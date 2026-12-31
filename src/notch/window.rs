use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Instant;

use windows::Win32::Foundation::{
    CloseHandle, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, GetLastError,
    GlobalFree, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, S_OK, TRUE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRectRgn, CreateRoundRectRgn, DeleteObject, EnumDisplayMonitors,
    GetMonitorInfoW, HDC, HGDIOBJ, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST,
    InvalidateRect, MONITORINFO, MonitorFromPoint, MonitorFromWindow, ScreenToClient,
    SetWindowRgn, ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};
use windows::Win32::System::Com::{FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, DoDragDrop,
    IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize,
    RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, ReleaseCapture, SendInput,
    SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey,
    VIRTUAL_KEY, VK_A, VK_BACK, VK_C, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LBUTTON, VK_LEFT, VK_MENU, VK_N, VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP, VK_V, VK_VOLUME_DOWN, VK_VOLUME_UP, VK_X, VK_Y, VK_Z,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND,
    FindWindowW, GWLP_USERDATA, GetCursorPos, GetForegroundWindow, GetShellWindow,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW, IsWindow,
    IsWindowVisible, KillTimer, LoadCursorW, MA_ACTIVATE, MA_NOACTIVATE, MONITORINFOF_PRIMARY,
    MSGFLT_ALLOW, OBJID_WINDOW, PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, PostMessageW, RegisterClassExW, RegisterWindowMessageW, SM_CXDRAG,
    SM_CYDRAG, SW_HIDE,
    SW_SHOWNORMAL, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, WA_INACTIVE, WHEEL_DELTA,
    WINEVENT_OUTOFCONTEXT, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_COPYDATA,
    WM_DESTROY, WM_DROPFILES, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_NCHITTEST,
    WM_PAINT, WM_POWERBROADCAST, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::Win32::UI::Shell::{
    BHID_DataObject, DROPFILES, DragAcceptFiles, DragFinish, DragQueryFileW, HDROP, IShellItem,
    SHCreateItemFromParsingName, ShellExecuteW,
};
use windows::core::{BOOL, Error, HRESULT, Interface, PCWSTR, Ref, implement, w};
use windows::Win32::UI::WindowsAndMessaging::SWP_NOREDRAW;
use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionClip, CompositionColorBrush, CompositionGeometry,
    CompositionRoundedRectangleGeometry, Compositor, SpriteVisual, Visual,
};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};

use crate::config::SpotlightConfig;
use crate::notch::activity::{ActivityRange, ActivitySnapshot, WM_APP_NOTCH_ACTIVITY_EVENT};
use crate::notch::quick_control::{
    QuickControlReceiver, QuickControlRequester, QuickControlSnapshot, WM_APP_NOTCH_QC_EVENT,
};
use crate::notch::sysmon::{SysMonRequester, SysMonSnapshot, WM_APP_NOTCH_SYSMON_EVENT};
use crate::notch::chat::{
    ChatHit, ChatOutcome, ChatRequest, ChatRequester, ChatTurnPayload, ChatUpdate,
    WM_APP_NOTCH_CHAT_EVENT, format_chat_timestamp_ampm,
};
use crate::notch::config::{NotchConfig, ShortcutAutoCloseMode};
use crate::spotlight::actions::{
    ContextMenuOutcome, copy_text_to_clipboard, execute_entry, show_item_context_menu,
};
use crate::spotlight::indexer::{IndexEntry, SpotlightIndexer};
use crate::spotlight::parse_hotkey_spec;
use crate::notch::focus::FocusManager;
use crate::notch::fullscreen::{
    FULLSCREEN_DEBOUNCE_TIMER_ID, FullscreenMonitor, WindowOcclusion, detect_window_occlusion,
    is_foreground_transient_shell_flyout, is_window_dragging,
};
use crate::notch::ics::{IcsRequester, IcsUpdate, WM_APP_NOTCH_ICS_EVENT};
use crate::notch::lyrics::{
    LyricsRequest, LyricsRequester, LyricsStatus, LyricsUpdate, WM_APP_NOTCH_LYRICS_EVENT,
    lyrics_track_key,
};
use crate::notch::notif::{
    WM_APP_NOTCH_NOTIF_EVENT, WhatsAppNotification, focus_or_launch_whatsapp,
};
use crate::notch::providers::power::read_low_battery_threshold_pct;
use crate::notch::providers::{
    MediaCommand, NotchEvent, WM_APP_NOTCH_EVENT, read_battery_snapshot,
};
use crate::notch::renderer::{
    NotchRenderer, WM_APP_NOTCH_CLIP_THUMB_READY, WM_APP_NOTCH_LYCODUCK_READY,
};
use crate::notch::state::{
    AskGeminiLayout, ClipboardPaneLayout,
    HiddenBehavior, HomeCardHit, HomePaneLayout, HomeSliderKind,
    HomeSubView, HomeSubViewLayout,
    LyricsSplitLayout, MediaButton,
    NotchMode, NotchSlide, NotchState, NotepadPaneLayout, PEEK_HEIGHT_DIP, PEEK_HIT_HEIGHT_DIP, PEEK_OPACITY,
    PEEK_WIDTH_DIP, PillRect, ScreenTimeHit, ScreenTimePaneLayout, SlideNavHit, SlideNavLayout,
    TasksHit, TasksPaneLayout, TimerHit, TimerPaneLayout, TranslatePaneLayout, UrgencyPeekHit, UrgencyPeekLayout,
    WifiContextMenuState, canvas_logical_size,
    format_local_clock_hhmm, resolve_occlusion_hidden_behavior, ui_scale,
};
use crate::notch::tasks::{format_ymd, shift_month};
use crate::notch::translate::{
    TRANSLATE_DEBOUNCE_MS, TranslateHit, TranslateRequest, TranslateRequester, TranslateStatus,
    TranslateUpdate, WM_APP_NOTCH_TRANSLATE_EVENT,
};
use crate::win32::gpu_context::SharedGpuContext;

mod multimon;

const NOTCH_WINDOW_CLASS: PCWSTR = w!("LycoNotchWindow");
const NOTCH_WINDOW_TITLE: PCWSTR = w!("LycoNotch");
const NOTCH_BACKDROP_CLASS: PCWSTR = w!("LycoNotchFrostedBackdrop");
const NOTCH_BACKDROP_TITLE: PCWSTR = w!("LycoNotchFrostedBackdrop");
const RELOAD_CONFIG_MSG_NAME: PCWSTR = w!("LycoShell_ReloadConfig");
const WM_COPYGLOBALDATA: u32 = 0x0049;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_APP_NOTCH_OVERVIEW_SYNC: u32 = WM_APP + 102;
const WM_APP_NOTCH_ALT_TAB_SYNC: u32 = WM_APP + 104;
const ANIM_TIMER_ID: usize = 1;
const PEEK_REVEAL_TIMER_ID: usize = 3;
const CLOCK_TIMER_ID: usize = 4;
const LYRICS_SYNC_TIMER_ID: usize = 5;
const SHRINK_GRACE_TIMER_ID: usize = 6;
const BATTERY_TIMER_ID: usize = 7;
const AUTO_COLLAPSE_TIMER_ID: usize = 8;
const FILE_SHELF_DRAG_CLOSE_TIMER_ID: usize = 9;
const TRANSLATE_DEBOUNCE_TIMER_ID: usize = 10;
const STARTUP_PEEK_TIMER_ID: usize = 11;
const SHORTCUT_AUTO_CLOSE_TIMER_ID: usize = 12;
const NOTEPAD_SAVE_TIMER_ID: usize = 13;
const NOTEPAD_SAVE_DEBOUNCE_MS: u32 = 500;
const LYCODUCK_IDLE_EVICT_TIMER_ID: usize = 14;
const FILE_SHELF_DRAG_POLL_TIMER_ID: usize = 17;
const FILE_SHELF_DRAG_POLL_INTERVAL_MS: u32 = 55;
const LYCODUCK_IDLE_EVICT_MS: u32 = 15_000;
const SHORTCUT_AUTO_CLOSE_MS: u32 = 5_000;
/// Short startup wait (ms) so initial `.ics` fetch can arrive before firing startup UrgencyPeek.
const STARTUP_PEEK_FALLBACK_MS: u32 = 2_500;
const GOOGLE_CALENDAR_URL: &str = "https://calendar.google.com";
const GOOGLE_TASKS_URL: &str = "https://tasks.google.com";
/// ~144 Hz animation tick interval while springs are actively moving.
const ANIM_SPRING_INTERVAL_MS: u32 = 7;
/// ~30 fps lightweight tick interval for compact equalizer spectrum when springs are settled.
const ANIM_SPECTRUM_INTERVAL_MS: u32 = 33;
/// Hover delay (ms) over the peek handle / invisible top zone before revealing the notch.
const PEEK_REVEAL_DELAY_MS: u32 = 250;
/// 1-second lightweight check for minute rollover (`HH:MM`); renders only when the minute changes.
const CLOCK_TIMER_INTERVAL_MS: u32 = 1000;
/// ~150 ms lightweight lyric line synchronization interval while playing in `LyricsSplit`/`LyricsSingle`.
const LYRICS_SYNC_INTERVAL_MS: u32 = 150;
/// Post-shrink grace check (ms) after collapsing `LyricsSplit -> MediaExpanded`.
const SHRINK_GRACE_CHECK_MS: u32 = 310;
/// Low-frequency 30-second fallback timer for battery percentage updates (`WM_POWERBROADCAST`
/// handles instant AC/charging/saver transitions).
const BATTERY_POLL_INTERVAL_MS: u32 = 30_000;
/// Region padding around `current_pill_rect` (DIPs) so concave top ears (up to 16 DIP) and
/// bottom border are unclipped while keeping outside areas click-through.
const RGN_PAD_X_DIP: f32 = 16.0;
const RGN_PAD_BOTTOM_DIP: f32 = 2.0;

/// Embedded 16-bit PCM WAV alarm (`assets/sounds/timer_alarm.wav`) with `'static` lifetime
/// so `PlaySoundW(SND_MEMORY | SND_ASYNC | SND_LOOP)` never dangles or blocks the UI thread.
const EMBEDDED_TIMER_ALARM_WAV: &[u8] = include_bytes!("../../assets/sounds/timer_alarm.wav");

const SND_ASYNC: u32 = 0x0001;
const SND_NODEFAULT: u32 = 0x0002;
const SND_MEMORY: u32 = 0x0004;
const SND_LOOP: u32 = 0x0008;
const SND_FILENAME: u32 = 0x0002_0000;
const MB_ICONINFORMATION_FLAG: u32 = 0x0000_0040;

#[link(name = "winmm")]
unsafe extern "system" {
    fn PlaySoundW(psz_sound: *const u16, hmod: *const c_void, fdw_sound: u32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn Beep(dw_freq: u32, dw_duration: u32) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBeep(u_type: u32) -> i32;
}

/// Starts non-blocking Timer Done alarm audio with clear diagnostic logging and safe fallbacks:
/// 1. Custom `cfg.timer_alarm_wav` file (if configured and present on disk) via `PlaySoundW`.
/// 2. Embedded `'static` PCM WAV (`assets/sounds/timer_alarm.wav`) via `PlaySoundW(SND_MEMORY | SND_ASYNC | SND_LOOP)`.
/// 3. Windows system default WAV (`C:\Windows\Media\Alarm04.wav`) via `PlaySoundW`.
/// 4. Background-thread `MessageBeep` + two-tone `Beep` fallback so the UI thread never blocks.
fn play_timer_done_alarm(cfg: &NotchConfig) {
    // 1. User-configured custom WAV file (if explicitly set and exists).
    if let Some(ref custom_path) = cfg.timer_alarm_wav {
        let trimmed = custom_path.trim();
        if !trimmed.is_empty() && std::path::Path::new(trimmed).is_file() {
            let wide: Vec<u16> = std::ffi::OsStr::new(trimmed)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let ok = unsafe {
                PlaySoundW(
                    wide.as_ptr(),
                    ptr::null(),
                    SND_FILENAME | SND_ASYNC | SND_LOOP | SND_NODEFAULT,
                )
            };
            if ok != 0 {
                tracing::info!(
                    method = "PlaySoundW(SND_FILENAME)",
                    path = trimmed,
                    "Timer Done alarm started"
                );
                return;
            }
            let err = unsafe { GetLastError().0 };
            tracing::warn!(
                method = "PlaySoundW(SND_FILENAME)",
                path = trimmed,
                last_error = err,
                "Custom Timer Done WAV failed; falling back to embedded WAV"
            );
        }
    }

    // 2. Embedded `'static` PCM WAV (`assets/sounds/timer_alarm.wav`).
    let mem_ok = unsafe {
        PlaySoundW(
            EMBEDDED_TIMER_ALARM_WAV.as_ptr() as *const u16,
            ptr::null(),
            SND_MEMORY | SND_ASYNC | SND_LOOP | SND_NODEFAULT,
        )
    };
    if mem_ok != 0 {
        tracing::info!(
            method = "PlaySoundW(SND_MEMORY)",
            bytes = EMBEDDED_TIMER_ALARM_WAV.len(),
            "Timer Done alarm started"
        );
        return;
    }
    let mem_err = unsafe { GetLastError().0 };
    tracing::warn!(
        method = "PlaySoundW(SND_MEMORY)",
        last_error = mem_err,
        "Embedded Timer Done WAV failed; trying Windows default alarm WAV"
    );

    // 3. Windows default system alarm WAV (`C:\Windows\Media\Alarm04.wav`).
    let fallback_path = cfg.effective_timer_alarm_wav();
    if std::path::Path::new(fallback_path).is_file() {
        let wide: Vec<u16> = std::ffi::OsStr::new(fallback_path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let file_ok = unsafe {
            PlaySoundW(
                wide.as_ptr(),
                ptr::null(),
                SND_FILENAME | SND_ASYNC | SND_LOOP | SND_NODEFAULT,
            )
        };
        if file_ok != 0 {
            tracing::info!(
                method = "PlaySoundW(SND_FILENAME_DEFAULT)",
                path = fallback_path,
                "Timer Done alarm started"
            );
            return;
        }
        let file_err = unsafe { GetLastError().0 };
        tracing::warn!(
            method = "PlaySoundW(SND_FILENAME_DEFAULT)",
            path = fallback_path,
            last_error = file_err,
            "Default Windows alarm WAV failed; falling back to MessageBeep/Beep"
        );
    }

    // 4. Non-blocking fallback chime on a background thread so UI never stalls.
    let _ = std::thread::Builder::new()
        .name("lyco-timer-beep".to_owned())
        .spawn(|| {
            let mb_ok = unsafe { MessageBeep(MB_ICONINFORMATION_FLAG) };
            let b1_ok = unsafe { Beep(880, 180) };
            let b2_ok = unsafe { Beep(1046, 280) };
            tracing::info!(
                method = "MessageBeep+Beep",
                message_beep_ok = mb_ok != 0,
                beep1_ok = b1_ok != 0,
                beep2_ok = b2_ok != 0,
                "Timer Done fallback chime executed"
            );
        });
}

/// Stops any active asynchronous/looping Timer Done `PlaySoundW` playback immediately.
fn stop_timer_done_alarm() {
    let _ = unsafe { PlaySoundW(ptr::null(), ptr::null(), 0) };
}

static NOTCH_BLUR_CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

/// Separate, click-through backdrop surface. The notch HWND is already owned by a DirectComposition
/// target (one HWND can only host one composition target), so this sibling HWND hosts a
/// `Windows.UI.Composition` tree whose `HostBackdropBrush` sprite is clipped by an anti-aliased
/// `CompositionRoundedRectangleGeometry` that tracks the live pill rectangle.
struct CompositionBackdrop {
    _dispatcher: Option<DispatcherQueueController>,
    _compositor: Compositor,
    _target: DesktopWindowTarget,
    sprite: SpriteVisual,
    geometry: CompositionRoundedRectangleGeometry,
    solid: Option<CompositionColorBrush>,
    dark: bool,
}

impl CompositionBackdrop {
    fn new(hwnd: HWND, dark: bool) -> windows::core::Result<Self> {
        let dispatcher = if DispatcherQueue::GetForCurrentThread().is_ok() {
            None
        } else {
            let options = DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            };
            Some(unsafe { CreateDispatcherQueueController(options) }?)
        };
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true) }?;
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root.cast::<Visual>()?)?;

        let sprite = compositor.CreateSpriteVisual()?;
        let geometry = compositor.CreateRoundedRectangleGeometry()?;
        let clip = compositor.CreateGeometricClip()?;
        clip.SetGeometry(&geometry.cast::<CompositionGeometry>()?)?;
        sprite.SetClip(&clip.cast::<CompositionClip>()?)?;
        root.Children()?.InsertAtTop(&sprite.cast::<Visual>()?)?;

        let mut this = Self {
            _dispatcher: dispatcher,
            _compositor: compositor,
            _target: target,
            sprite,
            geometry,
            solid: None,
            dark,
        };
        this.apply_brush()?;
        Ok(this)
    }

    /// Prefers the host backdrop (frosted) brush; falls back to a solid theme color brush.
    fn apply_brush(&mut self) -> windows::core::Result<()> {
        let compositor = &self._compositor;
        match compositor
            .CreateHostBackdropBrush()
            .and_then(|brush| brush.cast::<CompositionBrush>())
        {
            Ok(brush) => {
                tracing::info!("Notch backdrop: HostBackdropBrush created (acrylic)");
                self.solid = None;
                self.sprite.SetBrush(&brush)
            }
            Err(err) => {
                tracing::warn!("HostBackdropBrush unavailable ({err}); using translucent tint fallback");
                let color = if self.dark {
                    Color { A: 96, R: 11, G: 11, B: 13 }
                } else {
                    Color { A: 112, R: 250, G: 250, B: 252 }
                };
                let brush = compositor.CreateColorBrush()?;
                brush.SetColor(color)?;
                self.sprite.SetBrush(&brush.cast::<CompositionBrush>()?)?;
                self.solid = Some(brush);
                Ok(())
            }
        }
    }

    fn set_theme(&mut self, dark: bool) {
        if self.dark == dark {
            return;
        }
        self.dark = dark;
        if let Some(brush) = &self.solid {
            let color = if dark {
                Color { A: 96, R: 11, G: 11, B: 13 }
            } else {
                Color { A: 112, R: 250, G: 250, B: 252 }
            };
            let _ = brush.SetColor(color);
        }
    }

    /// Updates the pill visual (window-local physical pixels) and its rounded clip.
    fn update(&self, offset: (f32, f32), size: (f32, f32), radius: f32) -> windows::core::Result<()> {
        let size_v = Vector2 { x: size.0, y: size.1 };
        self.sprite.SetOffset(Vector3 { x: offset.0, y: offset.1, z: 0.0 })?;
        self.sprite.SetSize(size_v)?;
        self.geometry.SetSize(size_v)?;
        self.geometry.SetCornerRadius(Vector2 { x: radius, y: radius })
    }
}

struct FrostedBackdropWindow {
    hwnd: HWND,
    composition: CompositionBackdrop,
    last_bounds: Option<(i32, i32, i32, i32)>,
    /// Last applied (offset_x, offset_y, width, height, radius) so unchanged frames skip COM calls.
    last_visual: Option<[f32; 5]>,
    last_detached: Option<bool>,
}

impl FrostedBackdropWindow {
    fn create(dark: bool) -> Option<Self> {
        let hinstance = unsafe { GetModuleHandleW(None) }
            .ok()
            .map(|m| HINSTANCE(m.0))?;
        let registered = *NOTCH_BLUR_CLASS_REGISTERED.get_or_init(|| {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(notch_backdrop_wnd_proc),
                hInstance: hinstance,
                lpszClassName: NOTCH_BACKDROP_CLASS,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) != 0 }
        });
        if !registered {
            tracing::warn!("Could not register the notch frosted backdrop window class");
            return None;
        }
        let ex_style = WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_TRANSPARENT
            | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                NOTCH_BACKDROP_CLASS,
                NOTCH_BACKDROP_TITLE,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinstance),
                None::<*const c_void>,
            )
        }
        .ok()?;
        if hwnd.is_invalid() {
            return None;
        }
        // NOTE: no WS_EX_LAYERED here. A layered window owns its own surface, which conflicts with
        // WS_EX_NOREDIRECTIONBITMAP + Windows.UI.Composition and can stall DWM (global freeze).
        // The backdrop is pill-sized, so WS_EX_TRANSPARENT + HTTRANSPARENT is sufficient.
        match CompositionBackdrop::new(hwnd, dark) {
            Ok(composition) => {
                tracing::info!(hwnd = ?hwnd, "Created Windows.UI.Composition notch backdrop");
                Some(Self {
                    hwnd,
                    composition,
                    last_bounds: None,
                    last_visual: None,
                    last_detached: None,
                })
            }
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                tracing::warn!("Windows.UI.Composition backdrop unavailable ({err}); rendering without backdrop");
                None
            }
        }
    }

    fn sync(
        &mut self,
        main_hwnd: HWND,
        state: &NotchState,
        enabled: bool,
        dpi_scale: f32,
        canvas_w: u32,
        dark: bool,
    ) {
        let pill = state.current_pill_rect(canvas_w as f32, dpi_scale);
        // Docked / morphing notch includes concave top ears that a rounded-rect clip cannot
        // cover; only show the rounded-rect backdrop once fully settled in floating mode.
        let force_flush_wa = state.whatsapp_toast_from_hidden
            && matches!(state.mode, NotchMode::WhatsAppToast | NotchMode::Hidden);
        let detached = !force_flush_wa && state.hanging_progress <= 0.001;
        if self.last_detached != Some(detached) {
            tracing::debug!(detached, "Notch backdrop docked/floating transition");
            self.last_detached = Some(detached);
        }
        if !enabled
            || !detached
            || state.faulted
            || state.opacity.value <= 0.01
            || pill.width() < 2.0
            || pill.height() < 2.0
        {
            self.hide();
            return;
        }
        let mut main_rect = RECT::default();
        if unsafe { GetWindowRect(main_hwnd, &mut main_rect) }.is_err() {
            self.hide();
            return;
        }
        let left = pill.left.floor();
        let top = pill.top.floor();
        let x = main_rect.left + left as i32;
        let y = main_rect.top + top as i32;
        let w = (pill.right.ceil() as i32 - left as i32).max(1);
        let h = (pill.bottom.ceil() as i32 - top as i32).max(1);
        let bounds = (x, y, w, h);
        let radius = (state.corner_radius.value.max(2.0) * dpi_scale)
            .min(pill.height() * 0.5)
            .min(pill.width() * 0.5);
        self.composition.set_theme(dark);
        let visual = [pill.left - left, pill.top - top, pill.width(), pill.height(), radius];
        if self.last_visual != Some(visual) {
            if let Err(err) = self
                .composition
                .update((visual[0], visual[1]), (visual[2], visual[3]), visual[4])
            {
                tracing::warn!("Notch backdrop visual update failed: {err}");
                self.hide();
                return;
            }
            self.last_visual = Some(visual);
        }
        if self.last_bounds != Some(bounds) {
            let moved = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(main_hwnd),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOREDRAW,
                )
            }
            .is_ok();
            if !moved {
                tracing::warn!("SetWindowPos failed for notch backdrop");
                self.hide();
                return;
            }
            self.last_bounds = Some(bounds);
        }
    }

    fn hide(&mut self) {
        if self.last_bounds.take().is_some() {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        self.last_visual = None;
    }
}

impl Drop for FrostedBackdropWindow {
    fn drop(&mut self) {
        self.hide();
        if !self.hwnd.is_invalid() {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

unsafe extern "system" fn notch_backdrop_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(hwnd), None) };
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.notepad_paint_pending {
                    inner.notepad_paint_pending = false;
                    if !inner.state.faulted && inner.config.enabled {
                        let t0 = Instant::now();
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                        tracing::debug!(
                            wm_paint_ms = format_args!("{:.3}", t0.elapsed().as_secs_f64() * 1000.0),
                            "notch WM_PAINT coalesced notes repaint"
                        );
                    }
                }
            });
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

static CLASS_REGISTRATION: OnceLock<Result<(), String>> = OnceLock::new();
static RELOAD_CONFIG_MSG: OnceLock<u32> = OnceLock::new();
static OVERVIEW_HOOK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static OVERVIEW_ACTIVE_OVERLAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// Tracks `lyco-shell`'s active overlay mode so `OverviewOverlayHook` distinguishes
/// `Win+Tab` Overview (`2`) from `Alt+Tab` switcher (`1`) and idle (`0`).
static SHELL_OVERLAY_MODE: AtomicU8 = AtomicU8::new(0);

const SHELL_MODE_NONE: u8 = 0;
const SHELL_MODE_ALT_TAB: u8 = 1;
const SHELL_MODE_OVERVIEW: u8 = 2;

/// Notifies `lyco-notch` about `lyco-shell`'s active overlay mode (`Overview` vs `Alt+Tab`).
///
/// During `Alt+Tab`, the notch stays visible (`Compact` / `TopBar` untouched; any expanded
/// `MediaExpanded` / `Spotlight` / `Tasks` panel smoothly collapses back to `Compact` without
/// hiding the notch or stealing keyboard focus).
pub fn notify_shell_overlay_mode(is_overview: bool, is_alt_tab: bool) {
    let next = if is_overview {
        SHELL_MODE_OVERVIEW
    } else if is_alt_tab {
        SHELL_MODE_ALT_TAB
    } else {
        SHELL_MODE_NONE
    };
    SHELL_OVERLAY_MODE.store(next, Ordering::Relaxed);

    if next == SHELL_MODE_ALT_TAB {
        let target_raw = OVERVIEW_HOOK_TARGET_HWND.load(Ordering::Relaxed);
        if target_raw != 0 {
            let notch_hwnd = HWND(target_raw as *mut c_void);
            let _ = unsafe {
                PostMessageW(
                    Some(notch_hwnd),
                    WM_APP_NOTCH_ALT_TAB_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }
}

/// Returns the system-wide registered Win32 message ID for `"LycoShell_ReloadConfig"`.
fn reload_config_window_message() -> u32 {
    *RELOAD_CONFIG_MSG.get_or_init(|| unsafe { RegisterWindowMessageW(RELOAD_CONFIG_MSG_NAME) })
}

/// Loads the latest `[notch]` section from the active `config.toml` (`<exe_dir>` or `%APPDATA%`).
fn reload_notch_config_from_disk() -> Option<NotchConfig> {
    let exe_candidate = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("config.toml")));
    let appdata_candidate = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| std::path::PathBuf::from(v).join("lyco-shell").join("config.toml"));

    for candidate in [exe_candidate, appdata_candidate].into_iter().flatten() {
        if candidate.is_file() {
            if let Ok(app_cfg) = crate::config::AppConfig::try_load_from_path(&candidate) {
                return Some(app_cfg.notch);
            }
        }
    }
    None
}

/// Own-process WinEvent observer that detects when `lyco-shell`'s fullscreen Overview (`Win+Tab`)
/// overlay window is shown or hidden, triggering smooth notch close/open transitions.
struct OverviewOverlayHook {
    target_hwnd_raw: isize,
    hooks: [Option<HWINEVENTHOOK>; 4],
}

impl OverviewOverlayHook {
    fn new(notch_hwnd: HWND) -> Self {
        let raw = notch_hwnd.0 as isize;
        OVERVIEW_HOOK_TARGET_HWND.store(raw, Ordering::Relaxed);
        OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);

        let pid = unsafe { GetCurrentProcessId() };
        let events = [
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_HIDE,
            EVENT_OBJECT_DESTROY,
            EVENT_SYSTEM_FOREGROUND,
        ];

        let mut hooks = [None; 4];
        for (idx, ev) in events.into_iter().enumerate() {
            let h = unsafe {
                SetWinEventHook(
                    ev,
                    ev,
                    None,
                    Some(overview_win_event_proc),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if !h.is_invalid() {
                hooks[idx] = Some(h);
            }
        }

        Self {
            target_hwnd_raw: raw,
            hooks,
        }
    }

    fn unhook(&mut self) {
        let _ = OVERVIEW_HOOK_TARGET_HWND.compare_exchange(
            self.target_hwnd_raw,
            0,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);

        for slot in &mut self.hooks {
            if let Some(h) = slot.take() {
                let _ = unsafe { UnhookWinEvent(h) };
            }
        }
    }
}

impl Drop for OverviewOverlayHook {
    fn drop(&mut self) {
        self.unhook();
    }
}

unsafe extern "system" fn overview_win_event_proc(
    _h_win_event_hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let target_raw = OVERVIEW_HOOK_TARGET_HWND.load(Ordering::Relaxed);
        if target_raw == 0 || hwnd.is_invalid() {
            return;
        }
        let notch_hwnd = HWND(target_raw as *mut c_void);
        if hwnd == notch_hwnd {
            return;
        }

        if event != EVENT_SYSTEM_FOREGROUND && (id_object != OBJID_WINDOW.0 || id_child != 0) {
            return;
        }

        match event {
            EVENT_OBJECT_SHOW | EVENT_SYSTEM_FOREGROUND => {
                // Only suppress the notch for genuine `Win+Tab` Overview overlays;
                // never hide the notch when `lyco-shell`'s own `Alt+Tab` switcher is open.
                if SHELL_OVERLAY_MODE.load(Ordering::Relaxed) != SHELL_MODE_ALT_TAB
                    && is_own_fullscreen_overlay(hwnd)
                {
                    let _ = unsafe {
                        PostMessageW(
                            Some(notch_hwnd),
                            WM_APP_NOTCH_OVERVIEW_SYNC,
                            WPARAM(1),
                            LPARAM(hwnd.0 as isize),
                        )
                    };
                }
            }
            EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => {
                let active_raw = OVERVIEW_ACTIVE_OVERLAY_HWND.load(Ordering::Relaxed);
                if active_raw != 0 && hwnd.0 as isize == active_raw {
                    let _ = unsafe {
                        PostMessageW(
                            Some(notch_hwnd),
                            WM_APP_NOTCH_OVERVIEW_SYNC,
                            WPARAM(0),
                            LPARAM(hwnd.0 as isize),
                        )
                    };
                }
            }
            _ => {}
        }
    }));
}

fn is_own_fullscreen_overlay(hwnd: HWND) -> bool {
    if hwnd.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        return false;
    }

    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err() {
        return false;
    }

    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let Some(mon_rect) = query_monitor_rect(hmon) else {
        return false;
    };

    let mon_w = mon_rect.right - mon_rect.left;
    let mon_h = mon_rect.bottom - mon_rect.top;
    mon_w > 0
        && mon_h > 0
        && win_rect.left <= mon_rect.left
        && win_rect.top <= mon_rect.top
        && win_rect.right >= mon_rect.right
        && win_rect.bottom >= mon_rect.bottom
}

fn overlay_covers_monitor(hwnd: HWND, target_monitor: HMONITOR) -> bool {
    if hwnd.is_invalid()
        || target_monitor.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        return false;
    }

    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err() {
        return false;
    }
    let Some(mon_rect) = query_monitor_rect(target_monitor) else {
        return false;
    };
    win_rect.left <= mon_rect.left
        && win_rect.top <= mon_rect.top
        && win_rect.right >= mon_rect.right
        && win_rect.bottom >= mon_rect.bottom
}

#[derive(Clone, Copy)]
struct MonitorGeometry {
    hmonitor: HMONITOR,
    rect: RECT,
    /// Monitor work area (`MONITORINFO::rcWork`) used to clamp the upscaled pill so it never
    /// overshoots the usable desktop region.
    work_rect: RECT,
    dpi_scale: f32,
    /// `true` when `MONITORINFOF_PRIMARY` is set for this monitor.
    primary: bool,
}

const SPOTLIGHT_HOTKEY_ID: i32 = 9001;
const ASK_GEMINI_HOTKEY_ID: i32 = 9002;
const NOTCH_TOGGLE_HOTKEY_ID: i32 = 9003;
const NOTCH_NAV_LEFT_HOTKEY_ID: i32 = 9004;
const NOTCH_NAV_RIGHT_HOTKEY_ID: i32 = 9005;
const NOTCH_ESC_HOTKEY_ID: i32 = 9006;
const SPOTLIGHT_CARET_TIMER_ID: usize = 9101;
const SPOTLIGHT_CARET_BLINK_MS: u32 = 530;
const SPOTLIGHT_MAX_QUERY_CHARS: usize = 128;
const TRANSLATE_CARET_TIMER_ID: usize = 9102;
const TRANSLATE_CARET_BLINK_MS: u32 = 530;
const CHAT_CARET_TIMER_ID: usize = 9103;
const CHAT_CARET_BLINK_MS: u32 = 530;
const HOME_WIFI_CARET_TIMER_ID: usize = 9104;
const HOME_WIFI_CARET_BLINK_MS: u32 = 530;
const WIFI_PASSWORD_MAX_CHARS: usize = 63;

struct NotchWindowInner {
    config: NotchConfig,
    spotlight_config: SpotlightConfig,
    spotlight_indexer: Option<SpotlightIndexer>,
    spotlight_entries: Vec<IndexEntry>,
    spotlight_hotkey_registered: bool,
    spotlight_caret_timer_active: bool,
    ask_gemini_hotkey_registered: bool,
    notch_toggle_hotkey_registered: bool,
    nav_hotkeys_registered: bool,
    shortcut_esc_hotkey_registered: bool,
    opened_via_shortcut: bool,
    shortcut_auto_close_pending: bool,
    state: NotchState,
    renderer: NotchRenderer,
    frosted_backdrop: Option<FrostedBackdropWindow>,
    frosted_backdrop_attempted: bool,
    focus_manager: FocusManager,
    fullscreen_monitor: Option<FullscreenMonitor>,
    overview_hook: Option<OverviewOverlayHook>,
    auto_overview_hwnd: Option<HWND>,
    target_monitor: HMONITOR,
    current_occlusion: WindowOcclusion,
    peek_reveal_pending: bool,
    auto_collapse_pending: bool,
    event_rx: Option<Receiver<NotchEvent>>,
    cmd_tx: Option<SyncSender<MediaCommand>>,
    lyrics_rx: Option<Receiver<LyricsUpdate>>,
    lyrics_req: Option<LyricsRequester>,
    lyrics_timer_active: bool,
    translate_rx: Option<Receiver<TranslateUpdate>>,
    translate_req: Option<TranslateRequester>,
    translate_caret_timer_active: bool,
    translate_debounce_pending: bool,
    notepad_save_pending: bool,
    notepad_paint_pending: bool,
    notepad_dragging_selection: bool,
    lycoduck_evict_pending: bool,
    chat_rx: Option<Receiver<ChatUpdate>>,
    chat_req: Option<ChatRequester>,
    chat_caret_timer_active: bool,
    ics_rx: Option<Receiver<IcsUpdate>>,
    ics_req: Option<IcsRequester>,
    notif_rx: Option<Receiver<WhatsAppNotification>>,
    activity_rx: Option<Receiver<ActivitySnapshot>>,
    sysmon_rx: Option<Receiver<SysMonSnapshot>>,
    sysmon_req: Option<SysMonRequester>,
    sysmon_polling_active: bool,
    qc_rx: Option<QuickControlReceiver>,
    qc_req: Option<QuickControlRequester>,
    pending_qc_snapshot: Option<QuickControlSnapshot>,
    home_wifi_caret_timer_active: bool,
    home_subview_owns_focus: bool,
    startup_peek_evaluated: bool,
    last_urgency_tick: Instant,
    /// **Effective layout scale** (`raw_dpi_scale * UI_SCALE`). Both `renderer.render` and every
    /// hit-test/region computation consume this single value so the ~1.15x UI upscale stays
    /// pixel-synchronised between what is drawn and what is clickable.
    dpi_scale: f32,
    /// Raw per-monitor DPI scale, used only for pure-DPI math (canvas px sizing, monitor
    /// logical-size conversion, DPI change detection).
    raw_dpi_scale: f32,
    width_px: u32,
    height_px: u32,
    last_rgn_rect: Option<(i32, i32, i32, i32)>,
    timer_interval_ms: Option<u32>,
    tracking_mouse: bool,
    last_tick: Instant,
    drop_target_registered: bool,
    /// Pending File Shelf drag-out candidate `(item_index, down_client_x, down_client_y)` awaiting
    /// either `SM_CXDRAG`/`SM_CYDRAG` threshold (`DoDragDrop`) or `WM_LBUTTONUP` (click-to-copy).
    file_shelf_drag_candidate: Option<(usize, i32, i32)>,
    /// Last observed Win32 clipboard sequence number so unchanged polls stay O(1).
    last_clipboard_seq: u32,
    /// Shared GPU context, kept so render-only mirror windows can create their own renderers.
    gpu: Rc<SharedGpuContext>,
    /// Render-only replicas on the other monitors (`monitor_mode = "all_monitors"`).
    mirrors: Vec<multimon::MirrorWindow>,
    /// Pending follow-hover target `(monitor, dwell_start)` (~250 ms debounce).
    follow_dwell: Option<(HMONITOR, Instant)>,
    follow_timer_active: bool,
    follow_tick_count: u32,
    /// Last observed primary monitor, used to detect the primary display moving.
    known_primary: HMONITOR,
}

/// Fixed-size, DirectComposition popup window for `lyco-notch`.
pub struct NotchWindow {
    hwnd: HWND,
    inner: Rc<RefCell<NotchWindowInner>>,
    destroyed: bool,
    ole_initialized: bool,
}

#[implement(IDropSource, Agile = false)]
struct FileShelfDropSource;

impl IDropSource_Impl for FileShelfDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        fescapepressed: windows::core::BOOL,
        grfkeystate: MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Starts a native Win32 OLE drag-out (`DoDragDrop`) for a File Shelf file/image using the Shell's
/// `IShellItem -> BHID_DataObject` handler so Explorer, browsers, and chat apps accept the drop.
fn start_file_shelf_drag_out(path: &std::path::Path) -> Result<(), &'static str> {
    if !path.exists() {
        return Err("File is missing");
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let shell_item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
            .map_err(|_| "Could not prepare file for drag")?;
    let data_obj: IDataObject = unsafe { shell_item.BindToHandler(None, &BHID_DataObject) }
        .map_err(|_| "Could not bind drag data object")?;
    let drop_source: IDropSource = FileShelfDropSource.into();
    let mut effect = DROPEFFECT_NONE;
    let hr = unsafe {
        DoDragDrop(
            &data_obj,
            &drop_source,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut effect,
        )
    };
    if hr == DRAGDROP_S_DROP || hr == DRAGDROP_S_CANCEL || hr.is_ok() {
        Ok(())
    } else {
        tracing::debug!(?hr, path = %path.display(), "DoDragDrop returned non-ok");
        Err("Drag-out was blocked")
    }
}

#[implement(IDropTarget, Agile = false)]
struct NotchDropTarget {
    hwnd_value: isize,
    has_valid_drag: AtomicBool,
}

impl NotchDropTarget {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd_value as *mut c_void)
    }
}

/// Returns `true` when Windows Shell (`shell32!CDragDropHelper`) is actively dragging a file
/// (mouse button held and top-level `SysDragImage` window is visible). Used to auto-expand the
/// Notch Clipboard drop zone when `uiAccess="true"` / elevated UIPI falls back to `WM_DROPFILES`,
/// and to allow multi-monitor Notch handoff during file drags.
pub(super) fn is_shell_file_drag_in_progress() -> bool {
    let mouse_down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0
        || unsafe { GetAsyncKeyState(VK_RBUTTON.0 as i32) } < 0;
    if !mouse_down {
        return false;
    }
    if let Ok(drag_hwnd) = unsafe { FindWindowW(w!("SysDragImage"), PCWSTR::null()) } {
        if !drag_hwnd.is_invalid() && unsafe { IsWindowVisible(drag_hwnd) }.as_bool() {
            return true;
        }
    }
    false
}

