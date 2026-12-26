use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus, MediaPropertiesChangedEventArgs,
    PlaybackInfoChangedEventArgs, TimelinePropertiesChangedEventArgs,
};
use windows::Storage::Streams::{DataReader, IInputStream, IRandomAccessStreamReference};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeHighQualityCubic,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::Interface;

use super::{DecodedBitmap, MediaCommand, MediaSnapshot, NotchEvent, WM_APP_NOTCH_EVENT};

const THUMBNAIL_TARGET_PX: u32 = 96;
const MAX_THUMBNAIL_STREAM_BYTES: u64 = 16 * 1024 * 1024;
const INTERNAL_QUEUE_CAPACITY: usize = 64;

/// Internal messages multiplexed onto the single `lyco-smtc` MTA worker loop.
#[derive(Debug, Clone, Copy)]
enum WorkerSignal {
    Command(MediaCommand),
    SessionChanged,
    MediaPropertiesChanged,
    PlaybackInfoChanged,
    TimelinePropertiesChanged,
}

/// RAII guard ensuring `RoUninitialize()` is called on worker thread exit.
struct RoMtaGuard;

impl RoMtaGuard {
    fn init() -> Result<Self, String> {
        // SAFETY: Initializes the dedicated `lyco-smtc` background thread as a WinRT MTA apartment.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .map_err(|err| format!("RoInitialize(RO_INIT_MULTITHREADED) failed: {err}"))?;
        Ok(Self)
    }
}

impl Drop for RoMtaGuard {
    fn drop(&mut self) {
        // SAFETY: Balances the successful `RoInitialize` call on this thread.
        unsafe { RoUninitialize() };
    }
}

struct ActiveSessionBinding {
    session: GlobalSystemMediaTransportControlsSession,
    props_token: Option<i64>,
    playback_token: Option<i64>,
    timeline_token: Option<i64>,
}

impl ActiveSessionBinding {
    fn detach(&mut self) {
        if let Some(tok) = self.props_token.take() {
            let _ = self.session.RemoveMediaPropertiesChanged(tok);
        }
        if let Some(tok) = self.playback_token.take() {
            let _ = self.session.RemovePlaybackInfoChanged(tok);
        }
        if let Some(tok) = self.timeline_token.take() {
            let _ = self.session.RemoveTimelinePropertiesChanged(tok);
        }
    }
}

impl Drop for ActiveSessionBinding {
    fn drop(&mut self) {
        self.detach();
    }
}

/// Handle owned by [`crate::notch::NotchController`] to send commands and stop `lyco-smtc`.
pub struct SmtcWorkerHandle {
    signal_tx: SyncSender<WorkerSignal>,
    join_handle: Option<JoinHandle<()>>,
}

