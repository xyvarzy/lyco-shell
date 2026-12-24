pub mod power;
pub mod smtc;

use std::time::Instant;

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub use power::{BatterySnapshot, BatteryVisualTone, read_battery_snapshot};

/// Custom Win32 message posted by background providers (`lyco-smtc`) to wake `NotchWindow`
/// when new events are queued in the bounded `NotchEvent` channel.
pub const WM_APP_NOTCH_EVENT: u32 = WM_APP + 101;

/// Decoded premultiplied BGRA8 bitmap (`GUID_WICPixelFormat32bppPBGRA`) ready for `ID2D1Bitmap` upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Default soft white spectrum accent color (`#E5E5EA`) used when no album art is available.
pub const DEFAULT_SPECTRUM_ACCENT_RGB: [f32; 3] = [229.0 / 255.0, 229.0 / 255.0, 234.0 / 255.0];

/// Snapshot of the active Windows SMTC media session delivered from `lyco-smtc` to the UI thread.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaSnapshot {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub has_session: bool,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    pub thumbnail: Option<DecodedBitmap>,
    /// Extracted bright RGB accent sampled once on thumbnail decode for spectrum bars.
    pub accent_rgb: Option<[u8; 3]>,
    /// Last reported SMTC playback position in milliseconds.
    pub position_ms: u64,
    /// Last reported SMTC track duration (`EndTime`) in milliseconds.
    pub duration_ms: u64,
    /// Monotonic timestamp when `position_ms` was sampled from SMTC.
    pub timeline_updated_at: Option<Instant>,
}

impl MediaSnapshot {
    /// Returns the estimated playback position in milliseconds at `now`, advancing
    /// smoothly from `position_ms` while `is_playing == true`.
    pub fn interpolated_position_ms(&self, now: Instant) -> u64 {
        if !self.has_session {
            return 0;
        }
        let pos = if self.is_playing {
            if let Some(updated_at) = self.timeline_updated_at {
                let elapsed = now.saturating_duration_since(updated_at).as_millis() as u64;
                self.position_ms.saturating_add(elapsed)
            } else {
                self.position_ms
            }
        } else {
            self.position_ms
        };
        if self.duration_ms > 0 {
            pos.min(self.duration_ms)
        } else {
            pos
        }
    }
}

/// Events emitted from background notch providers to the UI thread.
#[derive(Debug, Clone)]
pub enum NotchEvent {
    MediaUpdated(MediaSnapshot),
}

/// Non-blocking media transport commands sent from the UI thread to the `lyco-smtc` worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
    SeekTo(u64),
    Shutdown,
}