/// Expands the Notch into Clipboard drop-zone mode during a `WM_DROPFILES` Shell file drag and
/// arms [`FILE_SHELF_DRAG_POLL_TIMER_ID`] to collapse smoothly if the user moves away or cancels.
pub(super) fn begin_wm_dropfiles_drag_hover(hwnd: HWND) {
    if begin_file_drag_hover(hwnd) {
        let _ = unsafe {
            SetTimer(
                Some(hwnd),
                FILE_SHELF_DRAG_POLL_TIMER_ID,
                FILE_SHELF_DRAG_POLL_INTERVAL_MS,
                None,
            )
        };
    }
}

#[cfg_attr(not(debug_assertions), allow(unused_variables))]
fn dnd_diag_log(line: &str) {
    #[cfg(debug_assertions)]
    {
        use std::io::Write;
        let path = std::env::temp_dir().join("lyco-dnd.log");
        let ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "[{ts_ms}] {line}");
        }
    }
}

impl IDropTarget_Impl for NotchDropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _key_state: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
        point: &windows::Win32::Foundation::POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        catch_com_drop(|| {
            if effect.is_null() {
                dnd_diag_log("DragEnter: effect ptr is null");
                return Err(com_failure());
            }
            let in_effect = unsafe { *effect };
            let Some(data) = data.as_ref() else {
                self.has_valid_drag.store(false, Ordering::Relaxed);
                dnd_diag_log(&format!(
                    "DragEnter: data=None pt=({},{}) in_effect=0x{:X}",
                    point.x, point.y, in_effect.0
                ));
                unsafe { *effect = DROPEFFECT_NONE };
                return Ok(());
            };
            let format = hdrop_format();
            let qgd = unsafe { data.QueryGetData(&format) };
            let has_hdrop = qgd.is_ok();
            let qgd_hr = qgd.0;
            let chosen_effect = choose_drop_effect(in_effect);
            if !has_hdrop || chosen_effect == DROPEFFECT_NONE {
                self.has_valid_drag.store(false, Ordering::Relaxed);
                dnd_diag_log(&format!(
                    "DragEnter: REJECT hwnd={:?} pt=({},{}) has_hdrop={has_hdrop} qgd_hr=0x{:08X} in_effect=0x{:X}",
                    self.hwnd(),
                    point.x,
                    point.y,
                    qgd_hr as u32,
                    in_effect.0
                ));
                unsafe { *effect = DROPEFFECT_NONE };
                return Ok(());
            }
            self.has_valid_drag.store(true, Ordering::Relaxed);
            let began = begin_file_drag_hover(self.hwnd());
            dnd_diag_log(&format!(
                "DragEnter: hwnd={:?} pt=({},{}) has_hdrop={has_hdrop} qgd_hr=0x{:08X} in_effect=0x{:X} began={began}",
                self.hwnd(),
                point.x,
                point.y,
                qgd_hr as u32,
                in_effect.0
            ));
            if began {
                unsafe { *effect = chosen_effect };
            } else {
                unsafe { *effect = DROPEFFECT_NONE };
            }
            Ok(())
        })
    }

    fn DragOver(
        &self,
        _key_state: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
        _point: &windows::Win32::Foundation::POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        catch_com_drop(|| {
            if effect.is_null() {
                return Err(com_failure());
            }
            let in_effect = unsafe { *effect };
            let mut active = with_window_inner(self.hwnd(), |rc| {
                rc.try_borrow()
                    .map(|inner| inner.state.drag_hover_active)
                    .unwrap_or(false)
            })
            .unwrap_or(false);
            if !active && self.has_valid_drag.load(Ordering::Relaxed) {
                active = begin_file_drag_hover(self.hwnd());
            }
            let out_effect = if active {
                choose_drop_effect(in_effect)
            } else {
                DROPEFFECT_NONE
            };
            unsafe { *effect = out_effect };
            Ok(())
        })
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        catch_com_drop(|| {
            self.has_valid_drag.store(false, Ordering::Relaxed);
            dnd_diag_log(&format!("DragLeave: hwnd={:?}", self.hwnd()));
            end_file_drag_hover(self.hwnd(), 275);
            Ok(())
        })
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _key_state: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
        point: &windows::Win32::Foundation::POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        catch_com_drop(|| {
            self.has_valid_drag.store(false, Ordering::Relaxed);
            dnd_diag_log(&format!(
                "Drop: hwnd={:?} pt=({},{})",
                self.hwnd(),
                point.x,
                point.y
            ));
            if !effect.is_null() {
                unsafe { *effect = DROPEFFECT_NONE };
            }
            let Some(data) = data.as_ref() else {
                end_file_drag_hover(self.hwnd(), 275);
                return Ok(());
            };
            let format = hdrop_format();
            let medium = match unsafe { data.GetData(&format) } {
                Ok(medium) => medium,
                Err(err) => {
                    tracing::debug!(hwnd = ?self.hwnd(), error = %err, "IDataObject::GetData(CF_HDROP) failed");
                    set_file_shelf_feedback(self.hwnd(), "Could not read dropped files");
                    end_file_drag_hover(self.hwnd(), 275);
                    return Ok(());
                }
            };
            let medium = StgMediumGuard(medium);
            if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
                end_file_drag_hover(self.hwnd(), 275);
                return Ok(());
            }
            let hdrop = unsafe { HDROP(medium.0.u.hGlobal.0) };
            let paths = match query_dropped_paths(hdrop) {
                Ok(paths) => paths,
                Err(message) => {
                    set_file_shelf_feedback(self.hwnd(), message);
                    end_file_drag_hover(self.hwnd(), 275);
                    return Ok(());
                }
            };
            if paths.is_empty() {
                set_file_shelf_feedback(self.hwnd(), "Could not read dropped files");
                end_file_drag_hover(self.hwnd(), 275);
                return Ok(());
            }
            add_dropped_paths_to_shelf(self.hwnd(), paths);
            if !effect.is_null() {
                unsafe { *effect = DROPEFFECT_COPY };
            }
            Ok(())
        })
    }
}

fn catch_com_drop(f: impl FnOnce() -> windows::core::Result<()>) -> windows::core::Result<()> {
    match crate::win32::run_caught_ffi(f) {
        Ok(result) => result,
        Err(_) => Err(com_failure()),
    }
}

fn com_failure() -> Error {
    Error::from_hresult(HRESULT(0x8000_4005u32 as i32))
}

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: 15,
        ptd: ptr::null_mut(),
        dwAspect: 1,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn choose_drop_effect(allowed: DROPEFFECT) -> DROPEFFECT {
    if allowed.contains(DROPEFFECT_COPY) || allowed == DROPEFFECT_NONE {
        DROPEFFECT_COPY
    } else if allowed.contains(DROPEFFECT_LINK) {
        DROPEFFECT_LINK
    } else if allowed.contains(DROPEFFECT_MOVE) {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_NONE
    }
}

struct OwnedWin32Handle(HANDLE);

impl Drop for OwnedWin32Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

struct HdropFinishGuard(HDROP);

impl Drop for HdropFinishGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe { DragFinish(self.0) };
        }
    }
}

/// Reads a process's mandatory integrity RID (e.g. `0x2000` Medium, `0x3000` High).
fn query_process_integrity_rid(process: HANDLE) -> Option<u32> {
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_INTEGRITY_LEVEL_CLASS: u32 = 25;

    windows::core::link!("advapi32.dll" "system" fn OpenProcessToken(
        processhandle: HANDLE,
        desiredaccess: u32,
        tokenhandle: *mut HANDLE,
    ) -> BOOL);
    windows::core::link!("advapi32.dll" "system" fn GetTokenInformation(
        tokenhandle: HANDLE,
        tokeninformationclass: u32,
        tokeninformation: *mut c_void,
        tokeninformationlength: u32,
        returnlength: *mut u32,
    ) -> BOOL);
    windows::core::link!("advapi32.dll" "system" fn IsValidSid(
        psid: *const c_void,
    ) -> BOOL);
    windows::core::link!("advapi32.dll" "system" fn GetSidSubAuthorityCount(
        psid: *const c_void,
    ) -> *mut u8);
    windows::core::link!("advapi32.dll" "system" fn GetSidSubAuthority(
        psid: *const c_void,
        nsubauthority: u32,
    ) -> *mut u32);

    let mut token = HANDLE::default();
    if !unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.as_bool() {
        return None;
    }
    let _token_guard = OwnedWin32Handle(token);

    let mut needed: u32 = 0;
    let _ = unsafe {
        GetTokenInformation(
            token,
            TOKEN_INTEGRITY_LEVEL_CLASS,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if needed < size_of::<*const c_void>() as u32 || needed > 4096 {
        return None;
    }
    let mut buf = vec![0u8; needed as usize];
    if !unsafe {
        GetTokenInformation(
            token,
            TOKEN_INTEGRITY_LEVEL_CLASS,
            buf.as_mut_ptr().cast::<c_void>(),
            needed,
            &mut needed,
        )
    }
    .as_bool()
    {
        return None;
    }
    let sid_ptr = unsafe { ptr::read_unaligned(buf.as_ptr().cast::<*const c_void>()) };
    if sid_ptr.is_null() || !unsafe { IsValidSid(sid_ptr) }.as_bool() {
        return None;
    }
    let count_ptr = unsafe { GetSidSubAuthorityCount(sid_ptr) };
    if count_ptr.is_null() {
        return None;
    }
    let count = unsafe { *count_ptr };
    if count == 0 {
        return None;
    }
    let rid_ptr = unsafe { GetSidSubAuthority(sid_ptr, u32::from(count - 1)) };
    if rid_ptr.is_null() {
        return None;
    }
    Some(unsafe { *rid_ptr })
}

/// Returns `(self_integrity_rid, shell_integrity_rid)`. Defaults to Medium (`0x2000`) when unavailable.
fn query_self_and_shell_integrity() -> (u32, u32) {
    const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x2000;
    let self_rid = query_process_integrity_rid(unsafe { GetCurrentProcess() })
        .unwrap_or(SECURITY_MANDATORY_MEDIUM_RID);
    let shell_hwnd = unsafe { GetShellWindow() };
    let shell_rid = if !shell_hwnd.is_invalid() {
        let mut shell_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(shell_hwnd, Some(&mut shell_pid));
        }
        if shell_pid != 0 {
            match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, shell_pid) } {
                Ok(hproc) => {
                    let _proc_guard = OwnedWin32Handle(hproc);
                    query_process_integrity_rid(hproc).unwrap_or(SECURITY_MANDATORY_MEDIUM_RID)
                }
                Err(_) => SECURITY_MANDATORY_MEDIUM_RID,
            }
        } else {
            SECURITY_MANDATORY_MEDIUM_RID
        }
    } else {
        SECURITY_MANDATORY_MEDIUM_RID
    };
    (self_rid, shell_rid)
}

struct StgMediumGuard(STGMEDIUM);

impl Drop for StgMediumGuard {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}

#[inline]
fn ensure_notch_topmost(hwnd: HWND) {
    if !hwnd.is_invalid() {
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }
}

fn begin_file_drag_hover(hwnd: HWND) -> bool {
    let mut hide_hwnd = false;
    let began = with_window_inner(hwnd, |rc| {
        let Ok(mut inner_guard) = rc.try_borrow_mut() else {
            return false;
        };
        let inner = &mut *inner_guard;
        if inner.state.faulted || !inner.config.enabled {
            return false;
        }
        let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
        stop_peek_reveal_timer(hwnd, inner);
        stop_auto_collapse_timer(hwnd, inner);
        stop_shortcut_auto_close_timer(hwnd, inner);
        if inner.focus_manager.is_active() {
            inner.focus_manager.exit_active_mode(false);
        }
        if inner.state.drag_restore_mode.is_none() {
            inner.state.drag_restore_mode = Some(inner.state.mode);
            inner.state.drag_restore_slide = Some(inner.state.active_slide);
        }
        inner.state.drag_hover_active = true;
        inner.state.file_shelf_feedback = None;
        refresh_clipboard_history(inner);
        let config = inner.config.clone();
        inner.state.set_slide(NotchSlide::Clipboard, &config);
        inner.state.set_mode(NotchMode::MediaExpanded, &config);
        sync_inner_window_region(hwnd, inner);
        sync_anim_timer(hwnd, inner);
        if inner.timer_interval_ms.is_none() {
            hide_hwnd = render_now_or_fault(hwnd, inner);
        }
        true
    })
    .unwrap_or(false);
    if hide_hwnd {
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        return false;
    }
    if began {
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    }
    began
}

fn end_file_drag_hover(hwnd: HWND, delay_ms: u32) {
    let _ = with_window_inner(hwnd, |rc| {
        let Ok(mut inner) = rc.try_borrow_mut() else {
            return;
        };
        inner.state.drag_hover_active = false;
        let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
        let timer = unsafe {
            SetTimer(
                Some(hwnd),
                FILE_SHELF_DRAG_CLOSE_TIMER_ID,
                delay_ms,
                None,
            )
        };
        if timer == 0 {
            tracing::warn!(?hwnd, "Could not arm File Shelf drag close timer; restoring notch state immediately");
            restore_file_drag_ui(hwnd, &mut inner);
        } else if inner.timer_interval_ms.is_none() {
            let _ = render_now_or_fault(hwnd, &mut inner);
        }
    });
}

fn restore_file_drag_ui(hwnd: HWND, inner: &mut NotchWindowInner) {
    let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_POLL_TIMER_ID) };
    inner.state.drag_hover_active = false;
    inner.state.drag_drop_hold_until = None;
    let previous_mode = inner.state.drag_restore_mode.take();
    let previous_slide = inner.state.drag_restore_slide.take();
    let config = inner.config.clone();
    if let Some(slide) = previous_slide {
        inner.state.set_slide(slide, &config);
    }
    if let Some(mode) = previous_mode {
        inner.state.set_mode(mode, &config);
    }
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
    if inner.timer_interval_ms.is_none() {
        let hide = render_now_or_fault(hwnd, inner);
        if hide {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }
}

fn add_dropped_paths_to_shelf(hwnd: HWND, paths: Vec<PathBuf>) {
    let _ = with_window_inner(hwnd, |rc| {
        let Ok(mut inner_guard) = rc.try_borrow_mut() else {
            return;
        };
        let inner = &mut *inner_guard;
        let was_empty = inner.state.file_shelf.is_empty();
        let mut added = false;
        for path in paths {
            added |= inner.state.push_file_shelf_path(path);
        }
        if added {
            inner.renderer.sync_clip_thumbnails(&inner.state.file_shelf);
            if was_empty && inner.state.active_slide == NotchSlide::Clipboard {
                inner.state.set_mode(NotchMode::MediaExpanded, &inner.config);
                sync_inner_window_region(hwnd, inner);
                sync_anim_timer(hwnd, inner);
            }
        }
        inner.state.file_shelf_feedback = Some((
            if added {
                "Files added".to_owned()
            } else {
                "Already on shelf".to_owned()
            },
            Instant::now(),
        ));
        let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
        let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_POLL_TIMER_ID) };
        inner.state.drag_hover_active = false;
        inner.state.drag_restore_mode = None;
        inner.state.drag_restore_slide = None;
        inner.state.drag_drop_hold_until = Some(
            Instant::now() + std::time::Duration::from_millis(1600),
        );
        stop_auto_collapse_timer(hwnd, inner);
        if inner.timer_interval_ms.is_none() {
            let hide = render_now_or_fault(hwnd, inner);
            if hide {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
        }
    });
}

fn set_file_shelf_feedback(hwnd: HWND, message: &str) {
    let _ = with_window_inner(hwnd, |rc| {
        if let Ok(mut inner) = rc.try_borrow_mut() {
            inner.state.file_shelf_feedback = Some((message.to_owned(), Instant::now()));
            if inner.timer_interval_ms.is_none() {
                let hide = render_now_or_fault(hwnd, &mut inner);
                if hide {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
            }
        }
    });
}

struct OleInitializationGuard(bool);

impl Drop for OleInitializationGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { OleUninitialize() };
        }
    }
}

impl NotchWindow {
    pub fn new(
        gpu: Rc<SharedGpuContext>,
        config: NotchConfig,
        spotlight_config: SpotlightConfig,
    ) -> Result<Self, String> {
        ensure_window_class_registered()?;
        let ole_result = unsafe { OleInitialize(None) };
        let ole_hr = match &ole_result {
            Ok(()) => 0u32,
            Err(e) => e.code().0 as u32,
        };
        dnd_diag_log(&format!(
            "OleInitialize(None) ok={} hr=0x{ole_hr:08X} result={ole_result:?}",
            ole_result.is_ok()
        ));
        let mut ole_guard = OleInitializationGuard(ole_result.is_ok());
        if let Err(err) = ole_result {
            tracing::warn!(error = %err, "OLE initialization failed; notch file drag target is unavailable");
        }

        let mon = resolve_target_monitor(config.monitor_index);
        let (logical_w, logical_h) = canvas_logical_size(&config);
        // Size the fixed canvas for the densest attached monitor so the notch can hop between
        // monitors of different DPI without clipping or recreating the swapchain.
        let canvas_dpi = multimon::max_raw_dpi_scale().max(mon.dpi_scale);
        let width_px = ((logical_w * canvas_dpi).ceil() as i32).max(64);
        let height_px = ((logical_h * canvas_dpi).ceil() as i32).max(32);

        let (pos_x, pos_y) = multimon::centered_origin(mon.rect, width_px);

        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
        let hinstance = HINSTANCE(hmodule.0);

        let ex_style =
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;

        // SAFETY: Creates a passive, non-activating fixed-size popup window for DirectComposition.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                NOTCH_WINDOW_CLASS,
                NOTCH_WINDOW_TITLE,
                WS_POPUP,
                pos_x,
                pos_y,
                width_px,
                height_px,
                None,
                None,
                Some(hinstance),
                None::<*const c_void>,
            )
        }
        .map_err(|err| format!("CreateWindowExW (LycoNotchWindow) failed: {err}"))?;

        let mut renderer = match NotchRenderer::new(Rc::clone(&gpu), hwnd, width_px as u32, height_px as u32) {
            Ok(r) => r,
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(err);
            }
        };

        let initial_occlusion = if config.enabled {
            detect_window_occlusion(
                mon.hmonitor,
                config.compact_width,
                config.compact_height,
                ui_scale(mon.dpi_scale),
                false,
            )
        } else {
            WindowOcclusion::None
        };
        let initial_hidden_behavior = resolve_occlusion_hidden_behavior(initial_occlusion, &config);

        let mut state = NotchState::new(&config);
        state.battery = read_battery_snapshot();
        // Seed initial AC line status & Windows low-battery threshold so startup never fires a fake toast.
        state.prev_ac_line_status = if state.battery.present {
            Some(state.battery.ac_line_status)
        } else {
            None
        };
        state.low_battery_threshold_pct = read_low_battery_threshold_pct();
        state.is_maximized_topbar = state
            .should_force_non_floating_on_maximized(initial_occlusion, initial_hidden_behavior);
        if state.is_maximized_topbar {
            state.hanging_progress = 1.0;
            state.offset_y.value = 0.0;
            state.offset_y.target = 0.0;
        }
        let (mon_logical_w, mon_logical_h) = work_area_logical_size(&mon);
        state.monitor_logical_width = mon_logical_w;
        state.monitor_logical_height = mon_logical_h;
        if let Some(behavior) = initial_hidden_behavior {
            state.set_hidden_with_behavior(behavior, &config);
            match behavior {
                HiddenBehavior::PeekBar => {
                    state.width.value = PEEK_WIDTH_DIP;
                    state.height.value = PEEK_HEIGHT_DIP;
                    state.corner_radius.value = PEEK_HEIGHT_DIP;
                    state.opacity.value = PEEK_OPACITY;
                }
                HiddenBehavior::InvisibleHoverable | HiddenBehavior::CompletelyHidden => {
                    state.width.value = 0.0;
                    state.height.value = 0.0;
                    state.corner_radius.value = 0.0;
                    state.opacity.value = 0.0;
                }
            }
        }

        if let Err(err) = renderer.render(&state, &config, ui_scale(mon.dpi_scale)) {
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(err);
        }

        let fullscreen_monitor = Some(FullscreenMonitor::new(hwnd));
        let overview_hook = Some(OverviewOverlayHook::new(hwnd));

        let mut last_rgn_rect = None;
        sync_window_region(
            hwnd,
            &state,
            config.enabled,
            ui_scale(mon.dpi_scale),
            width_px as u32,
            height_px as u32,
            &mut last_rgn_rect,
        );

        let initially_completely_hidden =
            !config.enabled || initial_hidden_behavior == Some(HiddenBehavior::CompletelyHidden);

        let mut state = state;
        state.spotlight_max_results = spotlight_config.max_results;

        let (spotlight_indexer, spotlight_hotkey_registered) = if spotlight_config.enabled {
            let registered = register_spotlight_hotkey(hwnd, &spotlight_config.hotkey);
            let indexer = Some(SpotlightIndexer::start(&spotlight_config));
            (indexer, registered)
        } else {
            (None, false)
        };
        let ask_gemini_hotkey_registered = register_ask_gemini_hotkey(hwnd);
        let notch_toggle_hotkey_registered = register_notch_toggle_hotkey(hwnd);

        let inner = Rc::new(RefCell::new(NotchWindowInner {
            config,
            spotlight_config,
            spotlight_indexer,
            spotlight_entries: Vec::new(),
            spotlight_hotkey_registered,
            spotlight_caret_timer_active: false,
            ask_gemini_hotkey_registered,
            notch_toggle_hotkey_registered,
            nav_hotkeys_registered: false,
            shortcut_esc_hotkey_registered: false,
            opened_via_shortcut: false,
            shortcut_auto_close_pending: false,
            state,
            renderer,
            frosted_backdrop: None,
            frosted_backdrop_attempted: false,
            focus_manager: FocusManager::new(hwnd),
            fullscreen_monitor,
            overview_hook,
            auto_overview_hwnd: None,
            target_monitor: mon.hmonitor,
            current_occlusion: initial_occlusion,
            peek_reveal_pending: false,
            auto_collapse_pending: false,
            event_rx: None,
            cmd_tx: None,
            lyrics_rx: None,
            lyrics_req: None,
            lyrics_timer_active: false,
            translate_rx: None,
            translate_req: None,
            translate_caret_timer_active: false,
            translate_debounce_pending: false,
            notepad_save_pending: false,
            notepad_paint_pending: false,
            notepad_dragging_selection: false,
            lycoduck_evict_pending: false,
            chat_rx: None,
            chat_req: None,
            chat_caret_timer_active: false,
            ics_rx: None,
            ics_req: None,
            notif_rx: None,
            activity_rx: None,
            sysmon_rx: None,
            sysmon_req: None,
            sysmon_polling_active: false,
            qc_rx: None,
            qc_req: None,
            pending_qc_snapshot: None,
            home_wifi_caret_timer_active: false,
            home_subview_owns_focus: false,
            startup_peek_evaluated: false,
            last_urgency_tick: Instant::now(),
            dpi_scale: ui_scale(mon.dpi_scale),
            raw_dpi_scale: mon.dpi_scale,
            width_px: width_px as u32,
            height_px: height_px as u32,
            last_rgn_rect,
            timer_interval_ms: None,
            tracking_mouse: false,
            last_tick: Instant::now(),
            drop_target_registered: false,
            file_shelf_drag_candidate: None,
            last_clipboard_seq: 0,
            gpu,
            mirrors: Vec::new(),
            follow_dwell: None,
            follow_timer_active: false,
            follow_tick_count: 0,
            known_primary: multimon::primary_monitor_handle(),
        }));

        // Store an owned Rc reference inside GWLP_USERDATA; released in WM_NCDESTROY.
        let user_data_ptr = Rc::into_raw(Rc::clone(&inner)) as isize;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, user_data_ptr) };
        if let Ok(mut guard) = inner.try_borrow_mut() {
            sync_inner_window_region(hwnd, &mut guard);
        }

        // Allow medium-integrity `lyco-settings` to post `LycoShell_ReloadConfig` even when
        // `lyco-shell` runs elevated / with `uiAccess="true"`.
        let reload_msg = reload_config_window_message();
        if reload_msg != 0 {
            let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, reload_msg, MSGFLT_ALLOW, None) };
        }

        // Under Windows UIPI, OLE `RegisterDragDrop` (`IDropTarget`) is blocked across integrity
        // boundaries (Medium Explorer -> High elevated / `uiAccess="true"` app), showing a blocked
        // cursor (`⊘`). Skip `RegisterDragDrop` when `self_rid > shell_rid` and use the
        // UIPI-permitted `DragAcceptFiles` + `WM_DROPFILES` fallback (with `ChangeWindowMessageFilterEx`).
        let (self_rid, shell_rid) = query_self_and_shell_integrity();
        let mut use_wm_dropfiles_fallback = false;
        if self_rid > shell_rid {
            use_wm_dropfiles_fallback = true;
            dnd_diag_log(&format!(
                "Skip RegisterDragDrop(hwnd={hwnd:?}): elevated self_rid=0x{self_rid:X} > shell_rid=0x{shell_rid:X}; using WM_DROPFILES"
            ));
            tracing::info!(
                ?hwnd,
                self_rid = format_args!("0x{self_rid:X}"),
                shell_rid = format_args!("0x{shell_rid:X}"),
                "Process runs above shell integrity; using UIPI-allowed WM_DROPFILES instead of OLE RegisterDragDrop"
            );
        } else if ole_guard.0 {
            let target: IDropTarget = NotchDropTarget {
                hwnd_value: hwnd.0 as isize,
                has_valid_drag: AtomicBool::new(false),
            }
            .into();
            let reg_res = unsafe { RegisterDragDrop(hwnd, &target) };
            let reg_hr = match &reg_res {
                Ok(()) => 0u32,
                Err(e) => e.code().0 as u32,
            };
            dnd_diag_log(&format!(
                "RegisterDragDrop(hwnd={hwnd:?}) self_rid=0x{self_rid:X} shell_rid=0x{shell_rid:X} ok={} hr=0x{reg_hr:08X} result={reg_res:?}",
                reg_res.is_ok()
            ));
            match reg_res {
                Ok(()) => {
                    if let Ok(mut inner_guard) = inner.try_borrow_mut() {
                        inner_guard.drop_target_registered = true;
                    } else {
                        let _ = unsafe { RevokeDragDrop(hwnd) };
                        use_wm_dropfiles_fallback = true;
                        dnd_diag_log("RegisterDragDrop: revoked because inner borrow failed");
                        tracing::warn!(?hwnd, "Could not store registered notch drop target state");
                    }
                }
                Err(err) => {
                    use_wm_dropfiles_fallback = true;
                    tracing::warn!(?hwnd, error = %err, "RegisterDragDrop failed; falling back to WM_DROPFILES");
                }
            }
        } else {
            use_wm_dropfiles_fallback = true;
            dnd_diag_log(&format!(
                "RegisterDragDrop skipped (OLE not initialized): hwnd={hwnd:?} self_rid=0x{self_rid:X} shell_rid=0x{shell_rid:X}; using WM_DROPFILES"
            ));
        }
        if use_wm_dropfiles_fallback {
            for (msg_id, label) in [
                (WM_DROPFILES, "WM_DROPFILES"),
                (WM_COPYDATA, "WM_COPYDATA"),
                (WM_COPYGLOBALDATA, "WM_COPYGLOBALDATA"),
            ] {
                if let Err(err) = unsafe { ChangeWindowMessageFilterEx(hwnd, msg_id, MSGFLT_ALLOW, None) } {
                    tracing::warn!(?hwnd, msg = label, error = %err, "ChangeWindowMessageFilterEx failed");
                }
            }
            unsafe { DragAcceptFiles(hwnd, true) };
        }

        if inner
            .try_borrow()
            .map(|guard| guard.config.enabled)
            .unwrap_or(false)
        {
            let _ = unsafe { SetTimer(Some(hwnd), CLOCK_TIMER_ID, CLOCK_TIMER_INTERVAL_MS, None) };
            let _ =
                unsafe { SetTimer(Some(hwnd), BATTERY_TIMER_ID, BATTERY_POLL_INTERVAL_MS, None) };
            let _ = unsafe {
                SetTimer(
                    Some(hwnd),
                    STARTUP_PEEK_TIMER_ID,
                    STARTUP_PEEK_FALLBACK_MS,
                    None,
                )
            };
            if !initially_completely_hidden {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                ensure_notch_topmost(hwnd);
            }
        }

        if let Ok(mut guard) = inner.try_borrow_mut() {
            multimon::sync_follow_timer(hwnd, &mut guard);
            multimon::sync_mirrors(hwnd, &mut guard);
        }

        let ole_initialized = ole_guard.0;
        ole_guard.0 = false;
        Ok(Self {
            hwnd,
            inner,
            destroyed: false,
            ole_initialized,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Connects the non-blocking provider event receiver and media command sender to this window.
    pub fn attach_media_channels(
        &mut self,
        event_rx: Receiver<NotchEvent>,
        cmd_tx: SyncSender<MediaCommand>,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.event_rx = Some(event_rx);
            inner.cmd_tx = Some(cmd_tx);
        }
    }

    /// Connects the non-blocking lyrics worker update receiver and request sender to this window.
    pub fn attach_lyrics_channels(
        &mut self,
        lyrics_rx: Receiver<LyricsUpdate>,
        lyrics_req: LyricsRequester,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.lyrics_rx = Some(lyrics_rx);
            inner.lyrics_req = Some(lyrics_req);
        }
    }

    /// Connects the non-blocking Gemini translate worker receiver and request sender to this window.
    pub fn attach_translate_channels(
        &mut self,
        translate_rx: Receiver<TranslateUpdate>,
        translate_req: TranslateRequester,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.translate_rx = Some(translate_rx);
            inner.translate_req = Some(translate_req);
        }
    }

    /// Connects the non-blocking Google Calendar `.ics` worker receiver and command sender.
    pub fn attach_ics_channels(
        &mut self,
        ics_rx: Receiver<IcsUpdate>,
        ics_req: IcsRequester,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.ics_rx = Some(ics_rx);
            inner.ics_req = Some(ics_req);
        }
    }

    /// Connects the non-blocking multi-turn Gemini chat worker receiver and requester.
    pub fn attach_chat_channels(
        &mut self,
        chat_rx: Receiver<ChatUpdate>,
        chat_req: ChatRequester,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.chat_rx = Some(chat_rx);
            inner.chat_req = Some(chat_req);
        }
    }

    /// Connects the non-blocking WinRT WhatsApp notification listener receiver.
    pub fn attach_notif_channel(&mut self, notif_rx: Receiver<WhatsAppNotification>) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.notif_rx = Some(notif_rx);
        }
    }

    /// Connects the non-blocking background Screen Time activity tracker receiver.
    pub fn attach_activity_channel(&mut self, activity_rx: Receiver<ActivitySnapshot>) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.activity_rx = Some(activity_rx);
        }
    }

    /// Connects the strictly lazy-polling System Monitor (`CPU`/`Memory`/`Disk`/`GPU`) channels.
    pub fn attach_sysmon_channels(
        &mut self,
        sysmon_rx: Receiver<SysMonSnapshot>,
        sysmon_req: SysMonRequester,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.sysmon_rx = Some(sysmon_rx);
            inner.sysmon_req = Some(sysmon_req);
            inner.sysmon_polling_active = false;
            sync_sysmon_polling(&mut inner);
        }
    }

    /// Connects the non-blocking Notch Home Quick Control worker channels.
    pub fn attach_quick_control_channels(
        &mut self,
        qc_rx: QuickControlReceiver,
        qc_req: QuickControlRequester,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.qc_rx = Some(qc_rx);
            inner.qc_req = Some(qc_req);
        }
    }

    /// Smoothly hides the notch to center when `lyco-shell`'s Overview (`Win+Tab`) opens,
    /// lifting Z-order once so the retract animation plays cleanly over the overlay, and
    /// smoothly restores the notch according to current occlusion when Overview closes.
    pub fn set_overview_active(&mut self, active: bool) {
        if self.destroyed {
            return;
        }
        let mut action = OverviewTransitionAction::None;
        if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            if !active {
                inner.auto_overview_hwnd = None;
                OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);
            }
            action = apply_overview_active(self.hwnd, inner, active);
        }
        execute_overview_window_action(self.hwnd, action);
    }

    /// Enters or exits active `Spotlight` mode (Phase 2 dry-run hook), coordinating
    /// `FocusManager` foreground capture/restoration and spring expansion.
    ///
    /// Always wakes the notch even when currently retracted under `WindowOcclusion::Fullscreen`
    /// with `allow_hover_on_fullscreen == false`.
    pub fn set_spotlight_mode(&mut self, active: bool) {
        if self.destroyed {
            return;
        }

        if active {
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
                let inner = &mut *inner_guard;
                enter_spotlight_mode(self.hwnd, inner);
            }
        } else if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            exit_spotlight_mode(self.hwnd, inner, true);
        }
    }

    /// Applies updated configuration. Returns `true` if the fixed HWND needs recreation
    /// because the required maximum canvas pixel dimensions grew beyond the current swapchain.
    pub fn apply_config(&mut self, cfg: NotchConfig) -> bool {
        if self.destroyed {
            return false;
        }

        let (cur_target, prev_cfg) = match self.inner.try_borrow() {
            Ok(inner) => (inner.target_monitor, inner.config.clone()),
            Err(_) => return false,
        };
        let mon = multimon::resolve_monitor_for_reload(cur_target, &prev_cfg, &cfg);
        let (logical_w, logical_h) = canvas_logical_size(&cfg);
        let canvas_dpi = multimon::max_raw_dpi_scale().max(mon.dpi_scale);
        let needed_w = ((logical_w * canvas_dpi).ceil() as u32).max(64);
        let needed_h = ((logical_h * canvas_dpi).ceil() as u32).max(32);

        let mut should_show = false;
        let mut should_hide = false;
        let mut needs_recreate = false;
        let mut reposition_to: Option<(i32, i32)> = None;

        if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            let (cur_w, cur_h) = inner.renderer.canvas_size_px();
            if cfg.enabled && (needed_w != cur_w || needed_h != cur_h) {
                needs_recreate = true;
            } else {
                let monitor_changed = inner.target_monitor != mon.hmonitor
                    || (inner.raw_dpi_scale - mon.dpi_scale).abs() > 0.001;
                let floating_changed = inner.config.floating_pill != cfg.floating_pill;
                let was_enabled = inner.config.enabled;
                let ics_url_prev = inner.config.effective_google_calendar_ics_url();
                let ics_poll_prev = inner.config.effective_ics_poll_mins();
                inner.config = cfg;
                if let Some(ref ics_req) = inner.ics_req {
                    let next_url = inner.config.effective_google_calendar_ics_url();
                    let next_poll = inner.config.effective_ics_poll_mins();
                    if next_url != ics_url_prev || next_poll != ics_poll_prev {
                        ics_req.configure(next_url, next_poll);
                    }
                }
                inner.state.floating_pill = inner.config.floating_pill;
                inner
                    .state
                    .apply_lycoduck_mode_setting(inner.config.lycoduck_mode);
                if !inner.config.home_animation_enabled {
                    if inner.state.is_home_visible() {
                        inner
                            .renderer
                            .ensure_lycoduck_asset(inner.state.active_lycoduck_mode(), false);
                    } else {
                        inner.renderer.evict_lycoduck_asset();
                    }
                }
                if floating_changed {
                    inner.last_rgn_rect = None;
                }
                inner.dpi_scale = ui_scale(mon.dpi_scale);
                inner.raw_dpi_scale = mon.dpi_scale;
                inner.target_monitor = mon.hmonitor;
                let (mon_logical_w, mon_logical_h) = work_area_logical_size(&mon);
                inner.state.monitor_logical_width = mon_logical_w;
                inner.state.monitor_logical_height = mon_logical_h;

                if monitor_changed {
                    reposition_to = Some(multimon::centered_origin(mon.rect, cur_w as i32));
                }

                if !inner.config.enabled {
                    let _ = unsafe { KillTimer(Some(self.hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(self.hwnd), FILE_SHELF_DRAG_POLL_TIMER_ID) };
                    inner.state.drag_hover_active = false;
                    inner.state.drag_drop_hold_until = None;
                    inner.state.drag_restore_mode = None;
                    inner.state.drag_restore_slide = None;
                    if inner.focus_manager.is_active() {
                        inner.focus_manager.exit_active_mode(true);
                    }
                    inner.current_occlusion = WindowOcclusion::None;
                    stop_peek_reveal_timer(self.hwnd, inner);
                    inner
                        .state
                        .set_hidden_with_behavior(HiddenBehavior::CompletelyHidden, &inner.config);
                    sync_inner_window_region(self.hwnd, inner);
                    stop_anim_timer(self.hwnd, inner);
                    stop_lyrics_timer(self.hwnd, inner);
                    stop_auto_collapse_timer(self.hwnd, inner);
                    stop_translate_caret_timer(self.hwnd, inner);
                    stop_translate_debounce_timer(self.hwnd, inner);
                    let _ = unsafe { KillTimer(Some(self.hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(self.hwnd), CLOCK_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(self.hwnd), BATTERY_TIMER_ID) };
                    should_hide = true;
                } else {
                    if !was_enabled {
                        inner.state.battery = read_battery_snapshot();
                        let _ = unsafe {
                            SetTimer(
                                Some(self.hwnd),
                                CLOCK_TIMER_ID,
                                CLOCK_TIMER_INTERVAL_MS,
                                None,
                            )
                        };
                        let _ = unsafe {
                            SetTimer(
                                Some(self.hwnd),
                                BATTERY_TIMER_ID,
                                BATTERY_POLL_INTERVAL_MS,
                                None,
                            )
                        };
                    }

                    let occlusion = detect_window_occlusion(
                inner.target_monitor,
                inner.config.compact_width,
                inner.config.compact_height,
                inner.dpi_scale,
                inner.current_occlusion == WindowOcclusion::Maximized,
            );
                    inner.current_occlusion = occlusion;
                    let hidden_behavior = inner
                        .state
                        .effective_hidden_behavior(occlusion, &inner.config);
                    inner.state.is_maximized_topbar = inner
                        .state
                        .should_force_non_floating_on_maximized(occlusion, hidden_behavior);

                    if let Some(behavior) = hidden_behavior {
                        if inner.focus_manager.is_active() {
                            inner.focus_manager.exit_active_mode(false);
                        }
                        if behavior == HiddenBehavior::CompletelyHidden {
                            stop_peek_reveal_timer(self.hwnd, inner);
                        } else {
                            should_show = true;
                        }
                        inner.state.set_hidden_with_behavior(behavior, &inner.config);
                    } else {
                        stop_peek_reveal_timer(self.hwnd, inner);
                        if !was_enabled || inner.state.mode == NotchMode::Hidden {
                            let next = inner.state.resting_mode();
                            inner.state.set_mode(next, &inner.config);
                            should_show = true;
                        } else {
                            let mode = inner.state.mode;
                            inner.state.set_mode(mode, &inner.config);
                        }
                    }

                    sync_inner_window_region(self.hwnd, inner);
                    sync_anim_timer(self.hwnd, inner);
                    sync_lyrics_timer(self.hwnd, inner);

                    // Immediately apply any updated `lyrics_offset_ms` from live-reloaded `config.toml`.
                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    inner.state.sync_lyrics_line(Instant::now(), offset_ms);

                    if inner.timer_interval_ms.is_none() {
                        let dpi = inner.dpi_scale;
                        let _ = inner.renderer.render(&inner.state, &inner.config, dpi);
                        multimon::render_mirrors(inner);
                        if should_hide_hwnd_after_settle(inner) {
                            should_hide = true;
                            should_show = false;
                        }
                    } else if hidden_behavior == Some(HiddenBehavior::CompletelyHidden) {
                        // Keep visible during the smooth shrink-to-center animation;
                        // WM_TIMER will apply SW_HIDE + empty region once settled.
                        should_show = true;
                    }
                }
            }
        }

        if needs_recreate {
            return true;
        }

        if let Some((pos_x, pos_y)) = reposition_to {
            let _ = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    pos_x,
                    pos_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }

        if should_hide {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        } else if should_show {
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            ensure_notch_topmost(self.hwnd);
        }

        if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            multimon::sync_mirrors(self.hwnd, &mut inner_guard);
            multimon::sync_follow_timer(self.hwnd, &mut inner_guard);
        }

        false
    }

    pub fn is_faulted(&self) -> bool {
        self.inner
            .try_borrow()
            .map(|inner| inner.state.faulted)
            .unwrap_or(true)
    }

    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;

        if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            if let Some(mut fs_mon) = inner.fullscreen_monitor.take() {
                fs_mon.unhook();
            }
            if let Some(mut ov_hook) = inner.overview_hook.take() {
                ov_hook.unhook();
            }
            inner.auto_overview_hwnd = None;
            multimon::shutdown(self.hwnd, inner);
            if inner.focus_manager.is_active() {
                inner.focus_manager.exit_active_mode(true);
            }
            stop_anim_timer(self.hwnd, inner);
            stop_peek_reveal_timer(self.hwnd, inner);
            stop_lyrics_timer(self.hwnd, inner);
            stop_auto_collapse_timer(self.hwnd, inner);
            stop_translate_caret_timer(self.hwnd, inner);
            stop_translate_debounce_timer(self.hwnd, inner);
            let _ = unsafe { KillTimer(Some(self.hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), CLOCK_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), SHRINK_GRACE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), BATTERY_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), FILE_SHELF_DRAG_POLL_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), STARTUP_PEEK_TIMER_ID) };
            inner.tracking_mouse = false;
            inner.event_rx = None;
            inner.cmd_tx = None;
            inner.lyrics_rx = None;
            inner.lyrics_req = None;
            inner.translate_rx = None;
            inner.translate_req = None;
            inner.ics_rx = None;
            inner.ics_req = None;
        }

        if !self.hwnd.is_invalid() {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
        if self.ole_initialized {
            unsafe { OleUninitialize() };
            self.ole_initialized = false;
        }
    }
}