impl SmtcWorkerHandle {
    /// Spawns the dedicated `lyco-smtc` MTA thread and returns a command sender for `NotchWindow`
    /// along with the lifecycle handle.
    pub fn spawn(
        hwnd: HWND,
        event_tx: SyncSender<NotchEvent>,
    ) -> Result<(Self, SyncSender<MediaCommand>), String> {
        let (signal_tx, signal_rx) = mpsc::sync_channel::<WorkerSignal>(INTERNAL_QUEUE_CAPACITY);
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<MediaCommand>(32);

        // Bridge non-blocking UI `MediaCommand`s into the worker's unified signal queue.
        let bridge_signal_tx = signal_tx.clone();
        let _ = thread::Builder::new()
            .name("lyco-smtc-cmd".to_owned())
            .spawn(move || {
                while let Ok(cmd) = cmd_rx.recv() {
                    let is_shutdown = cmd == MediaCommand::Shutdown;
                    let _ = bridge_signal_tx.send(WorkerSignal::Command(cmd));
                    if is_shutdown {
                        break;
                    }
                }
            });

        let hwnd_raw = hwnd.0 as isize;
        let worker_signal_tx = signal_tx.clone();

        let join_handle = thread::Builder::new()
            .name("lyco-smtc".to_owned())
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    run_smtc_worker(hwnd_raw, event_tx, worker_signal_tx, signal_rx);
                }));
            })
            .map_err(|err| format!("Failed to spawn lyco-smtc thread: {err}"))?;

        Ok((
            Self {
                signal_tx,
                join_handle: Some(join_handle),
            },
            cmd_tx,
        ))
    }

    pub fn shutdown(&mut self) {
        let _ = self
            .signal_tx
            .try_send(WorkerSignal::Command(MediaCommand::Shutdown));
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SmtcWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_smtc_worker(
    hwnd_raw: isize,
    event_tx: SyncSender<NotchEvent>,
    signal_tx: SyncSender<WorkerSignal>,
    signal_rx: Receiver<WorkerSignal>,
) {
    let _ro_guard = match RoMtaGuard::init() {
        Ok(guard) => guard,
        Err(err) => {
            tracing::warn!(error = %err, "lyco-smtc failed to enter WinRT MTA; exiting worker");
            return;
        }
    };

    let wic_factory: Option<IWICImagingFactory> =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();

    let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.join())
    {
        Ok(mgr) => mgr,
        Err(err) => {
            tracing::warn!(error = %err, "SMTC SessionManager::RequestAsync failed; exiting worker");
            return;
        }
    };

    let session_changed_tx = signal_tx.clone();
    let session_changed_handler = TypedEventHandler::<
        GlobalSystemMediaTransportControlsSessionManager,
        CurrentSessionChangedEventArgs,
    >::new(move |_sender, _args| {
        let _ = session_changed_tx.try_send(WorkerSignal::SessionChanged);
        Ok(())
    });

    let manager_token = manager
        .CurrentSessionChanged(&session_changed_handler)
        .ok();

    let mut active_binding = bind_current_session(&manager, &signal_tx);
    let mut last_track_key: Option<(String, String, String)> = None;
    let mut last_thumb_hash: Option<u64> = None;

    // Emit initial media snapshot immediately after startup.
    emit_snapshot(
        hwnd_raw,
        &event_tx,
        active_binding.as_ref().map(|b| &b.session),
        wic_factory.as_ref(),
        &mut last_track_key,
        &mut last_thumb_hash,
        true,
    );

    while let Ok(first_sig) = signal_rx.recv() {
        let mut should_shutdown = false;
        let mut rebind_session = false;
        let mut refresh_props = false;
        let mut refresh_playback = false;
        let mut commands: Vec<MediaCommand> = Vec::new();

        classify_signal(
            first_sig,
            &mut should_shutdown,
            &mut rebind_session,
            &mut refresh_props,
            &mut refresh_playback,
            &mut commands,
        );

        // Coalesce any queued bursts without dropping commands.
        while let Ok(next_sig) = signal_rx.try_recv() {
            classify_signal(
                next_sig,
                &mut should_shutdown,
                &mut rebind_session,
                &mut refresh_props,
                &mut refresh_playback,
                &mut commands,
            );
        }

        if should_shutdown {
            break;
        }

        if rebind_session {
            if let Some(mut old) = active_binding.take() {
                old.detach();
            }
            active_binding = bind_current_session(&manager, &signal_tx);
            refresh_props = true;
        }

        for cmd in commands {
            if let Some(ref binding) = active_binding {
                execute_media_command(&binding.session, cmd);
            }
        }

        if refresh_props || refresh_playback {
            emit_snapshot(
                hwnd_raw,
                &event_tx,
                active_binding.as_ref().map(|b| &b.session),
                wic_factory.as_ref(),
                &mut last_track_key,
                &mut last_thumb_hash,
                refresh_props,
            );
        }
    }

    if let Some(mut binding) = active_binding.take() {
        binding.detach();
    }
    if let Some(tok) = manager_token {
        let _ = manager.RemoveCurrentSessionChanged(tok);
    }
}

fn classify_signal(
    sig: WorkerSignal,
    should_shutdown: &mut bool,
    rebind_session: &mut bool,
    refresh_props: &mut bool,
    refresh_playback: &mut bool,
    commands: &mut Vec<MediaCommand>,
) {
    match sig {
        WorkerSignal::Command(MediaCommand::Shutdown) => *should_shutdown = true,
        WorkerSignal::Command(cmd) => commands.push(cmd),
        WorkerSignal::SessionChanged => *rebind_session = true,
        WorkerSignal::MediaPropertiesChanged => *refresh_props = true,
        WorkerSignal::PlaybackInfoChanged | WorkerSignal::TimelinePropertiesChanged => {
            *refresh_playback = true;
        }
    }
}

fn bind_current_session(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    signal_tx: &SyncSender<WorkerSignal>,
) -> Option<ActiveSessionBinding> {
    let session = manager.GetCurrentSession().ok()?;

    let props_tx = signal_tx.clone();
    let props_handler = TypedEventHandler::<
        GlobalSystemMediaTransportControlsSession,
        MediaPropertiesChangedEventArgs,
    >::new(move |_sender, _args| {
        let _ = props_tx.try_send(WorkerSignal::MediaPropertiesChanged);
        Ok(())
    });
    let props_token = session.MediaPropertiesChanged(&props_handler).ok();

    let playback_tx = signal_tx.clone();
    let playback_handler = TypedEventHandler::<
        GlobalSystemMediaTransportControlsSession,
        PlaybackInfoChangedEventArgs,
    >::new(move |_sender, _args| {
        let _ = playback_tx.try_send(WorkerSignal::PlaybackInfoChanged);
        Ok(())
    });
    let playback_token = session.PlaybackInfoChanged(&playback_handler).ok();

    let timeline_tx = signal_tx.clone();
    let timeline_handler = TypedEventHandler::<
        GlobalSystemMediaTransportControlsSession,
        TimelinePropertiesChangedEventArgs,
    >::new(move |_sender, _args| {
        let _ = timeline_tx.try_send(WorkerSignal::TimelinePropertiesChanged);
        Ok(())
    });
    let timeline_token = session.TimelinePropertiesChanged(&timeline_handler).ok();

    Some(ActiveSessionBinding {
        session,
        props_token,
        playback_token,
        timeline_token,
    })
}

/// Seeks the active SMTC session to `position_ms` (relative to `StartTime`) via
/// `TryChangePlaybackPositionAsync`, converting `ms * 10_000` into 100ns WinRT ticks.
pub fn seek_to_ms(
    session: &GlobalSystemMediaTransportControlsSession,
    position_ms: u64,
) -> bool {
    let start_ticks = session
        .GetTimelineProperties()
        .ok()
        .and_then(|t| t.StartTime().ok())
        .map(|ts| ts.duration.max(0))
        .unwrap_or(0);
    let offset_ticks = (position_ms.saturating_mul(10_000)).min(i64::MAX as u64) as i64;
    let target_ticks = start_ticks.saturating_add(offset_ticks);
    match session
        .TryChangePlaybackPositionAsync(target_ticks)
        .and_then(|op| op.join())
    {
        Ok(changed) => changed,
        Err(err) => {
            tracing::debug!(position_ms, error = %err, "SMTC seek_to_ms failed");
            false
        }
    }
}

fn execute_media_command(
    session: &GlobalSystemMediaTransportControlsSession,
    cmd: MediaCommand,
) {
    let res = match cmd {
        MediaCommand::PlayPause => session.TryTogglePlayPauseAsync().and_then(|op| op.join()),
        MediaCommand::Next => session.TrySkipNextAsync().and_then(|op| op.join()),
        MediaCommand::Previous => session.TrySkipPreviousAsync().and_then(|op| op.join()),
        MediaCommand::SeekTo(position_ms) => {
            let _ = seek_to_ms(session, position_ms);
            return;
        }
        MediaCommand::Shutdown => return,
    };
    if let Err(err) = res {
        tracing::debug!(?cmd, error = %err, "SMTC transport command failed");
    }
}