impl Drop for NotchWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn ensure_window_class_registered() -> Result<(), String> {
    CLASS_REGISTRATION
        .get_or_init(|| {
            let hmodule = unsafe { GetModuleHandleW(None) }
                .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
            let hinstance = HINSTANCE(hmodule.0);
            let hcursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(notch_wnd_proc),
                hInstance: hinstance,
                hCursor: hcursor,
                lpszClassName: NOTCH_WINDOW_CLASS,
                ..Default::default()
            };

            let atom = unsafe { RegisterClassExW(&wc) };
            if atom == 0 {
                return Err("RegisterClassExW(LycoNotchWindow) returned 0".to_owned());
            }
            Ok(())
        })
        .clone()
}

const ANIM_SEEK_INTERVAL_MS: u32 = 200;

/// 24 fps (~41 ms) redraw cadence while Home is visible and Lycoduck is animating/decoding.
const HOME_ANIM_INTERVAL_MS: u32 = 41;

/// Lightweight 4 Hz countdown refresh while the Timer slide is visible and running.
const UTILITY_TICK_INTERVAL_MS: u32 = 250;

/// Starts, adjusts cadence (8 ms spring vs 33 ms spectrum vs 55 ms Home sprite vs 200 ms seek progress), or stops `ANIM_TIMER_ID` so
/// idle CPU usage stays ~0% whenever no spring, playing spectrum, Home sprite, or active seek bar is animating.
fn stop_lycoduck_evict_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.lycoduck_evict_pending {
        inner.lycoduck_evict_pending = false;
        let _ = unsafe { KillTimer(Some(hwnd), LYCODUCK_IDLE_EVICT_TIMER_ID) };
    }
}

fn arm_lycoduck_evict_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if !inner.lycoduck_evict_pending && inner.renderer.has_loaded_lycoduck_sheet() {
        let timer_id = unsafe {
            SetTimer(
                Some(hwnd),
                LYCODUCK_IDLE_EVICT_TIMER_ID,
                LYCODUCK_IDLE_EVICT_MS,
                None,
            )
        };
        if timer_id != 0 {
            inner.lycoduck_evict_pending = true;
        }
    }
}

fn sync_home_subview_focus(hwnd: HWND, inner: &mut NotchWindowInner) {
    let available = inner.config.enabled && !inner.state.faulted && !inner.state.overview_active;
    let wants_focus = available && inner.state.is_home_subview_open();
    if wants_focus && !inner.home_subview_owns_focus {
        inner.home_subview_owns_focus = true;
        stop_auto_collapse_timer(hwnd, inner);
        stop_shortcut_auto_close_timer(hwnd, inner);
        let _ = unsafe { KillTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID) };
        inner.state.shrink_leave_grace_until = None;
        inner.focus_manager.enter_active_mode();
    } else if !wants_focus && inner.home_subview_owns_focus {
        inner.home_subview_owns_focus = false;
        release_home_slider_capture(inner);
        inner.state.home_dragging_slider = None;
        inner.state.home_audio_drag = None;
        inner.state.wifi_password_focused = false;
        stop_home_wifi_caret_timer(hwnd, inner);
        // Spotlight or Ask Gemini may already have taken ownership of this activation.
        if !matches!(
            inner.state.mode,
            NotchMode::Spotlight | NotchMode::AskGemini
        ) {
            inner.focus_manager.exit_active_mode(available);
        }
    }
}

fn sync_anim_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    sync_home_subview_focus(hwnd, inner);
    sync_dynamic_notch_hotkeys(hwnd, inner);
    sync_sysmon_polling(inner);
    if inner.state.is_home_visible() {
        stop_lycoduck_evict_timer(hwnd, inner);
        inner.renderer.ensure_lycoduck_asset(
            inner.state.active_lycoduck_mode(),
            inner.config.home_animation_enabled,
        );
    } else {
        arm_lycoduck_evict_timer(hwnd, inner);
    }
    let desired_ms = if inner.state.faulted || !inner.config.enabled {
        None
    } else if inner.state.is_animating() || inner.state.should_animate_timer_toast_shake() {
        Some(ANIM_SPRING_INTERVAL_MS)
    } else if inner.state.should_animate_spectrum() {
        Some(ANIM_SPECTRUM_INTERVAL_MS)
    } else if inner.state.should_animate_translate()
        || inner.state.should_animate_chat()
        || inner.state.should_animate_toast_effects()
    {
        Some(ANIM_SPECTRUM_INTERVAL_MS)
    } else if inner.state.is_home_visible()
        && (inner.renderer.has_animated_lycoduck() || inner.renderer.is_lycoduck_decoding())
    {
        Some(HOME_ANIM_INTERVAL_MS)
    } else if inner.state.should_animate_seek_progress() {
        Some(ANIM_SEEK_INTERVAL_MS)
    } else if inner.state.should_animate_timer() {
        Some(UTILITY_TICK_INTERVAL_MS)
    } else {
        None
    };

    if inner.timer_interval_ms == desired_ms {
        return;
    }

    match desired_ms {
        Some(ms) => {
            let timer_id = unsafe { SetTimer(Some(hwnd), ANIM_TIMER_ID, ms, None) };
            if timer_id != 0 {
                // Reset `last_tick` whenever transitioning from idle (`None`) OR upgrading from
                // the 33ms spectrum cadence to the 7ms spring cadence so frame 1 has zero `dt` spike.
                if inner.timer_interval_ms.is_none() || ms == ANIM_SPRING_INTERVAL_MS {
                    inner.last_tick = Instant::now();
                }
                inner.timer_interval_ms = Some(ms);
            }
        }
        None => {
            let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
            inner.timer_interval_ms = None;
        }
    }
}

fn stop_anim_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.timer_interval_ms.is_some() {
        let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
        inner.timer_interval_ms = None;
    }
}

fn sync_sysmon_polling(inner: &mut NotchWindowInner) {
    let want = inner.config.enabled
        && !inner.state.faulted
        && inner.state.mode == NotchMode::MediaExpanded
        && inner.state.active_slide == NotchSlide::ScreenTime
        && inner.state.show_sysmon;
    if want == inner.sysmon_polling_active {
        return;
    }
    inner.sysmon_polling_active = want;
    if let Some(ref req) = inner.sysmon_req {
        req.set_active(want);
    }
}

fn sync_lyrics_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    sync_sysmon_polling(inner);
    let want = inner.config.enabled && inner.state.should_sync_lyrics_timer();
    if want == inner.lyrics_timer_active {
        return;
    }
    if want {
        let id = unsafe { SetTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID, LYRICS_SYNC_INTERVAL_MS, None) };
        if id != 0 {
            inner.lyrics_timer_active = true;
        }
    } else {
        stop_lyrics_timer(hwnd, inner);
    }
}

fn stop_lyrics_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.lyrics_timer_active {
        let _ = unsafe { KillTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID) };
        inner.lyrics_timer_active = false;
    }
}

fn maybe_trigger_lyrics_fetch(inner: &mut NotchWindowInner) {
    if !inner.state.lyrics_enabled {
        return;
    }
    if !inner.state.media.has_session || inner.state.media.title.trim().is_empty() {
        inner.state.lyrics_track_key = None;
        inner.state.lyrics_status = LyricsStatus::NotFound;
        inner.state.lyrics_active_line = None;
        return;
    }

    let key = lyrics_track_key(&inner.state.media.artist, &inner.state.media.title);
    if inner.state.lyrics_track_key.as_deref() == Some(key.as_str())
        && inner.state.lyrics_status != LyricsStatus::Idle
    {
        return;
    }

    inner.state.lyrics_track_key = Some(key.clone());
    inner.state.lyrics_status = LyricsStatus::Loading;
    inner.state.lyrics_active_line = None;

    if let Some(ref req_tx) = inner.lyrics_req {
        req_tx.request_lyrics(LyricsRequest {
            track_key: key,
            artist: inner.state.media.artist.clone(),
            title: inner.state.media.title.clone(),
            album: inner.state.media.album.clone(),
            duration_secs: inner.state.media.duration_ms / 1000,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverviewTransitionAction {
    None,
    ShowAndRaiseTopmost,
    ShowNoActivate,
    Hide,
}

fn apply_overview_active(
    hwnd: HWND,
    inner: &mut NotchWindowInner,
    active: bool,
) -> OverviewTransitionAction {
    if inner.state.faulted || !inner.config.enabled {
        return OverviewTransitionAction::None;
    }

    if active {
        if inner.focus_manager.is_active() {
            // Exit Spotlight cleanly without pulling focus away from Overview.
            inner.focus_manager.exit_active_mode(false);
        }
        stop_peek_reveal_timer(hwnd, inner);
        inner.tracking_mouse = false;
        inner.state.hovered_button = None;

        let was_visible = inner.state.width.value > 1.0 && inner.state.opacity.value > 0.01;
        inner
            .state
            .set_overview_active(true, &inner.config, inner.current_occlusion);
        sync_inner_window_region(hwnd, inner);
        sync_anim_timer(hwnd, inner);
        sync_lyrics_timer(hwnd, inner);

        if was_visible && inner.state.is_animating() {
            OverviewTransitionAction::ShowAndRaiseTopmost
        } else if should_hide_hwnd_after_settle(inner) {
            OverviewTransitionAction::Hide
        } else {
            OverviewTransitionAction::None
        }
    } else {
        let occlusion = detect_window_occlusion(
            inner.target_monitor,
            inner.config.compact_width,
            inner.config.compact_height,
            inner.dpi_scale,
            inner.current_occlusion == WindowOcclusion::Maximized,
        );
        inner.current_occlusion = occlusion;
        stop_peek_reveal_timer(hwnd, inner);

        inner
            .state
            .set_overview_active(false, &inner.config, occlusion);
        sync_inner_window_region(hwnd, inner);
        sync_anim_timer(hwnd, inner);
        sync_lyrics_timer(hwnd, inner);

        if should_hide_hwnd_after_settle(inner) {
            OverviewTransitionAction::Hide
        } else {
            OverviewTransitionAction::ShowNoActivate
        }
    }
}

fn execute_overview_window_action(hwnd: HWND, action: OverviewTransitionAction) {
    match action {
        OverviewTransitionAction::None => {}
        OverviewTransitionAction::ShowAndRaiseTopmost => {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
        OverviewTransitionAction::ShowNoActivate => {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
        OverviewTransitionAction::Hide => {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }
}

fn start_peek_reveal_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.state.faulted
        || inner.state.overview_active
        || inner.peek_reveal_pending
        || inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
    {
        return;
    }
    let timer_id = unsafe { SetTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID, PEEK_REVEAL_DELAY_MS, None) };
    if timer_id != 0 {
        inner.peek_reveal_pending = true;
    }
}

fn stop_peek_reveal_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.peek_reveal_pending {
        let _ = unsafe { KillTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID) };
        inner.peek_reveal_pending = false;
    }
}

fn start_auto_collapse_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.state.is_home_subview_open() {
        stop_auto_collapse_timer(hwnd, inner);
        return;
    }
    if inner.state.faulted || !inner.config.enabled || inner.state.overview_active {
        return;
    }
    let Some(delay_ms) = NotchState::collapse_delay_ms(&inner.config) else {
        stop_auto_collapse_timer(hwnd, inner);
        return;
    };
    let id = unsafe { SetTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID, delay_ms as u32, None) };
    if id != 0 {
        inner.auto_collapse_pending = true;
    }
}

fn stop_auto_collapse_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.auto_collapse_pending {
        let _ = unsafe { KillTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID) };
        inner.auto_collapse_pending = false;
    }
}

fn home_target_pill_rect(width_px: u32, scale: f32, state: &NotchState) -> PillRect {
    state.home_target_pill_rect(
        width_px as f32,
        scale,
        state.home_subview == HomeSubView::AudioOutput,
    )
}

fn hit_home_root(inner: &NotchWindowInner, x: i32, y: i32) -> Option<HomeCardHit> {
    let scale = inner.dpi_scale;
    let pill = inner.state.current_pill_rect(inner.width_px as f32, scale);
    let frame = inner.state.home_root_frame(pill, scale)?;
    let (x, y) = frame.layout_point(x, y);
    let has_nickname = !inner.config.effective_home_nickname().is_empty();
    HomePaneLayout::compute(frame.layout_pill, has_nickname, scale).hit_test(x, y)
}

fn home_root_slider_percent(inner: &NotchWindowInner, kind: HomeSliderKind, x: i32) -> Option<u8> {
    let scale = inner.dpi_scale;
    let pill = inner.state.current_pill_rect(inner.width_px as f32, scale);
    let frame = inner.state.home_root_frame(pill, scale)?;
    let has_nickname = !inner.config.effective_home_nickname().is_empty();
    let layout = HomePaneLayout::compute(frame.layout_pill, has_nickname, scale);
    Some(layout.slider_percent_for_x(kind, frame.layout_x(x)))
}

fn apply_or_defer_qc_snapshot(
    hwnd: HWND,
    inner: &mut NotchWindowInner,
    mut snap: QuickControlSnapshot,
) -> bool {
    if inner.state.faulted || !inner.config.enabled {
        return false;
    }
    // Preserve live slider thumb position while the user is actively dragging it.
    match inner.state.home_dragging_slider {
        Some(HomeSliderKind::Brightness) => {
            snap.brightness_percent = inner.state.qc.brightness_percent;
        }
        Some(HomeSliderKind::Volume) => {
            snap.volume_percent = inner.state.qc.volume_percent;
            snap.volume_muted = inner.state.qc.volume_muted;
        }
        None => {}
    }
    if let Some(key) = &inner.state.home_audio_drag
        && let Some(old) = inner.state.qc.audio_sessions.iter().find(|s| &s.key == key)
        && let Some(new) = snap.audio_sessions.iter_mut().find(|s| &s.key == key)
    {
        new.percent = old.percent;
    }
    // Defer UI list/layout updates while Notch is collapsing or leaving the Home tab so
    // background Wi-Fi operations never stall or disturb the collapse animation.
    let home_visible = inner.state.is_home_visible();
    if inner.state.is_home_subview_collapsing()
        || inner.state.is_home_subview_leaving_tab()
        || (!home_visible && inner.state.is_animating())
    {
        inner.pending_qc_snapshot = Some(snap);
        return false;
    }
    if snap == inner.state.qc {
        return false;
    }
    if !home_visible {
        // Notch is already collapsed/hidden or on another tab: keep data fresh silently
        // without computing Home layouts, waking the animation timer, or triggering redraws.
        inner.state.qc = snap;
        inner.state.snap_qc_tile_fills();
        return false;
    }
    let was_sampled = inner.state.qc.has_sample;
    let pill = home_target_pill_rect(inner.width_px, inner.dpi_scale, &inner.state);
    let layout = HomeSubViewLayout::compute(pill, inner.dpi_scale);
    inner.state.apply_quick_control_snapshot(snap, layout);
    if !was_sampled && inner.state.qc.has_sample {
        inner.state.snap_qc_tile_fills();
    }
    sync_anim_timer(hwnd, inner);
    if inner.timer_interval_ms.is_none() {
        return render_now_or_fault(hwnd, inner);
    }
    false
}

fn flush_pending_qc_snapshot(hwnd: HWND, inner: &mut NotchWindowInner) -> bool {
    if let Some(snap) = inner.pending_qc_snapshot.take() {
        return apply_or_defer_qc_snapshot(hwnd, inner, snap);
    }
    false
}

fn trigger_home_qc_refresh(inner: &NotchWindowInner) {
    if let Some(ref req) = inner.qc_req {
        req.refresh_summary();
    }
}

fn update_home_app_volume(inner: &mut NotchWindowInner, client_x: i32) -> bool {
    let Some(key) = inner.state.home_audio_drag.as_ref() else {
        return false;
    };
    let Some(idx) = inner
        .state
        .qc
        .audio_sessions
        .iter()
        .position(|session| &session.key == key)
    else {
        return false;
    };
    let pill = home_target_pill_rect(inner.width_px, inner.dpi_scale, &inner.state);
    let layout = HomeSubViewLayout::compute(pill, inner.dpi_scale);
    let (rows, _) = layout.audio_rows(&inner.state, true);
    let Some(row) = rows.get(idx + 1) else {
        return false;
    };
    let (_, _, track) = row.mixer_controls(layout.scale);
    let ratio = (client_x as f32 - track.left) / track.width().max(1.0);
    let percent = (ratio.clamp(0.0, 1.0) * 100.0).round() as u8;
    let session = &mut inner.state.qc.audio_sessions[idx];
    if session.percent == percent {
        return false;
    }
    session.percent = percent;
    if let Some(req) = &inner.qc_req {
        req.set_app_volume(key.clone(), percent);
    }
    true
}

fn start_home_wifi_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    let _ = unsafe { SetTimer(Some(hwnd), HOME_WIFI_CARET_TIMER_ID, HOME_WIFI_CARET_BLINK_MS, None) };
    inner.home_wifi_caret_timer_active = true;
}

fn stop_home_wifi_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.home_wifi_caret_timer_active {
        let _ = unsafe { KillTimer(Some(hwnd), HOME_WIFI_CARET_TIMER_ID) };
        inner.home_wifi_caret_timer_active = false;
    }
}

fn enter_wifi_password_focus(hwnd: HWND, inner: &mut NotchWindowInner) {
    inner.state.wifi_password_focused = true;
    inner.state.wifi_password_caret_visible = true;
    stop_auto_collapse_timer(hwnd, inner);
    stop_shortcut_auto_close_timer(hwnd, inner);
    inner.focus_manager.enter_active_mode();
    start_home_wifi_caret_timer(hwnd, inner);
}

fn exit_timer_editing(
    hwnd: HWND,
    inner: &mut NotchWindowInner,
    commit: bool,
    restore_previous: bool,
) {
    if inner.state.timer_edit_segment.is_some() {
        if commit {
            inner.state.timer_commit_edit();
        } else {
            inner.state.timer_cancel_edit();
        }
        inner.focus_manager.exit_active_mode(restore_previous);
        sync_dynamic_notch_hotkeys(hwnd, inner);
    }
}

fn exit_wifi_password_focus(hwnd: HWND, inner: &mut NotchWindowInner, restore_previous: bool) {
    let was_focused = inner.state.wifi_password_focused;
    inner.state.wifi_password_focused = false;
    inner.state.wifi_password_caret_visible = true;
    stop_home_wifi_caret_timer(hwnd, inner);
    if was_focused && !inner.home_subview_owns_focus {
        inner.focus_manager.exit_active_mode(restore_previous);
    }
}

fn submit_wifi_password_connect(hwnd: HWND, inner: &mut NotchWindowInner) {
    let Some(ssid) = inner.state.wifi_expanded_ssid.clone() else {
        exit_wifi_password_focus(hwnd, inner, true);
        return;
    };
    let password = inner.state.wifi_password_input.clone();
    if password.is_empty() {
        return;
    }
    let is_wpa3 = inner
        .state
        .qc
        .wifi_networks
        .iter()
        .find(|n| n.ssid == ssid)
        .is_some_and(|n| n.is_wpa3);
    inner.state.wifi_password_input.clear();
    inner.state.wifi_expanded_ssid = None;
    inner.state.wifi_password_revealed = false;
    inner.state.qc.wifi_connecting_ssid = Some(ssid.clone());
    inner.state.qc.wifi_error = None;
    exit_wifi_password_focus(hwnd, inner, true);
    if let Some(ref req) = inner.qc_req {
        req.connect_wifi(ssid, None, Some(password), is_wpa3);
    }
}

fn should_hide_hwnd_after_settle(inner: &NotchWindowInner) -> bool {
    if inner.state.faulted || !inner.config.enabled {
        return true;
    }
    if inner.state.overview_active && !inner.state.is_animating() {
        return true;
    }
    inner.state.mode == NotchMode::Hidden
        && inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
        && !inner.state.is_animating()
}

/// Returns the centered slim hover strip (`PEEK_WIDTH_DIP × PEEK_HIT_HEIGHT_DIP`) at `y = 0`.
fn centered_peek_strip_rect(canvas_w_px: f32, dpi_scale: f32) -> PillRect {
    let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let w = PEEK_WIDTH_DIP * scale;
    let h = PEEK_HIT_HEIGHT_DIP * scale;
    let left = (canvas_w_px.max(0.0) - w) * 0.5;
    PillRect {
        left,
        top: 0.0,
        right: left + w,
        bottom: h,
    }
}

fn hit_rect_for_state(state: &NotchState, canvas_w_px: f32, dpi_scale: f32) -> Option<PillRect> {
    if state.overview_active {
        return None;
    }
    if state.mode == NotchMode::Hidden {
        match state.hidden_behavior {
            HiddenBehavior::CompletelyHidden => return None,
            HiddenBehavior::PeekBar | HiddenBehavior::InvisibleHoverable => {
                let strip = centered_peek_strip_rect(canvas_w_px, dpi_scale);
                let pill = state.current_pill_rect(canvas_w_px, dpi_scale);
                return Some(PillRect {
                    left: pill.left.min(strip.left),
                    top: 0.0,
                    right: pill.right.max(strip.right),
                    bottom: pill.bottom.max(strip.bottom),
                });
            }
        }
    }

    Some(state.hover_hit_rect(canvas_w_px, dpi_scale))
}

#[inline]
fn safe_clamp_i32(value: i32, min: i32, max: i32) -> i32 {
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

fn compute_region_rect(
    pill: PillRect,
    mode: NotchMode,
    hidden_behavior: HiddenBehavior,
    enabled_and_healthy: bool,
    dpi_scale: f32,
    canvas_w_px: u32,
    canvas_h_px: u32,
    hanging_or_morphing: bool,
) -> (i32, i32, i32, i32) {
    if !enabled_and_healthy {
        return (0, 0, 0, 0);
    }

    let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let max_w = canvas_w_px as i32;
    let max_h = canvas_h_px as i32;

    if mode == NotchMode::Hidden {
        match hidden_behavior {
            HiddenBehavior::CompletelyHidden => {
                // Once shrunk away (<= 1px), collapse to an empty region (0 obstructing pixels).
                if pill.width() <= 1.0 || pill.height() <= 1.0 {
                    return (0, 0, 0, 0);
                }
            }
            HiddenBehavior::InvisibleHoverable => {
                // Even when visual width/height animate to 0, keep a slim top-center hit strip (~6px).
                let strip = centered_peek_strip_rect(canvas_w_px as f32, scale);
                let pad_x = (2.0 * scale).ceil() as i32;
                let left = safe_clamp_i32(pill.left.min(strip.left).floor() as i32 - pad_x, 0, max_w);
                let right =
                    safe_clamp_i32(pill.right.max(strip.right).ceil() as i32 + pad_x, left, max_w);
                let bottom = safe_clamp_i32(pill.bottom.max(strip.bottom).ceil() as i32, 0, max_h);
                return (left, 0, right, bottom);
            }
            HiddenBehavior::PeekBar => {
                if pill.height() <= 8.0 * scale {
                    let pad_x = (2.0 * scale).ceil() as i32;
                    let min_peek_bottom = (PEEK_HIT_HEIGHT_DIP * scale).ceil() as i32;
                    let left = safe_clamp_i32(pill.left.floor() as i32 - pad_x, 0, max_w);
                    let right = safe_clamp_i32(pill.right.ceil() as i32 + pad_x, left, max_w);
                    let bottom =
                        safe_clamp_i32((pill.bottom.ceil() as i32).max(min_peek_bottom), 0, max_h);
                    return (left, 0, right, bottom);
                }
            }
        }
    }

    if pill.width() <= 0.5 || pill.height() <= 0.5 {
        return (0, 0, 0, 0);
    }

    let is_detached = pill.top > 0.5 && !hanging_or_morphing;
    let bridge_top_gap = is_detached
        && matches!(
            mode,
            NotchMode::MediaExpanded
                | NotchMode::LyricsSplit
                | NotchMode::UrgencyPeek
                | NotchMode::WhatsAppToast
        );
    let pad_x = if mode == NotchMode::WhatsAppToast {
        let base = if hanging_or_morphing {
            RGN_PAD_X_DIP + 4.0
        } else {
            12.0
        };
        (base * scale).ceil().max(12.0) as i32
    } else if hanging_or_morphing || !is_detached {
        (RGN_PAD_X_DIP * scale).ceil().max(6.0) as i32
    } else {
        (2.0 * scale).ceil().max(2.0) as i32
    };
    let pad_top = if is_detached {
        (1.0 * scale).ceil() as i32
    } else {
        0
    };
    let pad_bottom = (RGN_PAD_BOTTOM_DIP * scale).ceil().max(2.0) as i32;

    let left = safe_clamp_i32(pill.left.floor() as i32 - pad_x, 0, max_w);
    let top = if bridge_top_gap {
        0
    } else {
        safe_clamp_i32(pill.top.floor() as i32 - pad_top, 0, max_h)
    };
    let right = safe_clamp_i32(pill.right.ceil() as i32 + pad_x, left, max_w);
    let bottom = safe_clamp_i32(pill.bottom.ceil() as i32 + pad_bottom, top, max_h);
    (left, top, right, bottom)
}

/// Tracks the active hit region of the notch pill so transparent regions outside it
/// (or peek hover zone) are truly click-through across processes.
///
/// Only calls `SetWindowRgn` when the integer bounding box changes; respects GDI ownership rules
/// (`DeleteObject` is called if and only if `SetWindowRgn` fails).
fn sync_window_region(
    hwnd: HWND,
    state: &NotchState,
    config_enabled: bool,
    dpi_scale: f32,
    canvas_w_px: u32,
    canvas_h_px: u32,
    last_rgn_rect: &mut Option<(i32, i32, i32, i32)>,
) {
    if hwnd.is_invalid() {
        return;
    }

    let enabled_and_healthy = config_enabled && !state.faulted;
    let hanging_or_morphing =
        state.hanging_progress > 0.001 || state.target_hanging_progress() > 0.5;
    let pill = state.current_pill_rect(canvas_w_px as f32, dpi_scale);
    let target = compute_region_rect(
        pill,
        state.mode,
        state.hidden_behavior,
        enabled_and_healthy,
        dpi_scale,
        canvas_w_px,
        canvas_h_px,
        hanging_or_morphing,
    );
    if *last_rgn_rect == Some(target) {
        return;
    }

    let (left, top, right, bottom) = target;
    let hrgn = if !hanging_or_morphing
        && !matches!(
            state.mode,
            NotchMode::Hidden
                | NotchMode::MediaExpanded
                | NotchMode::LyricsSplit
                | NotchMode::UrgencyPeek
                | NotchMode::AskGemini
        )
        && right > left
        && bottom > top
    {
        let r = (state.corner_radius.value.max(2.0) * dpi_scale)
            .min((bottom - top) as f32 * 0.5)
            .min((right - left) as f32 * 0.5);
        let diam = ((r * 2.0).round() as i32).max(2);
        unsafe { CreateRoundRectRgn(left, top, right + 1, bottom + 1, diam, diam) }
    } else {
        unsafe { CreateRectRgn(left, top, right, bottom) }
    };
    if hrgn.is_invalid() {
        return;
    }

    // Region clips only the main notch HWND hit-test area (cross-process click-through).
    // SAFETY: On success Windows owns `hrgn`; on failure we must delete it.
    // redraw = false: the notch is a DirectComposition surface; forcing a repaint on every
    // animated region change only floods the shared UI thread with invalidations.
    let applied = unsafe { SetWindowRgn(hwnd, Some(hrgn), false) };
    if applied != 0 {
        *last_rgn_rect = Some(target);
    } else {
        tracing::warn!(?target, "SetWindowRgn failed for notch window");
        let _ = unsafe { DeleteObject(HGDIOBJ(hrgn.0)) };
    }
}
thread_local! {
    /// Re-entrancy guard: SetWindowRgn/SetWindowPos synchronously send window messages whose
    /// handlers may call sync_inner_window_region again on the same UI thread.
    static IN_REGION_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn sync_inner_window_region(hwnd: HWND, inner: &mut NotchWindowInner) {
    if IN_REGION_SYNC.with(|flag| flag.replace(true)) {
        return;
    }
    sync_inner_window_region_guarded(hwnd, inner);
    IN_REGION_SYNC.with(|flag| flag.set(false));
}

fn sync_inner_window_region_guarded(hwnd: HWND, inner: &mut NotchWindowInner) {
    sync_window_region(
        hwnd,
        &inner.state,
        inner.config.enabled,
        inner.dpi_scale,
        inner.width_px,
        inner.height_px,
        &mut inner.last_rgn_rect,
    );
    multimon::sync_mirror_regions(inner);
    if inner.config.effective_frosted() {
        if inner.frosted_backdrop.is_none() && !inner.frosted_backdrop_attempted {
            inner.frosted_backdrop_attempted = true;
            inner.frosted_backdrop = FrostedBackdropWindow::create(matches!(
                inner.config.effective_theme(),
                crate::notch::config::NotchTheme::Dark
            ));
        }
        if let Some(backdrop) = inner.frosted_backdrop.as_mut() {
            backdrop.sync(
                hwnd,
                &inner.state,
                inner.config.enabled,
                inner.dpi_scale,
                inner.width_px,
                matches!(
                    inner.config.effective_theme(),
                    crate::notch::config::NotchTheme::Dark
                ),
            );
        }
    } else if let Some(backdrop) = inner.frosted_backdrop.as_mut() {
        backdrop.hide();
        inner.frosted_backdrop_attempted = false;
    } else {
        inner.frosted_backdrop_attempted = false;
    }
}

fn send_volume_key_tap(vk: VIRTUAL_KEY) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    // SAFETY: `inputs` is a valid stack array of 2 `INPUT` structs with exact element size.
    let _ = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

/// Reads the current `CF_UNICODETEXT` clipboard contents without panicking.
/// Uses raw `link!` bindings (same pattern as `spotlight::actions::copy_text_to_clipboard`)
/// so no extra `windows` crate features are required.
fn query_dropped_paths(hdrop: HDROP) -> Result<Vec<PathBuf>, &'static str> {
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    if count == 0 {
        return Err("No dropped file paths were readable");
    }
    let mut paths = Vec::new();
    for index in 0..count.min(12) {
        let len = unsafe { DragQueryFileW(hdrop, index, None) } as usize;
        if len == 0 {
            continue;
        }
        let capacity = len.checked_add(1).ok_or("Invalid dropped path length")?;
        let mut wide = Vec::<u16>::new();
        wide.try_reserve_exact(capacity)
            .map_err(|_| "Not enough memory to read dropped path")?;
        wide.resize(capacity, 0);
        let copied = unsafe { DragQueryFileW(hdrop, index, Some(&mut wide)) } as usize;
        if copied == 0 || copied > len {
            continue;
        }
        paths.push(PathBuf::from(std::ffi::OsString::from_wide(&wide[..copied])));
    }
    Ok(paths)
}

fn copy_path_to_clipboard(hwnd: HWND, path: &std::path::Path) -> Result<(), &'static str> {
    const CF_HDROP_FORMAT: u32 = 15;

    let encoded_len = path.as_os_str().encode_wide().count();
    let reserve_len = encoded_len
        .checked_add(2)
        .ok_or("File path is too large for the clipboard")?;
    let mut path_data = Vec::<u16>::new();
    path_data
        .try_reserve_exact(reserve_len)
        .map_err(|_| "Clipboard memory allocation failed")?;
    path_data.extend(path.as_os_str().encode_wide());
    path_data.push(0);
    path_data.push(0);

    let data_bytes = path_data
        .len()
        .checked_mul(size_of::<u16>())
        .and_then(|bytes| size_of::<DROPFILES>().checked_add(bytes))
        .ok_or("File path is too large for the clipboard")?;
    let allocation = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, data_bytes) }
        .map_err(|_| "Clipboard memory allocation failed")?;
    let locked = unsafe { GlobalLock(allocation) };
    if locked.is_null() {
        let _ = unsafe { GlobalFree(Some(allocation)) };
        return Err("Clipboard memory lock failed");
    }

    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: windows::Win32::Foundation::FALSE,
        fWide: TRUE,
    };
    unsafe {
        ptr::write_unaligned(locked.cast::<DROPFILES>(), header);
        ptr::copy_nonoverlapping(
            path_data.as_ptr(),
            locked.cast::<u8>().add(size_of::<DROPFILES>()).cast::<u16>(),
            path_data.len(),
        );
        let _ = GlobalUnlock(allocation);
    }

    if let Err(_) = unsafe { OpenClipboard(Some(hwnd)) } {
        let _ = unsafe { GlobalFree(Some(allocation)) };
        return Err("Clipboard is busy");
    }

    let mut ownership_transferred = false;
    let result = if unsafe { EmptyClipboard() }.is_err() {
        Err("Could not clear clipboard")
    } else {
        match unsafe { SetClipboardData(CF_HDROP_FORMAT, Some(windows::Win32::Foundation::HANDLE(allocation.0))) } {
            Ok(_) => {
                ownership_transferred = true;
                Ok(())
            }
            Err(_) => Err("Could not copy file to clipboard"),
        }
    };
    let close_result = unsafe { CloseClipboard() };
    if !ownership_transferred {
        let _ = unsafe { GlobalFree(Some(allocation)) };
    }
    if close_result.is_err() {
        tracing::warn!("CloseClipboard failed after File Shelf operation");
    }
    result
}

fn read_clipboard_text() -> Option<String> {
    windows::core::link!("user32.dll" "system" fn OpenClipboard(hwnd_new_owner: HWND) -> i32);
    windows::core::link!("user32.dll" "system" fn CloseClipboard() -> i32);
    windows::core::link!("user32.dll" "system" fn GetClipboardData(uformat: u32) -> *mut c_void);
    windows::core::link!("user32.dll" "system" fn IsClipboardFormatAvailable(uformat: u32) -> i32);
    windows::core::link!("kernel32.dll" "system" fn GlobalLock(hmem: *mut c_void) -> *mut c_void);
    windows::core::link!("kernel32.dll" "system" fn GlobalUnlock(hmem: *mut c_void) -> i32);
    windows::core::link!("kernel32.dll" "system" fn GlobalSize(hmem: *mut c_void) -> usize);

    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return None;
        }
        if OpenClipboard(HWND::default()) == 0 {
            return None;
        }
        let result = (|| {
            let hmem = GetClipboardData(CF_UNICODETEXT);
            if hmem.is_null() {
                return None;
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                return None;
            }
            let byte_len = GlobalSize(hmem);
            let max_units = (byte_len / 2).min(4096);
            let units = std::slice::from_raw_parts(ptr.cast::<u16>(), max_units);
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(hmem);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

fn read_clipboard_hdrop_paths() -> Vec<PathBuf> {
    windows::core::link!("user32.dll" "system" fn OpenClipboard(hwnd_new_owner: HWND) -> i32);
    windows::core::link!("user32.dll" "system" fn CloseClipboard() -> i32);
    windows::core::link!("user32.dll" "system" fn GetClipboardData(uformat: u32) -> *mut c_void);
    windows::core::link!("user32.dll" "system" fn IsClipboardFormatAvailable(uformat: u32) -> i32);

    const CF_HDROP_FORMAT: u32 = 15;
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP_FORMAT) == 0 {
            return Vec::new();
        }
        if OpenClipboard(HWND::default()) == 0 {
            return Vec::new();
        }
        let paths = (|| {
            let hmem = GetClipboardData(CF_HDROP_FORMAT);
            if hmem.is_null() {
                return Vec::new();
            }
            query_dropped_paths(HDROP(hmem))
                .unwrap_or_default()
                .into_iter()
                .take(4)
                .collect::<Vec<_>>()
        })();
        let _ = CloseClipboard();
        paths
    }
}