#[derive(Debug, Clone, Copy)]
struct PlaybackFlags {
    is_playing: bool,
    can_next: bool,
    can_previous: bool,
    can_seek: bool,
}

impl Default for PlaybackFlags {
    fn default() -> Self {
        Self {
            is_playing: false,
            can_next: true,
            can_previous: true,
            can_seek: true,
        }
    }
}

fn query_playback_flags(session: &GlobalSystemMediaTransportControlsSession) -> PlaybackFlags {
    let Ok(info) = session.GetPlaybackInfo() else {
        return PlaybackFlags::default();
    };
    let is_playing = info
        .PlaybackStatus()
        .map(|status| status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);
    let (can_next, can_previous, can_seek) = match info.Controls() {
        Ok(controls) => (
            controls.IsNextEnabled().unwrap_or(true),
            controls.IsPreviousEnabled().unwrap_or(true),
            controls.IsPlaybackPositionEnabled().unwrap_or(true),
        ),
        Err(_) => (true, true, true),
    };
    PlaybackFlags {
        is_playing,
        can_next,
        can_previous,
        can_seek,
    }
}

fn query_timeline_ms(
    session: &GlobalSystemMediaTransportControlsSession,
    is_playing: bool,
) -> (u64, u64, Option<Instant>) {
    let Ok(timeline) = session.GetTimelineProperties() else {
        return (0, 0, None);
    };
    let start_ticks = timeline
        .StartTime()
        .map(|ts| ts.duration.max(0))
        .unwrap_or(0);
    let end_ticks = timeline
        .EndTime()
        .map(|ts| ts.duration.max(0))
        .unwrap_or(0);
    let pos_ticks = timeline
        .Position()
        .map(|ts| ts.duration.max(0))
        .unwrap_or(0);

    let duration_ms = ((end_ticks.saturating_sub(start_ticks)).max(0) / 10_000) as u64;
    let mut raw_pos_ms = ((pos_ticks.saturating_sub(start_ticks)).max(0) / 10_000) as u64;

    // Compensate for stale SMTC Position() reports (common in Chrome/YouTube/Electron players)
    // using `LastUpdatedTime` when actively playing.
    if is_playing {
        if let Ok(last_updated) = timeline.LastUpdatedTime() {
            let updated_ticks = last_updated.universal_time;
            if updated_ticks > 0 {
                let ft = unsafe { GetSystemTimeAsFileTime() };
                let now_ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
                let updated_u64 = updated_ticks as u64;
                if now_ticks > updated_u64 {
                    let age_ms = (now_ticks - updated_u64) / 10_000;
                    // Guard against bogus/uninitialized timestamps (> 1 hour old).
                    if age_ms < 3_600_000 {
                        raw_pos_ms = raw_pos_ms.saturating_add(age_ms);
                    }
                }
            }
        }
    }

    let pos_ms = if duration_ms > 0 {
        raw_pos_ms.min(duration_ms)
    } else {
        raw_pos_ms
    };
    (pos_ms, duration_ms, Some(Instant::now()))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn emit_snapshot(
    hwnd_raw: isize,
    event_tx: &SyncSender<NotchEvent>,
    session: Option<&GlobalSystemMediaTransportControlsSession>,
    wic_factory: Option<&IWICImagingFactory>,
    last_track_key: &mut Option<(String, String, String)>,
    last_thumb_hash: &mut Option<u64>,
    allow_props_query: bool,
) {
    let Some(session) = session else {
        *last_track_key = None;
        *last_thumb_hash = None;
        send_event_to_ui(
            hwnd_raw,
            event_tx,
            NotchEvent::MediaUpdated(MediaSnapshot::default()),
        );
        return;
    };

    let flags = query_playback_flags(session);
    let (position_ms, duration_ms, timeline_updated_at) =
        query_timeline_ms(session, flags.is_playing);

    // When only PlaybackInfoChanged / TimelinePropertiesChanged fired and we already know
    // the current track metadata, reuse `(title, artist, album)` without re-decoding art.
    if !allow_props_query {
        if let Some((ref title, ref artist, ref album)) = *last_track_key {
            let snapshot = MediaSnapshot {
                title: title.clone(),
                artist: artist.clone(),
                album: album.clone(),
                is_playing: flags.is_playing,
                has_session: true,
                can_next: flags.can_next,
                can_previous: flags.can_previous,
                can_seek: flags.can_seek && duration_ms > 0,
                thumbnail: None,
                accent_rgb: None,
                position_ms,
                duration_ms,
                timeline_updated_at,
            };
            send_event_to_ui(hwnd_raw, event_tx, NotchEvent::MediaUpdated(snapshot));
            return;
        }
    }

    let props_opt = session
        .TryGetMediaPropertiesAsync()
        .and_then(|op| op.join())
        .ok();

    let Some(props) = props_opt else {
        let fallback = if let Some((ref title, ref artist, ref album)) = *last_track_key {
            MediaSnapshot {
                title: title.clone(),
                artist: artist.clone(),
                album: album.clone(),
                is_playing: flags.is_playing,
                has_session: true,
                can_next: flags.can_next,
                can_previous: flags.can_previous,
                can_seek: flags.can_seek && duration_ms > 0,
                thumbnail: None,
                accent_rgb: None,
                position_ms,
                duration_ms,
                timeline_updated_at,
            }
        } else {
            MediaSnapshot {
                is_playing: flags.is_playing,
                has_session: true,
                can_next: flags.can_next,
                can_previous: flags.can_previous,
                can_seek: flags.can_seek && duration_ms > 0,
                position_ms,
                duration_ms,
                timeline_updated_at,
                ..MediaSnapshot::default()
            }
        };
        send_event_to_ui(hwnd_raw, event_tx, NotchEvent::MediaUpdated(fallback));
        return;
    };

    let title = props
        .Title()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
        .trim()
        .to_owned();
    let artist = props
        .Artist()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
        .trim()
        .to_owned();
    let album = props
        .AlbumTitle()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
        .trim()
        .to_owned();

    *last_track_key = Some((title.clone(), artist.clone(), album.clone()));

    // Always inspect the raw thumbnail stream on MediaPropertiesChanged so late-arriving
    // thumbnails (e.g. Chrome replacing its browser logo with YouTube artwork under the
    // exact same title) are caught via content hash without re-decoding unchanged art.
    let (thumbnail, accent_rgb) = match (wic_factory, props.Thumbnail().ok()) {
        (Some(factory), Some(thumb_ref)) => match read_thumbnail_bytes(&thumb_ref) {
            Some(raw_bytes) => {
                let hash = fnv1a_64(&raw_bytes);
                if *last_thumb_hash != Some(hash) {
                    let decoded = decode_bytes_with_wic(factory, &raw_bytes);
                    let accent = decoded.as_ref().and_then(extract_spectrum_accent_rgb);
                    if decoded.is_some() {
                        *last_thumb_hash = Some(hash);
                    }
                    (decoded, accent)
                } else {
                    (None, None)
                }
            }
            None => {
                *last_thumb_hash = None;
                (None, None)
            }
        },
        _ => {
            *last_thumb_hash = None;
            (None, None)
        }
    };

    let snapshot = MediaSnapshot {
        title,
        artist,
        album,
        is_playing: flags.is_playing,
        has_session: true,
        can_next: flags.can_next,
        can_previous: flags.can_previous,
        can_seek: flags.can_seek && duration_ms > 0,
        thumbnail,
        accent_rgb,
        position_ms,
        duration_ms,
        timeline_updated_at,
    };

    send_event_to_ui(hwnd_raw, event_tx, NotchEvent::MediaUpdated(snapshot));
}

fn send_event_to_ui(hwnd_raw: isize, event_tx: &SyncSender<NotchEvent>, event: NotchEvent) {
    if event_tx.try_send(event).is_ok() && hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        // SAFETY: `PostMessageW` is thread-safe; invalid HWND after shutdown is ignored cleanly.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_NOTCH_EVENT, WPARAM(0), LPARAM(0)) };
    }
}

fn read_thumbnail_bytes(thumb_ref: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = thumb_ref.OpenReadAsync().ok()?.join().ok()?;
    let byte_len = stream.Size().ok()?;
    if byte_len == 0 || byte_len > MAX_THUMBNAIL_STREAM_BYTES {
        return None;
    }

    let input_stream: IInputStream = stream.cast().ok()?;
    let reader = DataReader::CreateDataReader(&input_stream).ok()?;
    let loaded = reader.LoadAsync(byte_len as u32).ok()?.join().ok()?;
    if loaded == 0 {
        let _ = reader.Close();
        return None;
    }

    let mut raw_bytes = vec![0u8; loaded as usize];
    if reader.ReadBytes(&mut raw_bytes).is_err() {
        let _ = reader.Close();
        return None;
    }
    let _ = reader.Close();

    Some(raw_bytes)
}

fn decode_bytes_with_wic(
    wic_factory: &IWICImagingFactory,
    raw_bytes: &[u8],
) -> Option<DecodedBitmap> {
    // SAFETY: All WIC COM objects are created and consumed locally on the MTA worker thread.
    unsafe {
        let wic_stream = wic_factory.CreateStream().ok()?;
        wic_stream.InitializeFromMemory(raw_bytes).ok()?;

        let decoder = wic_factory
            .CreateDecoderFromStream(&wic_stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;

        let mut src_w: u32 = 0;
        let mut src_h: u32 = 0;
        frame.GetSize(&mut src_w, &mut src_h).ok()?;
        if src_w == 0 || src_h == 0 {
            return None;
        }

        // Center-crop non-square thumbnails (e.g. 16:9 browser video frames) to a crisp square.
        let side = src_w.min(src_h);
        let cropped_source: IWICBitmapSource = if src_w != src_h {
            if let Ok(clipper) = wic_factory.CreateBitmapClipper() {
                let crop_rect = WICRect {
                    X: ((src_w - side) / 2) as i32,
                    Y: ((src_h - side) / 2) as i32,
                    Width: side as i32,
                    Height: side as i32,
                };
                if clipper.Initialize(&frame, &crop_rect).is_ok() {
                    clipper.into()
                } else {
                    frame.into()
                }
            } else {
                frame.into()
            }
        } else {
            frame.into()
        };

        let mut cur_w: u32 = 0;
        let mut cur_h: u32 = 0;
        cropped_source.GetSize(&mut cur_w, &mut cur_h).ok()?;
        if cur_w == 0 || cur_h == 0 {
            return None;
        }

        let scale = (THUMBNAIL_TARGET_PX as f32 / cur_w.max(cur_h) as f32).min(1.0);
        let dst_w = ((cur_w as f32 * scale).round() as u32).clamp(1, THUMBNAIL_TARGET_PX);
        let dst_h = ((cur_h as f32 * scale).round() as u32).clamp(1, THUMBNAIL_TARGET_PX);

        let scaled_source: IWICBitmapSource = if dst_w != cur_w || dst_h != cur_h {
            let scaler = wic_factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(
                    &cropped_source,
                    dst_w,
                    dst_h,
                    WICBitmapInterpolationModeHighQualityCubic,
                )
                .ok()?;
            scaler.into()
        } else {
            cropped_source
        };

        let converter = wic_factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaled_source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

        let stride = dst_w.checked_mul(4)?;
        let buf_len = (stride as usize).checked_mul(dst_h as usize)?;
        let mut bgra = vec![0u8; buf_len];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut bgra)
            .ok()?;

        Some(DecodedBitmap {
            width: dst_w,
            height: dst_h,
            data: bgra,
        })
    }
}