/// Reads a `CF_DIB` clipboard bitmap (e.g. screenshot / copied image), writes a lightweight
/// temporary `.bmp` file under `%TEMP%\lyco-shell-clip\`, and returns `(path, display_name)`.
fn capture_clipboard_dib_to_temp_bmp() -> Option<(PathBuf, String)> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    windows::core::link!("user32.dll" "system" fn OpenClipboard(hwnd_new_owner: HWND) -> i32);
    windows::core::link!("user32.dll" "system" fn CloseClipboard() -> i32);
    windows::core::link!("user32.dll" "system" fn GetClipboardData(uformat: u32) -> *mut c_void);
    windows::core::link!("user32.dll" "system" fn IsClipboardFormatAvailable(uformat: u32) -> i32);
    windows::core::link!("kernel32.dll" "system" fn GlobalLock(hmem: *mut c_void) -> *mut c_void);
    windows::core::link!("kernel32.dll" "system" fn GlobalUnlock(hmem: *mut c_void) -> i32);
    windows::core::link!("kernel32.dll" "system" fn GlobalSize(hmem: *mut c_void) -> usize);

    const CF_DIB_FORMAT: u32 = 8;
    const MAX_DIB_BYTES: usize = 32 * 1024 * 1024;
    let dib_bytes: Vec<u8> = unsafe {
        if IsClipboardFormatAvailable(CF_DIB_FORMAT) == 0 {
            return None;
        }
        if OpenClipboard(HWND::default()) == 0 {
            return None;
        }
        let bytes = (|| {
            let hmem = GetClipboardData(CF_DIB_FORMAT);
            if hmem.is_null() {
                return None;
            }
            let len = GlobalSize(hmem);
            if len < 40 || len > MAX_DIB_BYTES {
                return None;
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), len);
            let out = slice.to_vec();
            let _ = GlobalUnlock(hmem);
            Some(out)
        })();
        let _ = CloseClipboard();
        bytes?
    };

    // Parse BITMAPINFOHEADER to compute pixel data offset for BITMAPFILEHEADER.
    let header_size = u32::from_le_bytes(dib_bytes[0..4].try_into().ok()?);
    if header_size < 40 || (header_size as usize) > dib_bytes.len() {
        return None;
    }
    let bit_count = u16::from_le_bytes(dib_bytes[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib_bytes[16..20].try_into().ok()?);
    let clr_used = u32::from_le_bytes(dib_bytes[32..36].try_into().ok()?);
    let color_table_bytes = if clr_used > 0 {
        clr_used.saturating_mul(4)
    } else if bit_count <= 8 {
        (1u32 << bit_count).saturating_mul(4)
    } else if compression == 3 && header_size == 40 {
        12 // BI_BITFIELDS 3 DWORD masks
    } else {
        0
    };
    let pixel_offset = 14u32.saturating_add(header_size).saturating_add(color_table_bytes);
    let file_size = 14u32.saturating_add(dib_bytes.len() as u32);

    let mut hasher = DefaultHasher::new();
    dib_bytes.len().hash(&mut hasher);
    dib_bytes[..dib_bytes.len().min(65536)].hash(&mut hasher);
    let hash = hasher.finish();

    let dir = std::env::temp_dir().join("lyco-shell-clip");
    let _ = std::fs::create_dir_all(&dir);
    let filename = format!("clip-{hash:016x}.bmp");
    let path = dir.join(&filename);
    if !path.exists() {
        let mut bmp = Vec::with_capacity(14 + dib_bytes.len());
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&file_size.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&pixel_offset.to_le_bytes());
        bmp.extend_from_slice(&dib_bytes);
        std::fs::write(&path, &bmp).ok()?;
    }
    let display = format!("Image-{:04X}.bmp", (hash & 0xFFFF) as u16);
    Some((path, display))
}

/// Pulls the latest clipboard files, bitmap images, or text into the in-memory Clipboard tab.
/// Returns `true` when any list changed.
fn refresh_clipboard_history(inner: &mut NotchWindowInner) -> bool {
    let seq = unsafe { GetClipboardSequenceNumber() };
    if seq != 0 && seq == inner.last_clipboard_seq {
        return false;
    }
    inner.last_clipboard_seq = seq;

    let was_shelf_empty = inner.state.file_shelf.is_empty();
    let mut changed = false;

    let hdrop_paths = read_clipboard_hdrop_paths();
    if !hdrop_paths.is_empty() {
        for path in hdrop_paths {
            changed |= inner.state.push_file_shelf_path(path);
        }
    } else if let Some((bmp_path, display_name)) = capture_clipboard_dib_to_temp_bmp() {
        changed |= inner
            .state
            .push_clipboard_image_path(bmp_path, display_name);
    }

    if let Some(text) = read_clipboard_text() {
        changed |= inner.state.push_clipboard_text(&text);
    }

    if changed && !inner.state.file_shelf.is_empty() {
        inner.renderer.sync_clip_thumbnails(&inner.state.file_shelf);
        if was_shelf_empty
            && inner.state.mode == NotchMode::MediaExpanded
            && inner.state.active_slide == NotchSlide::Clipboard
        {
            inner
                .state
                .set_mode(NotchMode::MediaExpanded, &inner.config);
        }
    }
    changed
}

fn open_url_in_default_browser(url: &str) {
    let mut wide: Vec<u16> = url.encode_utf16().collect();
    wide.push(0);
    // SAFETY: `wide` is null-terminated UTF-16 and lives for the entire `ShellExecuteW` call.
    let _ = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}

fn render_now_or_fault(hwnd: HWND, inner: &mut NotchWindowInner) -> bool {
    inner.notepad_paint_pending = false;
    let dpi = inner.dpi_scale;
    if let Err(err) = inner.renderer.render(&inner.state, &inner.config, dpi) {
        tracing::error!(error = %err, "NotchRenderer::render failed; disabling notch");
        inner.state.faulted = true;
        sync_inner_window_region(hwnd, inner);
        stop_anim_timer(hwnd, inner);
        stop_peek_reveal_timer(hwnd, inner);
        stop_lyrics_timer(hwnd, inner);
        stop_auto_collapse_timer(hwnd, inner);
        let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
        let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
        return true;
    }
    multimon::render_mirrors(inner);
    false
}

/// Temporarily borrows the `Rc<RefCell<NotchWindowInner>>` stored in `GWLP_USERDATA`
/// without decrementing its reference count.
fn with_window_inner<F, R>(hwnd: HWND, f: F) -> Option<R>
where
    F: FnOnce(&Rc<RefCell<NotchWindowInner>>) -> R,
{
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if raw == 0 {
        return None;
    }

    // SAFETY: `raw` was created via `Rc::into_raw` on the UI thread and remains valid
    // until `WM_NCDESTROY` zeroes `GWLP_USERDATA` and drops it.
    let manual = std::mem::ManuallyDrop::new(unsafe {
        Rc::from_raw(raw as *const RefCell<NotchWindowInner>)
    });
    let cloned = Rc::clone(&manual);
    Some(f(&cloned))
}

unsafe extern "system" fn notch_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let outcome = crate::win32::run_caught_ffi(|| {
        handle_wnd_message(hwnd, msg, wparam, lparam)
    });

    match outcome {
        Ok(res) => res,
        Err(payload) => {
            let panic_msg = crate::win32::extract_panic_payload(payload.as_ref());
            handle_wnd_proc_fault(hwnd, msg, &panic_msg);
            LRESULT(0)
        }
    }
}

fn handle_wnd_proc_fault(hwnd: HWND, msg: u32, panic_msg: &str) {
    use std::cell::Cell;
    use std::time::Duration;

    thread_local! {
        static FAULT_WINDOW_START: Cell<Option<Instant>> = const { Cell::new(None) };
        static FAULT_COUNT: Cell<u32> = const { Cell::new(0) };
    }

    let now = Instant::now();
    let count = FAULT_COUNT.with(|c| {
        let reset = FAULT_WINDOW_START.with(|start| match start.get() {
            Some(ts) if now.duration_since(ts) <= Duration::from_secs(10) => false,
            _ => {
                start.set(Some(now));
                true
            }
        });
        let next = if reset { 1 } else { c.get().saturating_add(1) };
        c.set(next);
        next
    });

    crate::win32::write_panic_diagnostic(&format!(
        "notch_wnd_proc fault #{count} on msg=0x{msg:04X}: {panic_msg}"
    ));

    // For isolated transient faults (< 3 within 10s), recover gracefully back to resting Compact
    // mode instead of permanently hiding the Notch.
    if count < 3 {
        let recovered = with_window_inner(hwnd, |rc| {
            if let Ok(mut inner) = rc.try_borrow_mut() {
                stop_chat_caret_timer(hwnd, &mut inner);
                stop_spotlight_caret_timer(hwnd, &mut inner);
                stop_translate_caret_timer(hwnd, &mut inner);
                if inner.focus_manager.is_active() {
                    inner.focus_manager.exit_active_mode(false);
                }
                inner.state.chat.status = crate::notch::chat::ChatStatus::Idle;
                let next = inner.state.resting_mode();
                let inner_ref = &mut *inner;
                inner_ref.state.set_mode(next, &inner_ref.config);
                sync_inner_window_region(hwnd, &mut inner);
                sync_anim_timer(hwnd, &mut inner);
                sync_lyrics_timer(hwnd, &mut inner);
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                return true;
            }
            false
        })
        .unwrap_or(false);

        if recovered {
            let _ = crate::win32::run_caught_ffi(|| {
                tracing::error!(
                    fault_count = count,
                    msg = format_args!("0x{msg:04X}"),
                    panic = panic_msg,
                    "Caught panic inside notch_wnd_proc; recovered notch back to resting mode"
                );
            });
            return;
        }
    }

    let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), TRANSLATE_DEBOUNCE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), TRANSLATE_CARET_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), CHAT_CARET_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), SHORTCUT_AUTO_CLOSE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), LYCODUCK_IDLE_EVICT_TIMER_ID) };
    let _ = with_window_inner(hwnd, |rc| {
        if let Ok(mut inner) = rc.try_borrow_mut() {
            if let Some(mut fs_mon) = inner.fullscreen_monitor.take() {
                fs_mon.unhook();
            }
            if let Some(mut ov_hook) = inner.overview_hook.take() {
                ov_hook.unhook();
            }
            inner.auto_overview_hwnd = None;
            multimon::shutdown(hwnd, &mut inner);
            if inner.focus_manager.is_active() {
                inner.focus_manager.exit_active_mode(false);
            }
            inner.state.faulted = true;
            inner.timer_interval_ms = None;
            inner.peek_reveal_pending = false;
            inner.auto_collapse_pending = false;
            inner.lyrics_timer_active = false;
            inner.translate_caret_timer_active = false;
            inner.translate_debounce_pending = false;
            inner.chat_caret_timer_active = false;
            inner.opened_via_shortcut = false;
            inner.shortcut_auto_close_pending = false;
            unregister_dynamic_notch_hotkeys(hwnd, &mut inner);
            inner.tracking_mouse = false;
            sync_inner_window_region(hwnd, &mut inner);
        }
    });
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    let _ = catch_unwind(|| {
        tracing::error!(
            fault_count = count,
            msg = format_args!("0x{msg:04X}"),
            panic = panic_msg,
            "Repeated panics inside notch_wnd_proc; notch marked faulted and hidden"
        );
    });
}

fn register_spotlight_hotkey(hwnd: HWND, spec: &str) -> bool {
    let primary = parse_hotkey_spec(spec).unwrap_or((MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32));
    if unsafe { RegisterHotKey(Some(hwnd), SPOTLIGHT_HOTKEY_ID, primary.0, primary.1) }.is_ok() {
        tracing::info!(hotkey = %spec, "Registered integrated Notch Spotlight hotkey");
        return true;
    }

    tracing::warn!(
        requested = %spec,
        "Failed to register Spotlight hotkey on notch (primary hotkey conflicted)"
    );
    false
}

fn register_ask_gemini_hotkey(hwnd: HWND) -> bool {
    let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    let vk = VK_SPACE.0 as u32;
    if unsafe { RegisterHotKey(Some(hwnd), ASK_GEMINI_HOTKEY_ID, mods, vk) }.is_ok() {
        tracing::info!(hotkey = "ctrl+alt+space", "Registered Ask Gemini floating chat hotkey");
        true
    } else {
        tracing::warn!(
            hotkey = "ctrl+alt+space",
            "Failed to register Ask Gemini hotkey (Ctrl+Alt+Space conflicted with another app)"
        );
        false
    }
}

fn register_notch_toggle_hotkey(hwnd: HWND) -> bool {
    let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    let vk = VK_N.0 as u32;
    if unsafe { RegisterHotKey(Some(hwnd), NOTCH_TOGGLE_HOTKEY_ID, mods, vk) }.is_ok() {
        tracing::info!(hotkey = "ctrl+alt+n", "Registered Notch toggle/expand hotkey");
        true
    } else {
        tracing::warn!(
            hotkey = "ctrl+alt+n",
            "Failed to register Notch toggle hotkey (Ctrl+Alt+N conflicted with another app)"
        );
        false
    }
}

/// Dynamically registers `Ctrl + Alt + Left/Right` only while the notch is expanded,
/// and `Esc` for shortcut expansion and Home sub-views (outside focused text input).
fn sync_dynamic_notch_hotkeys(hwnd: HWND, inner: &mut NotchWindowInner) {
    let is_expanded = !inner.state.faulted
        && inner.config.enabled
        && !inner.state.overview_active
        && matches!(
            inner.state.mode,
            NotchMode::MediaExpanded | NotchMode::LyricsSplit | NotchMode::AskGemini
        );

    if is_expanded && !inner.nav_hotkeys_registered {
        let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let left_ok =
            unsafe { RegisterHotKey(Some(hwnd), NOTCH_NAV_LEFT_HOTKEY_ID, mods, VK_LEFT.0 as u32) }
                .is_ok();
        let right_ok = unsafe {
            RegisterHotKey(Some(hwnd), NOTCH_NAV_RIGHT_HOTKEY_ID, mods, VK_RIGHT.0 as u32)
        }
        .is_ok();
        inner.nav_hotkeys_registered = left_ok || right_ok;
    } else if !is_expanded && inner.nav_hotkeys_registered {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), NOTCH_NAV_LEFT_HOTKEY_ID) };
        let _ = unsafe { UnregisterHotKey(Some(hwnd), NOTCH_NAV_RIGHT_HOTKEY_ID) };
        inner.nav_hotkeys_registered = false;
    }

    let inner_editor_active = inner.state.is_adding_task
        || inner.state.notepad_editing
        || inner.state.translate.editing
        || inner.state.is_timer_editing()
        || inner.state.is_home_text_input_focused();
    let needs_escape_hotkey = if inner.state.is_home_subview_open() {
        // Active sub-views receive Esc through WM_KEYDOWN.
        unsafe { GetForegroundWindow() != hwnd }
    } else {
        inner.opened_via_shortcut
    };
    let want_esc = is_expanded
        && needs_escape_hotkey
        && matches!(
            inner.state.mode,
            NotchMode::MediaExpanded | NotchMode::LyricsSplit
        )
        && !inner_editor_active;

    if want_esc && !inner.shortcut_esc_hotkey_registered {
        inner.shortcut_esc_hotkey_registered = unsafe {
            RegisterHotKey(Some(hwnd), NOTCH_ESC_HOTKEY_ID, MOD_NOREPEAT, VK_ESCAPE.0 as u32)
        }
        .is_ok();
    } else if !want_esc && inner.shortcut_esc_hotkey_registered {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), NOTCH_ESC_HOTKEY_ID) };
        inner.shortcut_esc_hotkey_registered = false;
    }
}

fn unregister_dynamic_notch_hotkeys(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.nav_hotkeys_registered {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), NOTCH_NAV_LEFT_HOTKEY_ID) };
        let _ = unsafe { UnregisterHotKey(Some(hwnd), NOTCH_NAV_RIGHT_HOTKEY_ID) };
        inner.nav_hotkeys_registered = false;
    }
    if inner.shortcut_esc_hotkey_registered {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), NOTCH_ESC_HOTKEY_ID) };
        inner.shortcut_esc_hotkey_registered = false;
    }
}

fn stop_shortcut_auto_close_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.shortcut_auto_close_pending {
        let _ = unsafe { KillTimer(Some(hwnd), SHORTCUT_AUTO_CLOSE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), LYCODUCK_IDLE_EVICT_TIMER_ID) };
        inner.shortcut_auto_close_pending = false;
    }
}

fn reset_shortcut_auto_close_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.state.is_home_subview_open()
        || !inner.opened_via_shortcut
        || inner.config.shortcut_auto_close_mode != ShortcutAutoCloseMode::AutoClose5s
        || !matches!(
            inner.state.mode,
            NotchMode::MediaExpanded | NotchMode::LyricsSplit
        )
    {
        stop_shortcut_auto_close_timer(hwnd, inner);
        return;
    }
    let id = unsafe {
        SetTimer(
            Some(hwnd),
            SHORTCUT_AUTO_CLOSE_TIMER_ID,
            SHORTCUT_AUTO_CLOSE_MS,
            None,
        )
    };
    inner.shortcut_auto_close_pending = id != 0;
}

fn return_home_subview_to_root(hwnd: HWND, inner: &mut NotchWindowInner) {
    release_home_slider_capture(inner);
    inner.state.set_home_subview(HomeSubView::Root);
    trigger_home_qc_refresh(inner);
    sync_anim_timer(hwnd, inner);
    reset_shortcut_auto_close_timer(hwnd, inner);

    let mut pt = POINT::default();
    let pointer_is_outside = unsafe { GetCursorPos(&mut pt) }.is_ok()
        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
        && !inner
            .state
            .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
            .contains_px(pt.x, pt.y);
    let esc_only = inner.opened_via_shortcut
        && inner.config.shortcut_auto_close_mode == ShortcutAutoCloseMode::EscOnly;
    if pointer_is_outside && !esc_only {
        if NotchState::collapse_delay_ms(&inner.config).is_some() {
            start_auto_collapse_timer(hwnd, inner);
        } else {
            inner
                .state
                .on_mouse_leave(&inner.config, inner.current_occlusion);
            sync_anim_timer(hwnd, inner);
        }
    }
    sync_inner_window_region(hwnd, inner);
}

fn release_home_slider_capture(inner: &NotchWindowInner) {
    if inner.state.home_dragging_slider.is_some() || inner.state.home_audio_drag.is_some() {
        let _ = unsafe { ReleaseCapture() };
    }
}

fn collapse_notch(hwnd: HWND, inner: &mut NotchWindowInner, restore_focus: bool) {
    stop_shortcut_auto_close_timer(hwnd, inner);
    stop_auto_collapse_timer(hwnd, inner);
    stop_translate_caret_timer(hwnd, inner);
    stop_chat_caret_timer(hwnd, inner);
    stop_home_wifi_caret_timer(hwnd, inner);
    inner.opened_via_shortcut = false;
    if inner.state.is_adding_task {
        inner.state.set_adding_task(false, &inner.config);
    }
    if inner.state.timer_edit_segment.is_some() {
        inner.state.timer_commit_edit();
    }
    inner.state.notepad_editing = false;
    inner.state.translate.editing = false;
    if std::mem::take(&mut inner.notepad_dragging_selection) {
        let _ = unsafe { ReleaseCapture() };
    }
    stop_notepad_save_timer(hwnd, inner);
    release_home_slider_capture(inner);
    inner.home_subview_owns_focus = false;
    if inner.focus_manager.is_active() {
        inner.focus_manager.exit_active_mode(restore_focus);
    }

    // Prevent immediate hover-bounce if the cursor happens to be inside the notch.
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok()
        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
    {
        let pill = inner
            .state
            .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
        if pill.contains_px(pt.x, pt.y) {
            inner.state.suppress_hover_expand_until_leave = true;
        }
    }

    let occlusion = detect_window_occlusion(
        inner.target_monitor,
        inner.config.compact_width,
        inner.config.compact_height,
        inner.dpi_scale,
        inner.current_occlusion == WindowOcclusion::Maximized,
    );
    inner.current_occlusion = occlusion;
    let hidden_behavior = inner.state.effective_hidden_behavior(occlusion, &inner.config);
    inner.state.is_maximized_topbar = inner
        .state
        .should_force_non_floating_on_maximized(occlusion, hidden_behavior);
    if let Some(behavior) = hidden_behavior {
        inner.state.set_hidden_with_behavior(behavior, &inner.config);
    } else {
        let next = inner.state.resting_mode();
        inner.state.set_mode(next, &inner.config);
    }
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
}

fn start_chat_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.chat_caret_timer_active {
        return;
    }
    inner.chat_caret_timer_active = true;
    let _ = unsafe { SetTimer(Some(hwnd), CHAT_CARET_TIMER_ID, CHAT_CARET_BLINK_MS, None) };
}

fn stop_chat_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if !inner.chat_caret_timer_active {
        return;
    }
    inner.chat_caret_timer_active = false;
    let _ = unsafe { KillTimer(Some(hwnd), CHAT_CARET_TIMER_ID) };
}

fn dispatch_chat_turns(
    inner: &mut NotchWindowInner,
    request_id: u64,
    turns: Vec<ChatTurnPayload>,
) {
    let api_key = match inner.config.resolve_gemini_api_key() {
        Ok(Some(key)) => key,
        Ok(None) => String::new(),
        Err(err) => {
            let _ = inner.state.chat.apply_update(
                ChatUpdate {
                    request_id,
                    outcome: ChatOutcome::Error(err),
                },
                format_chat_timestamp_ampm(),
            );
            return;
        }
    };
    let model = inner.config.effective_gemini_model().to_owned();
    if let Some(ref req) = inner.chat_req {
        req.request(ChatRequest {
            request_id,
            turns,
            api_key,
            model,
        });
    } else {
        let _ = inner.state.chat.apply_update(
            ChatUpdate {
                request_id,
                outcome: ChatOutcome::Error("Gemini chat worker is unavailable".to_owned()),
            },
            format_chat_timestamp_ampm(),
        );
    }
}

fn start_spotlight_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.spotlight_caret_timer_active {
        return;
    }
    inner.spotlight_caret_timer_active = true;
    let _ = unsafe { SetTimer(Some(hwnd), SPOTLIGHT_CARET_TIMER_ID, SPOTLIGHT_CARET_BLINK_MS, None) };
}

fn stop_spotlight_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if !inner.spotlight_caret_timer_active {
        return;
    }
    inner.spotlight_caret_timer_active = false;
    let _ = unsafe { KillTimer(Some(hwnd), SPOTLIGHT_CARET_TIMER_ID) };
}

fn start_translate_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.translate_caret_timer_active {
        return;
    }
    inner.translate_caret_timer_active = true;
    let _ = unsafe {
        SetTimer(
            Some(hwnd),
            TRANSLATE_CARET_TIMER_ID,
            TRANSLATE_CARET_BLINK_MS,
            None,
        )
    };
}

fn stop_translate_caret_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if !inner.translate_caret_timer_active {
        return;
    }
    inner.translate_caret_timer_active = false;
    let _ = unsafe { KillTimer(Some(hwnd), TRANSLATE_CARET_TIMER_ID) };
}

fn exit_translate_editing(hwnd: HWND, inner: &mut NotchWindowInner, restore_previous: bool) {
    stop_translate_caret_timer(hwnd, inner);
    let was_editing = inner.state.translate.editing;
    inner.state.translate.editing = false;
    inner.state.translate.anchor_char_idx = None;
    if was_editing && inner.focus_manager.is_active() {
        inner.focus_manager.exit_active_mode(restore_previous);
    }
}

fn request_notepad_repaint(hwnd: HWND, inner: &mut NotchWindowInner) {
    if !inner.notepad_paint_pending {
        inner.notepad_paint_pending = true;
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
}

fn stop_notepad_save_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.notepad_save_pending {
        inner.notepad_save_pending = false;
        let _ = unsafe { KillTimer(Some(hwnd), NOTEPAD_SAVE_TIMER_ID) };
    }
}

fn schedule_notepad_save_debounce(hwnd: HWND, inner: &mut NotchWindowInner) {
    let timer_id = unsafe {
        SetTimer(
            Some(hwnd),
            NOTEPAD_SAVE_TIMER_ID,
            NOTEPAD_SAVE_DEBOUNCE_MS,
            None,
        )
    };
    if timer_id != 0 {
        inner.notepad_save_pending = true;
    } else {
        inner.state.flush_notepad_if_dirty();
    }
}

fn stop_translate_debounce_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.translate_debounce_pending {
        inner.translate_debounce_pending = false;
        let _ = unsafe { KillTimer(Some(hwnd), TRANSLATE_DEBOUNCE_TIMER_ID) };
    }
}

fn schedule_translate_debounce(hwnd: HWND, inner: &mut NotchWindowInner) {
    let next_id = inner.state.translate.next_request_id();
    if let Some(ref req) = inner.translate_req {
        req.cancel_pending(next_id);
    }
    if inner.state.translate.input_text.trim().is_empty() {
        stop_translate_debounce_timer(hwnd, inner);
        inner.state.translate.output_text.clear();
        inner.state.translate.output_scroll_px = 0.0;
        inner.state.translate.status = TranslateStatus::Idle;
        sync_anim_timer(hwnd, inner);
        return;
    }
    let timer_id = unsafe {
        SetTimer(
            Some(hwnd),
            TRANSLATE_DEBOUNCE_TIMER_ID,
            TRANSLATE_DEBOUNCE_MS,
            None,
        )
    };
    if timer_id != 0 {
        inner.translate_debounce_pending = true;
    } else {
        trigger_translate_now(hwnd, inner);
    }
}

fn trigger_translate_now(hwnd: HWND, inner: &mut NotchWindowInner) {
    stop_translate_debounce_timer(hwnd, inner);
    let next_id = inner.state.translate.next_request_id();

    if inner.state.translate.input_text.trim().is_empty() {
        if let Some(ref req) = inner.translate_req {
            req.cancel_pending(next_id);
        }
        inner.state.translate.output_text.clear();
        inner.state.translate.output_scroll_px = 0.0;
        inner.state.translate.status = TranslateStatus::Idle;
        sync_anim_timer(hwnd, inner);
        return;
    }

    let source_lang = inner.state.translate.source_lang_name().to_owned();
    let target_lang = inner.state.translate.target_lang_name().to_owned();
    if source_lang != "Auto" && source_lang == target_lang {
        if let Some(ref req) = inner.translate_req {
            req.cancel_pending(next_id);
        }
        inner.state.translate.output_text = inner.state.translate.input_text.clone();
        inner.state.translate.output_scroll_px = 0.0;
        inner.state.translate.status = TranslateStatus::Ready;
        sync_anim_timer(hwnd, inner);
        return;
    }

    let api_key = match inner.config.resolve_gemini_api_key() {
        Ok(Some(key)) => key,
        Ok(None) => {
            if let Some(ref req) = inner.translate_req {
                req.cancel_pending(next_id);
            }
            inner.state.translate.status = TranslateStatus::Error(
                "API key belum diatur — tambahkan di Settings → Integrations (disimpan lokal & private)."
                    .to_owned(),
            );
            sync_anim_timer(hwnd, inner);
            return;
        }
        Err(err) => {
            if let Some(ref req) = inner.translate_req {
                req.cancel_pending(next_id);
            }
            inner.state.translate.status = TranslateStatus::Error(err);
            sync_anim_timer(hwnd, inner);
            return;
        }
    };

    let model = inner.config.effective_gemini_model().to_owned();
    inner.state.translate.status = TranslateStatus::Loading;
    inner.state.translate.loading_phase = 0.0;
    if let Some(ref req) = inner.translate_req {
        req.request_translate(TranslateRequest {
            request_id: next_id,
            text: inner.state.translate.input_text.clone(),
            source_lang,
            target_lang,
            api_key,
            model,
        });
    } else {
        inner.state.translate.status =
            TranslateStatus::Error("Translation worker is unavailable".to_owned());
    }
    sync_anim_timer(hwnd, inner);
}

fn enter_spotlight_mode(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.state.faulted || !inner.config.enabled {
        return;
    }
    stop_translate_caret_timer(hwnd, inner);
    stop_chat_caret_timer(hwnd, inner);
    if let Some(ref indexer) = inner.spotlight_indexer {
        indexer.request_refresh_if_stale();
        if let Some(snap) = indexer.try_snapshot() {
            inner.spotlight_entries = snap;
        }
    }
    stop_peek_reveal_timer(hwnd, inner);
    stop_auto_collapse_timer(hwnd, inner);
    let opened_from_notch = matches!(
        inner.state.mode,
        NotchMode::MediaExpanded | NotchMode::LyricsSplit
    );
    inner.state.clear_spotlight();
    inner.state.spotlight_opened_from_notch = opened_from_notch;
    inner.state.spotlight_back_hovered = false;
    inner.state.spotlight_close_hovered = false;
    inner.state.set_mode(NotchMode::Spotlight, &inner.config);
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    start_spotlight_caret_timer(hwnd, inner);
    inner.focus_manager.enter_active_mode();
}

/// Smoothly returns from `NotchMode::Spotlight` back to the active expanded Notch tab
/// without collapsing the Notch or stealing external focus.
fn return_from_spotlight_to_notch(hwnd: HWND, inner: &mut NotchWindowInner) {
    stop_spotlight_caret_timer(hwnd, inner);
    stop_auto_collapse_timer(hwnd, inner);
    inner.state.clear_spotlight();
    inner.state.spotlight_opened_from_notch = false;
    inner.state.spotlight_back_hovered = false;
    inner.state.spotlight_close_hovered = false;
    inner.focus_manager.exit_active_mode(false);
    if inner.state.faulted || !inner.config.enabled {
        return;
    }
    let next = inner.state.hover_expand_mode();
    inner.state.set_mode(next, &inner.config);
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
    ensure_notch_topmost(hwnd);
}

fn exit_spotlight_mode(hwnd: HWND, inner: &mut NotchWindowInner, restore_previous: bool) {
    stop_spotlight_caret_timer(hwnd, inner);
    inner.state.clear_spotlight();
    inner.state.spotlight_opened_from_notch = false;
    inner.state.spotlight_back_hovered = false;
    inner.state.spotlight_close_hovered = false;
    inner.focus_manager.exit_active_mode(restore_previous);
    if inner.state.faulted || !inner.config.enabled {
        return;
    }

    // If the cursor is still inside the panel/notch area when pressing Esc or clicking `×`,
    // suppress hover-expand until the cursor leaves so the collapse animation never bounces.
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok()
        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
    {
        let pill = inner
            .state
            .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
        if pill.contains_px(pt.x, pt.y) {
            inner.state.suppress_hover_expand_until_leave = true;
        }
    }
    let occlusion = detect_window_occlusion(
        inner.target_monitor,
        inner.config.compact_width,
        inner.config.compact_height,
        inner.dpi_scale,
        inner.current_occlusion == WindowOcclusion::Maximized,
    );
    inner.current_occlusion = occlusion;
    let hidden_behavior = inner.state.effective_hidden_behavior(occlusion, &inner.config);
    inner.state.is_maximized_topbar = inner
        .state
        .should_force_non_floating_on_maximized(occlusion, hidden_behavior);
    if let Some(behavior) = hidden_behavior {
        inner.state.set_hidden_with_behavior(behavior, &inner.config);
    } else {
        let next = inner.state.resting_mode();
        inner.state.set_mode(next, &inner.config);
    }
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
}

fn enter_ask_gemini_mode(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.state.faulted || !inner.config.enabled {
        return;
    }
    stop_spotlight_caret_timer(hwnd, inner);
    stop_translate_caret_timer(hwnd, inner);
    stop_peek_reveal_timer(hwnd, inner);
    stop_auto_collapse_timer(hwnd, inner);
    inner.state.is_adding_task = false;
    if inner.state.timer_edit_segment.is_some() {
        inner.state.timer_commit_edit();
    }
    inner.state.notepad_editing = false;
    inner.state.translate.editing = false;
    inner.state.chat.caret_visible = true;
    inner.state.chat.hovered_hit = None;
    inner.state.set_mode(NotchMode::AskGemini, &inner.config);
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
    start_chat_caret_timer(hwnd, inner);
    inner.focus_manager.enter_active_mode();
}

fn exit_ask_gemini_mode(hwnd: HWND, inner: &mut NotchWindowInner, restore_previous: bool) {
    stop_chat_caret_timer(hwnd, inner);
    inner.state.chat.hovered_hit = None;
    inner.state.chat.anchor_char_idx = None;
    inner.state.ask_gemini_back_hovered = false;
    inner.focus_manager.exit_active_mode(restore_previous);
    if inner.state.faulted || !inner.config.enabled {
        return;
    }

    // If the cursor is still inside the panel/notch area when pressing Esc or `×`,
    // suppress hover-expand until the cursor leaves so the collapse animation never bounces.
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok()
        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
    {
        let pill = inner
            .state
            .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
        if pill.contains_px(pt.x, pt.y) {
            inner.state.suppress_hover_expand_until_leave = true;
        }
    }

    let occlusion = detect_window_occlusion(
        inner.target_monitor,
        inner.config.compact_width,
        inner.config.compact_height,
        inner.dpi_scale,
        inner.current_occlusion == WindowOcclusion::Maximized,
    );
    inner.current_occlusion = occlusion;
    let hidden_behavior = inner.state.effective_hidden_behavior(occlusion, &inner.config);
    inner.state.is_maximized_topbar = inner
        .state
        .should_force_non_floating_on_maximized(occlusion, hidden_behavior);
    if let Some(behavior) = hidden_behavior {
        inner.state.set_hidden_with_behavior(behavior, &inner.config);
    } else {
        let next = inner.state.resting_mode();
        inner.state.set_mode(next, &inner.config);
    }
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
}

/// Smoothly returns from `NotchMode::AskGemini` back to the active expanded notch tab,
/// restoring `WS_EX_NOACTIVATE` without hard-cutting or stealing external focus.
fn return_from_ask_gemini_to_notch(hwnd: HWND, inner: &mut NotchWindowInner) {
    stop_chat_caret_timer(hwnd, inner);
    stop_auto_collapse_timer(hwnd, inner);
    inner.state.chat.hovered_hit = None;
    inner.state.chat.anchor_char_idx = None;
    inner.state.ask_gemini_back_hovered = false;
    inner.focus_manager.exit_active_mode(false);
    if inner.state.faulted || !inner.config.enabled {
        return;
    }
    let next = inner.state.hover_expand_mode();
    inner.state.set_mode(next, &inner.config);
    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
}