/// Samples a decoded premultiplied BGRA8 album art bitmap once to compute a vibrant,
/// OLED-legible RGB accent color for the compact equalizer spectrum bars.
fn extract_spectrum_accent_rgb(bmp: &DecodedBitmap) -> Option<[u8; 3]> {
    if bmp.width == 0 || bmp.height == 0 {
        return None;
    }
    let stride = (bmp.width as usize).checked_mul(4)?;
    let expected = stride.checked_mul(bmp.height as usize)?;
    if bmp.data.len() < expected {
        return None;
    }

    let step = if bmp.width >= 32 && bmp.height >= 32 {
        2usize
    } else {
        1usize
    };

    let mut sum_r = 0.0_f32;
    let mut sum_g = 0.0_f32;
    let mut sum_b = 0.0_f32;
    let mut total_w = 0.0_f32;

    let mut y = 0usize;
    while y < bmp.height as usize {
        let row = y * stride;
        let mut x = 0usize;
        while x < bmp.width as usize {
            let idx = row + x * 4;
            let b_p = bmp.data[idx];
            let g_p = bmp.data[idx + 1];
            let r_p = bmp.data[idx + 2];
            let a = bmp.data[idx + 3];

            if a >= 160 {
                let inv_a = 1.0 / (a as f32);
                let r = (r_p as f32 * inv_a).clamp(0.0, 1.0);
                let g = (g_p as f32 * inv_a).clamp(0.0, 1.0);
                let b = (b_p as f32 * inv_a).clamp(0.0, 1.0);
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;

                if lum >= 0.08 {
                    let max_c = r.max(g).max(b);
                    let min_c = r.min(g).min(b);
                    let chroma = max_c - min_c;
                    // Favor saturated accent pixels while still allowing monochrome covers.
                    let weight = 0.20 + chroma * 2.2;
                    sum_r += r * weight;
                    sum_g += g * weight;
                    sum_b += b * weight;
                    total_w += weight;
                }
            }
            x += step;
        }
        y += step;
    }

    if total_w <= 0.001 {
        return None;
    }

    let mut r = (sum_r / total_w).clamp(0.0, 1.0);
    let mut g = (sum_g / total_w).clamp(0.0, 1.0);
    let mut b = (sum_b / total_w).clamp(0.0, 1.0);

    // Subtle saturation boost if the sampled tone is slightly muted.
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    if max_c - min_c > 0.04 {
        const SAT_BOOST: f32 = 1.35;
        r = (lum + (r - lum) * SAT_BOOST).clamp(0.0, 1.0);
        g = (lum + (g - lum) * SAT_BOOST).clamp(0.0, 1.0);
        b = (lum + (b - lum) * SAT_BOOST).clamp(0.0, 1.0);
    }

    // Clamp minimum luminance so bars remain crisp on `#0B0B0D` OLED dark notch surface.
    const MIN_LUMINANCE: f32 = 0.48;
    let cur_lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if cur_lum < MIN_LUMINANCE {
        if cur_lum > 0.01 {
            let gain = (MIN_LUMINANCE / cur_lum).min(2.6);
            r = (r * gain).clamp(0.0, 1.0);
            g = (g * gain).clamp(0.0, 1.0);
            b = (b * gain).clamp(0.0, 1.0);
        }
        let after_lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if after_lum < MIN_LUMINANCE {
            let lift = ((MIN_LUMINANCE - after_lum) / (1.0 - after_lum).max(0.01)).clamp(0.0, 1.0);
            r = (r + (1.0 - r) * lift).clamp(0.0, 1.0);
            g = (g + (1.0 - g) * lift).clamp(0.0, 1.0);
            b = (b + (1.0 - b) * lift).clamp(0.0, 1.0);
        }
    }

    Some([
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ])
}