fn handle_wnd_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let reload_msg = reload_config_window_message();
    if reload_msg != 0 && msg == reload_msg {
        crate::notch::chat::invalidate_gemini_model_cache();
        if let Some(new_cfg) = reload_notch_config_from_disk() {
            let mut should_show = false;
            let mut should_hide = false;
            let mut reposition_to: Option<(i32, i32)> = None;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    return;
                }

                let mon = multimon::resolve_monitor_for_reload(
                    inner.target_monitor,
                    &inner.config,
                    &new_cfg,
                );
                let (cur_w, _cur_h) = inner.renderer.canvas_size_px();
                let monitor_changed = inner.target_monitor != mon.hmonitor
                    || (inner.raw_dpi_scale - mon.dpi_scale).abs() > 0.001;
                let floating_changed = inner.config.floating_pill != new_cfg.floating_pill;
                let was_enabled = inner.config.enabled;
                let ics_url_prev = inner.config.effective_google_calendar_ics_url();
                let ics_poll_prev = inner.config.effective_ics_poll_mins();

                inner.config = new_cfg;
                if let Some(ref ics_req) = inner.ics_req {
                    let next_url = inner.config.effective_google_calendar_ics_url();
                    let next_poll = inner.config.effective_ics_poll_mins();
                    if next_url != ics_url_prev || next_poll != ics_poll_prev {
                        ics_req.configure(next_url, next_poll);
                    }
                }
                inner.state.floating_pill = inner.config.floating_pill;
                inner
                    .state
                    .apply_lycoduck_mode_setting(inner.config.lycoduck_mode);
                if !inner.config.home_animation_enabled {
                    if inner.state.is_home_visible() {
                        inner
                            .renderer
                            .ensure_lycoduck_asset(inner.state.active_lycoduck_mode(), false);
                    } else {
                        inner.renderer.evict_lycoduck_asset();
                    }
                }
                if floating_changed {
                    inner.last_rgn_rect = None;
                }
                inner.dpi_scale = ui_scale(mon.dpi_scale);
                inner.raw_dpi_scale = mon.dpi_scale;
                inner.target_monitor = mon.hmonitor;
                let (mon_logical_w, mon_logical_h) = work_area_logical_size(&mon);
                inner.state.monitor_logical_width = mon_logical_w;
                inner.state.monitor_logical_height = mon_logical_h;

                if monitor_changed {
                    reposition_to = Some(multimon::centered_origin(mon.rect, cur_w as i32));
                }

                stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }

                if !inner.config.enabled {
                    if inner.focus_manager.is_active() {
                        inner.focus_manager.exit_active_mode(true);
                    }
                    inner.current_occlusion = WindowOcclusion::None;
                    stop_peek_reveal_timer(hwnd, inner);
                    inner
                        .state
                        .set_hidden_with_behavior(HiddenBehavior::CompletelyHidden, &inner.config);
                    sync_inner_window_region(hwnd, inner);
                    stop_anim_timer(hwnd, inner);
                    stop_lyrics_timer(hwnd, inner);
                    let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
                    should_hide = true;
                } else {
                    if !was_enabled {
                        inner.state.battery = read_battery_snapshot();
                        let _ = unsafe {
                            SetTimer(Some(hwnd), CLOCK_TIMER_ID, CLOCK_TIMER_INTERVAL_MS, None)
                        };
                        let _ = unsafe {
                            SetTimer(
                                Some(hwnd),
                                BATTERY_TIMER_ID,
                                BATTERY_POLL_INTERVAL_MS,
                                None,
                            )
                        };
                    }

                    let occlusion = detect_window_occlusion(
                        inner.target_monitor,
                        inner.config.compact_width,
                        inner.config.compact_height,
                        inner.dpi_scale,
                        inner.current_occlusion == WindowOcclusion::Maximized,
                    );
                    inner.current_occlusion = occlusion;
                    let hidden_behavior = inner
                        .state
                        .effective_hidden_behavior(occlusion, &inner.config);
                    inner.state.is_maximized_topbar = inner
                        .state
                        .should_force_non_floating_on_maximized(occlusion, hidden_behavior);

                    if let Some(behavior) = hidden_behavior {
                        if inner.focus_manager.is_active() {
                            inner.focus_manager.exit_active_mode(false);
                        }
                        if behavior == HiddenBehavior::CompletelyHidden {
                            stop_peek_reveal_timer(hwnd, inner);
                        } else {
                            should_show = true;
                        }
                        inner.state.set_hidden_with_behavior(behavior, &inner.config);
                    } else {
                        stop_peek_reveal_timer(hwnd, inner);
                        if !was_enabled || inner.state.mode == NotchMode::Hidden {
                            let next = inner.state.resting_mode();
                            inner.state.set_mode(next, &inner.config);
                            should_show = true;
                        } else {
                            let mode = inner.state.mode;
                            inner.state.set_mode(mode, &inner.config);
                            should_show = true;
                        }
                    }

                    inner.state.sync_compact_width(&inner.config);
                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    inner.state.sync_lyrics_line(Instant::now(), offset_ms);
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);

                    if !render_now_or_fault(hwnd, inner) && should_hide_hwnd_after_settle(inner) {
                        should_hide = true;
                        should_show = false;
                    }
                }
            });

            if let Some((pos_x, pos_y)) = reposition_to {
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        pos_x,
                        pos_y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                };
            }
            if should_hide {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            } else if should_show {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            }

            // Apply the (possibly changed) monitor policy cleanly: reconcile mirror windows and
            // the follow-hover timer without ever hiding or recreating the primary notch.
            let _ = with_window_inner(hwnd, |rc| {
                if let Ok(mut guard) = rc.try_borrow_mut() {
                    multimon::sync_mirrors(hwnd, &mut guard);
                    multimon::sync_follow_timer(hwnd, &mut guard);
                }
            });
        }
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(hwnd), None) };
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.notepad_paint_pending {
                    inner.notepad_paint_pending = false;
                    if !inner.state.faulted && inner.config.enabled {
                        let t0 = Instant::now();
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                        tracing::debug!(
                            wm_paint_ms = format_args!("{:.3}", t0.elapsed().as_secs_f64() * 1000.0),
                            "notch WM_PAINT coalesced notes repaint"
                        );
                    }
                }
            });
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_POWERBROADCAST => {
            let pbt = wparam.0 as u32;
            if pbt == PBT_APMPOWERSTATUSCHANGE {
                let mut show_hwnd = false;
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        return;
                    }

                    let snap = read_battery_snapshot();
                    inner.state.low_battery_threshold_pct = read_low_battery_threshold_pct();
                    let changed = inner.state.update_battery(snap);
                    if let Some(evt) = inner.state.evaluate_battery_toast(snap) {
                        if inner.state.show_battery_toast(evt, &inner.config) {
                            inner.last_urgency_tick = Instant::now();
                            show_hwnd = true;
                            sync_inner_window_region(hwnd, inner);
                        }
                    }
                    inner.state.sync_compact_width(&inner.config);
                    sync_anim_timer(hwnd, inner);
                    if changed
                        && inner.state.mode != NotchMode::Hidden
                        && inner.timer_interval_ms.is_none()
                    {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                } else if show_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                    let _ = unsafe {
                        SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        )
                    };
                }
            } else if pbt == PBT_APMRESUMEAUTOMATIC || pbt == PBT_APMRESUMESUSPEND {
                let mut show_hwnd = false;
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        return;
                    }
                    if let Some(ref ics_req) = inner.ics_req {
                        ics_req.refresh_now();
                    }
                    inner.last_urgency_tick = Instant::now();
                    if inner
                        .state
                        .try_trigger_startup_or_wake_peek(Instant::now(), &inner.config)
                    {
                        show_hwnd = true;
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                } else if show_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                }
            }
            LRESULT(1)
        }

        WM_MOUSEACTIVATE => {
            let active = with_window_inner(hwnd, |rc| {
                rc.try_borrow()
                    .map(|inner| inner.focus_manager.is_active())
                    .unwrap_or(false)
            })
            .unwrap_or(false);

            if active {
                LRESULT(MA_ACTIVATE as isize)
            } else {
                LRESULT(MA_NOACTIVATE as isize)
            }
        }

        WM_HOTKEY => {
            if wparam.0 as i32 == SPOTLIGHT_HOTKEY_ID {
                let mut should_show = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted
                        || !inner.config.enabled
                        || !inner.spotlight_config.enabled
                        || inner.state.overview_active
                    {
                        return;
                    }
                    if inner.state.mode == NotchMode::Spotlight {
                        exit_spotlight_mode(hwnd, inner, true);
                    } else {
                        should_show = true;
                        enter_spotlight_mode(hwnd, inner);
                    }
                });
                if should_show {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                    ensure_notch_topmost(hwnd);
                    let _ = with_window_inner(hwnd, |rc| {
                        if let Ok(mut inner) = rc.try_borrow_mut() {
                            inner.focus_manager.enter_active_mode();
                        }
                    });
                }
                return LRESULT(0);
            }
            if wparam.0 as i32 == ASK_GEMINI_HOTKEY_ID {
                let mut should_show = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                    {
                        return;
                    }
                    if inner.state.mode == NotchMode::AskGemini {
                        exit_ask_gemini_mode(hwnd, inner, true);
                    } else {
                        should_show = true;
                        enter_ask_gemini_mode(hwnd, inner);
                    }
                });
                if should_show {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                    ensure_notch_topmost(hwnd);
                    let _ = with_window_inner(hwnd, |rc| {
                        if let Ok(mut inner) = rc.try_borrow_mut() {
                            inner.focus_manager.enter_active_mode();
                        }
                    });
                }
                return LRESULT(0);
            }
            if wparam.0 as i32 == NOTCH_TOGGLE_HOTKEY_ID {
                let mut should_show = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                    {
                        return;
                    }
                    if matches!(
                        inner.state.mode,
                        NotchMode::MediaExpanded | NotchMode::LyricsSplit
                    ) {
                        collapse_notch(hwnd, inner, false);
                    } else if inner.state.mode == NotchMode::AskGemini {
                        exit_ask_gemini_mode(hwnd, inner, true);
                    } else {
                        should_show = true;
                        stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                        stop_peek_reveal_timer(hwnd, inner);
                        inner.state.suppress_hover_expand_until_leave = false;
                        inner.opened_via_shortcut = true;
                        let next = inner.state.hover_expand_mode();
                        inner.state.set_mode(next, &inner.config);
                        reset_shortcut_auto_close_timer(hwnd, inner);
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    }
                });
                if should_show {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                    ensure_notch_topmost(hwnd);
                }
                return LRESULT(0);
            }
            if wparam.0 as i32 == NOTCH_NAV_LEFT_HOTKEY_ID
                || wparam.0 as i32 == NOTCH_NAV_RIGHT_HOTKEY_ID
            {
                let go_right = wparam.0 as i32 == NOTCH_NAV_RIGHT_HOTKEY_ID;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                    {
                        return;
                    }
                    if inner.state.mode == NotchMode::AskGemini {
                        if !go_right {
                            return_from_ask_gemini_to_notch(hwnd, inner);
                            reset_shortcut_auto_close_timer(hwnd, inner);
                        }
                        return;
                    }
                    if !matches!(
                        inner.state.mode,
                        NotchMode::MediaExpanded | NotchMode::LyricsSplit
                    ) {
                        return;
                    }
                    if inner.state.is_adding_task {
                        inner.state.set_adding_task(false, &inner.config);
                        inner.focus_manager.exit_active_mode(false);
                    }
                    if inner.state.notepad_editing {
                        inner.state.notepad_editing = false;
                        inner.focus_manager.exit_active_mode(false);
                    }
                    if inner.state.translate.editing {
                        exit_translate_editing(hwnd, inner, false);
                    }
                    if go_right {
                        inner.state.next_slide(&inner.config);
                    } else {
                        inner.state.prev_slide(&inner.config);
                    }
                    if inner.state.active_slide == NotchSlide::Clipboard {
                        refresh_clipboard_history(inner);
                    }
                    stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                    reset_shortcut_auto_close_timer(hwnd, inner);
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);
                });
                return LRESULT(0);
            }
            if wparam.0 as i32 == NOTCH_ESC_HOTKEY_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted
                        || !inner.config.enabled
                        || !matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        return;
                    }
                    let restore_focus = inner.state.is_home_subview_open();
                    collapse_notch(hwnd, inner, restore_focus);
                });
                return LRESULT(0);
            }
            LRESULT(0)
        }

        WM_KEYDOWN => {
            let mut exec_entry: Option<IndexEntry> = None;
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    return;
                }
                let vk = wparam.0 as u16;
                if vk == VK_ESCAPE.0 && inner.state.is_home_subview_open() {
                    collapse_notch(hwnd, inner, true);
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                    return;
                }
                // Timer slide inline HH:MM:SS keyboard handling.
                if inner.state.is_timer_editing() {
                    if vk == VK_ESCAPE.0 {
                        exit_timer_editing(hwnd, inner, false, true);
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_RETURN.0 {
                        let total = inner.state.timer_commit_edit();
                        inner.focus_manager.exit_active_mode(true);
                        if total > 0 {
                            stop_timer_done_alarm();
                            inner.state.timer_toggle();
                        }
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_BACK.0 {
                        if inner.state.timer_edit_backspace() && inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_TAB.0 {
                        let shift_down =
                            (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000) != 0;
                        inner.state.timer_edit_step_segment(!shift_down);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_LEFT.0 {
                        inner.state.timer_edit_step_segment(false);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_RIGHT.0 {
                        inner.state.timer_edit_step_segment(true);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                    return;
                }
                // Home Wi-Fi sub-view inline password input keyboard handling.
                if inner.state.is_home_text_input_focused() {
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    if vk == VK_RETURN.0 {
                        submit_wifi_password_connect(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_BACK.0 {
                        if ctrl_down {
                            inner.state.wifi_password_input.clear();
                        } else {
                            inner.state.wifi_password_input.pop();
                        }
                        inner.state.wifi_password_caret_visible = true;
                        start_home_wifi_caret_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if ctrl_down && vk == VK_V.0 {
                        if let Some(clip) = read_clipboard_text() {
                            for ch in clip.chars().filter(|c| !c.is_control()) {
                                if inner.state.wifi_password_input.chars().count()
                                    >= WIFI_PASSWORD_MAX_CHARS
                                {
                                    break;
                                }
                                inner.state.wifi_password_input.push(ch);
                            }
                            inner.state.wifi_password_caret_visible = true;
                            start_home_wifi_caret_timer(hwnd, inner);
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                    }
                    return;
                }
                if vk == VK_ESCAPE.0
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Translate
                    && inner.state.translate.open_dropdown.is_some()
                {
                    inner.state.translate.close_dropdown();
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                    return;
                }
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Tasks
                    && inner.state.is_adding_task
                {
                    if vk == VK_ESCAPE.0 {
                        inner.state.set_adding_task(false, &inner.config);
                        inner.focus_manager.exit_active_mode(true);
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_RETURN.0 {
                        inner.state.confirm_add_task(&inner.config);
                        inner.focus_manager.exit_active_mode(true);
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if vk == VK_BACK.0 {
                        let ctrl_down =
                            (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                        if ctrl_down {
                            inner.state.new_task_title.clear();
                        } else {
                            inner.state.new_task_title.pop();
                        }
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                    return;
                }
                // Notepad slide: multiline editing with caret navigation, text selection,
                // clipboard shortcuts (`Ctrl+A/C/X/V`), and debounced disk save.
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Notepad
                    && inner.state.notepad_editing
                {
                    let t_key = Instant::now();
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let shift_down =
                        (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000) != 0;
                    let alt_down =
                        (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                    let ctrl_only = ctrl_down && !alt_down;

                    if vk == VK_ESCAPE.0 {
                        inner.state.notepad_editing = false;
                        inner.state.notes_selection_anchor = None;
                        inner.notepad_dragging_selection = false;
                        stop_notepad_save_timer(hwnd, inner);
                        inner.state.flush_notepad_if_dirty();
                        inner.focus_manager.exit_active_mode(true);
                        sync_anim_timer(hwnd, inner);
                        request_notepad_repaint(hwnd, inner);
                    } else if ctrl_only && vk == VK_A.0 {
                        if inner.state.notepad_select_all() {
                            request_notepad_repaint(hwnd, inner);
                        }
                    } else if ctrl_only && vk == VK_C.0 {
                        if let Some(sel) = inner.state.notepad_selected_text() {
                            if !sel.is_empty() {
                                let _ = copy_text_to_clipboard(sel);
                            }
                        }
                    } else if ctrl_only && vk == VK_X.0 {
                        if let Some(sel) = inner.state.notepad_selected_text().map(str::to_owned) {
                            if !sel.is_empty()
                                && copy_text_to_clipboard(&sel)
                                && inner.state.notepad_delete_selection()
                            {
                                schedule_notepad_save_debounce(hwnd, inner);
                                request_notepad_repaint(hwnd, inner);
                            }
                        }
                    } else if ctrl_only && vk == VK_V.0 {
                        if let Some(clip) = read_clipboard_text() {
                            if inner.state.notepad_paste_text(&clip) {
                                schedule_notepad_save_debounce(hwnd, inner);
                                request_notepad_repaint(hwnd, inner);
                            }
                        }
                    } else if vk == VK_LEFT.0 {
                        if inner.state.notepad_move_left(ctrl_down, shift_down) {
                            request_notepad_repaint(hwnd, inner);
                        }
                    } else if vk == VK_RIGHT.0 {
                        if inner.state.notepad_move_right(ctrl_down, shift_down) {
                            request_notepad_repaint(hwnd, inner);
                        }
                    } else if vk == VK_UP.0 || vk == VK_DOWN.0 {
                        let move_up = vk == VK_UP.0;
                        if let Some(target_byte) = inner.renderer.notepad_vertical_target_byte(
                            &inner.state,
                            inner.dpi_scale,
                            move_up,
                        ) {
                            let cur = inner.state.notes_cursor;
                            if !shift_down {
                                inner.state.notes_selection_anchor = None;
                            } else if inner.state.notes_selection_anchor.is_none() {
                                inner.state.notes_selection_anchor = Some(cur);
                            }
                            if target_byte != cur {
                                inner.state.notes_cursor = target_byte;
                                inner.state.notepad_follow_caret = true;
                                if shift_down
                                    && inner.state.notes_selection_anchor == Some(target_byte)
                                {
                                    inner.state.notes_selection_anchor = None;
                                }
                                request_notepad_repaint(hwnd, inner);
                            }
                        }
                    } else if vk == VK_HOME.0 {
                        if inner.state.notepad_move_home(ctrl_down, shift_down) {
                            request_notepad_repaint(hwnd, inner);
                        }
                    } else if vk == VK_END.0 {
                        if inner.state.notepad_move_end(ctrl_down, shift_down) {
                            request_notepad_repaint(hwnd, inner);
                        }
                    } else if vk == VK_RETURN.0 {
                        if inner.state.notepad_newline() {
                            schedule_notepad_save_debounce(hwnd, inner);
                            request_notepad_repaint(hwnd, inner);
                        }
                    } else if vk == VK_BACK.0 {
                        if inner.state.notepad_backspace(ctrl_down) {
                            schedule_notepad_save_debounce(hwnd, inner);
                            request_notepad_repaint(hwnd, inner);
                        }
                    } else if vk == VK_DELETE.0 {
                        if inner.state.notepad_delete(ctrl_down) {
                            schedule_notepad_save_debounce(hwnd, inner);
                            request_notepad_repaint(hwnd, inner);
                        }
                    }
                    tracing::debug!(
                        vk,
                        wm_keydown_ms = format_args!("{:.3}", t_key.elapsed().as_secs_f64() * 1000.0),
                        "notch notes WM_KEYDOWN profile"
                    );
                    return;
                }
                // Translate slide: full keyboard shortcuts, caret navigation, clipboard, and undo/redo.
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Translate
                    && inner.state.translate.editing
                {
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let shift_down =
                        (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000) != 0;
                    let alt_down =
                        (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                    let ctrl_only = ctrl_down && !alt_down;
                    let mut needs_paint = false;

                    if vk == VK_ESCAPE.0 {
                        exit_translate_editing(hwnd, inner, true);
                        sync_anim_timer(hwnd, inner);
                        needs_paint = true;
                    } else if ctrl_only && vk == VK_Z.0 {
                        let changed = if shift_down {
                            inner.state.translate.redo()
                        } else {
                            inner.state.translate.undo()
                        };
                        if changed {
                            schedule_translate_debounce(hwnd, inner);
                        }
                        needs_paint = true;
                    } else if ctrl_only && vk == VK_Y.0 {
                        if inner.state.translate.redo() {
                            schedule_translate_debounce(hwnd, inner);
                        }
                        needs_paint = true;
                    } else if ctrl_only && vk == VK_A.0 {
                        inner.state.translate.select_all();
                        needs_paint = true;
                    } else if ctrl_only && vk == VK_C.0 {
                        let text = inner.state.translate.selected_or_all_text().to_owned();
                        if !text.is_empty() {
                            let _ = copy_text_to_clipboard(&text);
                        }
                    } else if ctrl_only && vk == VK_X.0 {
                        let text = inner.state.translate.selected_or_all_text().to_owned();
                        if !text.is_empty() && copy_text_to_clipboard(&text) {
                            if inner.state.translate.selected_char_range().is_none() {
                                inner.state.translate.select_all();
                            }
                            if inner.state.translate.delete_selected_range() {
                                schedule_translate_debounce(hwnd, inner);
                                needs_paint = true;
                            }
                        }
                    } else if ctrl_only && vk == VK_V.0 {
                        if let Some(clip) = read_clipboard_text() {
                            if inner.state.translate.paste_text(&clip) {
                                schedule_translate_debounce(hwnd, inner);
                                needs_paint = true;
                            }
                        }
                    } else if vk == VK_RETURN.0 {
                        if ctrl_only {
                            trigger_translate_now(hwnd, inner);
                            needs_paint = true;
                        } else if inner.state.translate.insert_char('\n') {
                            schedule_translate_debounce(hwnd, inner);
                            needs_paint = true;
                        }
                    } else if vk == VK_BACK.0 {
                        if inner.state.translate.backspace(ctrl_only) {
                            schedule_translate_debounce(hwnd, inner);
                            needs_paint = true;
                        }
                    } else if vk == VK_DELETE.0 {
                        if inner.state.translate.delete_forward(ctrl_only) {
                            schedule_translate_debounce(hwnd, inner);
                            needs_paint = true;
                        }
                    } else if vk == VK_LEFT.0 {
                        inner
                            .state
                            .translate
                            .move_cursor_horizontal(-1, shift_down, ctrl_only);
                        needs_paint = true;
                    } else if vk == VK_RIGHT.0 {
                        inner
                            .state
                            .translate
                            .move_cursor_horizontal(1, shift_down, ctrl_only);
                        needs_paint = true;
                    } else if vk == VK_HOME.0 {
                        inner.state.translate.move_cursor_home(shift_down);
                        needs_paint = true;
                    } else if vk == VK_END.0 {
                        inner.state.translate.move_cursor_end(shift_down);
                        needs_paint = true;
                    }

                    if needs_paint && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                    return;
                }
                if inner.state.mode == NotchMode::AskGemini {
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let shift_down =
                        (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000) != 0;
                    let alt_down =
                        (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                    let ctrl_only = ctrl_down && !alt_down;
                    let mut needs_paint = false;

                    if vk == VK_ESCAPE.0 {
                        exit_ask_gemini_mode(hwnd, inner, true);
                        return;
                    } else if vk == VK_RETURN.0 {
                        if shift_down {
                            if inner.state.chat.insert_newline() {
                                inner.state.sync_ask_gemini_height();
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                needs_paint = true;
                            }
                        } else if let Some((req_id, turns)) =
                            inner.state.chat.submit_prompt(format_chat_timestamp_ampm())
                        {
                            dispatch_chat_turns(inner, req_id, turns);
                            inner.state.sync_ask_gemini_height();
                            sync_inner_window_region(hwnd, inner);
                            sync_anim_timer(hwnd, inner);
                            needs_paint = true;
                        }
                    } else if ctrl_only && vk == VK_A.0 {
                        inner.state.chat.select_all();
                        needs_paint = true;
                    } else if ctrl_only && vk == VK_C.0 {
                        let text = inner
                            .state
                            .chat
                            .selected_text()
                            .unwrap_or_else(|| inner.state.chat.input_text.clone());
                        if !text.is_empty() {
                            let _ = copy_text_to_clipboard(&text);
                        }
                    } else if ctrl_only && vk == VK_X.0 {
                        let text = inner
                            .state
                            .chat
                            .selected_text()
                            .unwrap_or_else(|| inner.state.chat.input_text.clone());
                        if !text.is_empty() && copy_text_to_clipboard(&text) {
                            if inner.state.chat.selected_char_range().is_none() {
                                inner.state.chat.select_all();
                            }
                            if inner.state.chat.backspace(false) {
                                inner.state.sync_ask_gemini_height();
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                needs_paint = true;
                            }
                        }
                    } else if ctrl_only && vk == VK_V.0 {
                        if let Some(clip) = read_clipboard_text() {
                            if inner.state.chat.paste_text(&clip) {
                                inner.state.sync_ask_gemini_height();
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                needs_paint = true;
                            }
                        }
                    } else if vk == VK_BACK.0 {
                        if inner.state.chat.backspace(ctrl_only) {
                            inner.state.sync_ask_gemini_height();
                            sync_inner_window_region(hwnd, inner);
                            sync_anim_timer(hwnd, inner);
                            needs_paint = true;
                        }
                    } else if vk == VK_DELETE.0 {
                        if inner.state.chat.delete_forward(ctrl_only) {
                            inner.state.sync_ask_gemini_height();
                            sync_inner_window_region(hwnd, inner);
                            sync_anim_timer(hwnd, inner);
                            needs_paint = true;
                        }
                    } else if vk == VK_LEFT.0 {
                        inner.state.chat.move_left(ctrl_only, shift_down);
                        needs_paint = true;
                    } else if vk == VK_RIGHT.0 {
                        inner.state.chat.move_right(ctrl_only, shift_down);
                        needs_paint = true;
                    } else if vk == VK_HOME.0 {
                        inner.state.chat.move_home(shift_down);
                        needs_paint = true;
                    } else if vk == VK_END.0 {
                        inner.state.chat.move_end(shift_down);
                        needs_paint = true;
                    }

                    if needs_paint && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                    return;
                }
                if inner.state.mode != NotchMode::Spotlight {
                    return;
                }
                if vk == VK_ESCAPE.0 {
                    exit_spotlight_mode(hwnd, inner, true);
                } else if vk == VK_UP.0 {
                    inner.state.spotlight_move_selection(-1);
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                } else if vk == VK_DOWN.0 {
                    inner.state.spotlight_move_selection(1);
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                } else if vk == VK_RETURN.0 {
                    if let Some(item) = inner
                        .state
                        .spotlight_results
                        .get(inner.state.spotlight_selected_index)
                        .cloned()
                    {
                        exec_entry = Some(item.entry);
                        exit_spotlight_mode(hwnd, inner, false);
                    }
                } else if vk == VK_LEFT.0 {
                    inner.state.spotlight_move_cursor_left();
                    let _ = unsafe {
                        SetTimer(
                            Some(hwnd),
                            SPOTLIGHT_CARET_TIMER_ID,
                            SPOTLIGHT_CARET_BLINK_MS,
                            None,
                        )
                    };
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                } else if vk == VK_RIGHT.0 {
                    inner.state.spotlight_move_cursor_right();
                    let _ = unsafe {
                        SetTimer(
                            Some(hwnd),
                            SPOTLIGHT_CARET_TIMER_ID,
                            SPOTLIGHT_CARET_BLINK_MS,
                            None,
                        )
                    };
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                } else if vk == VK_HOME.0 {
                    inner.state.spotlight_move_cursor_home();
                    let _ = unsafe {
                        SetTimer(
                            Some(hwnd),
                            SPOTLIGHT_CARET_TIMER_ID,
                            SPOTLIGHT_CARET_BLINK_MS,
                            None,
                        )
                    };
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                } else if vk == VK_END.0 {
                    inner.state.spotlight_move_cursor_end();
                    let _ = unsafe {
                        SetTimer(
                            Some(hwnd),
                            SPOTLIGHT_CARET_TIMER_ID,
                            SPOTLIGHT_CARET_BLINK_MS,
                            None,
                        )
                    };
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                } else if vk == VK_DELETE.0 {
                    if inner.spotlight_entries.is_empty() {
                        if let Some(ref indexer) = inner.spotlight_indexer {
                            if let Some(snap) = indexer.try_snapshot() {
            inner.spotlight_entries = snap;
        }
                        }
                    }
                    inner
                        .state
                        .spotlight_delete(&inner.spotlight_entries, &inner.config);
                    let _ = unsafe {
                        SetTimer(
                            Some(hwnd),
                            SPOTLIGHT_CARET_TIMER_ID,
                            SPOTLIGHT_CARET_BLINK_MS,
                            None,
                        )
                    };
                    sync_anim_timer(hwnd, inner);
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                } else if vk == VK_BACK.0 {
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    if inner.spotlight_entries.is_empty() {
                        if let Some(ref indexer) = inner.spotlight_indexer {
                            if let Some(snap) = indexer.try_snapshot() {
            inner.spotlight_entries = snap;
        }
                        }
                    }
                    inner.state.spotlight_backspace(
                        ctrl_down,
                        &inner.spotlight_entries,
                        &inner.config,
                    );
                    let _ = unsafe {
                        SetTimer(
                            Some(hwnd),
                            SPOTLIGHT_CARET_TIMER_ID,
                            SPOTLIGHT_CARET_BLINK_MS,
                            None,
                        )
                    };
                    sync_anim_timer(hwnd, inner);
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if let Some(entry) = exec_entry {
                let _ = execute_entry(&entry);
            }
            LRESULT(0)
        }

        WM_CHAR => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    return;
                }
                let code = wparam.0 as u32;
                if inner.state.is_timer_editing() {
                    if let Some(ch) = char::from_u32(code)
                        && ch.is_ascii_digit()
                        && inner.state.timer_edit_push_digit(ch)
                        && inner.timer_interval_ms.is_none()
                    {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                    return;
                }
                if inner.state.is_home_text_input_focused() {
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let alt_down =
                        (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                    let ctrl_only = ctrl_down && !alt_down;
                    if !ctrl_only && code >= 0x20 && code != 0x7F {
                        if let Some(ch) = char::from_u32(code) {
                            if inner.state.wifi_password_input.chars().count()
                                < WIFI_PASSWORD_MAX_CHARS
                            {
                                inner.state.wifi_password_input.push(ch);
                                inner.state.wifi_password_caret_visible = true;
                                start_home_wifi_caret_timer(hwnd, inner);
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                            }
                        }
                    }
                    return;
                }
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Tasks
                    && inner.state.is_adding_task
                {
                    if code >= 0x20 {
                        if let Some(ch) = char::from_u32(code) {
                            if inner.state.new_task_title.chars().count() < 80 {
                                inner.state.new_task_title.push(ch);
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                            }
                        }
                    }
                    return;
                }
                // Notepad slide: insert printable characters at caret (debounced save to `notepad.txt`).
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Notepad
                    && inner.state.notepad_editing
                {
                    let t_char = Instant::now();
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let alt_down =
                        (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                    let ctrl_only = ctrl_down && !alt_down;
                    if !ctrl_only && code >= 0x20 && code != 0x7F {
                        if let Some(ch) = char::from_u32(code) {
                            if inner.state.notepad_push_char(ch) {
                                schedule_notepad_save_debounce(hwnd, inner);
                                request_notepad_repaint(hwnd, inner);
                            }
                        }
                    }
                    tracing::debug!(
                        wm_char_ms = format_args!("{:.3}", t_char.elapsed().as_secs_f64() * 1000.0),
                        "notch notes WM_CHAR profile"
                    );
                    return;
                }
                // Translate slide: insert printable Unicode characters (suppressing Ctrl+* control codes, preserving AltGr).
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Translate
                    && inner.state.translate.editing
                {
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let alt_down =
                        (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                    let ctrl_only = ctrl_down && !alt_down;
                    if !ctrl_only && code >= 0x20 && code != 0x7F {
                        if let Some(ch) = char::from_u32(code) {
                            if inner.state.translate.insert_char(ch) {
                                schedule_translate_debounce(hwnd, inner);
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                            }
                        }
                    }
                    return;
                }
                if inner.state.mode == NotchMode::AskGemini {
                    let ctrl_down =
                        (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let alt_down =
                        (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                    let ctrl_only = ctrl_down && !alt_down;
                    if !ctrl_only && code >= 0x20 && code != 0x7F {
                        if let Some(ch) = char::from_u32(code) {
                            if inner.state.chat.insert_char(ch) {
                                inner.state.sync_ask_gemini_height();
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                            }
                        }
                    }
                    return;
                }
                if inner.state.mode != NotchMode::Spotlight {
                    return;
                }
                let ctrl_down =
                    (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                let alt_down =
                    (unsafe { GetKeyState(VK_MENU.0 as i32) } as u16 & 0x8000) != 0;
                let ctrl_only = ctrl_down && !alt_down;
                if !ctrl_only && code >= 0x20 && code != 0x7F {
                    if let Some(ch) = char::from_u32(code) {
                        if inner.spotlight_entries.is_empty() {
                            if let Some(ref indexer) = inner.spotlight_indexer {
                                if let Some(snap) = indexer.try_snapshot() {
            inner.spotlight_entries = snap;
        }
                            }
                        }
                        if inner.state.spotlight_insert_char(
                            ch,
                            SPOTLIGHT_MAX_QUERY_CHARS,
                            &inner.spotlight_entries,
                            &inner.config,
                        ) {
                            let _ = unsafe {
                                SetTimer(
                                    Some(hwnd),
                                    SPOTLIGHT_CARET_TIMER_ID,
                                    SPOTLIGHT_CARET_BLINK_MS,
                                    None,
                                )
                            };
                            sync_anim_timer(hwnd, inner);
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                    }
                }
            });
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_ACTIVATE => {
            let activation = (wparam.0 & 0xFFFF) as u32;
            if activation == WA_INACTIVE {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.is_home_subview_open()
                        || inner.state.notepad_editing
                        || inner.state.is_timer_editing()
                    {
                        if inner.state.is_timer_editing() {
                            inner.state.timer_commit_edit();
                        }
                        // WA_INACTIVE leaves focus with the window the user activated.
                        collapse_notch(hwnd, inner, false);
                    } else if inner.focus_manager.is_active()
                        && !inner.state.spotlight_context_menu_open
                    {
                        if inner.state.mode == NotchMode::Spotlight {
                            // User clicked outside the notch; do NOT pull focus back (`restore_previous = false`).
                            exit_spotlight_mode(hwnd, inner, false);
                        } else if inner.state.mode == NotchMode::AskGemini {
                            // User clicked outside the Ask Gemini panel; close cleanly without stealing focus.
                            exit_ask_gemini_mode(hwnd, inner, false);
                        } else if inner.state.is_adding_task {
                            inner.state.set_adding_task(false, &inner.config);
                            inner.focus_manager.exit_active_mode(false);
                            sync_anim_timer(hwnd, inner);
                        } else if inner.state.translate.editing {
                            exit_translate_editing(hwnd, inner, false);
                            let mut pt = POINT::default();
                            let cursor_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                                && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                                && inner
                                    .state
                                    .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                                    .contains_px(pt.x, pt.y);
                            if !cursor_inside {
                                if NotchState::collapse_delay_ms(&inner.config).is_none() {
                                    stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                                    inner
                                        .state
                                        .on_mouse_leave(&inner.config, inner.current_occlusion);
                                } else {
                                    start_auto_collapse_timer(hwnd, inner);
                                }
                            }
                            sync_anim_timer(hwnd, inner);
                            if inner.timer_interval_ms.is_none() {
                                let _ = render_now_or_fault(hwnd, inner);
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }

        WM_NCHITTEST => {
            use std::sync::atomic::{AtomicI8, AtomicU64};
            static LAST_NCHIT_RET: AtomicI8 = AtomicI8::new(-1);
            static LAST_NCHIT_LOG_MS: AtomicU64 = AtomicU64::new(0);

            let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut pt = POINT {
                x: screen_x,
                y: screen_y,
            };
            if !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
                let prev = LAST_NCHIT_RET.swap(2, Ordering::Relaxed);
                if prev != 2 {
                    dnd_diag_log(&format!(
                        "WM_NCHITTEST: hwnd={hwnd:?} screen=({screen_x},{screen_y}) ScreenToClient=false -> HTTRANSPARENT"
                    ));
                }
                return LRESULT(HTTRANSPARENT as isize);
            }

            let info = with_window_inner(hwnd, |rc| {
                let Ok(inner) = rc.try_borrow() else {
                    return (false, None, NotchMode::Hidden, None, false, false, false, false);
                };
                if inner.state.faulted || !inner.config.enabled {
                    return (
                        false,
                        None,
                        inner.state.mode,
                        inner.last_rgn_rect,
                        inner.state.faulted,
                        inner.config.enabled,
                        inner.drop_target_registered,
                        inner.state.drag_hover_active,
                    );
                }
                let hr = hit_rect_for_state(&inner.state, inner.width_px as f32, inner.dpi_scale);
                let inside = hr.map(|rect| rect.contains_px(pt.x, pt.y)).unwrap_or(false);
                (
                    inside,
                    hr,
                    inner.state.mode,
                    inner.last_rgn_rect,
                    inner.state.faulted,
                    inner.config.enabled,
                    inner.drop_target_registered,
                    inner.state.drag_hover_active,
                )
            })
            .unwrap_or((false, None, NotchMode::Hidden, None, false, false, false, false));

            let (
                inside,
                hit_rect,
                mode,
                rgn,
                faulted,
                enabled,
                drop_target_registered,
                drag_hover_active,
            ) = info;
            if inside
                && enabled
                && !faulted
                && !drop_target_registered
                && !drag_hover_active
                && is_shell_file_drag_in_progress()
            {
                begin_wm_dropfiles_drag_hover(hwnd);
            }
            let ret_code: i8 = if inside { 1 } else { 0 };
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let prev_ret = LAST_NCHIT_RET.load(Ordering::Relaxed);
            let prev_ms = LAST_NCHIT_LOG_MS.load(Ordering::Relaxed);
            if ret_code != prev_ret || now_ms.saturating_sub(prev_ms) >= 500 {
                LAST_NCHIT_RET.store(ret_code, Ordering::Relaxed);
                LAST_NCHIT_LOG_MS.store(now_ms, Ordering::Relaxed);
                let ret_name = if inside { "HTCLIENT" } else { "HTTRANSPARENT" };
                dnd_diag_log(&format!(
                    "WM_NCHITTEST: hwnd={hwnd:?} screen=({screen_x},{screen_y}) client=({},{}) hit_rect={hit_rect:?} rgn={rgn:?} mode={mode:?} enabled={enabled} faulted={faulted} -> {ret_name}",
                    pt.x, pt.y
                ));
            }

            if inside {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }

        WM_MOUSEMOVE => {
            let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut hide_hwnd = false;
            let mut drag_out_path: Option<PathBuf> = None;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled || inner.state.overview_active {
                    return;
                }

                if let Some((idx, down_x, down_y)) = inner.file_shelf_drag_candidate {
                    let cx_drag = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4);
                    let cy_drag = unsafe { GetSystemMetrics(SM_CYDRAG) }.max(4);
                    if (client_x - down_x).abs() >= cx_drag || (client_y - down_y).abs() >= cy_drag {
                        inner.file_shelf_drag_candidate = None;
                        drag_out_path = inner.state.file_shelf.get(idx).map(|it| it.path.clone());
                    }
                    return;
                }

                if inner.state.mode == NotchMode::Hidden
                    && inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
                {
                    return;
                }

                if !inner.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                        inner.tracking_mouse = true;
                    }
                    ensure_notch_topmost(hwnd);
                }

                stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }

                if matches!(
                    inner.state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit | NotchMode::AskGemini
                ) && !inner.state.expanded_hovered
                {
                    inner.state.expanded_hovered = true;
                    sync_anim_timer(hwnd, inner);
                }

                if inner.notepad_dragging_selection
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Notepad
                    && inner.state.notepad_editing
                {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    if let Some(pos) = inner.renderer.hit_test_notepad_point(
                        &inner.state,
                        pill,
                        inner.dpi_scale,
                        client_x as f32,
                        client_y as f32,
                    ) {
                        if pos != inner.state.notes_cursor {
                            inner.state.notes_cursor = pos;
                            request_notepad_repaint(hwnd, inner);
                        }
                    }
                    return;
                }

                if inner.state.mode == NotchMode::Hidden {
                    // In PeekBar or InvisibleHoverable mode, arm the 250ms hover-to-reveal delay.
                    start_peek_reveal_timer(hwnd, inner);
                } else if matches!(inner.state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                    if inner.config.expand_on_hover && !inner.state.suppress_hover_expand_until_leave {
                        inner.state.on_hover_enter(&inner.config);
                        if inner.state.active_slide == NotchSlide::Home {
                            trigger_home_qc_refresh(inner);
                        }
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    }
                } else if inner.state.mode == NotchMode::WhatsAppToast {
                    let hovered = inner
                        .state
                        .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                        .contains_px(client_x, client_y);
                    if hovered != inner.state.whatsapp_toast_hovered {
                        inner.state.whatsapp_toast_hovered = hovered;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                } else if inner.state.mode == NotchMode::UrgencyPeek {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    let layout = UrgencyPeekLayout::compute(pill, &inner.state, inner.dpi_scale);
                    let hit = layout.hit_test(pill, client_x, client_y);
                    let link_hover = hit == Some(UrgencyPeekHit::OpenGoogleTasks);
                    if hit != inner.state.hovered_peek_hit
                        || link_hover != inner.state.google_tasks_link_hovered
                    {
                        inner.state.hovered_peek_hit = hit;
                        inner.state.google_tasks_link_hovered = link_hover;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                } else if inner.state.mode == NotchMode::AskGemini {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    let layout = AskGeminiLayout::compute(pill, &inner.state, inner.dpi_scale);
                    let back_hovered = layout.back_btn_rect.contains_px(client_x, client_y);
                    let hit = if back_hovered {
                        None
                    } else {
                        inner
                            .renderer
                            .hit_test_chat_action(client_x, client_y)
                            .or_else(|| layout.hit_test_chrome(client_x, client_y))
                    };
                    if hit != inner.state.chat.hovered_hit
                        || back_hovered != inner.state.ask_gemini_back_hovered
                    {
                        inner.state.chat.hovered_hit = hit;
                        inner.state.ask_gemini_back_hovered = back_hovered;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                } else if inner.state.mode == NotchMode::Spotlight {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    let back_hovered = inner.state.spotlight_opened_from_notch
                        && crate::notch::state::spotlight_back_btn_rect(pill, inner.dpi_scale)
                            .contains_px(client_x, client_y);
                    let close_hovered =
                        crate::notch::state::spotlight_close_btn_rect(pill, inner.dpi_scale)
                            .contains_px(client_x, client_y);
                    let hovered = if back_hovered || close_hovered {
                        None
                    } else {
                        inner.state.hit_test_spotlight_row(
                            inner.width_px as f32,
                            inner.dpi_scale,
                            client_x,
                            client_y,
                        )
                    };
                    if hovered != inner.state.spotlight_hovered_index
                        || back_hovered != inner.state.spotlight_back_hovered
                        || close_hovered != inner.state.spotlight_close_hovered
                    {
                        inner.state.spotlight_hovered_index = hovered;
                        inner.state.spotlight_back_hovered = back_hovered;
                        inner.state.spotlight_close_hovered = close_hovered;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                } else if matches!(
                    inner.state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) {
                    if inner.state.home_audio_drag.is_some() {
                        if update_home_app_volume(inner, client_x) {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if let Some(slider_kind) = inner.state.home_dragging_slider {
                        let Some(pct) = home_root_slider_percent(inner, slider_kind, client_x)
                        else {
                            return;
                        };
                        let changed = match slider_kind {
                            HomeSliderKind::Brightness => {
                                if inner.state.qc.brightness_percent != pct {
                                    inner.state.qc.brightness_percent = pct;
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_brightness(pct);
                                    }
                                    true
                                } else {
                                    false
                                }
                            }
                            HomeSliderKind::Volume => {
                                if inner.state.qc.volume_percent != pct
                                    || (pct > 0 && inner.state.qc.volume_muted)
                                {
                                    inner.state.qc.volume_percent = pct;
                                    if pct > 0 {
                                        inner.state.qc.volume_muted = false;
                                    }
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_volume(pct);
                                    }
                                    true
                                } else {
                                    false
                                }
                            }
                        };
                        if changed {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    } else if inner.state.is_seeking {
                        if let Some(layout) =
                            inner.state.seek_layout(inner.width_px as f32, inner.dpi_scale)
                        {
                            let ratio = layout.seek_ratio_for_x(client_x);
                            let preview_ms = ((inner.state.media.duration_ms as f64)
                                * (ratio as f64))
                                .round() as u64;
                            if inner.state.seek_preview_ms != Some(preview_ms) {
                                inner.state.seek_preview_ms = Some(preview_ms);
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                    } else {
                        let pill = inner
                            .state
                            .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                        let slide_nav_hover =
                            SlideNavLayout::compute(pill, inner.dpi_scale).hit_test(client_x, client_y);
                        let is_media_slide = inner.state.active_slide == NotchSlide::Media;
                        let hovered = if is_media_slide && slide_nav_hover.is_none() {
                            inner.state.hit_test_media_button(
                                inner.width_px as f32,
                                inner.dpi_scale,
                                client_x,
                                client_y,
                            )
                        } else {
                            None
                        };
                        let seek_hover = is_media_slide
                            && slide_nav_hover.is_none()
                            && inner.state.can_interactive_seek()
                            && inner
                                .state
                                .seek_layout(inner.width_px as f32, inner.dpi_scale)
                                .is_some_and(|l| l.seek_hit_rect.contains_px(client_x, client_y));
                        let (
                            cal_toggle_hover,
                            gcal_link_hover,
                            gtasks_link_hover,
                            add_task_hover,
                            edit_task_hover,
                        ) = if !is_media_slide
                            && inner.state.active_slide == NotchSlide::Tasks
                            && slide_nav_hover.is_none()
                        {
                            let tlayout =
                                TasksPaneLayout::compute(pill, &inner.state, inner.dpi_scale);
                            (
                                tlayout.calendar_icon_rect.contains_px(client_x, client_y),
                                tlayout.gcal_link_rect.contains_px(client_x, client_y),
                                tlayout
                                    .google_tasks_link_rect
                                    .is_some_and(|r| r.contains_px(client_x, client_y)),
                                tlayout.add_btn_rect.contains_px(client_x, client_y),
                                tlayout.edit_btn_rect.contains_px(client_x, client_y),
                            )
                        } else {
                            (false, false, false, false, false)
                        };
                        let (
                            timer_hover,
                            clip_hover,
                            file_hover,
                            note_hover,
                            translate_hover,
                            screen_time_hover,
                        ) = if slide_nav_hover.is_none() {
                            match inner.state.active_slide {
                                NotchSlide::Timer => (
                                    TimerPaneLayout::compute(pill, inner.dpi_scale)
                                        .hit_test(client_x, client_y),
                                    None,
                                    None,
                                    false,
                                    None,
                                    None,
                                ),
                                NotchSlide::Clipboard => {
                                    let layout = ClipboardPaneLayout::compute(
                                        pill,
                                        &inner.state,
                                        inner.dpi_scale,
                                    );
                                    (
                                        None,
                                        layout.hit_test_row(client_x, client_y),
                                        layout.hit_test_file_row(client_x, client_y),
                                        false,
                                        None,
                                        None,
                                    )
                                }
                                NotchSlide::Notepad => (
                                    None,
                                    None,
                                    None,
                                    NotepadPaneLayout::compute(pill, inner.dpi_scale)
                                        .body_rect
                                        .contains_px(client_x, client_y),
                                    None,
                                    None,
                                ),
                                NotchSlide::Translate => {
                                    let tlayout =
                                        TranslatePaneLayout::compute(pill, inner.dpi_scale);
                                    if inner.state.translate.open_dropdown.is_some() {
                                        let dd_hover = tlayout.hit_test_dropdown(
                                            pill,
                                            &inner.state.translate,
                                            inner.dpi_scale,
                                            client_x,
                                            client_y,
                                        );
                                        if dd_hover != inner.state.translate.dropdown_hovered_idx {
                                            inner.state.translate.dropdown_hovered_idx = dd_hover;
                                            if inner.timer_interval_ms.is_none() {
                                                hide_hwnd = render_now_or_fault(hwnd, inner);
                                            }
                                        }
                                        (None, None, None, false, None, None)
                                    } else {
                                        (
                                            None,
                                            None,
                                            None,
                                            false,
                                            tlayout.hit_test(client_x, client_y),
                                            None,
                                        )
                                    }
                                }
                                NotchSlide::ScreenTime => (
                                    None,
                                    None,
                                    None,
                                    false,
                                    None,
                                    ScreenTimePaneLayout::compute(pill, &inner.state, inner.dpi_scale)
                                        .hit_test(client_x, client_y),
                                ),
                                _ => (None, None, None, false, None, None),
                            }
                        } else {
                            (None, None, None, false, None, None)
                        };
                        let home_card_hover = if inner.state.mode == NotchMode::MediaExpanded
                            && inner.state.active_slide == NotchSlide::Home
                        {
                            if inner.state.home_subview == HomeSubView::Root {
                                hit_home_root(inner, client_x, client_y)
                            } else {
                                let home_pill = home_target_pill_rect(
                                    inner.width_px,
                                    inner.dpi_scale,
                                    &inner.state,
                                );
                                HomeSubViewLayout::compute(home_pill, inner.dpi_scale).hit_test(
                                    &inner.state,
                                    client_x,
                                    client_y,
                                )
                            }
                        } else {
                            None
                        };
                        let search_corner_hovered = inner
                            .state
                            .spotlight_corner_btn_rect(pill, inner.dpi_scale)
                            .contains_px(client_x, client_y);
                        let settings_corner_hovered = inner
                            .state
                            .settings_corner_btn_rect(pill, inner.dpi_scale)
                            .contains_px(client_x, client_y);
                        let home_corner_hovered = inner
                            .state
                            .home_corner_btn_rect(pill, inner.dpi_scale)
                            .contains_px(client_x, client_y);
                        let gemini_corner_hovered = inner
                            .state
                            .gemini_corner_btn_rect(pill, inner.dpi_scale)
                            .contains_px(client_x, client_y);
                        let mut file_remove_hover = None;
                        if inner.state.active_slide == NotchSlide::Clipboard {
                            let layout = ClipboardPaneLayout::compute(
                                pill,
                                &inner.state,
                                inner.dpi_scale,
                            );
                            file_remove_hover = layout.hit_test_file_remove(client_x, client_y);
                        }
                        if hovered != inner.state.hovered_button
                            || seek_hover != inner.state.seek_hover
                            || slide_nav_hover != inner.state.hovered_slide_nav
                            || cal_toggle_hover != inner.state.calendar_toggle_hovered
                            || gcal_link_hover != inner.state.gcal_header_link_hovered
                            || gtasks_link_hover != inner.state.google_tasks_link_hovered
                            || add_task_hover != inner.state.add_task_hovered
                            || edit_task_hover != inner.state.edit_task_hovered
                            || timer_hover != inner.state.hovered_timer_btn
                            || clip_hover != inner.state.clipboard_hovered
                            || file_hover != inner.state.file_shelf_hovered
                            || file_remove_hover != inner.state.file_shelf_remove_hovered
                            || note_hover != inner.state.notepad_body_hovered
                            || translate_hover != inner.state.translate.hovered_hit
                            || screen_time_hover != inner.state.hovered_screen_time_hit
                            || home_card_hover != inner.state.hovered_home_card
                            || search_corner_hovered != inner.state.spotlight_corner_hovered
                            || settings_corner_hovered != inner.state.settings_corner_hovered
                            || home_corner_hovered != inner.state.home_corner_hovered
                            || gemini_corner_hovered != inner.state.gemini_corner_hovered
                        {
                            inner.state.hovered_button = hovered;
                            inner.state.seek_hover = seek_hover;
                            inner.state.hovered_slide_nav = slide_nav_hover;
                            inner.state.calendar_toggle_hovered = cal_toggle_hover;
                            inner.state.gcal_header_link_hovered = gcal_link_hover;
                            inner.state.google_tasks_link_hovered = gtasks_link_hover;
                            inner.state.add_task_hovered = add_task_hover;
                            inner.state.edit_task_hovered = edit_task_hover;
                            inner.state.hovered_timer_btn = timer_hover;
                            inner.state.clipboard_hovered = clip_hover;
                            inner.state.file_shelf_hovered = file_hover;
                            inner.state.file_shelf_remove_hovered = file_remove_hover;
                            inner.state.notepad_body_hovered = note_hover;
                            inner.state.translate.hovered_hit = translate_hover;
                            inner.state.hovered_screen_time_hit = screen_time_hover;
                            inner.state.hovered_home_card = home_card_hover;
                            let corner_tip_changed =
                                search_corner_hovered != inner.state.spotlight_corner_hovered
                                    || gemini_corner_hovered != inner.state.gemini_corner_hovered;
                            inner.state.spotlight_corner_hovered = search_corner_hovered;
                            inner.state.settings_corner_hovered = settings_corner_hovered;
                            inner.state.home_corner_hovered = home_corner_hovered;
                            inner.state.gemini_corner_hovered = gemini_corner_hovered;
                            if corner_tip_changed {
                                sync_anim_timer(hwnd, inner);
                            }
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                    }
                }
            });

            if let Some(path) = drag_out_path {
                let _ = unsafe { ReleaseCapture() };
                if let Err(msg) = start_file_shelf_drag_out(&path) {
                    set_file_shelf_feedback(hwnd, msg);
                }
            }
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                inner.tracking_mouse = false;
                inner.state.hovered_button = None;
                stop_peek_reveal_timer(hwnd, inner);

                if inner.state.is_seeking
                    || inner.state.is_adding_task
                    || inner.state.notepad_editing
                    || inner.state.translate.editing
                    || inner.state.is_timer_editing()
                    || inner.state.is_home_text_input_focused()
                    || inner.state.home_dragging_slider.is_some()
                    || inner.state.home_audio_drag.is_some()
                {
                    inner.state.translate.hovered_hit = None;
                    // Keep notch open while dragging seek/Quick Control sliders or typing in Tasks/Notepad/Translate/Wi-Fi password.
                    return;
                }
                inner.state.seek_hover = false;
                inner.state.hovered_slide_nav = None;
                inner.state.calendar_toggle_hovered = false;
                inner.state.gcal_header_link_hovered = false;
                inner.state.google_tasks_link_hovered = false;
                inner.state.hovered_peek_hit = None;
                inner.state.hovered_timer_btn = None;
                inner.state.clipboard_hovered = None;
                inner.state.file_shelf_hovered = None;
                inner.state.file_shelf_remove_hovered = None;
                inner.state.notepad_body_hovered = false;
                inner.state.translate.hovered_hit = None;
                inner.state.hovered_screen_time_hit = None;
                inner.state.hovered_home_card = None;
                inner.state.chat.hovered_hit = None;
                inner.state.ask_gemini_back_hovered = false;
                inner.state.spotlight_back_hovered = false;
                inner.state.spotlight_close_hovered = false;
                inner.state.spotlight_corner_hovered = false;
                inner.state.settings_corner_hovered = false;
            inner.state.home_corner_hovered = false;
                inner.state.gemini_corner_hovered = false;
                if inner.state.expanded_hovered {
                    inner.state.expanded_hovered = false;
                    sync_anim_timer(hwnd, inner);
                }
                if inner.state.whatsapp_toast_hovered {
                    inner.state.whatsapp_toast_hovered = false;
                    if inner.timer_interval_ms.is_none() {
                        let _ = render_now_or_fault(hwnd, inner);
                    }
                }

                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                // Keep the File Shelf open while an OLE file drag is hovering over the notch,
                // or briefly after a successful drop so confirmation remains visible.
                if inner.state.drag_hover_active
                    || inner
                        .state
                        .drag_drop_hold_until
                        .is_some_and(|until| Instant::now() < until)
                {
                    return;
                }

                // Always clear hover-expand suppression once the cursor genuinely leaves the notch.
                inner.state.suppress_hover_expand_until_leave = false;

                if inner.state.is_home_subview_open() {
                    stop_auto_collapse_timer(hwnd, inner);
                    stop_shortcut_auto_close_timer(hwnd, inner);
                    if inner.timer_interval_ms.is_none() {
                        let _ = render_now_or_fault(hwnd, inner);
                    }
                    return;
                }

                // During the 300ms shrink grace after `LyricsSplit -> MediaExpanded`, ignore
                // transient edge-graze `WM_MOUSELEAVE` events; `SHRINK_GRACE_TIMER_ID` will
                // re-verify cursor position once the grace window expires.
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner
                        .state
                        .shrink_leave_grace_until
                        .is_some_and(|until| Instant::now() < until)
                {
                    let _ = unsafe {
                        SetTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID, SHRINK_GRACE_CHECK_MS, None)
                    };
                    return;
                }

                if matches!(
                    inner.state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) {
                    if inner.opened_via_shortcut
                        && inner.config.shortcut_auto_close_mode == ShortcutAutoCloseMode::EscOnly
                    {
                        // In `esc_only` mode after Ctrl+Alt+N, ignore mouse-leave auto-collapse.
                        return;
                    }
                    // `0` ms (`Instant`) collapses immediately; positive delays arm `AUTO_COLLAPSE_TIMER_ID`.
                    if NotchState::collapse_delay_ms(&inner.config).is_none() {
                        stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                        inner
                            .state
                            .on_mouse_leave(&inner.config, inner.current_occlusion);
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    } else {
                        start_auto_collapse_timer(hwnd, inner);
                    }
                }
            });
            LRESULT(0)
        }

        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if delta != 0 {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        return;
                    }
                    if inner.state.mode == NotchMode::AskGemini {
                        if delta < 0 {
                            return_from_ask_gemini_to_notch(hwnd, inner);
                        }
                        return;
                    }
                    if !matches!(
                        inner.state.mode,
                        NotchMode::MediaExpanded | NotchMode::LyricsSplit
                    ) {
                        return;
                    }
                    if inner.state.is_adding_task {
                        inner.focus_manager.exit_active_mode(true);
                    }
                    if inner.state.notepad_editing {
                        inner.state.notepad_editing = false;
                        inner.focus_manager.exit_active_mode(true);
                    }
                    if inner.state.translate.editing {
                        exit_translate_editing(hwnd, inner, true);
                    }
                    if inner.state.wifi_password_focused {
                        exit_wifi_password_focus(hwnd, inner, true);
                    }
                    if inner.state.timer_edit_segment.is_some() {
                        exit_timer_editing(hwnd, inner, true, true);
                    }
                    let leaving_home_subview = inner.state.is_home_subview_open();
                    if delta > 0 {
                        inner.state.next_slide(&inner.config);
                    } else {
                        inner.state.prev_slide(&inner.config);
                    }
                    if leaving_home_subview {
                        inner.state.shrink_leave_grace_until =
                            Some(Instant::now() + crate::notch::state::SHRINK_LEAVE_GRACE_DURATION);
                    }
                    if inner.state.active_slide == NotchSlide::Home {
                        trigger_home_qc_refresh(inner);
                    }
                    if inner.state.active_slide == NotchSlide::Clipboard {
                        refresh_clipboard_history(inner);
                    }
                    stop_auto_collapse_timer(hwnd, inner);
                    if inner.opened_via_shortcut {
                        reset_shortcut_auto_close_timer(hwnd, inner);
                    }
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                });
            }
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if delta == 0 {
                return LRESULT(0);
            }

            let shift_down = (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000) != 0;
            if shift_down {
                let mut handled_slide = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if !inner.state.faulted
                        && inner.config.enabled
                        && inner.state.mode == NotchMode::AskGemini
                    {
                        if delta > 0 {
                            return_from_ask_gemini_to_notch(hwnd, inner);
                        }
                        handled_slide = true;
                        return;
                    }
                    if !inner.state.faulted
                        && inner.config.enabled
                        && matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        if inner.state.is_adding_task {
                            inner.focus_manager.exit_active_mode(true);
                        }
                        if inner.state.notepad_editing {
                            inner.state.notepad_editing = false;
                            inner.focus_manager.exit_active_mode(true);
                        }
                        if inner.state.translate.editing {
                            exit_translate_editing(hwnd, inner, true);
                        }
                        if inner.state.wifi_password_focused {
                            exit_wifi_password_focus(hwnd, inner, true);
                        }
                        if inner.state.timer_edit_segment.is_some() {
                            exit_timer_editing(hwnd, inner, true, true);
                        }
                        if delta < 0 {
                            inner.state.next_slide(&inner.config);
                        } else {
                            inner.state.prev_slide(&inner.config);
                        }
                        if inner.state.active_slide == NotchSlide::Home {
                            trigger_home_qc_refresh(inner);
                        }
                        if inner.state.active_slide == NotchSlide::Clipboard {
                            refresh_clipboard_history(inner);
                        }
                        stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                        sync_anim_timer(hwnd, inner);
                        handled_slide = true;
                    }
                });
                if handled_slide {
                    return LRESULT(0);
                }
            }

            // Vertical scroll inside Ask Gemini scrolls the multi-turn conversation history.
            let mut handled_chat_scroll = false;
            let mut hide_hwnd_chat = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if !inner.state.faulted
                    && inner.config.enabled
                    && inner.state.mode == NotchMode::AskGemini
                    && inner.state.chat.has_conversation()
                {
                    let max_s = inner.renderer.last_chat_max_scroll_px().max(0.0);
                    if max_s > 0.5 {
                        let base = if inner.state.chat.auto_scroll_to_bottom {
                            max_s
                        } else {
                            inner.state.chat.scroll_px.clamp(0.0, max_s)
                        };
                        let step = -(delta as f32 / (WHEEL_DELTA as f32)) * 34.0 * inner.dpi_scale;
                        let next_s = (base + step).clamp(0.0, max_s);
                        inner.state.chat.scroll_px = next_s;
                        inner.state.chat.auto_scroll_to_bottom = (max_s - next_s) <= 2.0;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd_chat = render_now_or_fault(hwnd, inner);
                        }
                    }
                    handled_chat_scroll = true;
                }
            });
            if hide_hwnd_chat {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if handled_chat_scroll {
                return LRESULT(0);
            }

            // Wheel coordinates are screen pixels. Route to the pane under the cursor.
            let mut home_wheel_pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let home_wheel_local = unsafe { ScreenToClient(hwnd, &mut home_wheel_pt) }.as_bool();
            // Vertical scroll inside a Home sub-view.
            let mut handled_home_subview_scroll = false;
            let mut hide_hwnd_home_scroll = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if !inner.state.faulted
                    && inner.config.enabled
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Home
                    && inner.state.home_subview != HomeSubView::Root
                {
                    if inner.state.home_audio_drag.is_some() {
                        handled_home_subview_scroll = true;
                        return;
                    }
                    handled_home_subview_scroll = true;
                    let pill = home_target_pill_rect(inner.width_px, inner.dpi_scale, &inner.state);
                    let layout = HomeSubViewLayout::compute(pill, inner.dpi_scale);
                    let (x, y) = (home_wheel_pt.x, home_wheel_pt.y);
                    if !home_wheel_local || !layout.body_rect.contains_px(x, y) {
                        return;
                    }
                    let (max_scroll, scroll) =
                        if inner.state.home_subview == HomeSubView::AudioOutput {
                            let (outputs, mixer) = layout.audio_columns(&inner.state);
                            let use_mixer = inner.state.home_mixer_open
                                && mixer.is_some_and(|r| r.contains_px(x, y));
                            if !use_mixer && !outputs.contains_px(x, y) {
                                return;
                            }
                            let (_, max_scroll) = layout.audio_rows(&inner.state, use_mixer);
                            (
                                max_scroll,
                                if use_mixer {
                                    &mut inner.state.home_mixer_scroll_px
                                } else {
                                    &mut inner.state.home_subview_scroll_px
                                },
                            )
                        } else {
                            (
                                layout.compute_rows(&inner.state).1,
                                &mut inner.state.home_subview_scroll_px,
                            )
                        };
                    let step = -(delta as f32 / (WHEEL_DELTA as f32)) * 30.0 * inner.dpi_scale;
                    let next_s = (scroll.clamp(0.0, max_scroll) + step).clamp(0.0, max_scroll);
                    if (next_s - *scroll).abs() > 0.1 {
                        *scroll = next_s;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd_home_scroll = render_now_or_fault(hwnd, inner);
                        }
                    }
                }
            });
            if hide_hwnd_home_scroll {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if handled_home_subview_scroll {
                return LRESULT(0);
            }

            // Vertical scroll inside Slide 2 (`TodoList`) scrolls the task list instead of volume.
            let mut handled_task_scroll = false;
            let mut hide_hwnd_scroll = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if !inner.state.faulted
                    && inner.config.enabled
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Tasks
                {
                    let total = inner.state.visible_agenda_items().len();
                    let max_off = total.saturating_sub(1);
                    if delta < 0 {
                        inner.state.task_scroll_offset =
                            inner.state.task_scroll_offset.saturating_add(1).min(max_off);
                    } else {
                        inner.state.task_scroll_offset =
                            inner.state.task_scroll_offset.saturating_sub(1);
                    }
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd_scroll = render_now_or_fault(hwnd, inner);
                    }
                    handled_task_scroll = true;
                }
            });
            if hide_hwnd_scroll {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if handled_task_scroll {
                return LRESULT(0);
            }

            // Vertical scroll inside the Clipboard slide scrolls the history list.
            let mut handled_clip_scroll = false;
            let mut hide_hwnd_clip = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if !inner.state.faulted
                    && inner.config.enabled
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Clipboard
                {
                    let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let mut cursor = POINT { x: screen_x, y: screen_y };
                    let cursor_inside = unsafe { ScreenToClient(hwnd, &mut cursor) }.as_bool();
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    let layout = ClipboardPaneLayout::compute(pill, &inner.state, inner.dpi_scale);
                    let over_shelf = cursor_inside
                        && (layout.file_shelf_label_rect.contains_px(cursor.x, cursor.y)
                            || layout.file_shelf_grid_rect.contains_px(cursor.x, cursor.y)
                            || layout
                                .file_row_rects
                                .iter()
                                .any(|(_, rect)| rect.contains_px(cursor.x, cursor.y)));
                    if over_shelf && !inner.state.file_shelf.is_empty() {
                        let cols = layout.file_shelf_cols.max(1);
                        let visible_slots = cols * layout.file_shelf_visible_rows.max(1);
                        let max_off = inner.state.file_shelf.len().saturating_sub(visible_slots);
                        if delta < 0 {
                            inner.state.file_shelf_scroll = inner
                                .state
                                .file_shelf_scroll
                                .saturating_add(cols)
                                .min(max_off);
                        } else {
                            inner.state.file_shelf_scroll =
                                inner.state.file_shelf_scroll.saturating_sub(cols);
                        }
                    } else {
                        let total = inner.state.clipboard_history.len();
                        let max_off = total.saturating_sub(1);
                        if delta < 0 {
                            inner.state.clipboard_scroll =
                                inner.state.clipboard_scroll.saturating_add(1).min(max_off);
                        } else {
                            inner.state.clipboard_scroll =
                                inner.state.clipboard_scroll.saturating_sub(1);
                        }
                    }
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd_clip = render_now_or_fault(hwnd, inner);
                    }
                    handled_clip_scroll = true;
                }
            });
            if hide_hwnd_clip {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if handled_clip_scroll {
                return LRESULT(0);
            }

            // Vertical scroll inside the Notepad slide scrolls the text body instead of system volume.
            let mut handled_notepad_scroll = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if !inner.state.faulted
                    && inner.config.enabled
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Notepad
                {
                    let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let mut cursor = POINT {
                        x: screen_x,
                        y: screen_y,
                    };
                    if unsafe { ScreenToClient(hwnd, &mut cursor) }.as_bool() {
                        let pill = inner
                            .state
                            .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                        let layout = NotepadPaneLayout::compute(pill, inner.dpi_scale);
                        if layout.body_rect.contains_px(cursor.x, cursor.y) {
                            let max_s = inner.renderer.last_notepad_max_scroll_px().max(0.0);
                            if max_s > 0.5 {
                                let base = inner.renderer.last_notepad_scroll_px().clamp(0.0, max_s);
                                let step =
                                    -(delta as f32 / (WHEEL_DELTA as f32)) * 30.0 * inner.dpi_scale;
                                inner.state.notepad_scroll_y = (base + step).clamp(0.0, max_s);
                                inner.state.notepad_follow_caret = false;
                                request_notepad_repaint(hwnd, inner);
                            }
                            handled_notepad_scroll = true;
                        }
                    }
                }
            });
            if handled_notepad_scroll {
                return LRESULT(0);
            }

            // Vertical scroll inside the Translate slide scrolls the hovered input/output card.
            let mut handled_translate_scroll = false;
            let mut hide_hwnd_translate = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if !inner.state.faulted
                    && inner.config.enabled
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Translate
                {
                    let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let mut cursor = POINT {
                        x: screen_x,
                        y: screen_y,
                    };
                    if unsafe { ScreenToClient(hwnd, &mut cursor) }.as_bool() {
                        let pill = inner
                            .state
                            .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                        let layout = TranslatePaneLayout::compute(pill, inner.dpi_scale);
                        if let Some(side) = inner.state.translate.open_dropdown {
                            let (_, row_h, visible_rows) =
                                layout.dropdown_geometry(pill, side, inner.dpi_scale);
                            let total =
                                crate::notch::translate::TranslateState::dropdown_indices(side)
                                    .len();
                            let max_scroll_px =
                                (total.saturating_sub(visible_rows) as f32 * row_h).max(0.0);
                            let delta_px =
                                -(delta as f32 / (WHEEL_DELTA as f32)) * (row_h * 1.45);
                            inner
                                .state
                                .translate
                                .scroll_dropdown_px(delta_px, max_scroll_px);
                            sync_anim_timer(hwnd, inner);
                            handled_translate_scroll = true;
                        } else {
                            let step =
                                -(delta as f32 / (WHEEL_DELTA as f32)) * 26.0 * inner.dpi_scale;
                            if layout.input_card_rect.contains_px(cursor.x, cursor.y) {
                                let max_s =
                                    inner.renderer.last_translate_input_max_scroll_px().max(0.0);
                                inner.state.translate.input_scroll_px =
                                    (inner.state.translate.input_scroll_px + step).clamp(0.0, max_s);
                                handled_translate_scroll = true;
                            } else if layout.output_card_rect.contains_px(cursor.x, cursor.y) {
                                let max_s =
                                    inner.renderer.last_translate_output_max_scroll_px().max(0.0);
                                inner.state.translate.output_scroll_px =
                                    (inner.state.translate.output_scroll_px + step).clamp(0.0, max_s);
                                handled_translate_scroll = true;
                            }
                        }
                        if handled_translate_scroll && inner.timer_interval_ms.is_none() {
                            hide_hwnd_translate = render_now_or_fault(hwnd, inner);
                        }
                    }
                }
            });
            if hide_hwnd_translate {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if handled_translate_scroll {
                return LRESULT(0);
            }

            let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut pt = POINT {
                x: screen_x,
                y: screen_y,
            };
            if !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
                return LRESULT(0);
            }

            let should_adjust = with_window_inner(hwnd, |rc| {
                let Ok(inner) = rc.try_borrow() else {
                    return false;
                };
                if inner.state.faulted
                    || !inner.config.enabled
                    || inner.state.overview_active
                    || !matches!(
                        inner.state.mode,
                        NotchMode::Compact
                            | NotchMode::LyricsSingle
                            | NotchMode::MediaExpanded
                            | NotchMode::LyricsSplit
                    )
                {
                    return false;
                }
                let pill = inner
                    .state
                    .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                pill.contains_px(pt.x, pt.y)
            })
            .unwrap_or(false);

            if should_adjust {
                let steps = (delta.abs() / (WHEEL_DELTA as i32)).clamp(1, 4);
                let vk = if delta > 0 {
                    VK_VOLUME_UP
                } else {
                    VK_VOLUME_DOWN
                };
                for _ in 0..steps {
                    send_volume_key_tap(vk);
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut capture_mouse = false;
            let mut hide_hwnd = false;
            let mut url_to_open: Option<&'static str> = None;
            let mut launch_settings = false;
            let mut settings_uri_to_open: Option<&'static str> = None;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                // 0. Spotlight header buttons: `×` Close (Esc equivalent) & `‹` Back to Notch tab.
                if inner.state.mode == NotchMode::Spotlight {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    if crate::notch::state::spotlight_close_btn_rect(pill, inner.dpi_scale)
                        .contains_px(client_x, client_y)
                    {
                        exit_spotlight_mode(hwnd, inner, true);
                        return;
                    }
                    if inner.state.spotlight_opened_from_notch
                        && crate::notch::state::spotlight_back_btn_rect(pill, inner.dpi_scale)
                            .contains_px(client_x, client_y)
                    {
                        return_from_spotlight_to_notch(hwnd, inner);
                        return;
                    }
                }

                // 0a. Ask Gemini floating panel interactions (`‹` Back, `×` Close, Copy, Regenerate, Clear, Input caret).
                if inner.state.mode == NotchMode::AskGemini {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    let layout = AskGeminiLayout::compute(pill, &inner.state, inner.dpi_scale);
                    if layout.back_btn_rect.contains_px(client_x, client_y) {
                        return_from_ask_gemini_to_notch(hwnd, inner);
                        return;
                    }
                    let hit = inner
                        .renderer
                        .hit_test_chat_action(client_x, client_y)
                        .or_else(|| layout.hit_test_chrome(client_x, client_y));
                    if let Some(target) = hit {
                        match target {
                            ChatHit::Close => {
                                exit_ask_gemini_mode(hwnd, inner, true);
                                return;
                            }
                            ChatHit::CopyMessage(idx) => {
                                if let Some(msg) = inner.state.chat.messages.get(idx) {
                                    if copy_text_to_clipboard(&msg.raw_text) {
                                        inner.state.chat.copied_msg =
                                            Some((idx, Instant::now()));
                                    }
                                }
                            }
                            ChatHit::Regenerate(idx) => {
                                if let Some((req_id, turns)) =
                                    inner.state.chat.regenerate_from(idx)
                                {
                                    dispatch_chat_turns(inner, req_id, turns);
                                    inner.state.sync_ask_gemini_height();
                                    sync_inner_window_region(hwnd, inner);
                                    sync_anim_timer(hwnd, inner);
                                }
                            }
                            ChatHit::ClearChat => {
                                inner.state.chat.clear_conversation();
                                if let Some(ref req) = inner.chat_req {
                                    req.cancel_inflight(inner.state.chat.active_request_id);
                                }
                                inner.state.sync_ask_gemini_height();
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                            }
                            ChatHit::InputBox => {
                                let in_box = layout.input_text_rect;
                                let rel_x = (client_x as f32 - in_box.left).max(0.0);
                                let rel_y = (client_y as f32 - in_box.top).max(0.0);
                                let shift_down = (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16
                                    & 0x8000)
                                    != 0;
                                if let Some((pos_u16, trailing)) = inner.renderer.hit_test_chat_caret(
                                    &inner.state.chat.input_text,
                                    in_box.width(),
                                    rel_x,
                                    rel_y,
                                ) {
                                    let target_u16 =
                                        if trailing { pos_u16.saturating_add(1) } else { pos_u16 };
                                    inner
                                        .state
                                        .chat
                                        .set_cursor_from_utf16(target_u16, shift_down);
                                }
                                inner.focus_manager.enter_active_mode();
                            }
                        }
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                    return;
                }

                // 0b. Dynamic Island toast click:
                //     - Timer Done: stops alarm, resets finished state, and opens Notch on Timer tab.
                //     - WhatsApp toast: focuses/launches WhatsApp Desktop.
                //     - Battery toast: simply dismisses cleanly.
                if inner.state.mode == NotchMode::WhatsAppToast {
                    let (is_whatsapp, is_timer, aumid) = inner
                        .state
                        .dismiss_whatsapp_toast(inner.current_occlusion, &inner.config);
                    if is_timer {
                        stop_timer_done_alarm();
                        inner.state.set_slide(NotchSlide::Timer, &inner.config);
                        inner
                            .state
                            .set_mode(NotchMode::MediaExpanded, &inner.config);
                        stop_auto_collapse_timer(hwnd, inner);
                        if inner.opened_via_shortcut {
                            reset_shortcut_auto_close_timer(hwnd, inner);
                        }
                    }
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);
                    if is_timer && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                    if is_whatsapp {
                        focus_or_launch_whatsapp(aumid);
                    }
                    return;
                }

                // 0. Urgency Peek Banner interactions: checkbox, clickable `Google Tasks` link,
                //    or clicking anywhere else on the banner opens the Todo/Calendar slide.
                if inner.state.mode == NotchMode::UrgencyPeek {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    let layout = UrgencyPeekLayout::compute(pill, &inner.state, inner.dpi_scale);
                    if let Some(hit) = layout.hit_test(pill, client_x, client_y) {
                        stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                        match hit {
                            UrgencyPeekHit::CheckItem(key) => {
                                let _ = inner.state.check_agenda_item(&key, false, &inner.config);
                                inner.last_urgency_tick = Instant::now();
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                            }
                            UrgencyPeekHit::OpenGoogleTasks => {
                                url_to_open = Some(GOOGLE_TASKS_URL);
                            }
                            UrgencyPeekHit::OpenTasksTab => {
                                inner.state.set_slide(NotchSlide::Tasks, &inner.config);
                                inner.state.set_mode(NotchMode::MediaExpanded, &inner.config);
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                sync_lyrics_timer(hwnd, inner);
                            }
                        }
                    }
                    return;
                }

                // 1. Carousel navigation (`‹` Prev, `›` Next, pagination dots) and corner Search
                //    button take strict priority so clicking controls never collapses the notch.
                if matches!(
                    inner.state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    if inner
                        .state
                        .home_corner_btn_rect(pill, inner.dpi_scale)
                        .contains_px(client_x, client_y)
                    {
                        if inner.state.is_adding_task {
                            inner.focus_manager.exit_active_mode(true);
                        }
                        if inner.state.notepad_editing {
                            inner.state.notepad_editing = false;
                            inner.focus_manager.exit_active_mode(true);
                        }
                        if inner.state.translate.editing {
                            exit_translate_editing(hwnd, inner, true);
                        }
                        if inner.state.wifi_password_focused {
                            exit_wifi_password_focus(hwnd, inner, true);
                        }
                        if inner.state.timer_edit_segment.is_some() {
                            exit_timer_editing(hwnd, inner, true, true);
                        }
                        if inner.state.active_slide == NotchSlide::Home
                            && inner.state.home_subview != HomeSubView::Root
                        {
                            inner.state.set_home_subview(HomeSubView::Root);
                        } else {
                            inner.state.set_slide(NotchSlide::Home, &inner.config);
                        }
                        let _ = flush_pending_qc_snapshot(hwnd, inner);
                        trigger_home_qc_refresh(inner);
                        inner.state.home_corner_hovered = false;
                        stop_auto_collapse_timer(hwnd, inner);
                        if inner.opened_via_shortcut {
                            reset_shortcut_auto_close_timer(hwnd, inner);
                        }
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                        return;
                    }
                    if inner
                        .state
                        .settings_corner_btn_rect(pill, inner.dpi_scale)
                        .contains_px(client_x, client_y)
                    {
                        if inner.state.wifi_password_focused {
                            exit_wifi_password_focus(hwnd, inner, false);
                        }
                        launch_settings = true;
                        return;
                    }
                    if inner
                        .state
                        .spotlight_corner_btn_rect(pill, inner.dpi_scale)
                        .contains_px(client_x, client_y)
                    {
                        if inner.state.wifi_password_focused {
                            exit_wifi_password_focus(hwnd, inner, false);
                        }
                        inner.state.spotlight_corner_hovered = false;
                        inner.state.settings_corner_hovered = false;
                        inner.state.home_corner_hovered = false;
                        inner.state.gemini_corner_hovered = false;
                        enter_spotlight_mode(hwnd, inner);
                        return;
                    }
                    if inner
                        .state
                        .gemini_corner_btn_rect(pill, inner.dpi_scale)
                        .contains_px(client_x, client_y)
                    {
                        if inner.state.is_adding_task {
                            inner.focus_manager.exit_active_mode(false);
                        }
                        if inner.state.notepad_editing {
                            inner.state.notepad_editing = false;
                            inner.focus_manager.exit_active_mode(false);
                        }
                        if inner.state.translate.editing {
                            exit_translate_editing(hwnd, inner, false);
                        }
                        if inner.state.wifi_password_focused {
                            exit_wifi_password_focus(hwnd, inner, false);
                        }
                        if inner.state.timer_edit_segment.is_some() {
                            exit_timer_editing(hwnd, inner, true, false);
                        }
                        inner.state.spotlight_corner_hovered = false;
                        inner.state.settings_corner_hovered = false;
                        inner.state.home_corner_hovered = false;
                        inner.state.gemini_corner_hovered = false;
                        enter_ask_gemini_mode(hwnd, inner);
                        return;
                    }
                    if let Some(nav_hit) =
                        SlideNavLayout::compute(pill, inner.dpi_scale).hit_test(client_x, client_y)
                    {
                        if inner.state.is_adding_task {
                            inner.focus_manager.exit_active_mode(true);
                        }
                        if inner.state.notepad_editing {
                            inner.state.notepad_editing = false;
                            inner.focus_manager.exit_active_mode(true);
                        }
                        if inner.state.translate.editing {
                            exit_translate_editing(hwnd, inner, true);
                        }
                        if inner.state.wifi_password_focused {
                            exit_wifi_password_focus(hwnd, inner, true);
                        }
                        if inner.state.timer_edit_segment.is_some() {
                            exit_timer_editing(hwnd, inner, true, true);
                        }
                        let leaving_home_subview = inner.state.is_home_subview_open();
                        match nav_hit {
                            SlideNavHit::Prev => inner.state.prev_slide(&inner.config),
                            SlideNavHit::Next => inner.state.next_slide(&inner.config),
                            SlideNavHit::Dot(slide) => inner.state.set_slide(slide, &inner.config),
                        }
                        if leaving_home_subview {
                            inner.state.shrink_leave_grace_until =
                                Some(Instant::now() + crate::notch::state::SHRINK_LEAVE_GRACE_DURATION);
                        }
                        if inner.state.active_slide == NotchSlide::Home {
                            trigger_home_qc_refresh(inner);
                        }
                        if inner.state.active_slide == NotchSlide::Clipboard {
                            refresh_clipboard_history(inner);
                        }
                        stop_auto_collapse_timer(hwnd, inner);
                        if inner.opened_via_shortcut {
                            reset_shortcut_auto_close_timer(hwnd, inner);
                        }
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                        return;
                    }

                    // 1b. Home slide: Root Quick Control 2-column & Wi-Fi / Bluetooth sub-views.
                    if inner.state.mode == NotchMode::MediaExpanded
                        && inner.state.active_slide == NotchSlide::Home
                    {
                        let home_pill =
                            home_target_pill_rect(inner.width_px, inner.dpi_scale, &inner.state);
                        let hit = if inner.state.home_subview == HomeSubView::Root {
                            hit_home_root(inner, client_x, client_y)
                        } else {
                            HomeSubViewLayout::compute(home_pill, inner.dpi_scale).hit_test(
                                &inner.state,
                                client_x,
                                client_y,
                            )
                        };
                        if let Some(hit) = hit {
                            stop_auto_collapse_timer(hwnd, inner);
                            if inner.opened_via_shortcut {
                                reset_shortcut_auto_close_timer(hwnd, inner);
                            }
                            match hit {
                                HomeCardHit::AskQuestion => {
                                    inner.state.hovered_home_card = None;
                                    enter_ask_gemini_mode(hwnd, inner);
                                    return;
                                }
                                HomeCardHit::WifiToggle => {
                                    // Strictly toggle actual Wi-Fi radio state (never conflated with Ethernet).
                                    let next = !inner.state.qc.wifi_radio_on;
                                    inner.state.qc.wifi_radio_on = next;
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_wifi_enabled(next);
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::WifiChevron => {
                                    inner.state.set_home_subview(HomeSubView::Wifi);
                                    if let Some(ref req) = inner.qc_req {
                                        req.refresh_wifi(true);
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::BluetoothToggle => {
                                    let next = !inner.state.qc.bt_radio_on;
                                    inner.state.qc.bt_radio_on = next;
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_bluetooth_enabled(next);
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::BluetoothChevron => {
                                    inner.state.set_home_subview(HomeSubView::Bluetooth);
                                    if let Some(ref req) = inner.qc_req {
                                        req.refresh_bluetooth();
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::DndToggle => {
                                    let next = !inner.state.qc.dnd_enabled;
                                    inner.state.qc.dnd_enabled = next;
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_dnd(next);
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::PowerModeCycle => {
                                    let next = inner.state.qc.power_mode.next();
                                    inner.state.qc.power_mode = next;
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_power_mode(next);
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::BrightnessSlider => {
                                    let Some(pct) = home_root_slider_percent(
                                        inner,
                                        HomeSliderKind::Brightness,
                                        client_x,
                                    ) else {
                                        return;
                                    };
                                    inner.state.home_dragging_slider =
                                        Some(HomeSliderKind::Brightness);
                                    inner.state.qc.brightness_percent = pct;
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_brightness(pct);
                                    }
                                    capture_mouse = true;
                                }
                                HomeCardHit::VolumeMuteToggle => {
                                    let next = !inner.state.qc.volume_muted;
                                    inner.state.qc.volume_muted = next;
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_mute(next);
                                    }
                                }
                                HomeCardHit::VolumeSlider => {
                                    let Some(pct) = home_root_slider_percent(
                                        inner,
                                        HomeSliderKind::Volume,
                                        client_x,
                                    ) else {
                                        return;
                                    };
                                    inner.state.home_dragging_slider = Some(HomeSliderKind::Volume);
                                    inner.state.qc.volume_percent = pct;
                                    if pct > 0 {
                                        inner.state.qc.volume_muted = false;
                                    }
                                    if let Some(ref req) = inner.qc_req {
                                        req.set_volume(pct);
                                    }
                                    capture_mouse = true;
                                }
                                HomeCardHit::VolumeChevron => {
                                    inner.state.set_home_subview(HomeSubView::AudioOutput);
                                    if let Some(ref req) = inner.qc_req {
                                        req.refresh_audio_outputs();
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::Settings => {
                                    settings_uri_to_open = Some("ms-settings:");
                                }
                                HomeCardHit::SubViewBack => {
                                    return_home_subview_to_root(hwnd, inner);
                                }
                                HomeCardHit::SubViewToggle => {
                                    exit_wifi_password_focus(hwnd, inner, true);
                                    inner.state.wifi_context_menu = None;
                                    match inner.state.home_subview {
                                        HomeSubView::Wifi => {
                                            let next = !inner.state.qc.wifi_radio_on;
                                            inner.state.qc.wifi_radio_on = next;
                                            inner.state.wifi_expanded_ssid = None;
                                            inner.state.wifi_password_input.clear();
                                            if let Some(ref req) = inner.qc_req {
                                                req.set_wifi_enabled(next);
                                            }
                                            sync_anim_timer(hwnd, inner);
                                        }
                                        HomeSubView::Bluetooth => {
                                            let next = !inner.state.qc.bt_radio_on;
                                            inner.state.qc.bt_radio_on = next;
                                            if let Some(ref req) = inner.qc_req {
                                                req.set_bluetooth_enabled(next);
                                            }
                                            sync_anim_timer(hwnd, inner);
                                        }
                                        HomeSubView::AudioOutput => {
                                            let muted = !inner.state.qc.volume_muted;
                                            inner.state.qc.volume_muted = muted;
                                            if let Some(req) = &inner.qc_req {
                                                req.set_mute(muted);
                                            }
                                        }
                                        HomeSubView::Root => {}
                                    }
                                }
                                HomeCardHit::SubViewRefresh => {
                                    inner.state.wifi_context_menu = None;
                                    match inner.state.home_subview {
                                        HomeSubView::Wifi => {
                                            if let Some(ref req) = inner.qc_req {
                                                req.refresh_wifi(true);
                                            }
                                        }
                                        HomeSubView::Bluetooth => {
                                            if let Some(ref req) = inner.qc_req {
                                                req.refresh_bluetooth();
                                            }
                                        }
                                        HomeSubView::AudioOutput => {
                                            if let Some(ref req) = inner.qc_req {
                                                req.refresh_audio_outputs();
                                            }
                                        }
                                        HomeSubView::Root => {}
                                    }
                                }
                                HomeCardHit::SubViewFooterSettings => {
                                    exit_wifi_password_focus(hwnd, inner, false);
                                    inner.state.wifi_context_menu = None;
                                    settings_uri_to_open = match inner.state.home_subview {
                                        HomeSubView::Wifi => Some("ms-settings:network-wifi"),
                                        HomeSubView::Bluetooth => Some("ms-settings:bluetooth"),
                                        HomeSubView::AudioOutput => Some("ms-settings:sound"),
                                        HomeSubView::Root => None,
                                    };
                                }
                                HomeCardHit::WifiInfo(idx) => {
                                    exit_wifi_password_focus(hwnd, inner, true);
                                    if let Some(net) = inner.state.qc.wifi_networks.get(idx).cloned()
                                    {
                                        let already_open = inner
                                            .state
                                            .wifi_context_menu
                                            .as_ref()
                                            .is_some_and(|m| m.ssid == net.ssid);
                                        if already_open {
                                            inner.state.wifi_context_menu = None;
                                        } else {
                                            let sub_layout = HomeSubViewLayout::compute(
                                                home_pill,
                                                inner.dpi_scale,
                                            );
                                            let (rows, _) = sub_layout.compute_rows(&inner.state);
                                            let anchor_y = rows
                                                .get(idx)
                                                .map(|r| r.main_rect.center().1)
                                                .unwrap_or(client_y as f32);
                                            inner.state.wifi_context_menu =
                                                Some(WifiContextMenuState {
                                                    ssid: net.ssid,
                                                    profile_name: net.profile_name,
                                                    has_profile: net.has_profile,
                                                    connected: net.connected,
                                                    secured: net.secured,
                                                    is_wpa3: net.is_wpa3,
                                                    signal_quality: net.signal_quality,
                                                    anchor_y,
                                                });
                                        }
                                    }
                                }
                                HomeCardHit::WifiContextForget => {
                                    if let Some(menu) = inner.state.wifi_context_menu.take() {
                                        exit_wifi_password_focus(hwnd, inner, true);
                                        inner.state.wifi_expanded_ssid = None;
                                        inner.state.wifi_password_input.clear();
                                        let prof = (!menu.profile_name.is_empty())
                                            .then_some(menu.profile_name);
                                        if let Some(ref req) = inner.qc_req {
                                            req.forget_wifi(menu.ssid, prof);
                                        }
                                    }
                                }
                                HomeCardHit::WifiContextProperties => {
                                    inner.state.wifi_context_menu = None;
                                    exit_wifi_password_focus(hwnd, inner, false);
                                    settings_uri_to_open = Some("ms-settings:network-wifi");
                                }
                                HomeCardHit::WifiRow(idx) => {
                                    inner.state.wifi_context_menu = None;
                                    if let Some(net) = inner.state.qc.wifi_networks.get(idx).cloned()
                                    {
                                        if net.connected {
                                            // Already connected; user can click Disconnect or (i).
                                        } else if !net.secured || net.has_profile {
                                            exit_wifi_password_focus(hwnd, inner, true);
                                            inner.state.wifi_expanded_ssid = None;
                                            inner.state.wifi_password_input.clear();
                                            inner.state.qc.wifi_connecting_ssid =
                                                Some(net.ssid.clone());
                                            inner.state.qc.wifi_error = None;
                                            let prof = (!net.profile_name.is_empty())
                                                .then_some(net.profile_name);
                                            if let Some(ref req) = inner.qc_req {
                                                req.connect_wifi(net.ssid, prof, None, net.is_wpa3);
                                            }
                                        } else if inner
                                            .state
                                            .wifi_expanded_ssid
                                            .as_deref()
                                            .is_some_and(|s| s == net.ssid)
                                        {
                                            // Clicking an already-expanded row collapses it.
                                            exit_wifi_password_focus(hwnd, inner, true);
                                            inner.state.wifi_expanded_ssid = None;
                                            inner.state.wifi_password_input.clear();
                                            inner.state.wifi_password_revealed = false;
                                        } else {
                                            // Expand inline password prompt and acquire focus (holds hover-collapse).
                                            inner.state.wifi_expanded_ssid = Some(net.ssid);
                                            inner.state.wifi_password_input.clear();
                                            inner.state.wifi_password_revealed = false;
                                            inner.state.qc.wifi_error = None;
                                            enter_wifi_password_focus(hwnd, inner);
                                        }
                                    }
                                }
                                HomeCardHit::WifiDisconnect(_) => {
                                    inner.state.wifi_context_menu = None;
                                    exit_wifi_password_focus(hwnd, inner, true);
                                    if let Some(ref req) = inner.qc_req {
                                        req.disconnect_wifi();
                                    }
                                }
                                HomeCardHit::WifiPasswordInput => {
                                    inner.state.wifi_context_menu = None;
                                    enter_wifi_password_focus(hwnd, inner);
                                }
                                HomeCardHit::WifiPasswordReveal => {
                                    inner.state.wifi_password_revealed =
                                        !inner.state.wifi_password_revealed;
                                    if !inner.state.wifi_password_focused {
                                        enter_wifi_password_focus(hwnd, inner);
                                    }
                                }
                                HomeCardHit::WifiPasswordConnect => {
                                    submit_wifi_password_connect(hwnd, inner);
                                }
                                HomeCardHit::BluetoothRow(idx) => {
                                    if let Some(dev) = inner.state.qc.bt_devices.get(idx).cloned() {
                                        inner.state.qc.bt_busy_addr = Some(dev.address);
                                        if let Some(ref req) = inner.qc_req {
                                            req.toggle_bluetooth_device(
                                                dev.address,
                                                !dev.connected,
                                            );
                                        }
                                    }
                                }
                                HomeCardHit::AudioMixerToggle => {
                                    inner.state.toggle_home_mixer();
                                    sync_inner_window_region(hwnd, inner);
                                    sync_anim_timer(hwnd, inner);
                                }
                                HomeCardHit::AudioOutputRow(idx) => {
                                    if let Some(dev) = inner.state.qc.audio_devices.get(idx)
                                        && !dev.is_default
                                        && inner.state.qc.audio_busy_id.is_none()
                                        && let Some(req) = &inner.qc_req
                                    {
                                        inner.state.qc.audio_busy_id = Some(dev.id.clone());
                                        inner.state.qc.audio_switch_failed = false;
                                        req.set_audio_output(dev.id.clone());
                                    }
                                }
                                HomeCardHit::AudioAppMute(idx) => {
                                    if let Some(session) =
                                        inner.state.qc.audio_sessions.get_mut(idx)
                                        && let Some(req) = &inner.qc_req
                                    {
                                        session.muted = !session.muted;
                                        req.set_app_mute(session.key.clone(), session.muted);
                                    }
                                }
                                HomeCardHit::AudioAppVolume(idx) => {
                                    if let Some(session) = inner.state.qc.audio_sessions.get(idx)
                                        && inner.qc_req.is_some()
                                    {
                                        inner.state.home_audio_drag = Some(session.key.clone());
                                        update_home_app_volume(inner, client_x);
                                        capture_mouse = true;
                                    }
                                }
                            }
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                            return;
                        } else if inner.state.wifi_context_menu.is_some()
                            || inner.state.wifi_password_focused
                        {
                            // Clicking neutral background dismisses Wi-Fi context menu or releases password focus.
                            inner.state.wifi_context_menu = None;
                            exit_wifi_password_focus(hwnd, inner, true);
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                            return;
                        }
                    }

                    // 2. Slide 2 (`Tasks` + optional Calendar) interactive controls.
                    if inner.state.mode == NotchMode::MediaExpanded
                        && inner.state.active_slide == NotchSlide::Tasks
                    {
                        let layout = TasksPaneLayout::compute(pill, &inner.state, inner.dpi_scale);
                        if let Some(hit) = layout.hit_test(&inner.state, client_x, client_y) {
                            stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                            match hit {
                                TasksHit::ToggleAdd => {
                                    let next_adding = !inner.state.is_adding_task;
                                    inner.state.set_adding_task(next_adding, &inner.config);
                                    if next_adding {
                                        inner.focus_manager.enter_active_mode();
                                    } else {
                                        inner.focus_manager.exit_active_mode(true);
                                    }
                                    sync_anim_timer(hwnd, inner);
                                }
                                TasksHit::ToggleEdit => {
                                    inner.state.is_editing_tasks = !inner.state.is_editing_tasks;
                                }
                                TasksHit::ToggleCalendar => {
                                    inner.state.toggle_calendar(&inner.config);
                                    sync_anim_timer(hwnd, inner);
                                }
                                TasksHit::OpenGoogleCalendar => {
                                    url_to_open = Some(GOOGLE_CALENDAR_URL);
                                }
                                TasksHit::OpenGoogleTasks => {
                                    url_to_open = Some(GOOGLE_TASKS_URL);
                                }
                                TasksHit::SetCalendarView(view_mode) => {
                                    inner.state.calendar_view_mode = view_mode;
                                }
                                TasksHit::CheckAgendaItem(key) => {
                                    let _ =
                                        inner.state.check_agenda_item(&key, true, &inner.config);
                                    inner.last_urgency_tick = Instant::now();
                                }
                                TasksHit::DeleteLocalTask(id) => {
                                    if inner.state.tasks.remove_task(id) {
                                        inner.state.refresh_urgency_cache(&inner.config);
                                    }
                                }
                                TasksHit::SelectColor(idx) => {
                                    inner.state.new_task_color_index = idx;
                                }
                                TasksHit::ToggleNoDate => {
                                    inner.state.toggle_new_task_no_date();
                                }
                                TasksHit::DatePrev => inner.state.shift_new_task_date(-1),
                                TasksHit::DateNext => inner.state.shift_new_task_date(1),
                                TasksHit::ConfirmAdd => {
                                    inner.state.confirm_add_task(&inner.config);
                                    inner.focus_manager.exit_active_mode(true);
                                    sync_anim_timer(hwnd, inner);
                                }
                                TasksHit::CalendarPrevMonth => {
                                    let (ny, nm) = shift_month(
                                        inner.state.calendar_year,
                                        inner.state.calendar_month,
                                        -1,
                                    );
                                    inner.state.calendar_year = ny;
                                    inner.state.calendar_month = nm;
                                }
                                TasksHit::CalendarNextMonth => {
                                    let (ny, nm) = shift_month(
                                        inner.state.calendar_year,
                                        inner.state.calendar_month,
                                        1,
                                    );
                                    inner.state.calendar_year = ny;
                                    inner.state.calendar_month = nm;
                                }
                                TasksHit::SelectCalendarCell(y, m, day) => {
                                    inner.state.calendar_year = y;
                                    inner.state.calendar_month = m;
                                    inner.state.task_scroll_offset = 0;
                                    let iso = format_ymd(y, m, day);
                                    if inner.state.selected_date.as_deref() == Some(iso.as_str()) {
                                        inner.state.selected_date = None;
                                    } else {
                                        if inner.state.is_adding_task {
                                            inner.state.new_task_due_date = iso.clone();
                                        }
                                        inner.state.selected_date = Some(iso);
                                    }
                                }
                            }
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                        return;
                    }
                }

                // 2b. Utility slides (`Timer`, `Notepad`, `Clipboard`) interactive controls.
                if inner.state.mode == NotchMode::MediaExpanded {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    match inner.state.active_slide {
                        NotchSlide::Timer => {
                            if let Some(hit) =
                                TimerPaneLayout::compute(pill, inner.dpi_scale)
                                    .hit_test(client_x, client_y)
                            {
                                stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                                match hit {
                                    TimerHit::Segment(seg) => {
                                        stop_timer_done_alarm();
                                        let was_editing = inner.state.timer_edit_segment.is_some();
                                        if inner.state.timer_begin_edit(seg) && !was_editing {
                                            inner.focus_manager.enter_active_mode();
                                        }
                                    }
                                    TimerHit::Preset(secs) => {
                                        exit_timer_editing(hwnd, inner, false, true);
                                        stop_timer_done_alarm();
                                        inner.state.timer_set_preset(secs);
                                    }
                                    TimerHit::Adjust(delta) => {
                                        exit_timer_editing(hwnd, inner, true, true);
                                        stop_timer_done_alarm();
                                        let _ = inner.state.timer_adjust_secs(delta);
                                    }
                                    TimerHit::StartPause => {
                                        exit_timer_editing(hwnd, inner, true, true);
                                        stop_timer_done_alarm();
                                        inner.state.timer_toggle();
                                    }
                                    TimerHit::Reset => {
                                        exit_timer_editing(hwnd, inner, false, true);
                                        stop_timer_done_alarm();
                                        inner.state.timer_reset();
                                    }
                                }
                                sync_anim_timer(hwnd, inner);
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                                return;
                            }
                        }
                        NotchSlide::Notepad => {
                            let layout = NotepadPaneLayout::compute(pill, inner.dpi_scale);
                            if layout.body_rect.contains_px(client_x, client_y) {
                                stop_auto_collapse_timer(hwnd, inner);
                                if inner.opened_via_shortcut {
                                    reset_shortcut_auto_close_timer(hwnd, inner);
                                }
                                if !inner.state.notepad_editing {
                                    inner.state.notepad_editing = true;
                                    // Notepad typing needs real keyboard focus; FocusManager
                                    // temporarily clears `WS_EX_NOACTIVATE` and restores it on exit.
                                    inner.focus_manager.enter_active_mode();
                                }
                                if let Some(pos) = inner.renderer.hit_test_notepad_point(
                                    &inner.state,
                                    pill,
                                    inner.dpi_scale,
                                    client_x as f32,
                                    client_y as f32,
                                ) {
                                    inner.state.notes_cursor = pos;
                                    inner.state.notes_selection_anchor = Some(pos);
                                    inner.notepad_dragging_selection = true;
                                    capture_mouse = true;
                                }
                                request_notepad_repaint(hwnd, inner);
                                return;
                            }
                        }
                        NotchSlide::Clipboard => {
                            let layout =
                                ClipboardPaneLayout::compute(pill, &inner.state, inner.dpi_scale);
                            if layout.clear_rect.contains_px(client_x, client_y) {
                                stop_auto_collapse_timer(hwnd, inner);
                                if inner.opened_via_shortcut {
                                    reset_shortcut_auto_close_timer(hwnd, inner);
                                }
                                let was_populated = !inner.state.file_shelf.is_empty();
                                inner.state.clipboard_history.clear();
                                inner.state.clipboard_scroll = 0;
                                inner.state.clipboard_copied = None;
                                inner.state.clear_file_shelf();
                                inner.renderer.clear_clip_thumbs();
                                inner.file_shelf_drag_candidate = None;
                                if was_populated {
                                    inner.state.set_mode(NotchMode::MediaExpanded, &inner.config);
                                    sync_inner_window_region(hwnd, inner);
                                    sync_anim_timer(hwnd, inner);
                                }
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                                return;
                            }
                            if let Some(idx) = layout.hit_test_file_remove(client_x, client_y) {
                                stop_auto_collapse_timer(hwnd, inner);
                                if inner.opened_via_shortcut {
                                    reset_shortcut_auto_close_timer(hwnd, inner);
                                }
                                inner.file_shelf_drag_candidate = None;
                                inner.state.remove_file_shelf_item(idx);
                                inner.renderer.sync_clip_thumbnails(&inner.state.file_shelf);
                                if inner.state.file_shelf.is_empty() {
                                    inner.state.set_mode(NotchMode::MediaExpanded, &inner.config);
                                    sync_inner_window_region(hwnd, inner);
                                    sync_anim_timer(hwnd, inner);
                                }
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                                return;
                            }
                            if let Some(idx) = layout.hit_test_file_row(client_x, client_y) {
                                stop_auto_collapse_timer(hwnd, inner);
                                if inner.opened_via_shortcut {
                                    reset_shortcut_auto_close_timer(hwnd, inner);
                                }
                                // Defer copy until `WM_LBUTTONUP`; dragging past `SM_CXDRAG`/`SM_CYDRAG`
                                // triggers native OLE `DoDragDrop` instead.
                                inner.file_shelf_drag_candidate = Some((idx, client_x, client_y));
                                capture_mouse = true;
                                return;
                            }
                            if let Some(idx) = layout.hit_test_row(client_x, client_y) {
                                stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                                if let Some(text) = inner.state.clipboard_history.get(idx).cloned()
                                {
                                    if copy_text_to_clipboard(&text) {
                                        inner.state.clipboard_copied = Some((idx, Instant::now()));
                                    }
                                }
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                                return;
                            }
                        }
                        NotchSlide::Translate => {
                            let layout = TranslatePaneLayout::compute(pill, inner.dpi_scale);
                            stop_auto_collapse_timer(hwnd, inner);
                            if inner.opened_via_shortcut {
                                reset_shortcut_auto_close_timer(hwnd, inner);
                            }

                            // 1) If a language dropdown is open, prioritize clicks inside it first.
                            if let Some(side) = inner.state.translate.open_dropdown {
                                if let Some(lang_idx) = layout.hit_test_dropdown(
                                    pill,
                                    &inner.state.translate,
                                    inner.dpi_scale,
                                    client_x,
                                    client_y,
                                ) {
                                    match side {
                                        crate::notch::translate::TranslateDropdown::Source => {
                                            inner.state.translate.select_source_lang(lang_idx);
                                        }
                                        crate::notch::translate::TranslateDropdown::Target => {
                                            inner.state.translate.select_target_lang(lang_idx);
                                        }
                                    }
                                    trigger_translate_now(hwnd, inner);
                                    sync_anim_timer(hwnd, inner);
                                    if inner.timer_interval_ms.is_none() {
                                        hide_hwnd = render_now_or_fault(hwnd, inner);
                                    }
                                    return;
                                }
                                // Clicked outside dropdown: if clicking a label pill, toggle/switch;
                                // otherwise just close the dropdown cleanly.
                                let outside_hit = layout.hit_test(client_x, client_y);
                                if !matches!(
                                    outside_hit,
                                    Some(TranslateHit::SourceLabel | TranslateHit::TargetLabel)
                                ) {
                                    inner.state.translate.close_dropdown();
                                    sync_anim_timer(hwnd, inner);
                                    if inner.timer_interval_ms.is_none() {
                                        hide_hwnd = render_now_or_fault(hwnd, inner);
                                    }
                                    return;
                                }
                            }

                            match layout.hit_test(client_x, client_y) {
                                Some(TranslateHit::Close) => {
                                    inner.state.translate.close_dropdown();
                                    exit_translate_editing(hwnd, inner, true);
                                    inner.state.suppress_hover_expand_until_leave = true;
                                    inner
                                        .state
                                        .on_mouse_leave(&inner.config, inner.current_occlusion);
                                    sync_anim_timer(hwnd, inner);
                                    sync_lyrics_timer(hwnd, inner);
                                    return;
                                }
                                Some(TranslateHit::SourceLabel) => {
                                    let (_, row_h, vis) = layout.dropdown_geometry(
                                        pill,
                                        crate::notch::translate::TranslateDropdown::Source,
                                        inner.dpi_scale,
                                    );
                                    inner.state.translate.toggle_dropdown(
                                        crate::notch::translate::TranslateDropdown::Source,
                                        vis,
                                        row_h,
                                    );
                                    sync_anim_timer(hwnd, inner);
                                }
                                Some(TranslateHit::TargetLabel) => {
                                    let (_, row_h, vis) = layout.dropdown_geometry(
                                        pill,
                                        crate::notch::translate::TranslateDropdown::Target,
                                        inner.dpi_scale,
                                    );
                                    inner.state.translate.toggle_dropdown(
                                        crate::notch::translate::TranslateDropdown::Target,
                                        vis,
                                        row_h,
                                    );
                                    sync_anim_timer(hwnd, inner);
                                }
                                Some(TranslateHit::DropdownItem(_)) => {}
                                Some(TranslateHit::SourcePrev) => {
                                    inner.state.translate.close_dropdown();
                                    inner.state.translate.cycle_source_lang(-1);
                                    trigger_translate_now(hwnd, inner);
                                }
                                Some(TranslateHit::SourceNext) => {
                                    inner.state.translate.close_dropdown();
                                    inner.state.translate.cycle_source_lang(1);
                                    trigger_translate_now(hwnd, inner);
                                }
                                Some(TranslateHit::TargetPrev) => {
                                    inner.state.translate.close_dropdown();
                                    inner.state.translate.cycle_target_lang(-1);
                                    trigger_translate_now(hwnd, inner);
                                }
                                Some(TranslateHit::TargetNext) => {
                                    inner.state.translate.close_dropdown();
                                    inner.state.translate.cycle_target_lang(1);
                                    trigger_translate_now(hwnd, inner);
                                }
                                Some(TranslateHit::SwapLanguages) => {
                                    inner.state.translate.close_dropdown();
                                    inner.state.translate.swap_languages();
                                    trigger_translate_now(hwnd, inner);
                                }
                                Some(TranslateHit::CopyOutput) => {
                                    if !inner.state.translate.output_text.is_empty()
                                        && !matches!(
                                            inner.state.translate.status,
                                            TranslateStatus::Error(_)
                                        )
                                        && copy_text_to_clipboard(&inner.state.translate.output_text)
                                    {
                                        inner.state.translate.copied_at = Some(Instant::now());
                                    }
                                }
                                Some(TranslateHit::InputCard) => {
                                    let shift_down = (unsafe { GetKeyState(VK_SHIFT.0 as i32) }
                                        as u16
                                        & 0x8000)
                                        != 0;
                                    if !inner.state.translate.input_text.is_empty() {
                                        let rel_x =
                                            (client_x as f32 - layout.input_text_rect.left).max(0.0);
                                        let rel_y = (client_y as f32 - layout.input_text_rect.top
                                            + inner.state.translate.input_scroll_px)
                                            .max(0.0);
                                        if let Some((u16_pos, is_trailing)) =
                                            inner.renderer.hit_test_translate_caret(
                                                &inner.state.translate.input_text,
                                                layout.input_text_rect.width(),
                                                rel_x,
                                                rel_y,
                                            )
                                        {
                                            inner.state.translate.set_cursor_from_utf16_offset(
                                                u16_pos,
                                                is_trailing,
                                                shift_down,
                                            );
                                        }
                                    }
                                    if !inner.state.translate.editing {
                                        inner.state.translate.editing = true;
                                        inner.state.translate.caret_visible = true;
                                        start_translate_caret_timer(hwnd, inner);
                                        inner.focus_manager.enter_active_mode();
                                    }
                                }
                                None => {
                                    if inner.state.translate.editing {
                                        exit_translate_editing(hwnd, inner, true);
                                    }
                                }
                            }
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                            return;
                        }
                        NotchSlide::ScreenTime => {
                            if let Some(hit) = ScreenTimePaneLayout::compute(
                                pill,
                                &inner.state,
                                inner.dpi_scale,
                            )
                            .hit_test(client_x, client_y)
                            {
                                stop_auto_collapse_timer(hwnd, inner);
                                if inner.opened_via_shortcut {
                                    reset_shortcut_auto_close_timer(hwnd, inner);
                                }
                                match hit {
                                    ScreenTimeHit::ToggleSysMon => {
                                        inner.state.toggle_sysmon(&inner.config);
                                        sync_sysmon_polling(inner);
                                        sync_inner_window_region(hwnd, inner);
                                        sync_anim_timer(hwnd, inner);
                                        if inner.timer_interval_ms.is_none() {
                                            hide_hwnd = render_now_or_fault(hwnd, inner);
                                        }
                                    }
                                    ScreenTimeHit::RangeToday => {
                                        if inner.state.activity_range != ActivityRange::Today {
                                            inner.state.activity_range = ActivityRange::Today;
                                            if inner.timer_interval_ms.is_none() {
                                                hide_hwnd = render_now_or_fault(hwnd, inner);
                                            }
                                        }
                                    }
                                    ScreenTimeHit::RangeWeek => {
                                        if inner.state.activity_range != ActivityRange::Week {
                                            inner.state.activity_range = ActivityRange::Week;
                                            if inner.timer_interval_ms.is_none() {
                                                hide_hwnd = render_now_or_fault(hwnd, inner);
                                            }
                                        }
                                    }
                                }
                                return;
                            }
                        }
                        _ => {}
                    }
                }

                // 3. Slide 1 (`Media`): `^` minimize button collapses `LyricsSplit` to single-line
                //    pinned lyrics (`Compact` / `LyricsSingle`); `LyricsToggle` handles open/close.
                if inner.state.active_slide == NotchSlide::Media
                    && inner.state.lyrics_progress > 0.05
                    && matches!(
                        inner.state.mode,
                        NotchMode::MediaExpanded | NotchMode::LyricsSplit
                    )
                {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    let split = LyricsSplitLayout::compute_with_progress(
                        pill,
                        inner.dpi_scale,
                        inner.state.lyrics_progress,
                    );
                    if split.minimize_rect.contains_px(client_x, client_y) {
                        stop_auto_collapse_timer(hwnd, inner);
                        if inner.opened_via_shortcut {
                            reset_shortcut_auto_close_timer(hwnd, inner);
                        }
                        inner.state.toggle_lyrics_single(&inner.config);
                        let offset_ms = inner.config.effective_lyrics_offset_ms();
                        inner.state.sync_lyrics_line(Instant::now(), offset_ms);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                        return;
                    }
                }

                // 4. Slide 1 (`Media`) interactive seek bar drag.
                if inner.state.active_slide != NotchSlide::Media
                    || !inner.state.can_interactive_seek()
                {
                    return;
                }
                if let Some(layout) = inner.state.seek_layout(inner.width_px as f32, inner.dpi_scale)
                {
                    if layout.seek_hit_rect.contains_px(client_x, client_y) {
                        let ratio = layout.seek_ratio_for_x(client_x);
                        let target_ms =
                            ((inner.state.media.duration_ms as f64) * (ratio as f64)).round() as u64;
                        inner.state.is_seeking = true;
                        inner.state.seek_hover = true;
                        inner.state.seek_preview_ms = Some(target_ms);
                        stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                        capture_mouse = true;
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if capture_mouse {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if let Some(url) = url_to_open {
                open_url_in_default_browser(url);
            }
            if launch_settings {
                crate::win32::tray::launch_settings_app();
            }
            if let Some(uri) = settings_uri_to_open {
                crate::win32::system_status::open_windows_settings_uri(uri);
            }
            LRESULT(0)
        }

        WM_CAPTURECHANGED => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                inner.file_shelf_drag_candidate = None;
                if inner.notepad_dragging_selection {
                    inner.notepad_dragging_selection = false;
                    if inner.state.notes_selection_anchor == Some(inner.state.notes_cursor) {
                        inner.state.notes_selection_anchor = None;
                    }
                }
                let was_dragging_audio = inner.state.home_audio_drag.take().is_some();
                if was_dragging_audio || inner.state.home_dragging_slider.is_some() {
                    inner.state.home_dragging_slider = None;
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
                if inner.state.is_seeking {
                    inner.state.is_seeking = false;
                    inner.state.seek_preview_ms = None;
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut hide_hwnd = false;
            let mut exec_spotlight: Option<IndexEntry> = None;
            let mut release_capture = false;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                if let Some((idx, _, _)) = inner.file_shelf_drag_candidate.take() {
                    release_capture = true;
                    if let Some(item) = inner.state.file_shelf.get(idx) {
                        if !item.path.exists() {
                            inner.state.file_shelf_feedback =
                                Some(("File is missing".to_owned(), Instant::now()));
                        } else {
                            match copy_path_to_clipboard(hwnd, &item.path) {
                                Ok(()) => {
                                    inner.state.file_shelf_feedback =
                                        Some(("File copied".to_owned(), Instant::now()));
                                }
                                Err(message) => {
                                    inner.state.file_shelf_feedback =
                                        Some((message.to_owned(), Instant::now()));
                                }
                            }
                        }
                    }
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                    return;
                }
                if inner.notepad_dragging_selection {
                    inner.notepad_dragging_selection = false;
                    release_capture = true;
                    if inner.state.notes_selection_anchor == Some(inner.state.notes_cursor) {
                        inner.state.notes_selection_anchor = None;
                    }
                    request_notepad_repaint(hwnd, inner);
                    return;
                }
                if inner.state.home_audio_drag.is_some() {
                    update_home_app_volume(inner, client_x);
                    inner.state.home_audio_drag = None;
                    release_capture = true;
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                    return;
                }
                if let Some(slider_kind) = inner.state.home_dragging_slider.take() {
                    release_capture = true;
                    let Some(pct) = home_root_slider_percent(inner, slider_kind, client_x) else {
                        return;
                    };
                    match slider_kind {
                        HomeSliderKind::Brightness => {
                            inner.state.qc.brightness_percent = pct;
                            if let Some(ref req) = inner.qc_req {
                                req.set_brightness(pct);
                            }
                        }
                        HomeSliderKind::Volume => {
                            inner.state.qc.volume_percent = pct;
                            if pct > 0 {
                                inner.state.qc.volume_muted = false;
                            }
                            if let Some(ref req) = inner.qc_req {
                                req.set_volume(pct);
                            }
                        }
                    }
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                    return;
                }
                if inner.state.is_seeking {
                    release_capture = true;
                    let target_ms = inner
                        .state
                        .seek_layout(inner.width_px as f32, inner.dpi_scale)
                        .map(|layout| {
                            let ratio = layout.seek_ratio_for_x(client_x);
                            ((inner.state.media.duration_ms as f64) * (ratio as f64)).round() as u64
                        })
                        .or(inner.state.seek_preview_ms)
                        .unwrap_or(inner.state.media.position_ms);
                    inner.state.is_seeking = false;
                    inner.state.seek_preview_ms = None;
                    inner.state.media.position_ms = target_ms.min(inner.state.media.duration_ms);
                    inner.state.media.timeline_updated_at = Some(Instant::now());
                    if let Some(ref tx) = inner.cmd_tx {
                        let _ = tx.try_send(MediaCommand::SeekTo(target_ms));
                    }
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                    return;
                }

                if inner.state.mode == NotchMode::Spotlight {
                    if let Some(idx) = inner.state.hit_test_spotlight_row(
                        inner.width_px as f32,
                        inner.dpi_scale,
                        client_x,
                        client_y,
                    ) {
                        if let Some(item) = inner.state.spotlight_results.get(idx).cloned() {
                            exec_spotlight = Some(item.entry);
                            exit_spotlight_mode(hwnd, inner, false);
                        }
                    }
                    return;
                }

                // When `expand_on_hover == false`, left-clicking the compact/single-line pill opens it.
                if !inner.config.expand_on_hover
                    && matches!(inner.state.mode, NotchMode::Compact | NotchMode::LyricsSingle)
                {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    if pill.contains_px(client_x, client_y)
                        && inner.state.on_compact_click(&inner.config)
                    {
                        if inner.state.active_slide == NotchSlide::Home {
                            trigger_home_qc_refresh(inner);
                        }
                        stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                        return;
                    }
                }

                if inner.state.active_slide != NotchSlide::Media {
                    return;
                }

                if let Some(button) = inner.state.hit_test_media_button(
                    inner.width_px as f32,
                    inner.dpi_scale,
                    client_x,
                    client_y,
                ) {
                    match button {
                        MediaButton::Previous | MediaButton::PlayPause | MediaButton::Next => {
                            // Always forward transport commands to the SMTC worker even if a browser
                            // (e.g. Chrome/YouTube) reports stale `can_next`/`can_previous` flags.
                            let cmd = match button {
                                MediaButton::Previous => MediaCommand::Previous,
                                MediaButton::PlayPause => MediaCommand::PlayPause,
                                MediaButton::Next => MediaCommand::Next,
                                _ => return,
                            };
                            if let Some(ref tx) = inner.cmd_tx {
                                let _ = tx.try_send(cmd);
                            }
                        }
                        MediaButton::LyricsToggle => {
                            let was_enabled = inner.state.lyrics_enabled;
                            inner.state.toggle_lyrics(&inner.config);
                            if was_enabled {
                                let _ = unsafe {
                                    SetTimer(
                                        Some(hwnd),
                                        SHRINK_GRACE_TIMER_ID,
                                        SHRINK_GRACE_CHECK_MS,
                                        None,
                                    )
                                };
                            } else {
                                maybe_trigger_lyrics_fetch(inner);
                                let offset_ms = inner.config.effective_lyrics_offset_ms();
                                inner.state.sync_lyrics_line(Instant::now(), offset_ms);
                            }
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                        MediaButton::LyricsMinimizeSingle => {
                            // Handled immediately on `WM_LBUTTONDOWN` (`><` collapse to `MediaExpanded`).
                        }
                    }
                }
            });

            if release_capture {
                let _ = unsafe { ReleaseCapture() };
            }
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if let Some(entry) = exec_spotlight {
                let _ = execute_entry(&entry);
            }
            LRESULT(0)
        }

        WM_RBUTTONUP => {
            let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut menu_entry: Option<IndexEntry> = None;
            let mut hide_hwnd = false;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    return;
                }
                // Right-click on a Wi-Fi network row inside Home Wi-Fi sub-view opens Forget / Properties menu.
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Home
                    && inner.state.home_subview == HomeSubView::Wifi
                {
                    let home_pill =
                        home_target_pill_rect(inner.width_px, inner.dpi_scale, &inner.state);
                    let sub_layout = HomeSubViewLayout::compute(home_pill, inner.dpi_scale);
                    if let Some((idx, anchor_y)) =
                        sub_layout.hit_test_wifi_row_index(&inner.state, client_x, client_y)
                    {
                        if let Some(net) = inner.state.qc.wifi_networks.get(idx).cloned() {
                            exit_wifi_password_focus(hwnd, inner, true);
                            inner.state.wifi_context_menu = Some(WifiContextMenuState {
                                ssid: net.ssid,
                                profile_name: net.profile_name,
                                has_profile: net.has_profile,
                                connected: net.connected,
                                secured: net.secured,
                                is_wpa3: net.is_wpa3,
                                signal_quality: net.signal_quality,
                                anchor_y,
                            });
                            stop_auto_collapse_timer(hwnd, inner);
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                    } else if inner.state.wifi_context_menu.is_some() {
                        inner.state.wifi_context_menu = None;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                    return;
                }
                if inner.state.mode != NotchMode::Spotlight {
                    return;
                }
                if let Some(idx) = inner.state.hit_test_spotlight_row(
                    inner.width_px as f32,
                    inner.dpi_scale,
                    client_x,
                    client_y,
                ) {
                    if let Some(item) = inner.state.spotlight_results.get(idx).cloned() {
                        inner.state.spotlight_selected_index = idx;
                        inner.state.spotlight_context_menu_open = true;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                        menu_entry = Some(item.entry);
                    }
                }
            });

            if let Some(entry) = menu_entry {
                let mut pt = POINT {
                    x: client_x,
                    y: client_y,
                };
                let _ = unsafe { ClientToScreen(hwnd, &mut pt) };
                let outcome = show_item_context_menu(hwnd, &entry, pt.x, pt.y);

                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    inner.state.spotlight_context_menu_open = false;
                    match outcome {
                        ContextMenuOutcome::Executed => {
                            exit_spotlight_mode(hwnd, inner, false);
                        }
                        ContextMenuOutcome::Dismissed => {
                            if inner.state.mode == NotchMode::Spotlight {
                                unsafe {
                                    let _ = SetFocus(Some(hwnd));
                                }
                                if inner.timer_interval_ms.is_none() {
                                    hide_hwnd = render_now_or_fault(hwnd, inner);
                                }
                            }
                        }
                    }
                });
            }

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_ALT_TAB_SYNC => {
            let mut keep_visible_topmost = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled || inner.state.overview_active {
                    return;
                }

                // If the notch was expanded (`MediaExpanded`, `LyricsSplit`, `Spotlight`, or `Tasks`),
                // collapse smoothly back to `Compact` (or `PeekBar` if maximized) without hiding
                // the notch and without stealing keyboard focus (`restore_previous = false`).
                if matches!(
                    inner.state.mode,
                    NotchMode::MediaExpanded
                        | NotchMode::LyricsSplit
                        | NotchMode::Spotlight
                        | NotchMode::AskGemini
                ) {
                    stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                    stop_spotlight_caret_timer(hwnd, inner);
                    stop_translate_caret_timer(hwnd, inner);
                    stop_chat_caret_timer(hwnd, inner);
                    inner.state.clear_spotlight();
                    inner.state.is_adding_task = false;
                    inner.state.new_task_title.clear();
                    if inner.focus_manager.is_active() {
                        inner.focus_manager.exit_active_mode(false);
                    }
                    if let Some(behavior) = inner
                        .state
                        .effective_hidden_behavior(inner.current_occlusion, &inner.config)
                    {
                        inner
                            .state
                            .set_hidden_with_behavior(behavior, &inner.config);
                    } else if inner.state.is_maximized_topbar {
                        inner
                            .state
                            .set_hidden_with_behavior(HiddenBehavior::PeekBar, &inner.config);
                    } else {
                        let resting = inner.state.resting_mode();
                        inner.state.set_mode(resting, &inner.config);
                    }
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);
                }

                if inner.state.mode != NotchMode::Hidden
                    || inner.state.hidden_behavior == HiddenBehavior::PeekBar
                {
                    keep_visible_topmost = true;
                }
            });

            if keep_visible_topmost {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_OVERVIEW_SYNC => {
            let mut action = OverviewTransitionAction::None;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                let overlay_hwnd = HWND(lparam.0 as *mut c_void);
                if wparam.0 != 0 {
                    if overlay_covers_monitor(overlay_hwnd, inner.target_monitor) {
                        OVERVIEW_ACTIVE_OVERLAY_HWND.store(lparam.0, Ordering::Relaxed);
                        inner.auto_overview_hwnd = Some(overlay_hwnd);
                        if !inner.state.overview_active {
                            action = apply_overview_active(hwnd, inner, true);
                        } else if inner.state.is_animating() {
                            action = OverviewTransitionAction::ShowAndRaiseTopmost;
                        }
                    }
                } else {
                    let _ = OVERVIEW_ACTIVE_OVERLAY_HWND.compare_exchange(
                        lparam.0,
                        0,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    );
                    if inner.auto_overview_hwnd == Some(overlay_hwnd) {
                        inner.auto_overview_hwnd = None;
                    }
                    if inner.state.overview_active {
                        action = apply_overview_active(hwnd, inner, false);
                    }
                }
            });
            execute_overview_window_action(hwnd, action);
            LRESULT(0)
        }

        WM_APP_NOTCH_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut drained: Vec<NotchEvent> = Vec::new();
                if let Some(ref rx) = inner.event_rx {
                    while let Ok(ev) = rx.try_recv() {
                        drained.push(ev);
                    }
                }

                if drained.is_empty() || inner.state.faulted {
                    return;
                }

                for ev in drained {
                    match ev {
                        NotchEvent::MediaUpdated(snapshot) => {
                            inner.state.apply_media_snapshot(snapshot);
                        }
                    }
                }

                if inner.state.lyrics_enabled {
                    maybe_trigger_lyrics_fetch(inner);
                }

                // Keep resting mode (`Compact` vs `LyricsSingle`) synced with session & lyrics
                // availability without clearing `lyrics_pinned_single`.
                if matches!(inner.state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                    let desired = inner.state.resting_mode();
                    if desired != inner.state.mode {
                        inner.state.set_mode(desired, &inner.config);
                        sync_inner_window_region(hwnd, inner);
                    } else if inner.state.mode == NotchMode::Compact {
                        // Smoothly widen/narrow `Compact` between 164px (idle) and 228px (media + battery).
                        inner.state.sync_compact_width(&inner.config);
                    }
                }

                let offset_ms = inner.config.effective_lyrics_offset_ms();
                inner.state.sync_lyrics_line(Instant::now(), offset_ms);

                if inner.config.enabled {
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);
                    if !should_hide_hwnd_after_settle(inner) {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_LYRICS_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut drained: Vec<LyricsUpdate> = Vec::new();
                if let Some(ref rx) = inner.lyrics_rx {
                    while let Ok(upd) = rx.try_recv() {
                        drained.push(upd);
                    }
                }

                if drained.is_empty() || inner.state.faulted {
                    return;
                }

                let now = Instant::now();
                let offset_ms = inner.config.effective_lyrics_offset_ms();
                let mut changed = false;
                for upd in drained {
                    if inner.state.apply_lyrics_update(upd, now, offset_ms) {
                        changed = true;
                    }
                }

                if changed && inner.config.enabled {
                    // Smoothly collapse to idle `Compact` if lyrics resolved as NotFound/empty,
                    // or smoothly widen back to `LyricsSingle` when valid lyrics arrive.
                    if matches!(inner.state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                        let desired = inner.state.resting_mode();
                        if desired != inner.state.mode {
                            inner.state.set_mode(desired, &inner.config);
                            sync_inner_window_region(hwnd, inner);
                        }
                    }
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);
                    if !should_hide_hwnd_after_settle(inner) && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_TRANSLATE_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut drained: Vec<TranslateUpdate> = Vec::new();
                if let Some(ref rx) = inner.translate_rx {
                    while let Ok(upd) = rx.try_recv() {
                        drained.push(upd);
                    }
                }

                if drained.is_empty() || inner.state.faulted {
                    return;
                }

                let mut changed = false;
                for upd in drained {
                    if inner.state.translate.apply_update(upd) {
                        changed = true;
                    }
                }

                if changed && inner.config.enabled {
                    sync_anim_timer(hwnd, inner);
                    if !should_hide_hwnd_after_settle(inner) && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_CHAT_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut drained: Vec<ChatUpdate> = Vec::new();
                if let Some(ref rx) = inner.chat_rx {
                    while let Ok(upd) = rx.try_recv() {
                        drained.push(upd);
                    }
                }

                if drained.is_empty() || inner.state.faulted {
                    return;
                }

                let mut changed = false;
                let ts = format_chat_timestamp_ampm();
                for upd in drained {
                    if inner.state.chat.apply_update(upd, ts.clone()) {
                        changed = true;
                    }
                }

                if changed && inner.config.enabled {
                    inner.state.sync_ask_gemini_height();
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                    if !should_hide_hwnd_after_settle(inner) && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_ICS_EVENT => {
            let mut show_hwnd = false;
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut latest: Option<IcsUpdate> = None;
                if let Some(ref rx) = inner.ics_rx {
                    while let Ok(upd) = rx.try_recv() {
                        latest = Some(upd);
                    }
                }
                let Some(upd) = latest else {
                    return;
                };
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                inner.state.apply_ics_update(upd, &inner.config);
                if !inner.startup_peek_evaluated {
                    inner.startup_peek_evaluated = true;
                    let _ = unsafe { KillTimer(Some(hwnd), STARTUP_PEEK_TIMER_ID) };
                    inner.last_urgency_tick = Instant::now();
                    if inner
                        .state
                        .try_trigger_startup_or_wake_peek(Instant::now(), &inner.config)
                    {
                        show_hwnd = true;
                    }
                }

                sync_inner_window_region(hwnd, inner);
                sync_anim_timer(hwnd, inner);
                if !should_hide_hwnd_after_settle(inner) && inner.timer_interval_ms.is_none() {
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            } else if show_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_NOTIF_EVENT => {
            let mut show_hwnd = false;
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut latest: Option<WhatsAppNotification> = None;
                if let Some(ref rx) = inner.notif_rx {
                    while let Ok(item) = rx.try_recv() {
                        latest = Some(item);
                    }
                }
                let Some(notif) = latest else {
                    return;
                };
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                if inner.state.show_whatsapp_toast(notif, &inner.config) {
                    inner.last_urgency_tick = Instant::now();
                    show_hwnd = true;
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                    if !should_hide_hwnd_after_settle(inner) && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            } else if show_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    )
                };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_SYSMON_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut latest: Option<SysMonSnapshot> = None;
                if let Some(ref rx) = inner.sysmon_rx {
                    while let Ok(snap) = rx.try_recv() {
                        latest = Some(snap);
                    }
                }
                let Some(snap) = latest else {
                    return;
                };
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                inner.state.sysmon = snap;
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::ScreenTime
                    && inner.state.sysmon_progress > 0.01
                    && inner.timer_interval_ms.is_none()
                {
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_QC_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let latest = inner.qc_rx.as_ref().and_then(QuickControlReceiver::take_latest);
                let Some(snap) = latest else {
                    return;
                };
                hide_hwnd = apply_or_defer_qc_snapshot(hwnd, inner, snap);
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_CLIP_THUMB_READY => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    return;
                }
                if inner.renderer.drain_clip_thumbnails()
                    && inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::Clipboard
                    && inner.timer_interval_ms.is_none()
                {
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                }
            });
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_LYCODUCK_READY => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    return;
                }
                inner.renderer.ensure_lycoduck_asset(
                    inner.state.active_lycoduck_mode(),
                    inner.config.home_animation_enabled,
                );
                if inner.state.is_home_visible() {
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                }
            });
            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_ACTIVITY_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut latest: Option<ActivitySnapshot> = None;
                if let Some(ref rx) = inner.activity_rx {
                    while let Ok(snap) = rx.try_recv() {
                        latest = Some(snap);
                    }
                }
                let Some(snap) = latest else {
                    return;
                };
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                inner.state.activity = snap;
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner.state.active_slide == NotchSlide::ScreenTime
                    && inner.timer_interval_ms.is_none()
                {
                    hide_hwnd = render_now_or_fault(hwnd, inner);
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == multimon::MONITOR_FOLLOW_TIMER_ID {
                multimon::handle_follow_tick(hwnd);
                return LRESULT(0);
            }
            if wparam.0 == multimon::DISPLAY_SETTLE_TIMER_ID {
                multimon::handle_display_settle(hwnd);
                return LRESULT(0);
            }

            if wparam.0 == FILE_SHELF_DRAG_POLL_TIMER_ID {
                let drag_active = is_shell_file_drag_in_progress();
                let mut should_end = false;
                let mut stop_poll = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(inner) = rc.try_borrow() else {
                        return;
                    };
                    if !inner.state.drag_hover_active {
                        stop_poll = true;
                        return;
                    }
                    if !drag_active {
                        stop_poll = true;
                        should_end = true;
                        return;
                    }
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok()
                        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                    {
                        let margin = 24.0 * inner.dpi_scale;
                        let px = pt.x as f32;
                        let py = pt.y as f32;
                        let inside_with_margin = hit_rect_for_state(
                            &inner.state,
                            inner.width_px as f32,
                            inner.dpi_scale,
                        )
                        .map(|r| {
                            px >= r.left - margin
                                && px <= r.right + margin
                                && py >= r.top - margin
                                && py <= r.bottom + margin
                        })
                        .unwrap_or(false);
                        if !inside_with_margin {
                            stop_poll = true;
                            should_end = true;
                        }
                    } else {
                        stop_poll = true;
                        should_end = true;
                    }
                });
                if stop_poll {
                    let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_POLL_TIMER_ID) };
                }
                if should_end {
                    end_file_drag_hover(hwnd, 275);
                }
                return LRESULT(0);
            }

            if wparam.0 == FILE_SHELF_DRAG_CLOSE_TIMER_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    if let Ok(mut inner) = rc.try_borrow_mut() {
                        restore_file_drag_ui(hwnd, &mut inner);
                    } else {
                        let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == FULLSCREEN_DEBOUNCE_TIMER_ID {
                // One-shot debounce: kill immediately so idle CPU stays 0%.
                let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };

                let mut show_hwnd = false;
                let mut reassert_topmost = false;
                let mut overview_restore_action = OverviewTransitionAction::None;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        return;
                    }

                    if inner.state.overview_active {
                        // If an auto-detected Overview overlay is no longer visible, restore cleanly.
                        if let Some(ov_hwnd) = inner.auto_overview_hwnd {
                            if !overlay_covers_monitor(ov_hwnd, inner.target_monitor) {
                                inner.auto_overview_hwnd = None;
                                OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);
                                overview_restore_action = apply_overview_active(hwnd, inner, false);
                            }
                        }
                        return;
                    }

                    // In click-to-expand mode (`expand_on_hover == false`), clicking another
                    // foreground window collapses an open expanded tray immediately.
                    if !inner.config.expand_on_hover
                        && !inner.state.is_home_subview_open()
                        && !inner.state.translate.editing
                        && !inner.state.notepad_editing
                        && !inner.state.is_timer_editing()
                        && !inner.state.is_adding_task
                        && matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        let mut pt = POINT::default();
                        let cursor_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                            && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                            && inner
                                .state
                                .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                                .contains_px(pt.x, pt.y);
                        if !cursor_inside {
                            stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                            inner
                                .state
                                .on_mouse_leave(&inner.config, inner.current_occlusion);
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                        }
                    }

                    // Preserve previous peek/occlusion state when a transient Windows shell flyout
                    // (Quick Control, Notification Center, Hidden Icons, Start Menu, Taskbar) is
                    // foreground so opening `Win+A` / `Win+N` / `^` never forces peek mode.
                    if is_foreground_transient_shell_flyout() {
                        return;
                    }

                    let prev_occlusion = inner.current_occlusion;
                    let occlusion = detect_window_occlusion(
                        inner.target_monitor,
                        inner.config.compact_width,
                        inner.config.compact_height,
                        inner.dpi_scale,
                        prev_occlusion == WindowOcclusion::Maximized,
                    );

                    // Drag guard: defer `None <-> Maximized` flicker while the user is actively
                    // dragging/resizing a window; allow true `Fullscreen` transitions immediately.
                    if is_window_dragging()
                        && occlusion != WindowOcclusion::Fullscreen
                        && prev_occlusion != WindowOcclusion::Fullscreen
                    {
                        return;
                    }

                    // Do not let background occlusion debounces interrupt an active Spotlight,
                    // Ask Gemini, Home sub-view (or tab transition out of it), or keyboard-focused editor.
                    if inner.state.mode == NotchMode::Spotlight
                        || inner.state.mode == NotchMode::AskGemini
                        || inner.state.is_home_subview_open()
                        || inner.state.is_home_subview_leaving_tab()
                        || inner.state.translate.editing
                        || inner.state.notepad_editing
                        || inner.state.is_timer_editing()
                        || inner.state.is_adding_task
                    {
                        return;
                    }

                    inner.current_occlusion = occlusion;

                    let prev_maximized_topbar = inner.state.is_maximized_topbar;
                    let next_hidden =
                        inner.state.effective_hidden_behavior(occlusion, &inner.config);
                    inner.state.is_maximized_topbar = inner
                        .state
                        .should_force_non_floating_on_maximized(occlusion, next_hidden);
                    let topbar_changed = prev_maximized_topbar != inner.state.is_maximized_topbar;

                    // When a background maximized window regains focus (e.g. after releasing
                    // Home sub-view activation while switching tabs), do NOT collapse an
                    // actively hovered/open expanded Notch to PeekBar; only true Fullscreen
                    // forces immediate hiding.
                    if occlusion == WindowOcclusion::Maximized
                        && matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        let mut pt = POINT::default();
                        let cursor_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                            && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                            && inner
                                .state
                                .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                                .contains_px(pt.x, pt.y);
                        if cursor_inside || inner.opened_via_shortcut {
                            if topbar_changed {
                                let target_offset = inner.state.effective_floating_offset_y_dip();
                                inner.state.offset_y.set_target(target_offset);
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                            }
                            return;
                        }
                    }

                    match next_hidden {
                        Some(behavior) => {
                            let already_matching = inner.state.mode == NotchMode::Hidden
                                && inner.state.hidden_behavior == behavior;
                            if !already_matching || prev_occlusion != occlusion {
                                inner.tracking_mouse = false;
                                inner.state.hovered_button = None;
                                stop_peek_reveal_timer(hwnd, inner);
                                if inner.focus_manager.is_active() {
                                    inner.focus_manager.exit_active_mode(false);
                                }
                                inner.state.set_hidden_with_behavior(behavior, &inner.config);
                                if behavior != HiddenBehavior::CompletelyHidden
                                    || inner.state.is_animating()
                                {
                                    show_hwnd = true;
                                }
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                sync_lyrics_timer(hwnd, inner);
                            }
                        }
                        None => {
                            stop_peek_reveal_timer(hwnd, inner);
                            reassert_topmost = true;
                            if inner.state.mode == NotchMode::Hidden {
                                show_hwnd = true;
                                let next = inner.state.resting_mode();
                                inner.state.set_mode(next, &inner.config);
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                sync_lyrics_timer(hwnd, inner);
                            } else if topbar_changed || prev_occlusion != occlusion {
                                // Smoothly transition `floating <-> non-floating` offset when the
                                // background window toggles between normal and maximized.
                                let target_offset = inner.state.effective_floating_offset_y_dip();
                                inner.state.offset_y.set_target(target_offset);
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                            }
                        }
                    }
                    if next_hidden.is_some_and(|b| b != HiddenBehavior::CompletelyHidden) {
                        reassert_topmost = true;
                    }
                });

                execute_overview_window_action(hwnd, overview_restore_action);
                if show_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                }
                if show_hwnd || reassert_topmost {
                    ensure_notch_topmost(hwnd);
                }
                return LRESULT(0);
            }

            if wparam.0 == PEEK_REVEAL_TIMER_ID {
                let mut revealed = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    stop_peek_reveal_timer(hwnd, inner);

                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                        || inner.state.mode != NotchMode::Hidden
                        || inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
                    {
                        return;
                    }

                    // Verify the cursor is still resting inside the peek zone after 250ms.
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_err()
                        || !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                    {
                        return;
                    }

                    if let Some(peek_rect) =
                        hit_rect_for_state(&inner.state, inner.width_px as f32, inner.dpi_scale)
                    {
                        if peek_rect.contains_px(pt.x, pt.y) {
                            revealed = true;
                            let next = inner.state.hover_expand_mode();
                            inner.state.set_mode(next, &inner.config);
                            sync_inner_window_region(hwnd, inner);
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                        }
                    }
                });
                if revealed {
                    ensure_notch_topmost(hwnd);
                }
                return LRESULT(0);
            }

            if wparam.0 == STARTUP_PEEK_TIMER_ID {
                let _ = unsafe { KillTimer(Some(hwnd), STARTUP_PEEK_TIMER_ID) };
                let mut show_hwnd = false;
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.startup_peek_evaluated || inner.state.faulted || !inner.config.enabled
                    {
                        return;
                    }
                    inner.startup_peek_evaluated = true;
                    inner.last_urgency_tick = Instant::now();
                    if inner
                        .state
                        .try_trigger_startup_or_wake_peek(Instant::now(), &inner.config)
                    {
                        show_hwnd = true;
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                } else if show_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == CLOCK_TIMER_ID {
                let mut show_hwnd = false;
                let mut hide_hwnd = false;
                let mut keep_topmost = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
                        return;
                    }
                    if !should_hide_hwnd_after_settle(inner) && !inner.state.overview_active {
                        keep_topmost = true;
                    }

                    let now = Instant::now();
                    let mut changed = inner.state.update_clock_text(format_local_clock_hhmm());
                    if changed {
                        // Refresh WIB H-x urgency badges on minute/day rollover.
                        inner.state.refresh_urgency_cache(&inner.config);
                    }

                    // Daily WIB 12:00 / 18:00 scheduled Urgency Peek trigger (with anti-backlog & 10m cooldown).
                    if inner.startup_peek_evaluated
                        && inner.state.try_trigger_scheduled_slot_peek(now, &inner.config)
                    {
                        show_hwnd = true;
                        changed = true;
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                    }

                    // Advance UrgencyPeek & `"Done · Update di Google Tasks"` timers, pausing when hovered.
                    let dt_ms = now
                        .saturating_duration_since(inner.last_urgency_tick)
                        .as_millis()
                        .min(2_000) as u64;
                    inner.last_urgency_tick = now;
                    if inner.state.mode == NotchMode::UrgencyPeek
                        || inner.state.google_tasks_notice_remaining_ms > 0
                    {
                        let mut pt = POINT::default();
                        let cursor_client = unsafe { GetCursorPos(&mut pt) }.is_ok()
                            && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool();
                        let hover_paused = if cursor_client {
                            let pill = inner
                                .state
                                .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                            if inner.state.mode == NotchMode::UrgencyPeek {
                                inner
                                    .state
                                    .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                                    .contains_px(pt.x, pt.y)
                            } else if inner.state.mode == NotchMode::MediaExpanded
                                && inner.state.active_slide == NotchSlide::Tasks
                            {
                                TasksPaneLayout::compute(pill, &inner.state, inner.dpi_scale)
                                    .notice_bar_rect
                                    .is_some_and(|r| r.contains_px(pt.x, pt.y))
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if inner.state.tick_urgency_timers(
                            dt_ms,
                            hover_paused,
                            inner.current_occlusion,
                            &inner.config,
                        ) {
                            changed = true;
                            sync_inner_window_region(hwnd, inner);
                            sync_anim_timer(hwnd, inner);
                        }
                    }

                    if inner.state.mode == NotchMode::WhatsAppToast {
                        let mut pt = POINT::default();
                        let hover_paused = unsafe { GetCursorPos(&mut pt) }.is_ok()
                            && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                            && inner
                                .state
                                .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                                .contains_px(pt.x, pt.y);
                        if inner.state.tick_whatsapp_toast_timer(
                            dt_ms,
                            hover_paused,
                            inner.current_occlusion,
                            &inner.config,
                        ) {
                            changed = true;
                            sync_inner_window_region(hwnd, inner);
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                        }
                    }

                    if inner.state.is_home_visible()
                        && inner.state.home_subview == HomeSubView::AudioOutput
                        && inner.state.home_audio_drag.is_none()
                        && let Some(req) = &inner.qc_req
                    {
                        req.refresh_audio_outputs();
                    }

                    // 1 Hz utility upkeep: keep the countdown accurate even while the Timer
                    // page is not visible, and poll clipboard text only while its page is open.
                    if inner.state.timer_tick(now) {
                        inner.state.sync_compact_width(&inner.config);
                        changed = true;
                        sync_anim_timer(hwnd, inner);
                        sync_inner_window_region(hwnd, inner);
                    }
                    if inner.state.mode == NotchMode::Compact
                        && inner.state.has_active_idle_timer()
                        && !inner.state.timer_running
                    {
                        inner.state.idle_timer_blink_phase = !inner.state.idle_timer_blink_phase;
                        changed = true;
                    }
                    if inner.state.take_timer_alarm() {
                        play_timer_done_alarm(&inner.config);
                        if inner
                            .state
                            .show_timer_toast(inner.state.timer_total_secs, &inner.config)
                        {
                            inner.last_urgency_tick = now;
                            show_hwnd = true;
                            sync_inner_window_region(hwnd, inner);
                        } else {
                            inner.state.sync_compact_width(&inner.config);
                        }
                        sync_anim_timer(hwnd, inner);
                        changed = true;
                    }
                    if inner.state.mode == NotchMode::MediaExpanded
                        && inner.state.active_slide == NotchSlide::Clipboard
                        && refresh_clipboard_history(inner)
                    {
                        changed = true;
                    }
                    if let Some((_, at)) = inner.state.clipboard_copied {
                        if now.duration_since(at).as_millis() >= 1200 {
                            inner.state.clipboard_copied = None;
                            changed = true;
                        }
                    }
                    if let Some(at) = inner.state.translate.copied_at {
                        if now.saturating_duration_since(at).as_millis() >= 1500 {
                            inner.state.translate.copied_at = None;
                            changed = true;
                        }
                    }
                    if let Some((_, at)) = inner.state.chat.copied_msg {
                        if now.saturating_duration_since(at).as_millis() >= 1200 {
                            inner.state.chat.copied_msg = None;
                            changed = true;
                        }
                    }
                    if changed
                        && inner.state.mode != NotchMode::Hidden
                        && inner.timer_interval_ms.is_none()
                    {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });

                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                } else if show_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                    ensure_notch_topmost(hwnd);
                } else if keep_topmost {
                    ensure_notch_topmost(hwnd);
                }
                return LRESULT(0);
            }

            if wparam.0 == BATTERY_TIMER_ID {
                let mut show_hwnd = false;
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
                        return;
                    }

                    let snap = read_battery_snapshot();
                    inner.state.low_battery_threshold_pct = read_low_battery_threshold_pct();
                    let changed = inner.state.update_battery(snap);
                    if let Some(evt) = inner.state.evaluate_battery_toast(snap) {
                        if inner.state.show_battery_toast(evt, &inner.config) {
                            inner.last_urgency_tick = Instant::now();
                            show_hwnd = true;
                            sync_inner_window_region(hwnd, inner);
                        }
                    }
                    inner.state.sync_compact_width(&inner.config);
                    sync_anim_timer(hwnd, inner);
                    if changed
                        && inner.state.mode != NotchMode::Hidden
                        && inner.timer_interval_ms.is_none()
                    {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });

                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                } else if show_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                    let _ = unsafe {
                        SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        )
                    };
                }
                return LRESULT(0);
            }

            if wparam.0 == AUTO_COLLAPSE_TIMER_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    stop_auto_collapse_timer(hwnd, inner);
                if inner.opened_via_shortcut {
                    reset_shortcut_auto_close_timer(hwnd, inner);
                }
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                        || inner.state.drag_hover_active
                        || inner.state.translate.editing
                        || inner.state.notepad_editing
                        || inner.state.is_timer_editing()
                        || inner.state.is_adding_task
                        || inner.state.is_home_subview_open()
                        || inner.state.is_home_subview_leaving_tab()
                        || inner.state.home_dragging_slider.is_some()
                        || inner.state.home_audio_drag.is_some()
                        || !matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        return;
                    }

                    // Verify cursor is still outside the expanded pill (including top hover bridge) before collapsing.
                    let mut pt = POINT::default();
                    let still_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                        && inner
                            .state
                            .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                            .contains_px(pt.x, pt.y);

                    if !still_inside {
                        inner.opened_via_shortcut = false;
                        stop_shortcut_auto_close_timer(hwnd, inner);
                        inner
                            .state
                            .on_mouse_leave(&inner.config, inner.current_occlusion);
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == SHORTCUT_AUTO_CLOSE_TIMER_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    stop_shortcut_auto_close_timer(hwnd, inner);
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                        || inner.state.drag_hover_active
                        || !inner.opened_via_shortcut
                        || inner.config.shortcut_auto_close_mode != ShortcutAutoCloseMode::AutoClose5s
                        || inner.state.translate.editing
                        || inner.state.notepad_editing
                        || inner.state.is_timer_editing()
                        || inner.state.is_adding_task
                        || inner.state.is_home_subview_open()
                        || inner.state.is_home_subview_leaving_tab()
                        || inner.state.home_dragging_slider.is_some()
                        || inner.state.home_audio_drag.is_some()
                        || !matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        return;
                    }
                    collapse_notch(hwnd, inner, false);
                });
                return LRESULT(0);
            }

            if wparam.0 == SHRINK_GRACE_TIMER_ID {
                let _ = unsafe { KillTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID) };
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    inner.state.shrink_leave_grace_until = None;
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.mode != NotchMode::MediaExpanded
                        || inner.state.is_home_subview_open()
                        || inner.state.is_home_subview_leaving_tab()
                        || inner.state.home_dragging_slider.is_some()
                        || inner.state.home_audio_drag.is_some()
                    {
                        return;
                    }

                    // Check actual cursor position once the 300ms shrink grace expires:
                    // if outside the shrunk `MediaExpanded` pill, collapse cleanly; if inside, keep open.
                    let mut pt = POINT::default();
                    let still_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                        && inner
                            .state
                            .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                            .contains_px(pt.x, pt.y);

                    if !still_inside {
                        inner
                            .state
                            .on_mouse_leave(&inner.config, inner.current_occlusion);
                        sync_inner_window_region(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    } else if !inner.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                            inner.tracking_mouse = true;
                        }
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == LYRICS_SYNC_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if !inner.config.enabled || !inner.state.should_sync_lyrics_timer() {
                        stop_lyrics_timer(hwnd, inner);
                        return;
                    }

                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    if inner.state.sync_lyrics_line(Instant::now(), offset_ms) {
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                });

                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == SPOTLIGHT_CARET_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || inner.state.mode != NotchMode::Spotlight {
                        stop_spotlight_caret_timer(hwnd, inner);
                        return;
                    }
                    inner.state.spotlight_caret_visible = !inner.state.spotlight_caret_visible;
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == LYCODUCK_IDLE_EVICT_TIMER_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    if let Ok(mut inner) = rc.try_borrow_mut() {
                        stop_lycoduck_evict_timer(hwnd, &mut inner);
                        if !inner.state.is_home_visible() {
                            inner.renderer.evict_lycoduck_asset();
                        }
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == NOTEPAD_SAVE_TIMER_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    if let Ok(mut inner) = rc.try_borrow_mut() {
                        stop_notepad_save_timer(hwnd, &mut inner);
                        inner.state.flush_notepad_if_dirty();
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == TRANSLATE_DEBOUNCE_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    stop_translate_debounce_timer(hwnd, inner);
                    if inner.state.faulted || !inner.config.enabled {
                        return;
                    }
                    trigger_translate_now(hwnd, inner);
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };

                }
                return LRESULT(0);
            }

            if wparam.0 == TRANSLATE_CARET_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted
                        || inner.state.mode != NotchMode::MediaExpanded
                        || inner.state.active_slide != NotchSlide::Translate
                        || !inner.state.translate.editing
                    {
                        stop_translate_caret_timer(hwnd, inner);
                        return;
                    }
                    inner.state.translate.caret_visible = !inner.state.translate.caret_visible;
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == HOME_WIFI_CARET_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.state.is_home_text_input_focused() {
                        stop_home_wifi_caret_timer(hwnd, inner);
                        return;
                    }
                    inner.state.wifi_password_caret_visible =
                        !inner.state.wifi_password_caret_visible;
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == CHAT_CARET_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || inner.state.mode != NotchMode::AskGemini {
                        stop_chat_caret_timer(hwnd, inner);
                        return;
                    }
                    inner.state.chat.caret_visible = !inner.state.chat.caret_visible;
                    if inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 != ANIM_TIMER_ID {
                return LRESULT(0);
            }

            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    stop_anim_timer(hwnd, inner);
                    stop_peek_reveal_timer(hwnd, inner);
                    hide_hwnd = true;
                    return;
                }

                let now = Instant::now();
                let dt = now
                    .saturating_duration_since(inner.last_tick)
                    .as_secs_f32()
                    .min(crate::notch::state::MAX_STEP_DT);
                inner.last_tick = now;

                let _animating = inner.state.tick(dt);
                inner.state.timer_tick(now);
                if inner.state.take_timer_alarm() {
                    play_timer_done_alarm(&inner.config);
                    if inner
                        .state
                        .show_timer_toast(inner.state.timer_total_secs, &inner.config)
                    {
                        inner.last_urgency_tick = now;
                        sync_inner_window_region(hwnd, inner);
                    }
                }
                if inner.state.should_animate_spectrum() {
                    inner.state.advance_spectrum(dt);
                }
                if inner.state.should_sync_lyrics_timer() {
                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    inner.state.sync_lyrics_line(now, offset_ms);
                }

                if render_now_or_fault(hwnd, inner) {
                    hide_hwnd = true;
                    return;
                }
                sync_inner_window_region(hwnd, inner);

                if should_hide_hwnd_after_settle(inner) {
                    let _ = flush_pending_qc_snapshot(hwnd, inner);
                    stop_anim_timer(hwnd, inner);
                    hide_hwnd = true;
                } else {
                    if !inner.state.is_animating() {
                        hide_hwnd = flush_pending_qc_snapshot(hwnd, inner);
                    }
                    sync_anim_timer(hwnd, inner);
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut c_void);
            let _finish_guard = HdropFinishGuard(hdrop);
            dnd_diag_log(&format!("WM_DROPFILES: hwnd={hwnd:?}"));
            match query_dropped_paths(hdrop) {
                Ok(paths) if !paths.is_empty() => {
                    let _ = begin_file_drag_hover(hwnd);
                    add_dropped_paths_to_shelf(hwnd, paths);
                }
                Ok(_) => {
                    set_file_shelf_feedback(hwnd, "Could not read dropped files");
                }
                Err(message) => {
                    set_file_shelf_feedback(hwnd, message);
                }
            }
            LRESULT(0)
        }

        windows::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE
        | windows::Win32::UI::WindowsAndMessaging::WM_DPICHANGED => {
            multimon::handle_display_change(hwnd);
            LRESULT(0)
        }

        WM_DESTROY => {
            stop_timer_done_alarm();
            let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_CLOSE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), FILE_SHELF_DRAG_POLL_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), SPOTLIGHT_CARET_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), TRANSLATE_DEBOUNCE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), TRANSLATE_CARET_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), CHAT_CARET_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), HOME_WIFI_CARET_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), SHORTCUT_AUTO_CLOSE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), NOTEPAD_SAVE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), LYCODUCK_IDLE_EVICT_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), STARTUP_PEEK_TIMER_ID) };
            let _ = with_window_inner(hwnd, |rc| {
                if let Ok(mut inner) = rc.try_borrow_mut() {
                    multimon::shutdown(hwnd, &mut inner);
                    inner.notepad_save_pending = false;
                    inner.state.flush_notepad_if_dirty();
                    inner.state.tasks.save_sync();
                    if inner.drop_target_registered {
                        if let Err(err) = unsafe { RevokeDragDrop(hwnd) } {
                            tracing::debug!(?hwnd, error = %err, "RevokeDragDrop failed during WM_DESTROY");
                        }
                        inner.drop_target_registered = false;
                    }
                    if inner.spotlight_hotkey_registered {
                        let _ = unsafe { UnregisterHotKey(Some(hwnd), SPOTLIGHT_HOTKEY_ID) };
                        inner.spotlight_hotkey_registered = false;
                    }
                    if inner.ask_gemini_hotkey_registered {
                        let _ = unsafe { UnregisterHotKey(Some(hwnd), ASK_GEMINI_HOTKEY_ID) };
                        inner.ask_gemini_hotkey_registered = false;
                    }
                    if inner.notch_toggle_hotkey_registered {
                        let _ = unsafe { UnregisterHotKey(Some(hwnd), NOTCH_TOGGLE_HOTKEY_ID) };
                        inner.notch_toggle_hotkey_registered = false;
                    }
                    unregister_dynamic_notch_hotkeys(hwnd, &mut inner);
                    if let Some(mut indexer) = inner.spotlight_indexer.take() {
                        indexer.shutdown();
                    }
                    if let Some(mut fs_mon) = inner.fullscreen_monitor.take() {
                        fs_mon.unhook();
                    }
                    if let Some(mut ov_hook) = inner.overview_hook.take() {
                        ov_hook.unhook();
                    }
                    inner.auto_overview_hwnd = None;
                    inner.timer_interval_ms = None;
                    inner.peek_reveal_pending = false;
                    inner.auto_collapse_pending = false;
                    inner.lyrics_timer_active = false;
                    inner.translate_caret_timer_active = false;
                    inner.translate_debounce_pending = false;
                    inner.chat_caret_timer_active = false;
                    inner.tracking_mouse = false;
                    inner.event_rx = None;
                    inner.cmd_tx = None;
                    inner.lyrics_rx = None;
                    inner.lyrics_req = None;
                    inner.translate_rx = None;
                    inner.translate_req = None;
                    inner.ics_rx = None;
                    inner.ics_req = None;
                }
            });
            LRESULT(0)
        }

        WM_NCDESTROY => {
            let raw = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            if raw != 0 {
                // SAFETY: Reclaims and drops the `Rc` stored via `Rc::into_raw` during creation.
                let _ = unsafe { Rc::from_raw(raw as *const RefCell<NotchWindowInner>) };
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Converts the active monitor's work area into logical DIP dimensions at its raw DPI, so the
/// pill can be clamped against the usable desktop (never the taskbar or beyond the screen).
fn work_area_logical_size(mon: &MonitorGeometry) -> (f32, f32) {
    let dpi = if mon.dpi_scale.is_finite() && mon.dpi_scale > 0.0 {
        mon.dpi_scale
    } else {
        1.0
    };
    let work_w = (mon.work_rect.right - mon.work_rect.left).max(1);
    // The notch is anchored at the monitor top edge, so the usable height spans from the
    // monitor top down to the work-area bottom.
    let work_h = (mon.work_rect.bottom - mon.rect.top).max(1);
    (
        (work_w as f32 / dpi).max(320.0),
        (work_h as f32 / dpi).max(240.0),
    )
}

/// Resolves the configured home monitor. `monitor_index` is interpreted over a **primary-first**
/// ordering (`0` = primary display), never raw `EnumDisplayMonitors` order.
fn resolve_target_monitor(monitor_index: usize) -> MonitorGeometry {
    multimon::resolve_home_monitor(monitor_index)
}

fn query_monitor_rect(hmon: HMONITOR) -> Option<RECT> {
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
        Some(info.rcMonitor)
    } else {
        None
    }
}

unsafe extern "system" fn enum_monitors_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 != 0 {
            // SAFETY: `lparam` points to `Vec<HMONITOR>` on `resolve_target_monitor`'s stack.
            let list = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
            list.push(hmonitor);
        }
        TRUE
    }));
    outcome.unwrap_or(BOOL(0))
}

#[cfg(test)]
mod tests {
    use super::compute_region_rect;
    use crate::notch::state::{HiddenBehavior, NotchMode, PillRect};

    #[test]
    fn disabled_notch_maps_to_empty_region() {
        let pill = PillRect {
            left: 245.0,
            top: 0.0,
            right: 455.0,
            bottom: 34.0,
        };
        assert_eq!(
            compute_region_rect(
                pill,
                NotchMode::Compact,
                HiddenBehavior::PeekBar,
                false,
                1.0,
                704,
                404,
                true
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn completely_hidden_fullscreen_maps_to_empty_region_once_retracted() {
        let collapsed = PillRect {
            left: 352.0,
            top: 0.0,
            right: 352.0,
            bottom: 0.0,
        };
        assert_eq!(
            compute_region_rect(
                collapsed,
                NotchMode::Hidden,
                HiddenBehavior::CompletelyHidden,
                true,
                1.0,
                704,
                404,
                true
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn invisible_hoverable_fullscreen_retains_slim_top_hit_strip() {
        let collapsed = PillRect {
            left: 352.0,
            top: 0.0,
            right: 352.0,
            bottom: 0.0,
        };
        assert_eq!(
            compute_region_rect(
                collapsed,
                NotchMode::Hidden,
                HiddenBehavior::InvisibleHoverable,
                true,
                1.0,
                704,
                404,
                true
            ),
            (314, 0, 390, 6)
        );
    }

    #[test]
    fn fullscreen_peek_handle_maps_to_slim_top_region() {
        let peek = PillRect {
            left: 316.0,
            top: 0.0,
            right: 388.0,
            bottom: 4.0,
        };
        assert_eq!(
            compute_region_rect(
                peek,
                NotchMode::Hidden,
                HiddenBehavior::PeekBar,
                true,
                1.0,
                704,
                404,
                true
            ),
            (314, 0, 390, 6)
        );
    }

    #[test]
    fn visible_pill_region_includes_ear_and_bottom_padding_clamped_to_canvas() {
        let pill = PillRect {
            left: 245.0,
            top: 0.0,
            right: 455.0,
            bottom: 34.0,
        };
        assert_eq!(
            compute_region_rect(
                pill,
                NotchMode::Compact,
                HiddenBehavior::PeekBar,
                true,
                1.0,
                704,
                404,
                true
            ),
            (229, 0, 471, 36)
        );
    }
}







