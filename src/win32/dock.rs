use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, HINSTANCE, HWND,
    LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1Bitmap1, ID2D1DeviceContext,
    ID2D1Image, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_CLOAKED, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface,
    IDXGISwapChain1,
};

use super::gpu_context::SharedGpuContext;
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, DeleteObject, GetMonitorInfoW, HBITMAP, HGDIOBJ, HPALETTE, HRGN,
    MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    ScreenToClient, SetWindowRgn, ValidateRect,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICFormatConverter,
    IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut,
    WICBitmapUseAlpha,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IBindCtx};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, ReleaseCapture, SendInput, VK_ESCAPE, VK_LBUTTON,
    VK_LWIN, VK_RBUTTON,
};
use windows::Win32::UI::Shell::{
    ABN_POSCHANGED, IShellItemImageFactory, SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_ICON,
    SHGFI_LARGEICON, SHGetFileInfoW, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, EnumChildWindows, FindWindowExW, FindWindowW,
    GCLP_HICON, GWL_EXSTYLE, GWL_STYLE, GWLP_USERDATA, GetClassLongPtrW, GetClassNameW,
    GetCursorPos, GetForegroundWindow, GetShellWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, HICON, HMENU, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST,
    ICON_BIG, ICON_SMALL2, IDC_ARROW, IDC_HAND, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    KillTimer, LoadCursorW, MA_NOACTIVATE, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSGFLT_ALLOW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SC_MINIMIZE, SC_TASKLIST, SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOW,
    SW_SHOWNORMAL, SW_SHOWNOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageTimeoutW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenuEx,
    WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_GETICON, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_NULL, WM_PAINT,
    WM_QUERYENDSESSION, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
    WNDCLASSEXW, WS_CAPTION,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, WS_THICKFRAME, WS_VISIBLE,
};
use windows::core::{BOOL, PCSTR, PCWSTR, PWSTR, w};

use crate::anim::{Spring, SpringConfig};
use crate::config::{
    AppConfig, DockSize, PinnedApp, TaskbarPinsSignature, compute_taskbar_pins_signature,
    extract_exe_filename_lower, file_modified_time, normalize_dock_magnification,
    scan_windows_taskbar_pins,
};
use crate::win32::appbar::VisibilityMode;
use crate::win32::dock_preview::{
    DockPreviewEvent, DockPreviewOutcome, DockPreviewPopup, PreviewWindowSpec,
};
use crate::win32::enum_windows::{WindowEntry, enumerate_switcher_windows};
use crate::win32::keyboard_hook::LYCO_INJECTED_TAG;
use crate::win32::system_status::{
    BatteryStatus, SystemStatusMonitor, SystemStatusSnapshot, query_dock_clock_lines,
};

/// Exported class name so `enum_windows.rs` strictly blacklists the Floating Bottom Dock.
pub(crate) mod multimon;

pub const DOCK_CLASS_NAME_STR: &str = "LycoShellBottomDockWindow";
const DOCK_CLASS_NAME: PCWSTR = w!("LycoShellBottomDockWindow");
const DOCK_BACKDROP_CLASS_NAME: PCWSTR = w!("LycoShellDockFrostedBackdrop");

/// Static persistent window height (`136 px`) positioned flush at `y = screen_h - 136`
/// so magnified icons (up to `1.857×` at `100%` magnification), click bounce, single-line
/// app tooltips, and 2-line native tray tooltips above the Dock have generous headroom
/// without clipping, while all headroom stays `HTTRANSPARENT` / click-through.
pub const DOCK_WINDOW_HEIGHT_PX: i32 = 136;

/// Compact Windows 11 Taskbar-proportional Floating Dock pill geometry (`44 px` pill + `4 px` bottom margin).
/// AppBar reservation uses `DOCK_PILL_HEIGHT_PX + (DOCK_BOTTOM_MARGIN_PX * 2) = 52 px` so the
/// gap above the pill (maximized window bottom -> pill top) matches the gap below the pill.
pub const DOCK_PILL_HEIGHT_PX: i32 = 44;
pub const DOCK_BOTTOM_MARGIN_PX: i32 = 4;
pub const DOCK_APPBAR_HEIGHT_PX: i32 = DOCK_PILL_HEIGHT_PX + (DOCK_BOTTOM_MARGIN_PX * 2);
const PILL_BOTTOM_MARGIN: f32 = DOCK_BOTTOM_MARGIN_PX as f32;
const PILL_CORNER_RADIUS: f32 = 16.0;
const PILL_PAD_X: f32 = 14.0;

/// Task View / GNOME Overview cosine magnification constants scaled for `28x28 px` base icons.
const ICON_BASE_SIZE: f32 = 28.0;
const ICON_MAX_SIZE: f32 = 40.0;
const ICON_SLOT_GAP: f32 = 12.0;
const DOCK_MAG_INFLUENCE_RADIUS: f32 = 92.0;
/// Scales the legacy extra-scale delta (`(ICON_MAX_SIZE / ICON_BASE_SIZE) - 1.0`) by `2.0×`
/// so `25%` matches old `50%`, `50%` matches old `100%`, `75%` is `1.5×`, and `100%` is `2.0×`.
const DOCK_MAG_GAIN_MULTIPLIER: f32 = 2.0;

#[derive(Debug, Clone, Copy)]
struct DockMetrics {
    pill_height: f32,
    pill_rest_top: f32,
    pill_corner_radius: f32,
    pill_pad_x: f32,
    icon_base_size: f32,
    icon_slot_gap: f32,
    appbar_height_px: i32,
}

impl DockMetrics {
    const fn for_size(size: DockSize) -> Self {
        let (pill_height_px, corner_radius, pad_x, icon_base, slot_gap) = match size {
            DockSize::Small => (DOCK_PILL_HEIGHT_PX, PILL_CORNER_RADIUS, PILL_PAD_X, ICON_BASE_SIZE, ICON_SLOT_GAP),
            DockSize::Medium => (50, 18.0, 16.0, 32.0, 13.5),
            DockSize::Large => (56, 20.0, 18.0, 36.0, 15.0),
        };
        let pill_height = pill_height_px as f32;
        Self {
            pill_height,
            pill_rest_top: (DOCK_WINDOW_HEIGHT_PX as f32) - PILL_BOTTOM_MARGIN - pill_height,
            pill_corner_radius: corner_radius,
            pill_pad_x: pad_x,
            icon_base_size: icon_base,
            icon_slot_gap: slot_gap,
            appbar_height_px: pill_height_px + (DOCK_BOTTOM_MARGIN_PX * 2),
        }
    }
}

impl Default for DockMetrics {
    fn default() -> Self {
        Self::for_size(DockSize::Small)
    }
}
const ICON_HOVER_LERP_60HZ: f32 = 0.22;
const ICON_ANIM_SETTLE_EPS: f32 = 0.002;
const TOOLTIP_HEIGHT: f32 = 22.0;
const TOOLTIP_GAP_ABOVE_ICON: f32 = 8.0;
const MAX_DOCK_APPS: usize = 16;

const DIVIDER_SECTION_W: f32 = 11.0;
const CHEVRON_BTN_W: f32 = 24.0;
const HIDDEN_ICONS_BTN_W: f32 = 24.0;
const QUICK_SETTINGS_BASE_W: f32 = 46.0; // Network + Volume Segoe Fluent Icons
const QUICK_SETTINGS_BATTERY_EXTRA_W: f32 = 22.0; // Battery Segoe Fluent Icon when present
const DRAWER_DIVIDER_W: f32 = 11.0;
const CLOCK_NOTIFY_W: f32 = 82.0;
const DRAWER_PAD_RIGHT: f32 = 2.0;

/// Intellihide overlap threshold: hide when an active non-shell window reaches `screen_h - 54`.
const INTELLIHIDE_OVERLAP_MARGIN_PX: i32 = 54;
/// Bottom screen-edge reveal trigger band (`y >= screen_h - 3`), dwell (~130 ms), and leave delay (~250 ms).
const EDGE_TRIGGER_THICKNESS_PX: i32 = 3;
const EDGE_DWELL_DURATION: Duration = Duration::from_millis(130);
const EDGE_LEAVE_DELAY: Duration = Duration::from_millis(250);
const OVERFLOW_REPOSITION_WINDOW: Duration = Duration::from_millis(400);
const CONTROL_CENTER_REPOSITION_WINDOW: Duration = Duration::from_millis(1_200);
/// Light-dismiss debounce: if the Hidden Icons popup was visible < 250 ms ago, a click on `^`
/// means Windows light-dismissed it on mouse-down, so the click must close (not re-open) it.
const FLYOUT_TOGGLE_DEBOUNCE: Duration = Duration::from_millis(250);
const UWP_ICON_MAX_RETRIES: u8 = 5;
const UWP_ICON_RETRY_INTERVAL: Duration = Duration::from_millis(280);
const TRAY_TOOLTIP_HOVER_DELAY: Duration = Duration::from_millis(350);

/// Spring settling epsilons so animations snap cleanly and stop at 0% CPU.
const DOCK_SPRING_POS_EPS: f32 = 0.001;
const DOCK_SPRING_VEL_EPS: f32 = 0.008;

/// App open/close lifecycle animation constants (bouncy spring entry + smooth pill width growth).
const ENTRY_OFFSET_Y_PX: f32 = 34.0;
const ENTRY_SPRING_STIFFNESS: f32 = 320.0;
const ENTRY_SPRING_DAMPING: f32 = 20.0; // gentle macOS-like bounce overshoot on enter
const EXIT_SPRING_STIFFNESS: f32 = 260.0;
const EXIT_SPRING_DAMPING: f32 = 32.0; // smooth critically damped drop on exit
const EXIT_PRUNE_WEIGHT: f32 = 0.02;

/// Tactile click feedback (squish on press + spring bounce overshoot on valid release).
const CLICK_SQUISH_SCALE: f32 = 0.86;
const CLICK_PRESS_STIFFNESS: f32 = 540.0;
const CLICK_PRESS_DAMPING: f32 = 42.0; // snappy critically-damped squish to 0.86
const CLICK_RELEASE_STIFFNESS: f32 = 560.0;
const CLICK_RELEASE_DAMPING: f32 = 24.0; // underdamped spring (~250ms settle, ~1.06-1.08 peak)
const CLICK_BOUNCE_IMPULSE: f32 = 3.4;

/// Win32 timer IDs & intervals.
const TIMER_ID_EDGE_POLL: usize = 10;
const TIMER_ID_APPS_SYNC: usize = 11;
const TIMER_ID_TRAY_CLOCK: usize = 12;
const TIMER_ID_TRAY_STATUS: usize = 13;
const TIMER_ID_TASKBAR_WATCHDOG: usize = 14;
const TIMER_ID_TASKBAR_PINS_SYNC: usize = 15;
const TIMER_ID_CC_REPOSITION: usize = 16;
const TIMER_ID_CONFIG_POLL: usize = 17;
const TIMER_ID_PREVIEW_HOVER: usize = 18;
const TIMER_ID_PREVIEW_WATCH: usize = 19;
const TIMER_ID_DISPLAY_SETTLE: usize = 20;
const DISPLAY_SETTLE_DELAY_MS: u32 = 550;

const EDGE_POLL_INTERVAL_MS: u32 = 28;
const APPS_SYNC_INTERVAL_MS: u32 = 1_500;
/// Short re-check window after `EVENT_SYSTEM_FOREGROUND` (`DesktopChanged`) so Start Menu /
/// Search activation is never missed if `GetForegroundWindow()` settles ~50-150 ms later.
const START_MENU_RECHECK_WINDOW: Duration = Duration::from_millis(400);
const START_MENU_RECHECK_INTERVAL: Duration = Duration::from_millis(55);
/// Lightweight poll interval while fullscreen/suppressed or Start Menu is open.
const START_MENU_POLL_INTERVAL: Duration = Duration::from_millis(110);
const TRAY_CLOCK_INTERVAL_MS: u32 = 1_000;
const TRAY_STATUS_INTERVAL_MS: u32 = 1_500;
const TASKBAR_WATCHDOG_INTERVAL_MS: u32 = 100;
const TASKBAR_PINS_SYNC_INTERVAL_MS: u32 = 3_000;
const CC_REPOSITION_INTERVAL_MS: u32 = 4;
const CONFIG_POLL_INTERVAL_MS: u32 = 500;
const PREVIEW_HOVER_DELAY_MS: u32 = 200;
const PREVIEW_WATCH_INTERVAL_MS: u32 = 40;
const PREVIEW_BRIDGE_GRACE_DURATION: Duration = Duration::from_millis(250);

/// Standard Win32 `WM_MOUSELEAVE` message constant (`0x02A3`).
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
/// Custom Win32 callback message for secondary-monitor bottom-edge `AppBarGuard` (`ABM_NEW`).
const WM_DOCK_APPBAR_CALLBACK: u32 = WM_APP + 20;

pub use crate::config::DockTheme;

/// Raw Win32 / WinEvent notifications queued for [`FloatingDock::handle_event`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockEvent {
    Repaint { hwnd_raw: isize },
    MouseMove { hwnd_raw: isize, x_px: i32, y_px: i32 },
    MouseLeave { hwnd_raw: isize },
    LeftDown { hwnd_raw: isize, x_px: i32, y_px: i32 },
    LeftUp { hwnd_raw: isize, x_px: i32, y_px: i32 },
    CaptureChanged { hwnd_raw: isize },
    MiddleDown { hwnd_raw: isize, x_px: i32, y_px: i32 },
    RightUp { hwnd_raw: isize, x_px: i32, y_px: i32 },
    EdgePollTick,
    AppsSyncTick,
    TrayClockTick,
    TrayStatusTick,
    TaskbarPinsSyncTick,
    ControlCenterRepositionTick,
    ConfigPollTick,
    RestartShell,
    PreviewHoverTick,
    PreviewWatchTick,
    TaskbarCreated,
    DesktopChanged,
    DisplayChanged,
    SecondaryAppBarPosChanged { hwnd_raw: isize },
}

/// High-level action emitted by [`FloatingDock::handle_event`] to `ShellApp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockAction {
    None,
    /// User clicked the Windows 11 Start button on the left end of the Dock.
    OpenStartMenu,
    /// User clicked a running app icon in the Bottom Dock.
    ClickApp(HWND),
    /// User clicked a window card in the Hover Window Preview popup (always focus & restore).
    ActivatePreviewWindow(HWND),
    /// User clicked `^` (Hidden Icons overflow).
    OpenHiddenIcons,
    /// User clicked Wi-Fi / Audio / Battery cluster (`Win + A`).
    OpenQuickSettings,
    /// User clicked 2-line Clock / Date / Notification Bell cluster (`Win + N`).
    OpenNotificationCenter,
    /// User toggled Stage Manager from the Dock right-click menu.
    ToggleStageManager,
    /// User clicked "Unstuck Windows" to recover staged / off-screen user windows.
    UnstuckWindows,
    /// User toggled Hide Windows Taskbar (`Shell_TrayWnd`) from the Dock right-click menu.
    ToggleHideWindowsTaskbar,
    /// External `config.toml` live-reload changed one or more Shell/Dock settings.
    ConfigReloaded {
        dock_enabled_changed: bool,
        dock_visibility_changed: bool,
        dock_size_changed: bool,
        stage_manager_changed: bool,
    },
    /// External `config.toml` live-reload set `shell_enabled = false`; Shell should exit gracefully.
    ConfigRequestQuit,
    /// Monitor topology or per-monitor DPI changed (`WM_DISPLAYCHANGE` / `WM_DPICHANGED`).
    DisplayChanged,
    /// Full process restart requested via `"LycoShell_RestartProcess"`.
    RestartShell,
    /// User chose "Quit lyco-shell" from the Dock right-click menu.
    QuitShell,
}

static REGISTER_DOCK_CLASS_ONCE: Once = Once::new();
static REGISTER_DOCK_BACKDROP_CLASS_ONCE: Once = Once::new();
static ENABLE_DARK_MENUS_ONCE: Once = Once::new();
static WM_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static WM_LYCO_RELOAD_CONFIG: AtomicU32 = AtomicU32::new(0);
static WM_LYCO_RESTART_PROCESS: AtomicU32 = AtomicU32::new(0);

/// Enables automatic Windows 10/11 Light/Dark theme support for native Win32 popup menus
/// (`TrackPopupMenuEx`) via `uxtheme.dll` ordinals 135 (`SetPreferredAppMode(AllowDark)`)
/// and 136 (`FlushMenuThemes`). Safely no-ops if unavailable.
fn enable_dark_mode_menus() {
    ENABLE_DARK_MENUS_ONCE.call_once(|| {
        // SAFETY: Dynamic lookup of `uxtheme.dll` ordinals 135 and 136 with full null checks.
        unsafe {
            let Ok(hmod) = LoadLibraryW(w!("uxtheme.dll")) else {
                return;
            };
            if hmod.is_invalid() {
                return;
            }
            if let Some(proc_135) = GetProcAddress(hmod, PCSTR(135 as *const u8)) {
                let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
                    std::mem::transmute(proc_135);
                let _ = set_preferred_app_mode(1); // AllowDark (follows Windows theme)
            }
            if let Some(proc_136) = GetProcAddress(hmod, PCSTR(136 as *const u8)) {
                let flush_menu_themes: unsafe extern "system" fn() = std::mem::transmute(proc_136);
                flush_menu_themes();
            }
        }
    });
}

/// Tracks whether the user explicitly hid Windows' native Taskbar (`Ctrl+Shift+Alt+T`).
/// Default is `false` (native Taskbar stays visible at startup).
static WINDOWS_TASKBAR_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Guards against any stale Win32 mouse capture (`GetCapture()`) remaining on a Dock `HWND`.
/// We intentionally avoid calling `SetCapture` on `WS_EX_NOACTIVATE` dock windows because Win32
/// (especially Windows 11 22H2) can synchronously emit `WM_CAPTURECHANGED` before `WM_LBUTTONUP`
/// is dequeued, dropping left-clicks. If a Dock HWND ever holds capture, `release_dock_capture_for`
/// cleanly releases it.
static RELEASING_CAPTURE_INTERNALLY: AtomicBool = AtomicBool::new(false);

fn release_dock_capture_for(hwnd: HWND) {
    let current = unsafe { GetCapture() };
    if current.is_invalid() {
        return;
    }
    if hwnd.is_invalid() || current == hwnd {
        RELEASING_CAPTURE_INTERNALLY.store(true, Ordering::Release);
        unsafe {
            let _ = ReleaseCapture();
        }
        RELEASING_CAPTURE_INTERNALLY.store(false, Ordering::Release);
    }
}

fn has_queued_left_up_for(hwnd_raw: isize) -> bool {
    DOCK_QUEUE.with(|cell| {
        cell.borrow().events.iter().any(|ev| {
            matches!(ev, DockEvent::LeftUp { hwnd_raw: h, .. } if hwnd_raw == 0 || *h == hwnd_raw)
        })
    })
}

#[derive(Default)]
struct ThreadDockQueue {
    events: VecDeque<DockEvent>,
}

thread_local! {
    static DOCK_QUEUE: RefCell<ThreadDockQueue> = RefCell::new(ThreadDockQueue::default());
}

/// Pops the next queued [`DockEvent`] produced by `dock_wnd_proc` or `WinEventHook`.
pub fn pop_pending_event() -> Option<DockEvent> {
    DOCK_QUEUE.with(|cell| cell.borrow_mut().events.pop_front())
}

/// Signals the Bottom Dock from external WinEvent hooks (`EVENT_SYSTEM_FOREGROUND`,
/// `EVENT_OBJECT_LOCATIONCHANGE`, minimize start/end) to re-evaluate Intellihide & running apps.
pub fn notify_desktop_changed() {
    push_dock_event(DockEvent::DesktopChanged);
}

fn clear_pending_events() {
    DOCK_QUEUE.with(|cell| {
        cell.borrow_mut().events.clear();
    });
}

fn push_dock_event(event: DockEvent) {
    DOCK_QUEUE.with(|cell| {
        let mut q = cell.borrow_mut();
        let coalesce = match (q.events.back(), event) {
            (
                Some(DockEvent::MouseMove { hwnd_raw: a, .. }),
                DockEvent::MouseMove { hwnd_raw: b, .. },
            ) if *a == b => true,
            (
                Some(DockEvent::Repaint { hwnd_raw: a }),
                DockEvent::Repaint { hwnd_raw: b },
            ) if *a == b => true,
            (Some(DockEvent::EdgePollTick), DockEvent::EdgePollTick) => true,
            (Some(DockEvent::AppsSyncTick), DockEvent::AppsSyncTick) => true,
            (Some(DockEvent::TrayClockTick), DockEvent::TrayClockTick) => true,
            (Some(DockEvent::TrayStatusTick), DockEvent::TrayStatusTick) => true,
            (Some(DockEvent::TaskbarPinsSyncTick), DockEvent::TaskbarPinsSyncTick) => true,
            (
                Some(DockEvent::ControlCenterRepositionTick),
                DockEvent::ControlCenterRepositionTick,
            ) => true,
            (Some(DockEvent::ConfigPollTick), DockEvent::ConfigPollTick) => true,
            (Some(DockEvent::PreviewHoverTick), DockEvent::PreviewHoverTick) => true,
            (Some(DockEvent::PreviewWatchTick), DockEvent::PreviewWatchTick) => true,
            (Some(DockEvent::DesktopChanged), DockEvent::DesktopChanged) => true,
            (Some(DockEvent::DisplayChanged), DockEvent::DisplayChanged) => true,
            _ => false,
        };
        if coalesce {
            q.events.pop_back();
        }
        q.events.push_back(event);
    });
}

/// Shows or hides the native Windows Taskbar (`Shell_TrayWnd` and all `Shell_SecondaryTrayWnd`).
pub fn set_windows_taskbar_visible(visible: bool) {
    let cmd = if visible { SW_SHOW } else { SW_HIDE };

    // Primary Taskbar (`Shell_TrayWnd`)
    // SAFETY: Standard Win32 shell window lookup and visibility toggle.
    if let Ok(primary) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) } {
        if !primary.is_invalid() {
            unsafe {
                let _ = ShowWindow(primary, cmd);
            }
        }
    }

    // Secondary monitor Taskbars (`Shell_SecondaryTrayWnd`)
    let mut after: Option<HWND> = None;
    loop {
        let next = unsafe {
            FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
        };
        match next {
            Ok(hwnd) if !hwnd.is_invalid() => {
                unsafe {
                    let _ = ShowWindow(hwnd, cmd);
                }
                after = Some(hwnd);
            }
            _ => break,
        }
    }

    WINDOWS_TASKBAR_HIDDEN.store(!visible, Ordering::SeqCst);
}

/// Lightweight watchdog invoked while native Windows Taskbar hide mode (`Ctrl+Shift+Alt+T`)
/// is active: if Windows auto-hide or Explorer makes `Shell_TrayWnd` / `Shell_SecondaryTrayWnd`
/// visible again, immediately hides it via `SW_HIDE`. Zero cost when hide mode is OFF.
pub fn enforce_windows_taskbar_hidden() {
    if !WINDOWS_TASKBAR_HIDDEN.load(Ordering::Acquire) {
        return;
    }

    if let Ok(primary) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) } {
        if !primary.is_invalid() && unsafe { IsWindowVisible(primary) }.as_bool() {
            unsafe {
                let _ = ShowWindow(primary, SW_HIDE);
            }
        }
    }

    let mut after: Option<HWND> = None;
    loop {
        let next = unsafe {
            FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
        };
        match next {
            Ok(hwnd) if !hwnd.is_invalid() => {
                if unsafe { IsWindowVisible(hwnd) }.as_bool() {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
                after = Some(hwnd);
            }
            _ => break,
        }
    }
}

/// Centralized synchronization between `lyco-shell`'s Floating Bottom Dock and the native
/// Windows Taskbar (`Shell_TrayWnd` + all `Shell_SecondaryTrayWnd` for multi-monitor):
/// - `dock_enabled == true`: hides native Windows Taskbar (`SW_HIDE`).
/// - `dock_enabled == false`: restores native Windows Taskbar (`SW_SHOW`).
pub fn sync_windows_taskbar(dock_enabled: bool) {
    set_windows_taskbar_visible(!dock_enabled);
    tracing::info!(
        dock_enabled,
        taskbar_hidden = dock_enabled,
        "Synchronized native Windows Taskbar with Dock enabled state"
    );
}

/// Queries the top Y screen coordinate of the native Windows Taskbar (`Shell_TrayWnd`)
/// on the primary monitor, falling back to `rcWork.bottom` (or `mon_rect.bottom - 48`).
fn query_native_taskbar_anchor_top(mon_rect: RECT) -> i32 {
    if let Ok(tb_hwnd) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) } {
        if !tb_hwnd.is_invalid() {
            let mut tb_rc = RECT::default();
            if unsafe { GetWindowRect(tb_hwnd, &mut tb_rc) }.is_ok()
                && tb_rc.top > mon_rect.top
                && tb_rc.bottom >= mon_rect.bottom - 4
                && tb_rc.top < mon_rect.bottom
            {
                return tb_rc.top;
            }
        }
    }

    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() && mi.rcWork.bottom < mon_rect.bottom {
        return mi.rcWork.bottom;
    }

    mon_rect.bottom - 48
}

/// Toggles native Windows Taskbar visibility (`Ctrl+Shift+Alt+T`).
/// Returns `true` if the Windows Taskbar is now hidden, `false` if now visible.
pub fn toggle_windows_taskbar() -> bool {
    let currently_hidden = WINDOWS_TASKBAR_HIDDEN.load(Ordering::SeqCst);
    let next_visible = currently_hidden;
    set_windows_taskbar_visible(next_visible);
    tracing::info!(
        taskbar_hidden = !next_visible,
        "Toggled native Windows Taskbar visibility"
    );
    !next_visible
}

/// Idempotently restores native Windows Taskbar (`SW_SHOW`) if it was hidden by `lyco-shell`.
/// Safe to invoke from `Drop`, `ConsoleCtrlHandler` (`Ctrl+C`), or panic hooks on any thread.
pub fn emergency_restore_windows_taskbar() {
    if WINDOWS_TASKBAR_HIDDEN.swap(false, Ordering::SeqCst) {
        set_windows_taskbar_visible(true);
        tracing::info!("Restored native Windows Taskbar (SW_SHOW) during safety cleanup");
    }
}

/// Opens the native Windows Start Menu.
///
/// Uses `SendInput(VK_LWIN)` tagged with `LYCO_INJECTED_TAG` when the foreground window is not
/// elevated, and falls back to `PostMessageW(..., WM_SYSCOMMAND, SC_TASKLIST, 0)` whenever the
/// foreground window is elevated or `SendInput` is blocked by UIPI (e.g. on Windows 11 22H2).
pub fn open_windows_start_menu() {
    open_windows_start_menu_from(HWND::default());
}

/// Opens the native Windows Start Menu using `dock_hwnd` as the same-process `SC_TASKLIST`
/// fallback target when `SendInput(VK_LWIN)` is blocked by UIPI or an elevated foreground window.
pub fn open_windows_start_menu_from(dock_hwnd: HWND) {
    let fg = unsafe { GetForegroundWindow() };
    if !fg.is_invalid() && crate::win32::enum_windows::should_keep_hands_off(fg) {
        tracing::debug!(
            ?fg,
            "Suppressed Start Menu trigger while foreground is a fullscreen game or protected process"
        );
        return;
    }

    let fg_elevated = !fg.is_invalid() && crate::win32::enum_windows::is_elevated_window(fg);
    if !fg_elevated {
        let make = |flags: KEYBD_EVENT_FLAGS| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LWIN,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: LYCO_INJECTED_TAG,
                },
            },
        };
        let inputs = [
            make(KEYEVENTF_EXTENDEDKEY),
            make(KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
        ];
        // SAFETY: `inputs` is a valid contiguous stack array of `INPUT` structs.
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            tracing::debug!(sent, "Triggered Windows Start Menu via SendInput (VK_LWIN)");
            return;
        }
        tracing::warn!(
            sent,
            expected = inputs.len(),
            "SendInput(VK_LWIN) was blocked or incomplete; falling back to WM_SYSCOMMAND(SC_TASKLIST)"
        );
    } else {
        tracing::debug!(
            ?fg,
            "Foreground window is elevated; opening Start Menu via UIPI-safe WM_SYSCOMMAND(SC_TASKLIST)"
        );
    }

    // Fallback 1: Post `WM_SYSCOMMAND(SC_TASKLIST)` to our own Dock HWND so `DefWindowProcW`
    // invokes `HSHELL_TASKMAN` in win32k without crossing UIPI boundaries.
    if !dock_hwnd.is_invalid()
        && unsafe {
            PostMessageW(
                Some(dock_hwnd),
                WM_SYSCOMMAND,
                WPARAM(SC_TASKLIST as usize),
                LPARAM(0),
            )
        }
        .is_ok()
    {
        tracing::debug!(?dock_hwnd, "Triggered Windows Start Menu via dock WM_SYSCOMMAND(SC_TASKLIST)");
        return;
    }

    // Fallback 2: Post `WM_SYSCOMMAND(SC_TASKLIST)` to `GetShellWindow()` or `Shell_TrayWnd`.
    let shell_hwnd = unsafe { GetShellWindow() };
    if !shell_hwnd.is_invalid()
        && unsafe {
            PostMessageW(
                Some(shell_hwnd),
                WM_SYSCOMMAND,
                WPARAM(SC_TASKLIST as usize),
                LPARAM(0),
            )
        }
        .is_ok()
    {
        tracing::debug!(?shell_hwnd, "Triggered Windows Start Menu via GetShellWindow WM_SYSCOMMAND(SC_TASKLIST)");
        return;
    }

    if let Ok(tray_hwnd) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) } {
        if !tray_hwnd.is_invalid()
            && unsafe {
                PostMessageW(
                    Some(tray_hwnd),
                    WM_SYSCOMMAND,
                    WPARAM(SC_TASKLIST as usize),
                    LPARAM(0),
                )
            }
            .is_ok()
        {
            tracing::debug!(?tray_hwnd, "Triggered Windows Start Menu via Shell_TrayWnd WM_SYSCOMMAND(SC_TASKLIST)");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTrayFlyout {
    QuickSettings,
    NotificationCenter,
    HiddenIcons,
}

fn is_shellexperience_core_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    let mut class_buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    if len <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&class_buf[..(len as usize).min(class_buf.len())]);
    if !class_name.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow") {
        return false;
    }
    query_process_exe_path_string(hwnd)
        .is_some_and(|p| extract_exe_filename_lower(&p) == "shellexperiencehost.exe")
}

fn read_window_title_string(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())])
}

fn is_notification_center_title(title_lower: &str) -> bool {
    title_lower.contains("notification")
        || title_lower.contains("action center")
        || title_lower.contains("pemberitahuan")
        || title_lower.contains("notifikasi")
        || title_lower.contains("calendar")
        || title_lower.contains("kalender")
}

fn is_quick_settings_title(title_lower: &str) -> bool {
    title_lower.contains("quick settings")
        || title_lower.contains("control center")
        || title_lower.contains("pengaturan cepat")
}

/// Finds the Windows 11 Quick Settings / Control Center window (`ControlCenterWindow`, falling back
/// to a `ShellExperienceHost.exe` `CoreWindow` panel). When `allow_cloaked` is true, also returns
/// a persistent `ControlCenterWindow` HWND before it becomes visible so it can be pre-positioned
/// at the center above the dock before frame 1 renders.
fn find_control_center_hwnd(allow_cloaked: bool) -> Option<HWND> {
    if let Ok(hwnd) = unsafe { FindWindowW(w!("ControlCenterWindow"), PCWSTR::null()) } {
        if !hwnd.is_invalid()
            && (allow_cloaked || unsafe { IsWindowVisible(hwnd) }.as_bool())
        {
            return Some(hwnd);
        }
    }

    let fg = unsafe { GetForegroundWindow() };
    if !is_shellexperience_core_window(fg) {
        return None;
    }
    let title_lower = read_window_title_string(fg).to_ascii_lowercase();
    if is_notification_center_title(&title_lower) {
        return None;
    }

    let mut rc = RECT::default();
    if unsafe { GetWindowRect(fg, &mut rc) }.is_err() {
        return None;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w > 100 && w <= 700 && h > 100 && h <= 900 {
        Some(fg)
    } else {
        None
    }
}

/// Finds the currently visible Windows 11 Notification Center / Calendar flyout (`Win+N`).
fn find_visible_notification_center_hwnd(allow_unlabeled_fg: bool) -> Option<HWND> {
    for title in [
        w!("Notification Center"),
        w!("New notification"),
        w!("Action Center"),
    ] {
        if let Ok(hwnd) = unsafe { FindWindowW(w!("Windows.UI.Core.CoreWindow"), title) } {
            if is_shellexperience_core_window(hwnd) {
                return Some(hwnd);
            }
        }
    }

    let fg = unsafe { GetForegroundWindow() };
    if !is_shellexperience_core_window(fg) {
        return None;
    }
    let title_lower = read_window_title_string(fg).to_ascii_lowercase();
    if is_quick_settings_title(&title_lower) {
        return None;
    }
    if !allow_unlabeled_fg && !is_notification_center_title(&title_lower) {
        return None;
    }

    let mut rc = RECT::default();
    if unsafe { GetWindowRect(fg, &mut rc) }.is_err() {
        return None;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w > 120 && w <= 1400 && h > 120 && h <= 2200 {
        Some(fg)
    } else {
        None
    }
}

/// Finds the Windows Hidden Icons overflow popup (`TopLevelWindowForOverflowXamlIsland` on
/// Windows 11, falling back to `NotifyIconOverflowWindow`).
/// - When `allow_cloaked == false`: returns only a currently visible & uncloaked popup.
/// - When `allow_cloaked == true`: prefers a visible/uncloaked popup, otherwise returns an
///   existing persistent hidden/cloaked HWND so it can be pre-positioned above `^` before frame 1.
fn find_hidden_icons_overflow_hwnd(allow_cloaked: bool) -> Option<HWND> {
    let mut fallback_hidden: Option<HWND> = None;
    for class_name in [
        w!("TopLevelWindowForOverflowXamlIsland"),
        w!("NotifyIconOverflowWindow"),
    ] {
        let mut after: Option<HWND> = None;
        loop {
            let Ok(hwnd) = (unsafe { FindWindowExW(None, after, class_name, PCWSTR::null()) })
            else {
                break;
            };
            if hwnd.is_invalid() {
                break;
            }
            if is_hwnd_visible_and_uncloaked(hwnd) {
                return Some(hwnd);
            }
            if allow_cloaked && fallback_hidden.is_none() {
                fallback_hidden = Some(hwnd);
            }
            after = Some(hwnd);
        }
    }
    fallback_hidden
}

/// Finds the currently visible and **uncloaked** Windows Hidden Icons overflow popup.
fn find_visible_hidden_icons_overflow_hwnd() -> Option<HWND> {
    find_hidden_icons_overflow_hwnd(false)
}

/// Checks whether the native Windows Hidden Icons overflow popup (`TopLevelWindowForOverflowXamlIsland`
/// or legacy `NotifyIconOverflowWindow`) is currently visible. If open, dismisses it cleanly:
/// - When the overflow HWND itself is foreground, sends `VK_ESCAPE` (cannot leak to other apps)
///   + `WM_CLOSE` so Explorer's XAML overflow state stays in sync.
/// - Otherwise posts `WM_CLOSE` and hides it with `SW_HIDE`.
fn try_close_windows_hidden_icons_if_open() -> bool {
    let Some(overflow_hwnd) = find_visible_hidden_icons_overflow_hwnd() else {
        return false;
    };

    let mut dismissed_via_escape = false;
    let fg = unsafe { GetForegroundWindow() };
    if fg == overflow_hwnd
        && !crate::win32::enum_windows::is_foreground_fullscreen_game_or_elevated()
    {
        let make = |flags: KEYBD_EVENT_FLAGS| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_ESCAPE,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: LYCO_INJECTED_TAG,
                },
            },
        };
        let inputs = [make(KEYBD_EVENT_FLAGS(0)), make(KEYEVENTF_KEYUP)];
        // SAFETY: `inputs` is a valid contiguous stack array of `INPUT` structs.
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        dismissed_via_escape = sent as usize == inputs.len();
    }

    let _ = unsafe { PostMessageW(Some(overflow_hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    if !dismissed_via_escape {
        // XAML overflow islands can ignore `WM_CLOSE` when not foreground; hide explicitly.
        let _ = unsafe { ShowWindow(overflow_hwnd, SW_HIDE) };
    }
    tracing::debug!(
        ?overflow_hwnd,
        dismissed_via_escape,
        "Closed visible Windows Hidden Icons overflow popup"
    );
    true
}

/// Transfer progress status detected from File Explorer's `OperationStatusWindow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExplorerProgressStatus {
    Normal,
    Paused,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ExplorerProgressSnapshot {
    fraction: f32,
    status: ExplorerProgressStatus,
}

#[derive(Debug, Clone, Copy)]
struct ExplorerProgressRender {
    fraction: f32,
    alpha: f32,
    status: ExplorerProgressStatus,
}

fn is_explorer_dock_item(app: &DockAppItem) -> bool {
    match &app.kind {
        DockSlotKind::Pinned { path_key, .. } => {
            path_key == "explorer.exe" || path_key.ends_with("\\explorer.exe")
        }
        DockSlotKind::Unpinned { exe_name_lower, .. } => {
            exe_name_lower.as_deref() == Some("explorer.exe")
        }
    }
}

/// Parses a percentage (`0.0..=1.0`) from an Explorer transfer dialog title
/// (e.g. `"45% complete"`, `"45 % selesai"`, `"100%"`).
fn parse_percent_from_title(title: &str) -> Option<f32> {
    let bytes = title.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b != b'%' {
            continue;
        }
        let mut end = idx;
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        let mut start = end;
        let mut saw_dot = false;
        while start > 0 {
            let ch = bytes[start - 1];
            if ch.is_ascii_digit() {
                start -= 1;
            } else if (ch == b'.' || ch == b',') && !saw_dot {
                saw_dot = true;
                start -= 1;
            } else {
                break;
            }
        }
        if start < end {
            let num_str = title[start..end].replace(',', ".");
            if let Ok(val) = num_str.parse::<f32>() {
                if val.is_finite() {
                    return Some((val / 100.0).clamp(0.0, 1.0));
                }
            }
        }
    }
    None
}

fn detect_status_from_title(title: &str) -> ExplorerProgressStatus {
    let lower = title.to_ascii_lowercase();
    if lower.contains("error")
        || lower.contains("interrupted")
        || lower.contains("failed")
        || lower.contains("conflict")
        || lower.contains("gagal")
        || lower.contains("terganggu")
        || lower.contains("konflik")
    {
        ExplorerProgressStatus::Error
    } else if lower.contains("paused")
        || lower.contains("pause")
        || lower.contains("dijeda")
        || lower.contains("jeda")
    {
        ExplorerProgressStatus::Paused
    } else {
        ExplorerProgressStatus::Normal
    }
}

fn is_hwnd_owned_by_explorer(hwnd: HWND) -> bool {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return false;
    }
    let proc_res = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    let Ok(proc_handle) = proc_res else {
        return false;
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            proc_handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    let _ = unsafe { CloseHandle(proc_handle) };
    if !ok || len == 0 {
        return false;
    }
    let full = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    extract_exe_filename_lower(&full) == "explorer.exe"
}

/// Polls active File Explorer copy/move/delete progress dialogs (`OperationStatusWindow`)
/// without DLL injection, hooks, or blocking cross-process UI Automation calls.
/// Aggregates multiple concurrent dialogs by averaging progress and prioritizing `Error > Paused > Normal`.
fn poll_explorer_transfer_progress() -> Option<ExplorerProgressSnapshot> {
    let mut prev = HWND::default();
    let mut sum_fraction = 0.0_f32;
    let mut count = 0_u32;
    let mut worst_status = ExplorerProgressStatus::Normal;
    let mut title_buf = [0u16; 256];

    for _ in 0..16 {
        let next = match unsafe {
            FindWindowExW(
                None,
                if prev.is_invalid() { None } else { Some(prev) },
                w!("OperationStatusWindow"),
                None,
            )
        } {
            Ok(h) if !h.is_invalid() => h,
            _ => break,
        };
        prev = next;

        if !unsafe { IsWindowVisible(next) }.as_bool() || !is_hwnd_owned_by_explorer(next) {
            continue;
        }

        let len = unsafe { GetWindowTextW(next, &mut title_buf) };
        let title = if len > 0 {
            String::from_utf16_lossy(&title_buf[..(len as usize).min(title_buf.len())])
        } else {
            String::new()
        };

        let status = detect_status_from_title(&title);
        worst_status = match (worst_status, status) {
            (ExplorerProgressStatus::Error, _) | (_, ExplorerProgressStatus::Error) => {
                ExplorerProgressStatus::Error
            }
            (ExplorerProgressStatus::Paused, _) | (_, ExplorerProgressStatus::Paused) => {
                ExplorerProgressStatus::Paused
            }
            _ => ExplorerProgressStatus::Normal,
        };

        let fraction = parse_percent_from_title(&title).unwrap_or(0.0);
        sum_fraction += fraction;
        count += 1;
    }

    if count == 0 {
        return None;
    }

    Some(ExplorerProgressSnapshot {
        fraction: (sum_fraction / count as f32).clamp(0.0, 1.0),
        status: worst_status,
    })
}

/// Origin of a Pinned App slot (manual `config.toml` entry vs auto-synced Windows Taskbar `.lnk`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum PinnedSource {
    Manual(usize),
    TaskbarLnk(String),
}

/// Smooth lifecycle state for every Dock icon (enter bounce, steady rest, exit glide-out).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DockItemLifecycle {
    Entering,
    Present,
    Exiting,
}

/// Distinguishes persistent Pinned Apps (`config.toml` / Taskbar `.lnk`) from dynamic Unpinned Running Apps.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DockSlotKind {
    Pinned {
        source: PinnedSource,
        path: String,
        path_key: String,
        args: Option<String>,
        aumid: Option<String>,
        aumid_key: Option<String>,
    },
    Unpinned {
        exe_path: Option<String>,
        exe_name_lower: Option<String>,
        aumid: Option<String>,
        aumid_key: Option<String>,
    },
}

/// Unified Dock application slot (either Pinned or Unpinned Running) with smooth per-icon
/// cosine magnification, lifecycle enter/exit bounce, smooth pill width weight, and tooltip metadata.
#[derive(Debug, Clone)]
struct DockAppItem {
    kind: DockSlotKind,
    /// Matched running window handle (`None` when a Pinned App is not currently running).
    hwnd: Option<HWND>,
    /// All active running windows belonging to this Dock slot (1..N for running apps, 0 when closed).
    windows: Vec<PreviewWindowSpec>,
    /// Stable identity across periodic syncs so hover & lifecycle animations never snap mid-flight.
    stable_key: String,
    title_utf16: Vec<u16>,
    initial_utf16: [u16; 1],
    is_minimized: bool,
    is_foreground: bool,
    icon_retry_count: u8,
    next_icon_retry_at: Option<Instant>,
    lifecycle: DockItemLifecycle,
    slot_weight: f32,
    opacity: f32,
    entry_y: f32,
    entry_vel: f32,
    hover_progress: f32,
    hover_target: f32,
    scale: f32,
    scale_target: f32,
    lift_y: f32,
    lift_target: f32,
    click_scale: f32,
    click_velocity: f32,
    is_pressed: bool,
}

impl DockAppItem {
    fn aumid_pair(&self) -> (Option<&str>, Option<&str>) {
        match &self.kind {
            DockSlotKind::Pinned {
                aumid, aumid_key, ..
            }
            | DockSlotKind::Unpinned {
                aumid, aumid_key, ..
            } => (aumid.as_deref(), aumid_key.as_deref()),
        }
    }

    fn set_aumid(&mut self, new_aumid: String) {
        let lower = new_aumid.trim().to_ascii_lowercase();
        match &mut self.kind {
            DockSlotKind::Pinned {
                aumid, aumid_key, ..
            }
            | DockSlotKind::Unpinned {
                aumid, aumid_key, ..
            } => {
                *aumid = Some(new_aumid);
                *aumid_key = Some(lower);
            }
        }
    }

    fn is_animating(&self) -> bool {
        self.lifecycle != DockItemLifecycle::Present
            || (self.scale - self.scale_target).abs() > ICON_ANIM_SETTLE_EPS
            || (self.lift_y - self.lift_target).abs() > 0.05
            || (self.hover_progress - self.hover_target).abs() > ICON_ANIM_SETTLE_EPS
            || self.is_pressed
            || (self.click_scale - 1.0).abs() > ICON_ANIM_SETTLE_EPS
            || self.click_velocity.abs() > ICON_ANIM_SETTLE_EPS
    }

    fn step_animation(&mut self, dt: f32, lerp_alpha: f32) {
        self.scale += (self.scale_target - self.scale) * lerp_alpha;
        if (self.scale - self.scale_target).abs() <= ICON_ANIM_SETTLE_EPS {
            self.scale = self.scale_target;
        }
        self.lift_y += (self.lift_target - self.lift_y) * lerp_alpha;
        if (self.lift_y - self.lift_target).abs() <= 0.05 {
            self.lift_y = self.lift_target;
        }
        self.hover_progress += (self.hover_target - self.hover_progress) * lerp_alpha;
        if (self.hover_progress - self.hover_target).abs() <= ICON_ANIM_SETTLE_EPS {
            self.hover_progress = self.hover_target;
        }

        step_click_scale_spring(
            &mut self.click_scale,
            &mut self.click_velocity,
            self.is_pressed,
            dt,
        );

        if self.lifecycle == DockItemLifecycle::Present {
            return;
        }

        let clamped_dt = dt.clamp(0.0, 1.0 / 30.0);
        let fade_alpha = (lerp_alpha * 1.35).min(1.0);
        match self.lifecycle {
            DockItemLifecycle::Entering => {
                self.slot_weight += (1.0 - self.slot_weight) * lerp_alpha;
                self.opacity += (1.0 - self.opacity) * fade_alpha;
                step_1d_spring(
                    &mut self.entry_y,
                    &mut self.entry_vel,
                    0.0,
                    ENTRY_SPRING_STIFFNESS,
                    ENTRY_SPRING_DAMPING,
                    clamped_dt,
                );
                if (1.0 - self.slot_weight).abs() <= 0.002
                    && (1.0 - self.opacity).abs() <= 0.002
                    && self.entry_y.abs() <= 0.15
                    && self.entry_vel.abs() <= 0.5
                {
                    self.slot_weight = 1.0;
                    self.opacity = 1.0;
                    self.entry_y = 0.0;
                    self.entry_vel = 0.0;
                    self.lifecycle = DockItemLifecycle::Present;
                }
            }
            DockItemLifecycle::Exiting => {
                self.slot_weight += (0.0 - self.slot_weight) * lerp_alpha;
                self.opacity += (0.0 - self.opacity) * fade_alpha;
                step_1d_spring(
                    &mut self.entry_y,
                    &mut self.entry_vel,
                    ENTRY_OFFSET_Y_PX,
                    EXIT_SPRING_STIFFNESS,
                    EXIT_SPRING_DAMPING,
                    clamped_dt,
                );
            }
            DockItemLifecycle::Present => {}
        }
    }
}

/// Semi-implicit substepped 1D damped spring integrator for per-icon enter/exit vertical motion.
fn step_1d_spring(
    pos: &mut f32,
    vel: &mut f32,
    target: f32,
    stiffness: f32,
    damping: f32,
    dt: f32,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    let substeps = ((dt * 240.0).ceil() as usize).max(1);
    let h = dt / (substeps as f32);
    for _ in 0..substeps {
        let accel = -stiffness * (*pos - target) - damping * (*vel);
        *vel += accel * h;
        *pos += (*vel) * h;
    }
}

/// Advances tactile click squish (`0.86` while pressed) and spring bounce (`~1.06-1.08 -> 1.0`
/// on release), snapping cleanly to `1.0` so idle CPU/GPU overhead returns to 0%.
fn step_click_scale_spring(scale: &mut f32, velocity: &mut f32, is_pressed: bool, dt: f32) {
    let clamped_dt = dt.clamp(0.0, 1.0 / 30.0);
    if is_pressed {
        if (*scale - CLICK_SQUISH_SCALE).abs() > ICON_ANIM_SETTLE_EPS
            || velocity.abs() > ICON_ANIM_SETTLE_EPS
        {
            step_1d_spring(
                scale,
                velocity,
                CLICK_SQUISH_SCALE,
                CLICK_PRESS_STIFFNESS,
                CLICK_PRESS_DAMPING,
                clamped_dt,
            );
            *scale = scale.clamp(0.78, 1.14);
            if (*scale - CLICK_SQUISH_SCALE).abs() <= ICON_ANIM_SETTLE_EPS
                && velocity.abs() <= ICON_ANIM_SETTLE_EPS
            {
                *scale = CLICK_SQUISH_SCALE;
                *velocity = 0.0;
            }
        }
    } else if (*scale - 1.0).abs() > ICON_ANIM_SETTLE_EPS || velocity.abs() > ICON_ANIM_SETTLE_EPS {
        step_1d_spring(
            scale,
            velocity,
            1.0,
            CLICK_RELEASE_STIFFNESS,
            CLICK_RELEASE_DAMPING,
            clamped_dt,
        );
        *scale = scale.clamp(0.78, 1.14);
        if (*scale - 1.0).abs() <= ICON_ANIM_SETTLE_EPS && velocity.abs() <= ICON_ANIM_SETTLE_EPS {
            *scale = 1.0;
            *velocity = 0.0;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PressedDockTarget {
    Start,
    App(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DockHoverTarget {
    None,
    Start,
    App(usize),
    Chevron,
    HiddenIcons,
    QuickSettings,
    NotificationCenter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TooltipItem {
    Start,
    App(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayTooltipTarget {
    Network,
    Volume,
    Battery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayContextTarget {
    Network,
    Volume,
    Battery,
    Clock,
    Bell,
}

#[derive(Debug, Clone, Default)]
struct DockLayout {
    metrics: DockMetrics,
    pill_rect: D2D_RECT_F,
    start_rect: D2D_RECT_F,
    start_rest_center_x: f32,
    start_divider_x: f32,
    pinned_divider_x: Option<f32>,
    app_rects: Vec<D2D_RECT_F>,
    app_rest_centers_x: Vec<f32>,
    apps_zone_right: f32,
    divider_x: f32,
    chevron_rect: D2D_RECT_F,
    drawer_clip_rect: D2D_RECT_F,
    hidden_icons_rect: D2D_RECT_F,
    quick_settings_rect: D2D_RECT_F,
    network_rect: D2D_RECT_F,
    volume_rect: D2D_RECT_F,
    battery_rect: Option<D2D_RECT_F>,
    drawer_divider_x: f32,
    clock_notify_rect: D2D_RECT_F,
    clock_rect: D2D_RECT_F,
    bell_rect: D2D_RECT_F,
}

impl DockLayout {
    fn hit_test_tray_context(
        &self,
        x: f32,
        y: f32,
        drawer_interactive: bool,
    ) -> Option<TrayContextTarget> {
        if !drawer_interactive {
            return None;
        }
        let hit_bottom = (DOCK_WINDOW_HEIGHT_PX as f32).max(self.pill_rect.bottom);
        if x < self.pill_rect.left - 2.0
            || x > self.pill_rect.right + 2.0
            || y < self.pill_rect.top - 2.0
            || y > hit_bottom + 2.0
        {
            return None;
        }
        let y = y.clamp(self.pill_rect.top + 2.0, self.pill_rect.bottom - 0.5);
        if x < self.drawer_clip_rect.left - 1.0 || x > self.pill_rect.right + 2.0 {
            return None;
        }
        if rect_contains(self.network_rect, x, y) {
            return Some(TrayContextTarget::Network);
        }
        if rect_contains(self.volume_rect, x, y) {
            return Some(TrayContextTarget::Volume);
        }
        if let Some(batt_rc) = self.battery_rect {
            if rect_contains(batt_rc, x, y) {
                return Some(TrayContextTarget::Battery);
            }
        }
        if x >= self.bell_rect.left && x <= self.pill_rect.right + 2.0 && y >= self.bell_rect.top && y <= self.bell_rect.bottom {
            return Some(TrayContextTarget::Bell);
        }
        if rect_contains(self.clock_rect, x, y) {
            return Some(TrayContextTarget::Clock);
        }
        None
    }

    fn hit_test(&self, x: f32, y: f32, drawer_interactive: bool) -> DockHoverTarget {
        // Fitts's Law vertical & edge tolerance so right-side chevron/tray/bell clicks never miss.
        let hit_bottom = (DOCK_WINDOW_HEIGHT_PX as f32).max(self.pill_rect.bottom);
        if x < self.pill_rect.left - 2.0
            || x > self.pill_rect.right + 2.0
            || y < self.pill_rect.top - 2.0
            || y > hit_bottom + 2.0
        {
            return DockHoverTarget::None;
        }
        let y = y.clamp(self.pill_rect.top + 2.0, self.pill_rect.bottom - 0.5);
        if rect_contains(self.start_rect, x, y) {
            return DockHoverTarget::Start;
        }
        for (idx, &rc) in self.app_rects.iter().enumerate() {
            if rect_contains(rc, x, y) {
                return DockHoverTarget::App(idx);
            }
        }
        let chevron_right_tol = if drawer_interactive {
            self.chevron_rect.right + 1.0
        } else {
            self.pill_rect.right + 2.0
        };
        if x >= self.chevron_rect.left - 2.0
            && x <= chevron_right_tol
            && y >= self.pill_rect.top
            && y <= self.pill_rect.bottom
        {
            return DockHoverTarget::Chevron;
        }
        if drawer_interactive && x >= self.drawer_clip_rect.left - 1.0 && x <= self.pill_rect.right + 2.0 {
            if x >= self.hidden_icons_rect.left - 1.0 && x <= self.hidden_icons_rect.right + 1.0 {
                return DockHoverTarget::HiddenIcons;
            }
            if x >= self.quick_settings_rect.left - 1.0 && x <= self.quick_settings_rect.right + 2.0 {
                return DockHoverTarget::QuickSettings;
            }
            if x >= self.clock_notify_rect.left - 2.0 && x <= self.pill_rect.right + 2.0 {
                return DockHoverTarget::NotificationCenter;
            }
        }
        DockHoverTarget::None
    }
}

#[inline]
fn rect_contains(rc: D2D_RECT_F, x: f32, y: f32) -> bool {
    rc.right > rc.left
        && rc.bottom > rc.top
        && x >= rc.left
        && x <= rc.right
        && y >= rc.top
        && y <= rc.bottom
}

const fn rgba_u8(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

/// Bouncy underdamped spring (`zeta ≈ 0.61`, smooth elastic overshoot) for the Expandable Tray Drawer.
#[inline]
fn drawer_bouncy_spring_config() -> SpringConfig {
    SpringConfig::new(340.0, 22.5, 1.0)
}

/// Critically damped smooth macOS-style spring for Intellihide slide up/down.
#[inline]
fn visibility_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(280.0, 1.0)
}

/// DirectComposition + Direct2D + DirectWrite transparent GPU renderer dedicated to the Bottom Dock.
/// Field declaration order enforces safe RAII COM teardown.
struct DockRenderer {
    icon_cache: HashMap<isize, Option<ID2D1Bitmap1>>,
    path_icon_cache: HashMap<String, Option<ID2D1Bitmap1>>,
    aumid_icon_cache: HashMap<String, Option<ID2D1Bitmap1>>,
    shadow_brush: ID2D1SolidColorBrush,
    pill_solid_brush: ID2D1SolidColorBrush,
    pill_transparent_brush: ID2D1SolidColorBrush,
    border_solid_brush: ID2D1SolidColorBrush,
    border_transparent_brush: ID2D1SolidColorBrush,
    tooltip_bg_brush: ID2D1SolidColorBrush,
    tooltip_border_brush: ID2D1SolidColorBrush,
    divider_brush: ID2D1SolidColorBrush,
    hover_brush: ID2D1SolidColorBrush,
    fallback_tile_brush: ID2D1SolidColorBrush,
    text_bright_brush: ID2D1SolidColorBrush,
    text_primary_brush: ID2D1SolidColorBrush,
    text_muted_brush: ID2D1SolidColorBrush,
    active_dot_brush: ID2D1SolidColorBrush,
    inactive_dot_brush: ID2D1SolidColorBrush,
    progress_brush: ID2D1SolidColorBrush,
    fluent_chevron_format: IDWriteTextFormat,
    fluent_tray_format: IDWriteTextFormat,
    clock_time_format: IDWriteTextFormat,
    clock_date_format: IDWriteTextFormat,
    initial_format: IDWriteTextFormat,
    tooltip_format: IDWriteTextFormat,
    tray_tooltip_format: IDWriteTextFormat,
    dwrite_factory: IDWriteFactory,
    target_bitmap: Option<ID2D1Bitmap1>,
    d2d_context: ID2D1DeviceContext,
    _dcomp_visual: IDCompositionVisual,
    _dcomp_target: IDCompositionTarget,
    swap_chain: IDXGISwapChain1,
    width_px: u32,
    height_px: u32,
    dpi_scale: f32,
    gpu: Rc<SharedGpuContext>,
}

impl DockRenderer {
    fn new(
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi_scale: f32,
        gpu: Rc<SharedGpuContext>,
    ) -> Result<Self, String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let dpi_scale = dpi_scale.clamp(0.75, 4.0);

        let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width_px,
            Height: height_px,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };

        let swap_chain: IDXGISwapChain1 = unsafe {
            gpu.dxgi_factory
                .CreateSwapChainForComposition(&gpu.d3d_device, &swap_desc, None)
        }
        .map_err(|err| format!("Dock CreateSwapChainForComposition failed: {err}"))?;

        let dcomp_target: IDCompositionTarget =
            unsafe { gpu.dcomp_device.CreateTargetForHwnd(hwnd, true) }
                .map_err(|err| format!("Dock CreateTargetForHwnd failed: {err}"))?;
        let dcomp_visual: IDCompositionVisual = unsafe { gpu.dcomp_device.CreateVisual() }
            .map_err(|err| format!("Dock CreateVisual failed: {err}"))?;
        unsafe { dcomp_visual.SetContent(&swap_chain) }
            .map_err(|err| format!("Dock SetContent failed: {err}"))?;
        unsafe { dcomp_target.SetRoot(&dcomp_visual) }
            .map_err(|err| format!("Dock SetRoot failed: {err}"))?;
        unsafe { gpu.dcomp_device.Commit() }.map_err(|err| format!("Dock Commit failed: {err}"))?;

        let d2d_context: ID2D1DeviceContext =
            unsafe { gpu.d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
                .map_err(|err| format!("Dock CreateDeviceContext failed: {err}"))?;

        // Scale Direct2D DIP space by the monitor's effective DPI so pill geometry, icons,
        // and typography render razor-sharp and proportionally sized on every display.
        let dpi = 96.0 * dpi_scale;
        unsafe {
            d2d_context.SetDpi(dpi, dpi);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let target_bitmap = create_target_bitmap(&d2d_context, &swap_chain)?;
        unsafe { d2d_context.SetTarget(&target_bitmap) };

        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|err| format!("Dock DWriteCreateFactory failed: {err}"))?;

        let fluent_chevron_format = create_text_format_with_family(
            &dwrite_factory,
            w!("Segoe Fluent Icons"),
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        let fluent_tray_format = create_text_format_with_family(
            &dwrite_factory,
            w!("Segoe Fluent Icons"),
            14.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        let clock_time_format = create_text_format(
            &dwrite_factory,
            11.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
        let clock_date_format = create_text_format(
            &dwrite_factory,
            9.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
        let initial_format = create_text_format(
            &dwrite_factory,
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        let tooltip_format = create_text_format(
            &dwrite_factory,
            11.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        let tray_tooltip_format = create_multiline_text_format(
            &dwrite_factory,
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        let mk_brush = |c: D2D1_COLOR_F| -> Result<ID2D1SolidColorBrush, String> {
            unsafe { d2d_context.CreateSolidColorBrush(&c, None) }
                .map_err(|err| format!("Dock CreateSolidColorBrush failed: {err}"))
        };

        Ok(Self {
            icon_cache: HashMap::new(),
            path_icon_cache: HashMap::new(),
            aumid_icon_cache: HashMap::new(),
            shadow_brush: mk_brush(rgba_u8(0, 0, 0, 0.25))?,
            pill_solid_brush: mk_brush(rgba_u8(0x16, 0x16, 0x1B, 0.96))?,
            pill_transparent_brush: mk_brush(rgba_u8(0x1E, 0x1E, 0x24, 0.80))?,
            border_solid_brush: mk_brush(rgba_u8(0xFF, 0xFF, 0xFF, 0.12))?,
            border_transparent_brush: mk_brush(rgba_u8(0xFF, 0xFF, 0xFF, 0.14))?,
            tooltip_bg_brush: mk_brush(rgba_u8(0x14, 0x14, 0x1A, 0.94))?,
            tooltip_border_brush: mk_brush(rgba_u8(0xFF, 0xFF, 0xFF, 0.16))?,
            divider_brush: mk_brush(rgba_u8(0xFF, 0xFF, 0xFF, 0.12))?,
            hover_brush: mk_brush(rgba_u8(0xFF, 0xFF, 0xFF, 0.10))?,
            fallback_tile_brush: mk_brush(rgba_u8(0xFF, 0xFF, 0xFF, 0.14))?,
            text_bright_brush: mk_brush(rgba_u8(0xF5, 0xF7, 0xFC, 0.98))?,
            text_primary_brush: mk_brush(rgba_u8(0xD4, 0xD8, 0xE2, 0.92))?,
            text_muted_brush: mk_brush(rgba_u8(0x71, 0x76, 0x84, 0.85))?,
            active_dot_brush: mk_brush(rgba_u8(0xF0, 0xF5, 0xFF, 0.98))?,
            inactive_dot_brush: mk_brush(rgba_u8(0xF0, 0xF5, 0xFF, 0.68))?,
            progress_brush: mk_brush(rgba_u8(0x22, 0xC5, 0x5E, 0.90))?,
            fluent_chevron_format,
            fluent_tray_format,
            clock_time_format,
            clock_date_format,
            initial_format,
            tooltip_format,
            tray_tooltip_format,
            dwrite_factory,
            target_bitmap: Some(target_bitmap),
            d2d_context,
            _dcomp_visual: dcomp_visual,
            _dcomp_target: dcomp_target,
            swap_chain,
            width_px,
            height_px,
            dpi_scale,
            gpu,
        })
    }

    fn resize(&mut self, width_px: u32, height_px: u32, dpi_scale: f32) -> Result<(), String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let dpi_scale = dpi_scale.clamp(0.75, 4.0);
        if (self.dpi_scale - dpi_scale).abs() > 0.001 {
            self.dpi_scale = dpi_scale;
            let dpi = 96.0 * dpi_scale;
            unsafe { self.d2d_context.SetDpi(dpi, dpi) };
        }
        if self.width_px == width_px && self.height_px == height_px {
            return Ok(());
        }

        unsafe { self.d2d_context.SetTarget(None::<&ID2D1Image>) };
        self.target_bitmap = None;

        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                width_px,
                height_px,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }
        .map_err(|err| format!("Dock ResizeBuffers failed: {err}"))?;

        let target = create_target_bitmap(&self.d2d_context, &self.swap_chain)?;
        unsafe { self.d2d_context.SetTarget(&target) };
        self.target_bitmap = Some(target);
        self.width_px = width_px;
        self.height_px = height_px;
        unsafe { self.gpu.dcomp_device.Commit() }
            .map_err(|err| format!("Dock Commit after resize failed: {err}"))?;
        Ok(())
    }

    /// Populates missing icon bitmaps in the renderer caches. Returns `true` if any item
    /// transitioned from no cached bitmap to a newly loaded `Some(ID2D1Bitmap1)` so callers
    /// can trigger an immediate redraw without waiting for pointer hover.
    fn warm_icons(&mut self, apps: &[DockAppItem]) -> bool {
        if self.icon_cache.len() > 64 {
            self.icon_cache.retain(|&key, _| {
                apps.iter()
                    .any(|a| a.hwnd.is_some_and(|h| (h.0 as isize) == key))
            });
        }
        if self.path_icon_cache.len() > 64 {
            self.path_icon_cache.retain(|path_key, _| {
                apps.iter().any(|a| {
                    matches!(&a.kind, DockSlotKind::Pinned { path_key: pk, .. } if pk == path_key)
                })
            });
        }
        if self.aumid_icon_cache.len() > 64 {
            self.aumid_icon_cache.retain(|aumid_key, _| {
                apps.iter().any(|a| a.aumid_pair().1 == Some(aumid_key.as_str()))
            });
        }

        let mut loaded_any = false;
        for app in apps {
            // Stage 1: UWP / Microsoft Store / MSIX app — ALWAYS check `aumid` FIRST (both Running
            // and Pinned-only) and cache under `aumid_key` via `shell:AppsFolder\<AUMID>`.
            let has_aumid = if let (Some(aumid), Some(aumid_key)) = app.aumid_pair() {
                if !self.aumid_icon_cache.contains_key(aumid_key) {
                    let bmp = load_aumid_icon_bitmap(&self.d2d_context, aumid).ok();
                    if bmp.is_some() {
                        loaded_any = true;
                    }
                    self.aumid_icon_cache.insert(aumid_key.to_owned(), bmp);
                }
                true
            } else {
                false
            };

            // Stage 2 (Pinned Win32 / .lnk fallback): ONLY when `aumid` is `None`, extract from
            // `path` (`IShellItemImageFactory` -> `SHGetFileInfoW`). Never touch `WindowsApps`
            // paths when `aumid` is present, and never cache `ApplicationFrameHost.exe` by path.
            if !has_aumid {
                if let DockSlotKind::Pinned { path, path_key, .. } = &app.kind {
                    let is_app_frame_host_path =
                        extract_exe_filename_lower(path) == "applicationframehost.exe";
                    if !path_key.is_empty()
                        && !is_app_frame_host_path
                        && !self.path_icon_cache.contains_key(path_key)
                    {
                        let bmp =
                            load_path_shell_icon_bitmap(&self.d2d_context, path).ok().or_else(
                                || {
                                    let wide: Vec<u16> =
                                        path.encode_utf16().chain(std::iter::once(0)).collect();
                                    extract_exe_hicon(&wide).and_then(|icon| {
                                        hicon_to_d2d_bitmap(&self.d2d_context, icon.hicon()).ok()
                                    })
                                },
                            );
                        if bmp.is_some() {
                            loaded_any = true;
                        }
                        self.path_icon_cache.insert(path_key.clone(), bmp);
                    }
                }
            }

            // Stage 3 (Running HWND): skip caching while awaiting UWP child attachment / AUMID retry
            // so `ApplicationFrameHost.exe`'s generic host icon is never cached permanently.
            if let Some(hwnd) = app.hwnd {
                let key = hwnd.0 as isize;
                let has_aumid_bmp = app
                    .aumid_pair()
                    .1
                    .and_then(|ak| self.aumid_icon_cache.get(ak))
                    .is_some_and(Option::is_some);
                if key != 0
                    && !has_aumid_bmp
                    && app.next_icon_retry_at.is_none()
                    && !self.icon_cache.contains_key(&key)
                {
                    let bmp = load_running_window_icon_bitmap(&self.d2d_context, hwnd);
                    if bmp.is_some() {
                        loaded_any = true;
                    }
                    self.icon_cache.insert(key, bmp);
                }
            }
        }
        loaded_any
    }

    #[allow(clippy::too_many_arguments)]
    fn render_frame(
        &self,
        theme: DockTheme,
        _frosted_backdrop_active: bool,
        visibility: f32,
        drawer_progress: f32,
        drawer_expanded: bool,
        is_overflow_open: bool,
        start_scale: f32,
        start_click_scale: f32,
        start_hover_progress: f32,
        layout: &DockLayout,
        apps: &[DockAppItem],
        hover: DockHoverTarget,
        tooltip_item: Option<TooltipItem>,
        tooltip_alpha: f32,
        active_tray_tooltip: Option<TrayTooltipTarget>,
        status: &SystemStatusSnapshot,
        clock_time_utf16: &[u16],
        clock_date_utf16: &[u16],
        explorer_progress: ExplorerProgressRender,
        magnify_icons: bool,
        wait_for_vblank: bool,
    ) -> Result<(), String> {
        let vis = visibility.clamp(0.0, 1.0);
        let transparent_clear = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        // SAFETY: Standard Direct2D BeginDraw -> clear transparent -> draw pill/icons/drawer -> EndDraw.
        unsafe {
            self.d2d_context.BeginDraw();
            self.d2d_context.Clear(Some(&transparent_clear));

            if vis > 0.005 && layout.pill_rect.right > layout.pill_rect.left {
                let pill_rc = layout.pill_rect;

                // Configure foreground/dot/divider/tooltip brush palette for the active theme.
                match theme {
                    DockTheme::Light => {
                        self.divider_brush.SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.34));
                        self.hover_brush.SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.08));
                        self.fallback_tile_brush
                            .SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.10));
                        self.text_bright_brush
                            .SetColor(&rgba_u8(0x10, 0x12, 0x18, 0.96));
                        self.text_primary_brush
                            .SetColor(&rgba_u8(0x22, 0x25, 0x30, 0.90));
                        self.text_muted_brush
                            .SetColor(&rgba_u8(0x56, 0x5B, 0x68, 0.84));
                        self.active_dot_brush
                            .SetColor(&rgba_u8(0x16, 0x18, 0x20, 0.92));
                        self.inactive_dot_brush
                            .SetColor(&rgba_u8(0x16, 0x18, 0x20, 0.48));
                        self.tooltip_bg_brush
                            .SetColor(&rgba_u8(0xF5, 0xF5, 0xF8, 0.95));
                        self.tooltip_border_brush
                            .SetColor(&rgba_u8(0x18, 0x18, 0x1E, 0.16));
                    }
                    DockTheme::Dark | DockTheme::Acrylic | DockTheme::Translucent => {
                        self.divider_brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.38));
                        self.hover_brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.10));
                        self.fallback_tile_brush
                            .SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.14));
                        self.text_bright_brush
                            .SetColor(&rgba_u8(0xF5, 0xF7, 0xFC, 0.98));
                        self.text_primary_brush
                            .SetColor(&rgba_u8(0xD8, 0xDC, 0xE6, 0.94));
                        self.text_muted_brush
                            .SetColor(&rgba_u8(0x88, 0x8E, 0x9E, 0.86));
                        self.active_dot_brush
                            .SetColor(&rgba_u8(0xF0, 0xF5, 0xFF, 0.98));
                        self.inactive_dot_brush
                            .SetColor(&rgba_u8(0xF0, 0xF5, 0xFF, 0.68));
                        self.tooltip_bg_brush
                            .SetColor(&rgba_u8(0x14, 0x14, 0x1A, 0.94));
                        self.tooltip_border_brush
                            .SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.16));
                    }
                }

                // Draw pill shadow + capsule body (skipped completely in `DockTheme::Translucent`).
                if theme != DockTheme::Translucent {
                    // Soft 2-layer drop shadow behind the floating pill.
                    let pill_radius = layout.metrics.pill_corner_radius;
                    self.shadow_brush.SetOpacity(0.14 * vis);
                    let shadow_outer = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill_rc.left - 3.0,
                            top: pill_rc.top + 4.0,
                            right: pill_rc.right + 3.0,
                            bottom: pill_rc.bottom + 7.0,
                        },
                        radiusX: pill_radius + 3.0,
                        radiusY: pill_radius + 3.0,
                    };
                    self.d2d_context
                        .FillRoundedRectangle(&shadow_outer, &self.shadow_brush);

                    self.shadow_brush.SetOpacity(0.22 * vis);
                    let shadow_inner = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill_rc.left - 1.0,
                            top: pill_rc.top + 2.0,
                            right: pill_rc.right + 1.0,
                            bottom: pill_rc.bottom + 4.0,
                        },
                        radiusX: pill_radius + 1.0,
                        radiusY: pill_radius + 1.0,
                    };
                    self.d2d_context
                        .FillRoundedRectangle(&shadow_inner, &self.shadow_brush);

                    let pill_rr = D2D1_ROUNDED_RECT {
                        rect: pill_rc,
                        radiusX: pill_radius,
                        radiusY: pill_radius,
                    };
                    let border_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill_rc.left + 0.5,
                            top: pill_rc.top + 0.5,
                            right: pill_rc.right - 0.5,
                            bottom: pill_rc.bottom - 0.5,
                        },
                        radiusX: pill_radius - 0.5,
                        radiusY: pill_radius - 0.5,
                    };

                    match theme {
                        DockTheme::Dark => {
                            self.pill_solid_brush
                                .SetColor(&rgba_u8(0x14, 0x14, 0x16, 0.82));
                            self.border_solid_brush
                                .SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.12));
                            self.pill_solid_brush.SetOpacity(vis);
                            self.border_solid_brush.SetOpacity(vis);
                            self.d2d_context
                                .FillRoundedRectangle(&pill_rr, &self.pill_solid_brush);
                            self.d2d_context.DrawRoundedRectangle(
                                &border_rr,
                                &self.border_solid_brush,
                                1.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                        }
                        DockTheme::Light => {
                            self.pill_solid_brush
                                .SetColor(&rgba_u8(0xF2, 0xF2, 0xF5, 0.85));
                            self.border_solid_brush
                                .SetColor(&rgba_u8(0x18, 0x18, 0x1E, 0.14));
                            self.pill_solid_brush.SetOpacity(vis);
                            self.border_solid_brush.SetOpacity(vis);
                            self.d2d_context
                                .FillRoundedRectangle(&pill_rr, &self.pill_solid_brush);
                            self.d2d_context.DrawRoundedRectangle(
                                &border_rr,
                                &self.border_solid_brush,
                                1.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                        }
                        DockTheme::Acrylic => {
                            // Translucent acrylic glass (pure Direct2D inside `WS_EX_NOREDIRECTIONBITMAP`
                            // so rounded corners stay crisp with zero rectangular blur bleed or 144fps stutter):
                            // 1. Neutral translucent frosted tint readable over both light & dark wallpapers.
                            self.pill_transparent_brush
                                .SetColor(&rgba_u8(0x1C, 0x1E, 0x26, 0.56));
                            self.pill_transparent_brush.SetOpacity(vis);
                            self.d2d_context
                                .FillRoundedRectangle(&pill_rr, &self.pill_transparent_brush);

                            // 2. Soft top-edge inner highlight gradient (white ~11% -> 0% over top 36% height),
                            // replacing the harsh mid-height glossy split.
                            let top_h = (pill_rc.bottom - pill_rc.top) * 0.36;
                            let stops = [
                                D2D1_GRADIENT_STOP {
                                    position: 0.0,
                                    color: rgba_u8(0xFF, 0xFF, 0xFF, 0.11 * vis),
                                },
                                D2D1_GRADIENT_STOP {
                                    position: 1.0,
                                    color: rgba_u8(0xFF, 0xFF, 0xFF, 0.0),
                                },
                            ];
                            if let Ok(stop_col) = ID2D1RenderTarget::CreateGradientStopCollection(
                                &self.d2d_context,
                                &stops,
                                D2D1_GAMMA_2_2,
                                D2D1_EXTEND_MODE_CLAMP,
                            ) {
                                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                    startPoint: Vector2 {
                                        x: pill_rc.left,
                                        y: pill_rc.top,
                                    },
                                    endPoint: Vector2 {
                                        x: pill_rc.left,
                                        y: pill_rc.top + top_h,
                                    },
                                };
                                if let Ok(grad_brush) = self
                                    .d2d_context
                                    .CreateLinearGradientBrush(&props, None, &stop_col)
                                {
                                    self.d2d_context
                                        .FillRoundedRectangle(&pill_rr, &grad_brush);
                                }
                            }

                            // 3. Soft 1px hairline outer border (white ~16% opacity).
                            self.border_transparent_brush
                                .SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.16));
                            self.border_transparent_brush.SetOpacity(vis);
                            self.d2d_context.DrawRoundedRectangle(
                                &border_rr,
                                &self.border_transparent_brush,
                                1.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                        }
                        DockTheme::Translucent => {}
                    }
                }

                self.divider_brush.SetOpacity(vis);
                self.text_bright_brush.SetOpacity(vis);
                self.text_primary_brush.SetOpacity(vis);
                self.text_muted_brush.SetOpacity(vis);
                self.fallback_tile_brush.SetOpacity(vis);

                // Fixed bottom baseline inside pill so magnified icons rise smoothly above pill.
                let icon_base_size = layout.metrics.icon_base_size;
                let pill_h = (pill_rc.bottom - pill_rc.top).max(16.0);
                let icon_baseline_y = pill_rc.bottom - ((pill_h - icon_base_size) * 0.5 + 1.0);
                let div_pad_y = (pill_h * 0.20).clamp(9.0, 14.0);
                let div_top = pill_rc.top + div_pad_y;
                let div_bottom = pill_rc.bottom - div_pad_y;
                let div_w = 1.25_f32;
                let draw_divider = |ctx: &ID2D1DeviceContext, x: f32, brush: &ID2D1SolidColorBrush| {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x,
                            top: div_top,
                            right: x + div_w,
                            bottom: div_bottom,
                        },
                        radiusX: div_w * 0.5,
                        radiusY: div_w * 0.5,
                    };
                    ctx.FillRoundedRectangle(&rr, brush);
                };
                let mut tooltip_anchor: Option<(f32, f32, &[u16])> = None;

                // --- 0. Windows 11 Start Button (blue 2x2 vector gradient) + Divider ---
                {
                    let start_cx = (layout.start_rect.left + layout.start_rect.right) * 0.5;
                    let start_base_size = icon_base_size * start_scale;
                    let start_base_top = icon_baseline_y - start_base_size;
                    let start_cy = start_base_top + start_base_size * 0.5;
                    let start_draw_size = start_base_size * start_click_scale;
                    let start_icon_rc = D2D_RECT_F {
                        left: start_cx - start_draw_size * 0.5,
                        top: start_cy - start_draw_size * 0.5,
                        right: start_cx + start_draw_size * 0.5,
                        bottom: start_cy + start_draw_size * 0.5,
                    };
                    draw_windows_start_logo(
                        &self.d2d_context,
                        start_icon_rc,
                        start_hover_progress,
                        vis,
                        &self.text_bright_brush,
                    );

                    if tooltip_item == Some(TooltipItem::Start) {
                        const START_LABEL_UTF16: &[u16] = &[
                            b'S' as u16,
                            b't' as u16,
                            b'a' as u16,
                            b'r' as u16,
                            b't' as u16,
                        ];
                        tooltip_anchor = Some((start_cx, start_base_top, START_LABEL_UTF16));
                    }

                    draw_divider(&self.d2d_context, layout.start_divider_x, &self.divider_brush);
                }

                // --- 1. Pinned Apps + optional Divider + Unpinned Running Apps ---
                if let Some(pin_div_x) = layout.pinned_divider_x {
                    draw_divider(&self.d2d_context, pin_div_x, &self.divider_brush);
                }

                for (idx, (app, &slot_rc)) in apps.iter().zip(layout.app_rects.iter()).enumerate() {
                    let item_opacity = app.opacity.clamp(0.0, 1.0);
                    if item_opacity <= 0.01 || app.slot_weight <= 0.01 {
                        continue;
                    }
                    let hp = if magnify_icons {
                        app.hover_progress.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let eff_scale = if magnify_icons { app.scale } else { 1.0 };
                    let icon_cx = (slot_rc.left + slot_rc.right) * 0.5;
                    let base_icon_size = icon_base_size * eff_scale;
                    let base_icon_bottom = icon_baseline_y + app.lift_y + app.entry_y;
                    let base_icon_top = base_icon_bottom - base_icon_size;
                    let icon_cy = (base_icon_top + base_icon_bottom) * 0.5;
                    let draw_size = base_icon_size * app.click_scale;
                    let icon_rc = D2D_RECT_F {
                        left: icon_cx - draw_size * 0.5,
                        top: icon_cy - draw_size * 0.5,
                        right: icon_cx + draw_size * 0.5,
                        bottom: icon_cy + draw_size * 0.5,
                    };

                    if tooltip_item == Some(TooltipItem::App(idx))
                        && app.lifecycle != DockItemLifecycle::Exiting
                    {
                        tooltip_anchor = Some((icon_cx, base_icon_top, &app.title_utf16));
                    }

                    let base_alpha = vis * item_opacity;
                    let icon_alpha = if app.hwnd.is_some() && app.is_minimized {
                        0.65 * base_alpha
                    } else {
                        base_alpha
                    };

                    // File Explorer copy/move/delete progress tile & bottom bar (Windows Taskbar style).
                    if explorer_progress.alpha > 0.01 && is_explorer_dock_item(app) {
                        let p_alpha = explorer_progress.alpha.clamp(0.0, 1.0) * base_alpha;
                        let frac = explorer_progress.fraction.clamp(0.0, 1.0);
                        let pad = 3.5;
                        let tile_rc = D2D_RECT_F {
                            left: icon_rc.left - pad,
                            top: icon_rc.top - pad,
                            right: icon_rc.right + pad,
                            bottom: icon_rc.bottom + pad,
                        };
                        let tile_w = (tile_rc.right - tile_rc.left).max(1.0);
                        let tile_rr = D2D1_ROUNDED_RECT {
                            rect: tile_rc,
                            radiusX: 7.0,
                            radiusY: 7.0,
                        };
                        let is_light = matches!(theme, DockTheme::Light);

                        // Subtle track tile behind the icon.
                        let track_color = if is_light {
                            rgba_u8(0x14, 0x16, 0x1E, 0.07 * p_alpha)
                        } else {
                            rgba_u8(0xFF, 0xFF, 0xFF, 0.08 * p_alpha)
                        };
                        self.progress_brush.SetColor(&track_color);
                        self.d2d_context
                            .FillRoundedRectangle(&tile_rr, &self.progress_brush);

                        let (r, g, b) = match explorer_progress.status {
                            ExplorerProgressStatus::Normal => {
                                if is_light {
                                    (0x16, 0xA3, 0x4A)
                                } else {
                                    (0x22, 0xC5, 0x5E)
                                }
                            }
                            ExplorerProgressStatus::Paused => (0xF5, 0x9E, 0x0B),
                            ExplorerProgressStatus::Error => (0xEF, 0x44, 0x44),
                        };

                        // Translucent horizontal fill inside the tile behind the Explorer icon.
                        let fill_w = (tile_w * frac).max(if frac > 0.005 { 4.0 } else { 0.0 });
                        if fill_w > 0.5 {
                            let fill_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: tile_rc.left,
                                    top: tile_rc.top,
                                    right: (tile_rc.left + fill_w).min(tile_rc.right),
                                    bottom: tile_rc.bottom,
                                },
                                radiusX: 7.0,
                                radiusY: 7.0,
                            };
                            let fill_opacity = if is_light { 0.24 } else { 0.26 } * p_alpha;
                            self.progress_brush
                                .SetColor(&rgba_u8(r, g, b, fill_opacity));
                            self.d2d_context
                                .FillRoundedRectangle(&fill_rr, &self.progress_brush);
                        }

                        // Crisp bottom horizontal progress strip inside the tile edge.
                        let bar_h = 2.8;
                        let bar_inset = 2.0;
                        let bar_max_w = (tile_w - bar_inset * 2.0).max(1.0);
                        let bar_w = (bar_max_w * frac).max(if frac > 0.005 { 3.0 } else { 0.0 });
                        if bar_w > 0.5 {
                            let bar_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: tile_rc.left + bar_inset,
                                    top: tile_rc.bottom - bar_h - 1.0,
                                    right: (tile_rc.left + bar_inset + bar_w)
                                        .min(tile_rc.right - bar_inset),
                                    bottom: tile_rc.bottom - 1.0,
                                },
                                radiusX: bar_h * 0.5,
                                radiusY: bar_h * 0.5,
                            };
                            self.progress_brush
                                .SetColor(&rgba_u8(r, g, b, 0.94 * p_alpha));
                            self.d2d_context
                                .FillRoundedRectangle(&bar_rr, &self.progress_brush);
                        }
                    }

                    // Icon lookup priority: AUMID Shell image (UWP/Store) -> Pinned exe/.lnk path -> HWND icon.
                    let aumid_bmp = app
                        .aumid_pair()
                        .1
                        .and_then(|ak| self.aumid_icon_cache.get(ak))
                        .and_then(|opt| opt.as_ref());
                    let path_bmp = match &app.kind {
                        DockSlotKind::Pinned { path_key, .. } => self
                            .path_icon_cache
                            .get(path_key)
                            .and_then(|opt| opt.as_ref()),
                        DockSlotKind::Unpinned { .. } => None,
                    };
                    let hwnd_bmp = app.hwnd.and_then(|h| {
                        self.icon_cache
                            .get(&(h.0 as isize))
                            .and_then(|opt| opt.as_ref())
                    });
                    let cached_bmp = aumid_bmp.or(path_bmp).or(hwnd_bmp);

                    if let Some(bmp) = cached_bmp {
                        self.d2d_context.DrawBitmap(
                            bmp,
                            Some(&icon_rc),
                            icon_alpha,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        );
                    } else {
                        self.fallback_tile_brush.SetOpacity(base_alpha);
                        self.text_primary_brush.SetOpacity(base_alpha);
                        let tile = D2D1_ROUNDED_RECT {
                            rect: icon_rc,
                            radiusX: 7.0,
                            radiusY: 7.0,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&tile, &self.fallback_tile_brush);
                        self.d2d_context.DrawText(
                            &app.initial_utf16,
                            &self.initial_format,
                            &icon_rc,
                            &self.text_primary_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                        self.fallback_tile_brush.SetOpacity(vis);
                        self.text_primary_brush.SetOpacity(vis);
                    }

                    // Multi-Dot running indicator beneath the icon: 1 dot (1 window), 2 dots (2 windows),
                    // or max 3 dots (3+ windows), centered horizontally and tracking hover magnification.
                    if app.hwnd.is_some() {
                        let dot_count = app.windows.len().clamp(1, 3);
                        let dot_y = pill_rc.bottom - 5.5;
                        let dot_r = 1.8_f32; // 3.6 px diameter
                        let dot_gap = 3.4_f32;
                        let step = dot_r * 2.0 + dot_gap;
                        let total_w = (dot_count as f32 - 1.0) * step;
                        let start_x = icon_cx - total_w * 0.5;
                        let active_idx = if dot_count == 3 { 1 } else { 0 };
                        let dim_opacity = (0.48 + 0.14 * hp) * base_alpha;

                        self.active_dot_brush.SetOpacity(base_alpha);
                        self.inactive_dot_brush.SetOpacity(dim_opacity);

                        for i in 0..dot_count {
                            let dx = start_x + (i as f32) * step;
                            let dot = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: dx - dot_r,
                                    top: dot_y - dot_r,
                                    right: dx + dot_r,
                                    bottom: dot_y + dot_r,
                                },
                                radiusX: dot_r,
                                radiusY: dot_r,
                            };
                            let brush = if app.is_foreground && i == active_idx {
                                &self.active_dot_brush
                            } else {
                                &self.inactive_dot_brush
                            };
                            self.d2d_context.FillRoundedRectangle(&dot, brush);
                        }
                    }
                }

                // Reset hover brush opacity for chevron & tray buttons.
                self.hover_brush.SetOpacity(vis);

                // --- 2. Vertical Divider before Chevron ---
                draw_divider(&self.d2d_context, layout.divider_x, &self.divider_brush);

                // --- 3. Chevron Toggle Button (Segoe Fluent Icons: `>` E76C / `<` E76B) ---
                if hover == DockHoverTarget::Chevron {
                    let hrr = D2D1_ROUNDED_RECT {
                        rect: layout.chevron_rect,
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    self.d2d_context
                        .FillRoundedRectangle(&hrr, &self.hover_brush);
                }
                let chevron_glyph = if drawer_expanded {
                    w!("\u{E76B}") // ChevronLeft
                } else {
                    w!("\u{E76C}") // ChevronRight
                };
                let chevron_brush = if hover == DockHoverTarget::Chevron || drawer_expanded {
                    &self.text_bright_brush
                } else {
                    &self.text_primary_brush
                };
                self.d2d_context.DrawText(
                    chevron_glyph.as_wide(),
                    &self.fluent_chevron_format,
                    &layout.chevron_rect,
                    chevron_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );

                // --- 4. Expandable Tray Drawer (clipped smoothly to expanding pill region) ---
                let drawer_clip = layout.drawer_clip_rect;
                let drawer_alpha = (drawer_progress.clamp(0.0, 1.0) * vis).clamp(0.0, 1.0);
                if drawer_alpha > 0.01 && drawer_clip.right - drawer_clip.left > 2.0 {
                    self.d2d_context
                        .PushAxisAlignedClip(&drawer_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

                    self.text_bright_brush.SetOpacity(drawer_alpha);
                    self.text_primary_brush.SetOpacity(drawer_alpha);
                    self.text_muted_brush.SetOpacity(drawer_alpha);
                    self.divider_brush.SetOpacity(drawer_alpha);
                    self.hover_brush.SetOpacity(drawer_alpha);

                    // 4a. Hidden Icons button (Segoe Fluent Icons: `^` E70E closed / `v` E70D open)
                    if hover == DockHoverTarget::HiddenIcons {
                        let hrr = D2D1_ROUNDED_RECT {
                            rect: layout.hidden_icons_rect,
                            radiusX: 8.0,
                            radiusY: 8.0,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&hrr, &self.hover_brush);
                    }
                    let caret_glyph = if is_overflow_open {
                        w!("\u{E70D}") // ChevronDown
                    } else {
                        w!("\u{E70E}") // ChevronUp
                    };
                    let caret_brush = if hover == DockHoverTarget::HiddenIcons || is_overflow_open {
                        &self.text_bright_brush
                    } else {
                        &self.text_primary_brush
                    };
                    self.d2d_context.DrawText(
                        caret_glyph.as_wide(),
                        &self.fluent_chevron_format,
                        &layout.hidden_icons_rect,
                        caret_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    // 4b. Dynamic Network, Volume, Battery native Windows 11 Segoe Fluent Icons (`Win + A`)
                    let qs_rc = layout.quick_settings_rect;
                    if hover == DockHoverTarget::QuickSettings {
                        let hrr = D2D1_ROUNDED_RECT {
                            rect: qs_rc,
                            radiusX: 8.0,
                            radiusY: 8.0,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&hrr, &self.hover_brush);
                    }
                    let qs_brush = if hover == DockHoverTarget::QuickSettings {
                        &self.text_bright_brush
                    } else {
                        &self.text_primary_brush
                    };
                    let mut glyph_buf = [0u16; 2];

                    let net_brush = if status.wifi.is_connected() {
                        qs_brush
                    } else {
                        &self.text_muted_brush
                    };
                    let net_slice = status.wifi.fluent_glyph().encode_utf16(&mut glyph_buf);
                    self.d2d_context.DrawText(
                        net_slice,
                        &self.fluent_tray_format,
                        &layout.network_rect,
                        net_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let vol_brush = if status.audio.is_muted() {
                        &self.text_muted_brush
                    } else {
                        qs_brush
                    };
                    let vol_slice = status.audio.fluent_glyph().encode_utf16(&mut glyph_buf);
                    self.d2d_context.DrawText(
                        vol_slice,
                        &self.fluent_tray_format,
                        &layout.volume_rect,
                        vol_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    if let (Some(batt_glyph), Some(batt_rc)) =
                        (status.battery.fluent_glyph(), layout.battery_rect)
                    {
                        let batt_brush = match status.battery {
                            BatteryStatus::Present { charging: true, .. } => {
                                &self.text_bright_brush
                            }
                            _ => qs_brush,
                        };
                        let batt_slice = batt_glyph.encode_utf16(&mut glyph_buf);
                        self.d2d_context.DrawText(
                            batt_slice,
                            &self.fluent_tray_format,
                            &batt_rc,
                            batt_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }

                    // 4c. Vertical divider before Clock/Date + Notification Bell
                    draw_divider(&self.d2d_context, layout.drawer_divider_x, &self.divider_brush);

                    // 4d. 2-line Clock/Date (`11:11` / `12/21/26`) + Notification Bell (`EA8F`, `Win + N`)
                    let cn_rc = layout.clock_notify_rect;
                    if hover == DockHoverTarget::NotificationCenter {
                        let hrr = D2D1_ROUNDED_RECT {
                            rect: cn_rc,
                            radiusX: 7.0,
                            radiusY: 7.0,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&hrr, &self.hover_brush);
                    }
                    let time_rc = D2D_RECT_F {
                        left: cn_rc.left + 2.0,
                        top: cn_rc.top + 1.0,
                        right: cn_rc.right - 22.0,
                        bottom: cn_rc.top + 16.0,
                    };
                    let date_rc = D2D_RECT_F {
                        left: cn_rc.left + 2.0,
                        top: cn_rc.top + 15.0,
                        right: cn_rc.right - 22.0,
                        bottom: cn_rc.bottom - 1.0,
                    };
                    self.d2d_context.DrawText(
                        clock_time_utf16,
                        &self.clock_time_format,
                        &time_rc,
                        &self.text_bright_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    self.d2d_context.DrawText(
                        clock_date_utf16,
                        &self.clock_date_format,
                        &date_rc,
                        &self.text_primary_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    let bell_brush = if hover == DockHoverTarget::NotificationCenter {
                        &self.text_bright_brush
                    } else {
                        &self.text_primary_brush
                    };
                    self.d2d_context.DrawText(
                        w!("\u{EA8F}").as_wide(),
                        &self.fluent_tray_format,
                        &layout.bell_rect,
                        bell_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    self.d2d_context.PopAxisAlignedClip();
                }

                // --- 5. Minimalist Fade-In Tooltip Pill above hovered Start/app icon (rendered in headroom) ---
                let tip_a = (tooltip_alpha.clamp(0.0, 1.0) * vis).clamp(0.0, 1.0);
                if tip_a > 0.01 {
                    if let Some((cx, icon_top, label_utf16)) = tooltip_anchor {
                        let measured_w = measure_tooltip_width(
                            &self.dwrite_factory,
                            &self.tooltip_format,
                            label_utf16,
                        );
                        let tip_w = (measured_w + 20.0).clamp(52.0, 210.0);
                        let win_w = self.width_px as f32;
                        let tip_left =
                            (cx - tip_w * 0.5).clamp(12.0, (win_w - tip_w - 12.0).max(12.0));
                        let float_offset = (1.0 - tooltip_alpha.clamp(0.0, 1.0)) * 3.0;
                        let tip_bottom = (icon_top - TOOLTIP_GAP_ABOVE_ICON + float_offset)
                            .max(TOOLTIP_HEIGHT + 4.0);
                        let tip_rc = D2D_RECT_F {
                            left: tip_left,
                            top: tip_bottom - TOOLTIP_HEIGHT,
                            right: tip_left + tip_w,
                            bottom: tip_bottom,
                        };
                        let tip_rr = D2D1_ROUNDED_RECT {
                            rect: tip_rc,
                            radiusX: 8.0,
                            radiusY: 8.0,
                        };
                        self.tooltip_bg_brush.SetOpacity(tip_a);
                        self.tooltip_border_brush.SetOpacity(tip_a);
                        self.text_bright_brush.SetOpacity(tip_a);
                        self.d2d_context
                            .FillRoundedRectangle(&tip_rr, &self.tooltip_bg_brush);
                        self.d2d_context.DrawRoundedRectangle(
                            &tip_rr,
                            &self.tooltip_border_brush,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );
                        let text_rc = D2D_RECT_F {
                            left: tip_rc.left + 8.0,
                            top: tip_rc.top,
                            right: tip_rc.right - 8.0,
                            bottom: tip_rc.bottom,
                        };
                        self.d2d_context.DrawText(
                            label_utf16,
                            &self.tooltip_format,
                            &text_rc,
                            &self.text_bright_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                // --- 6. Native-Style Multi-Line Tray Hover Tooltip (Network / Sound / Battery) ---
                if let Some(tray_tip) = active_tray_tooltip {
                    let (anchor_rc, tip_text) = match tray_tip {
                        TrayTooltipTarget::Network => {
                            (Some(layout.network_rect), status.network_tooltip.as_str())
                        }
                        TrayTooltipTarget::Volume => {
                            (Some(layout.volume_rect), status.volume_tooltip.as_str())
                        }
                        TrayTooltipTarget::Battery => {
                            (layout.battery_rect, status.battery_tooltip.as_str())
                        }
                    };
                    if let Some(icon_rc) = anchor_rc {
                        if !tip_text.trim().is_empty() {
                            let utf16: Vec<u16> = tip_text.encode_utf16().collect();
                            let (text_w, text_h) = measure_multiline_tooltip_size(
                                &self.dwrite_factory,
                                &self.tray_tooltip_format,
                                &utf16,
                                260.0,
                            );
                            let pad_x = 10.0_f32;
                            let pad_y = 6.0_f32;
                            let tip_w = (text_w + 2.0 * pad_x).clamp(64.0, 280.0);
                            let tip_h = (text_h + 2.0 * pad_y).clamp(24.0, 52.0);
                            let cx = (icon_rc.left + icon_rc.right) * 0.5;
                            let win_w = self.width_px as f32;
                            let tip_left =
                                (cx - tip_w * 0.5).clamp(12.0, (win_w - tip_w - 12.0).max(12.0));
                            let tip_bottom = (layout.pill_rect.top - 8.0).max(tip_h + 4.0);
                            let tip_top = (tip_bottom - tip_h).max(4.0);
                            let tip_rc = D2D_RECT_F {
                                left: tip_left,
                                top: tip_top,
                                right: tip_left + tip_w,
                                bottom: tip_bottom,
                            };
                            let text_rc = D2D_RECT_F {
                                left: tip_rc.left + pad_x,
                                top: tip_rc.top + pad_y,
                                right: tip_rc.right - pad_x,
                                bottom: tip_rc.bottom - pad_y,
                            };
                            let tip_rr = D2D1_ROUNDED_RECT {
                                rect: tip_rc,
                                radiusX: 9.0,
                                radiusY: 9.0,
                            };
                            let bg_brush = match theme {
                                DockTheme::Dark
                                | DockTheme::Light
                                | DockTheme::Translucent => &self.tooltip_bg_brush,
                                DockTheme::Acrylic => {
                                    self.tooltip_bg_brush
                                        .SetColor(&rgba_u8(0x1C, 0x1E, 0x26, 0.78));
                                    &self.tooltip_bg_brush
                                }
                            };
                            bg_brush.SetOpacity(vis);
                            self.tooltip_border_brush.SetOpacity(vis);
                            self.text_bright_brush.SetOpacity(vis);
                            self.d2d_context.FillRoundedRectangle(&tip_rr, bg_brush);
                            self.d2d_context.DrawRoundedRectangle(
                                &tip_rr,
                                &self.tooltip_border_brush,
                                1.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                            self.d2d_context.DrawText(
                                &utf16,
                                &self.tray_tooltip_format,
                                &text_rc,
                                &self.text_bright_brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                }
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("Dock ID2D1DeviceContext::EndDraw failed: {err}"))?;
        }

        // Present premultiplied transparent frame via DirectComposition.
        let present_hr = unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) };
        if present_hr.is_err() {
            tracing::debug!(?present_hr, "Dock IDXGISwapChain1::Present returned non-ok");
        }
        unsafe { self.gpu.dcomp_device.Commit() }
            .map_err(|err| format!("Dock IDCompositionDevice::Commit failed: {err}"))?;
        if wait_for_vblank {
            let _ = unsafe { DwmFlush() };
        }

        Ok(())
    }
}

/// Crisp Windows 11 blue Start logo (symmetric 2x2 grid with diagonal cyan-to-blue gradient)
/// drawn in Direct2D so it stays razor-sharp at every DPI scale.
unsafe fn draw_windows_start_logo(
    ctx: &ID2D1DeviceContext,
    icon_rc: D2D_RECT_F,
    hover_progress: f32,
    opacity: f32,
    fallback_brush: &ID2D1SolidColorBrush,
) {
    let w = (icon_rc.right - icon_rc.left).max(4.0);
    let h = (icon_rc.bottom - icon_rc.top).max(4.0);
    let inset_x = w * 0.19;
    let inset_y = h * 0.19;
    let grid_left = icon_rc.left + inset_x;
    let grid_top = icon_rc.top + inset_y;
    let grid_w = (w - 2.0 * inset_x).max(4.0);
    let grid_h = (h - 2.0 * inset_y).max(4.0);
    let gap = (grid_w * 0.11).clamp(1.6, 2.8);
    let cell_w = (grid_w - gap) * 0.5;
    let cell_h = (grid_h - gap) * 0.5;
    let radius = (cell_w * 0.14).clamp(1.0, 1.8);

    let hp = hover_progress.clamp(0.0, 1.0);
    let boost = (hp * 16.0).round() as u8;
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: rgba_u8(
                0x4C_u8.saturating_add(boost),
                0xC2_u8.saturating_add(boost),
                0xFF,
                opacity.clamp(0.0, 1.0),
            ),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: rgba_u8(
                0x00_u8.saturating_add(boost / 2),
                0x67_u8.saturating_add(boost),
                0xC0_u8.saturating_add(boost),
                opacity.clamp(0.0, 1.0),
            ),
        },
    ];

    let grad_brush = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            ctx,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )
        .ok()
        .and_then(|stop_col| {
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    x: grid_left,
                    y: grid_top,
                },
                endPoint: Vector2 {
                    x: grid_left + grid_w,
                    y: grid_top + grid_h,
                },
            };
            ctx.CreateLinearGradientBrush(&props, None, &stop_col).ok()
        })
    };

    for row in 0..2 {
        for col in 0..2 {
            let l = grid_left + (col as f32) * (cell_w + gap);
            let t = grid_top + (row as f32) * (cell_h + gap);
            let cell = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: l,
                    top: t,
                    right: l + cell_w,
                    bottom: t + cell_h,
                },
                radiusX: radius,
                radiusY: radius,
            };
            if let Some(ref gb) = grad_brush {
                unsafe { ctx.FillRoundedRectangle(&cell, gb) };
            } else {
                unsafe { ctx.FillRoundedRectangle(&cell, fallback_brush) };
            }
        }
    }
}

/// RAII owner for the Dock `HWND` declared LAST in [`FloatingDock`] so `DockRenderer`
/// (Direct2D / DirectComposition / DXGI swapchain) always tears down BEFORE `DestroyWindow`.
struct DockHwndGuard(HWND);

impl Drop for DockHwndGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
            }
            if let Err(err) = unsafe { DestroyWindow(self.0) } {
                tracing::warn!(error = %err, "DestroyWindow(Dock) returned an error during cleanup");
            } else {
                tracing::debug!("Destroyed Intellihide Floating Bottom Dock window");
            }
        }
    }
}

/// Persistent Intellihide Floating Bottom Dock with an expandable bouncy-spring Tray Drawer.
pub struct FloatingDock {
    renderer: DockRenderer,
    config: AppConfig,
    config_path: PathBuf,
    last_config_mtime: Option<SystemTime>,
    taskbar_pins: Vec<PinnedApp>,
    taskbar_pins_sig: Option<TaskbarPinsSignature>,
    status_monitor: SystemStatusMonitor,
    status: SystemStatusSnapshot,
    clock_time: String,
    clock_date: String,
    clock_time_utf16: Vec<u16>,
    clock_date_utf16: Vec<u16>,
    apps: Vec<DockAppItem>,
    /// Sticky `HWND -> AUMID` cache so minimizing an `ApplicationFrameHost.exe` UWP window
    /// (which temporarily detaches its `CoreWindow` child) never downgrades its AUMID/icon to `None`.
    hwnd_aumid_cache: HashMap<isize, String>,
    /// Tracks the last active `HWND` per grouped Dock slot (`stable_key`) for smart group click focus.
    last_active_group_hwnd: HashMap<String, HWND>,
    /// Tracks running non-maximized HWNDs that already received native `DWMWCP_ROUND`.
    rounded_hwnds: HashSet<isize>,
    pinned_count: usize,
    layout: DockLayout,
    hover: DockHoverTarget,
    pressed_target: Option<PressedDockTarget>,
    /// Preserves the most recent `LeftDown` target across transient `WM_CAPTURECHANGED` or 1px
    /// hover-magnification `MouseMove` jitter so fast left-clicks are never silently dropped.
    last_left_down: Option<(Instant, isize, PressedDockTarget)>,
    start_scale: f32,
    start_scale_target: f32,
    start_hover_progress: f32,
    start_hover_target: f32,
    start_click_scale: f32,
    start_click_velocity: f32,
    start_is_pressed: bool,
    tooltip_item: Option<TooltipItem>,
    tooltip_alpha: f32,
    tooltip_target: f32,
    hovered_tray_item: Option<TrayTooltipTarget>,
    hovered_tray_since: Option<Instant>,
    tray_tooltip_visible: bool,
    dock_enabled: bool,
    theme: DockTheme,
    visibility_mode: VisibilityMode,
    appbar_should_show: bool,
    visibility_spring: Spring,
    drawer_spring: Spring,
    drawer_expanded: bool,
    is_overflow_open: bool,
    pending_overflow_reposition_until: Option<Instant>,
    last_overflow_seen_at: Option<Instant>,
    overflow_closing_until: Option<Instant>,
    active_flyout_reposition: Option<ActiveTrayFlyout>,
    reposition_control_center_until: Option<Instant>,
    cc_reposition_timer_active: bool,
    stage_manager_active: bool,
    context_menu_open: bool,
    intellihide_obstructed: bool,
    fullscreen_active: bool,
    start_menu_open: bool,
    start_menu_recheck_until: Option<Instant>,
    last_start_menu_poll: Option<Instant>,
    last_fg_hwnd_checked: HWND,
    last_fg_was_start_menu: bool,
    overview_active: bool,
    edge_revealed: bool,
    edge_dwell_start: Option<Instant>,
    edge_leave_start: Option<Instant>,
    edge_timer_active: bool,
    tray_timers_active: bool,
    taskbar_watchdog_active: bool,
    is_click_through: bool,
    is_window_shown: bool,
    frosted_backdrop: Option<FrostedBackdropWindow>,
    frosted_backdrop_active: bool,
    mon_rect: RECT,
    primary_mon: multimon::DockMonitorInfo,
    primary_hit_state: Box<multimon::DockWindowHitState>,
    secondary_docks: Vec<multimon::SecondaryDock>,
    active_dock_hwnd: HWND,
    overlay_hwnd_cached: HWND,
    gpu: Rc<SharedGpuContext>,
    preview_popup: DockPreviewPopup,
    preview_hover_pending_key: Option<String>,
    preview_hover_timer_active: bool,
    preview_watch_timer_active: bool,
    preview_grace_deadline: Option<Instant>,
    preview_outside_mouse_was_down: bool,
    explorer_progress_target: Option<ExplorerProgressSnapshot>,
    explorer_progress_value: f32,
    explorer_progress_alpha: f32,
    explorer_progress_status: ExplorerProgressStatus,
    hwnd_guard: DockHwndGuard,
}

impl FloatingDock {
    pub fn create(overlay_hwnd: HWND, gpu: Rc<SharedGpuContext>) -> Result<Self, String> {
        enable_dark_mode_menus();
        let all_monitors = multimon::enumerate_dock_monitors();
        let primary_mon = all_monitors
            .first()
            .copied()
            .ok_or_else(|| "No active monitor detected for FloatingDock".to_owned())?;
        let mon_rect = primary_mon.rect;
        let win_w = primary_mon.win_width_px();
        let win_h = primary_mon.win_height_px();
        let (win_x, win_y) = primary_mon.win_origin();

        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW(Dock) failed: {err}"))?;
        let hinstance = HINSTANCE::from(hmodule);

        let mut class_err: Option<String> = None;
        REGISTER_DOCK_CLASS_ONCE.call_once(|| {
            let arrow_cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dock_wnd_proc),
                hInstance: hinstance,
                hCursor: arrow_cursor,
                lpszClassName: DOCK_CLASS_NAME,
                ..Default::default()
            };
            if unsafe { RegisterClassExW(&wc) } == 0 {
                class_err = Some("RegisterClassExW(Dock) returned 0".to_owned());
            }
        });
        if let Some(err) = class_err {
            return Err(err);
        }

        let style = WS_POPUP | WS_VISIBLE;
        // Include `WS_EX_LAYERED | WS_EX_TRANSPARENT` from the start so cross-process click-through
        // works immediately outside `current_pill_rect` (and when Intellihide is hidden).
        let ex_style = WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT;

        // SAFETY: Class registered above; creates persistent transparent bottom dock window.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                DOCK_CLASS_NAME,
                w!("lyco-shell bottom dock"),
                style,
                win_x,
                win_y,
                win_w,
                win_h,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|err| format!("CreateWindowExW(Dock) failed: {err}"))?;

        let renderer = match DockRenderer::new(
            hwnd,
            win_w as u32,
            win_h as u32,
            primary_mon.dpi_scale,
            Rc::clone(&gpu),
        ) {
            Ok(r) => r,
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(err);
            }
        };
        let primary_hit_state = multimon::DockWindowHitState::new_boxed();
        primary_hit_state.attach_to_hwnd(hwnd);

        // Light fallback apps sync timer + live Windows Taskbar `.lnk` pinned folder sync (~3s)
        // + lightweight `config.toml` mtime live-reload poll (~500ms).
        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_ID_APPS_SYNC, APPS_SYNC_INTERVAL_MS, None);
            let _ = SetTimer(
                Some(hwnd),
                TIMER_ID_TASKBAR_PINS_SYNC,
                TASKBAR_PINS_SYNC_INTERVAL_MS,
                None,
            );
            let _ = SetTimer(
                Some(hwnd),
                TIMER_ID_CONFIG_POLL,
                CONFIG_POLL_INTERVAL_MS,
                None,
            );
        }

        let (mut config, mut config_path) = AppConfig::load_or_create();
        if !config.shell_enabled {
            config.shell_enabled = true;
            if let Err(err) = config.save(&mut config_path) {
                tracing::warn!(
                    error = %err,
                    "Failed to reset shell_enabled = true in config.toml on startup"
                );
            } else {
                tracing::info!(
                    path = %config_path.display(),
                    "Reset shell_enabled = true in config.toml on startup"
                );
            }
        }
        let last_config_mtime = file_modified_time(&config_path);
        let taskbar_pins_sig = compute_taskbar_pins_signature();
        let taskbar_pins = scan_windows_taskbar_pins();
        let (clock_time, clock_date) = query_dock_clock_lines();
        let clock_time_utf16: Vec<u16> = clock_time.encode_utf16().collect();
        let clock_date_utf16: Vec<u16> = clock_date.encode_utf16().collect();

        // Register Explorer's `TaskbarCreated` broadcast message so restarting `explorer.exe`
        // automatically re-applies `sync_windows_taskbar(self.dock_enabled)`.
        let msg_tc = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        if msg_tc != 0 {
            WM_TASKBAR_CREATED.store(msg_tc, Ordering::Release);
        }
        let msg_reload = unsafe { RegisterWindowMessageW(w!("LycoShell_ReloadConfig")) };
        if msg_reload != 0 {
            WM_LYCO_RELOAD_CONFIG.store(msg_reload, Ordering::Release);
            let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, msg_reload, MSGFLT_ALLOW, None) };
        }
        let msg_restart = unsafe { RegisterWindowMessageW(w!("LycoShell_RestartProcess")) };
        if msg_restart != 0 {
            WM_LYCO_RESTART_PROCESS.store(msg_restart, Ordering::Release);
            let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, msg_restart, MSGFLT_ALLOW, None) };
        }

        let initial_dock_enabled = config.dock_enabled;
        let initial_theme = config.dock_theme;
        let frosted_backdrop = FrostedBackdropWindow::create(hinstance);
        let preview_popup = match DockPreviewPopup::create(initial_theme, Rc::clone(&gpu)) {
            Ok(p) => p,
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(err);
            }
        };
        let mut secondary_docks = Vec::new();
        for sec_mon in all_monitors.into_iter().skip(1) {
            match multimon::SecondaryDock::create(sec_mon, Rc::clone(&gpu), initial_dock_enabled) {
                Ok(sec) => secondary_docks.push(sec),
                Err(err) => {
                    tracing::warn!(error = %err, monitor = ?sec_mon.hmonitor, "Failed to create SecondaryDock");
                }
            }
        }

        let mut dock = Self {
            renderer,
            config,
            config_path,
            last_config_mtime,
            taskbar_pins,
            taskbar_pins_sig,
            status_monitor: SystemStatusMonitor::new(),
            status: SystemStatusSnapshot::default(),
            clock_time,
            clock_date,
            clock_time_utf16,
            clock_date_utf16,
            apps: Vec::new(),
            hwnd_aumid_cache: HashMap::new(),
            last_active_group_hwnd: HashMap::new(),
            rounded_hwnds: HashSet::new(),
            pinned_count: 0,
            layout: DockLayout::default(),
            hover: DockHoverTarget::None,
            pressed_target: None,
            last_left_down: None,
            start_scale: 1.0,
            start_scale_target: 1.0,
            start_hover_progress: 0.0,
            start_hover_target: 0.0,
            start_click_scale: 1.0,
            start_click_velocity: 0.0,
            start_is_pressed: false,
            tooltip_item: None,
            tooltip_alpha: 0.0,
            tooltip_target: 0.0,
            hovered_tray_item: None,
            hovered_tray_since: None,
            tray_tooltip_visible: false,
            dock_enabled: initial_dock_enabled,
            theme: initial_theme,
            visibility_mode: VisibilityMode::AlwaysVisible,
            appbar_should_show: true,
            visibility_spring: Spring::new(visibility_spring_config(), 1.0),
            drawer_spring: Spring::new(drawer_bouncy_spring_config(), 0.0),
            drawer_expanded: false,
            is_overflow_open: false,
            pending_overflow_reposition_until: None,
            last_overflow_seen_at: None,
            overflow_closing_until: None,
            active_flyout_reposition: None,
            reposition_control_center_until: None,
            cc_reposition_timer_active: false,
            stage_manager_active: false,
            context_menu_open: false,
            intellihide_obstructed: false,
            fullscreen_active: false,
            start_menu_open: false,
            start_menu_recheck_until: None,
            last_start_menu_poll: None,
            last_fg_hwnd_checked: HWND::default(),
            last_fg_was_start_menu: false,
            overview_active: false,
            edge_revealed: false,
            edge_dwell_start: None,
            edge_leave_start: None,
            edge_timer_active: false,
            tray_timers_active: false,
            taskbar_watchdog_active: false,
            is_click_through: true,
            is_window_shown: true,
            frosted_backdrop,
            frosted_backdrop_active: false,
            mon_rect,
            primary_mon,
            primary_hit_state,
            secondary_docks,
            active_dock_hwnd: hwnd,
            overlay_hwnd_cached: overlay_hwnd,
            gpu,
            preview_popup,
            preview_hover_pending_key: None,
            preview_hover_timer_active: false,
            preview_watch_timer_active: false,
            preview_grace_deadline: None,
            preview_outside_mouse_was_down: false,
            explorer_progress_target: None,
            explorer_progress_value: 0.0,
            explorer_progress_alpha: 0.0,
            explorer_progress_status: ExplorerProgressStatus::Normal,
            hwnd_guard: DockHwndGuard(hwnd),
        };

        // Synchronize native Windows Taskbar on startup (`dock_enabled == true` -> hide Taskbar;
        // `dock_enabled == false` -> show Taskbar and keep Dock hidden).
        sync_windows_taskbar(dock.dock_enabled);
        dock.sync_taskbar_watchdog_timer();

        dock.refresh_running_apps(overlay_hwnd, false);
        dock.evaluate_intellihide_immediate();
        // Snap initial visibility cleanly on startup so Dock starts in the right resting state.
        dock.visibility_spring.snap_to_target();
        dock.sync_secondary_docks_visibility(true);
        dock.recompute_layout_and_hit_rect();
        if !dock.dock_enabled || dock.visibility_spring.position() <= 0.001 {
            dock.hide_window_completely();
        } else {
            dock.sync_frosted_backdrop(true);
        }
        let _ = dock.render_current(false);
        dock.sync_edge_poll_timer();

        tracing::info!(
            x = win_x,
            y = win_y,
            width_px = win_w,
            height_px = win_h,
            apps = dock.apps.len(),
            "Initialized Intellihide Floating Bottom Dock (DirectComposition + Bouncy Drawer)"
        );

        Ok(dock)
    }

    pub const fn hwnd(&self) -> HWND {
        self.hwnd_guard.0
    }

    /// Returns the persisted Dock visibility policy loaded from `config.toml`.
    pub fn config_dock_visibility(&self) -> VisibilityMode {
        VisibilityMode::from(self.config.dock_visibility)
    }

    /// Returns the persisted Stage Manager (Dual-Swap Window Staging) state from `config.toml`.
    pub fn config_stage_manager_enabled(&self) -> bool {
        self.config.stage_manager_enabled
    }

    /// Persists a Stage Manager toggle change (hotkey / Dock menu) into `config.toml`.
    pub fn persist_stage_manager_enabled(&mut self, enabled: bool) {
        self.stage_manager_active = enabled;
        if self.config.stage_manager_enabled != enabled {
            self.config.stage_manager_enabled = enabled;
            if let Err(err) = self.save_config() {
                tracing::warn!(error = %err, "Failed to persist stage_manager_enabled to config.toml");
            }
        }
    }

    /// Persists a Dock visibility policy change (e.g. from System Tray) into `config.toml`.
    pub fn persist_visibility_mode(&mut self, mode: VisibilityMode) {
        let next = crate::config::DockVisibilityMode::from(mode);
        if self.config.dock_visibility != next {
            self.config.dock_visibility = next;
            if let Err(err) = self.save_config() {
                tracing::warn!(error = %err, "Failed to persist dock_visibility to config.toml");
            }
        }
    }

    /// Returns the dynamic AppBar reservation height (`pill_height + bottom_margin * 2`)
    /// scaled by the primary monitor's effective DPI.
    pub fn appbar_height_px(&self) -> i32 {
        self.primary_mon.appbar_height_px(self.config.dock_size)
    }

    /// Returns the primary monitor's latest physical screen bounds (`rcMonitor`).
    pub const fn primary_monitor_rect(&self) -> RECT {
        self.primary_mon.rect
    }

    /// Returns `true` when the active foreground window is a genuine fullscreen window on the primary monitor.
    pub fn is_primary_monitor_fullscreen(&self) -> bool {
        evaluate_foreground_obstruction(self.primary_mon.rect, self.primary_mon.dpi_scale).0
    }

    /// Returns the resting screen-space rectangle of the floating dock pill on the primary monitor
    /// (invariant even while the dock is slid off-screen) for accurate overlap detection.
    pub fn pill_screen_rect(&self) -> RECT {
        let appbar_h = self.appbar_height_px();
        let pill = self.layout.pill_rect;
        let s = self.primary_mon.dpi_scale.max(0.5);
        if pill.right > pill.left {
            RECT {
                left: self.mon_rect.left + (pill.left * s).floor() as i32,
                top: self.mon_rect.bottom - appbar_h,
                right: self.mon_rect.left + (pill.right * s).ceil() as i32,
                bottom: self.mon_rect.bottom,
            }
        } else {
            RECT {
                left: self.mon_rect.left,
                top: self.mon_rect.bottom - appbar_h,
                right: self.mon_rect.right,
                bottom: self.mon_rect.bottom,
            }
        }
    }

    pub const fn is_dock_enabled(&self) -> bool {
        self.dock_enabled
    }

    pub const fn switcher_scrim_enabled(&self) -> bool {
        self.config.switcher_scrim_enabled
    }

    /// Saves `self.config` to `self.config_path` and records the resulting file `mtime`
    /// so the 500ms live-reload watcher ignores internal writes (preventing self-trigger loops).
    fn save_config(&mut self) -> Result<(), String> {
        let res = self.config.save(&mut self.config_path);
        if res.is_ok() {
            self.last_config_mtime = file_modified_time(&self.config_path);
        }
        res
    }

    /// Checks `config.toml`'s last-modified timestamp and live-applies external changes
    /// (e.g. from `lyco-settings.exe` or manual edits) without restarting `lyco-shell`.
    /// Transient read/parse errors (e.g. mid-write) are ignored and retried on the next tick.
    fn poll_and_reload_config(&mut self, overlay_hwnd: HWND) -> DockAction {
        let Some(current_mtime) = file_modified_time(&self.config_path) else {
            return DockAction::None;
        };
        if self.last_config_mtime == Some(current_mtime) {
            return DockAction::None;
        }

        let new_cfg = match AppConfig::try_load_from_path(&self.config_path) {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::debug!(
                    path = %self.config_path.display(),
                    error = %err,
                    "Skipped config.toml live-reload (will retry on next poll tick)"
                );
                return DockAction::None;
            }
        };

        self.last_config_mtime = Some(current_mtime);

        if !new_cfg.shell_enabled {
            tracing::info!(
                path = %self.config_path.display(),
                "Detected shell_enabled = false in config.toml; initiating cooperative graceful shutdown"
            );
            self.config = new_cfg;
            return DockAction::ConfigRequestQuit;
        }

        let dock_enabled_changed = new_cfg.dock_enabled != self.dock_enabled;
        let dock_theme_changed = new_cfg.dock_theme != self.theme;
        let dock_mag_changed = normalize_dock_magnification(new_cfg.dock_magnification)
            != normalize_dock_magnification(self.config.dock_magnification);
        let dock_size_changed = new_cfg.dock_size != self.config.dock_size;
        let dock_visibility_changed = new_cfg.dock_visibility != self.config.dock_visibility;
        let stage_manager_changed =
            new_cfg.stage_manager_enabled != self.config.stage_manager_enabled;
        let switcher_scrim_changed =
            new_cfg.switcher_scrim_enabled != self.config.switcher_scrim_enabled;
        let pins_changed = new_cfg.pinned_apps != self.config.pinned_apps
            || new_cfg.hidden_taskbar_pins != self.config.hidden_taskbar_pins;

        if !dock_enabled_changed
            && !dock_theme_changed
            && !dock_mag_changed
            && !dock_size_changed
            && !dock_visibility_changed
            && !stage_manager_changed
            && !switcher_scrim_changed
            && !pins_changed
        {
            self.config = new_cfg;
            return DockAction::None;
        }

        tracing::info!(
            path = %self.config_path.display(),
            dock_enabled_changed,
            dock_theme_changed,
            dock_mag_changed,
            dock_size_changed,
            dock_visibility_changed,
            stage_manager_changed,
            switcher_scrim_changed,
            pins_changed,
            "Detected external config.toml change; applying live reload"
        );

        self.config = new_cfg;

        if stage_manager_changed {
            self.stage_manager_active = self.config.stage_manager_enabled;
        }
        if dock_theme_changed {
            self.apply_theme(self.config.dock_theme, false);
        }
        if dock_enabled_changed {
            self.apply_dock_enabled(self.config.dock_enabled, false);
        }
        if dock_mag_changed && normalize_dock_magnification(self.config.dock_magnification) == 0 {
            self.start_scale_target = 1.0;
            for app in &mut self.apps {
                app.scale_target = 1.0;
            }
        }
        if pins_changed {
            let apps_changed = self.refresh_running_apps(overlay_hwnd, true);
            if apps_changed && self.dock_enabled && !self.has_active_animation() {
                self.recompute_layout_and_hit_rect();
                let _ = self.render_current(false);
            }
        }
        if dock_size_changed || dock_mag_changed {
            self.recompute_layout_and_hit_rect();
            if dock_size_changed {
                self.sync_secondary_appbars();
            }
            if self.dock_enabled {
                let _ = self.render_current(false);
            }
        }

        if dock_enabled_changed
            || dock_visibility_changed
            || stage_manager_changed
            || dock_size_changed
        {
            DockAction::ConfigReloaded {
                dock_enabled_changed,
                dock_visibility_changed,
                dock_size_changed,
                stage_manager_changed,
            }
        } else {
            DockAction::None
        }
    }

    /// Enables or disables `lyco-shell`'s Bottom Dock live, persists `dock_enabled` to
    /// `config.toml`, synchronizes the native Windows Taskbar, and immediately adjusts any
    /// currently visible Control Center or Hidden Icons popup to the active anchor.
    pub fn set_dock_enabled(&mut self, enabled: bool) {
        self.apply_dock_enabled(enabled, true);
    }

    fn apply_dock_enabled(&mut self, enabled: bool, persist: bool) {
        self.dock_enabled = enabled;
        self.config.dock_enabled = enabled;
        if persist {
            if let Err(err) = self.save_config() {
                tracing::warn!(error = %err, "Failed to persist dock_enabled to config.toml");
            }
        }

        sync_windows_taskbar(enabled);
        self.sync_taskbar_watchdog_timer();

        if !enabled {
            self.close_preview_popup();
            self.edge_revealed = false;
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
            self.drawer_expanded = false;
            self.set_hover_target(DockHoverTarget::None);
            self.visibility_spring.set_target(0.0);
            self.visibility_spring.snap_to_target();
            self.hide_window_completely();
            self.sync_secondary_appbars();
            self.sync_secondary_docks_visibility(true);
        } else {
            self.evaluate_intellihide_immediate();
            self.visibility_spring.snap_to_target();
            self.sync_secondary_appbars();
            self.sync_secondary_docks_visibility(true);
            self.recompute_layout_and_hit_rect();
            if self.visibility_spring.position() > 0.001 {
                self.show_window_no_activate();
            }
            let _ = self.render_current(false);
        }

        // Live-adjust any currently open Control Center / Notification Center / Hidden Icons popup.
        if let Some(cc_hwnd) = find_control_center_hwnd(false) {
            self.reposition_control_center_to_anchor(cc_hwnd);
        }
        if let Some(nc_hwnd) = find_visible_notification_center_hwnd(false) {
            self.reposition_notification_center_to_anchor(nc_hwnd);
        }
        if let Some(overflow_hwnd) = find_visible_hidden_icons_overflow_hwnd() {
            self.reposition_hidden_icons_to_anchor(overflow_hwnd);
        }
    }

    /// Live-toggles `dock_enabled` (synchronizing Dock <-> native Windows Taskbar).
    pub fn toggle_dock_enabled(&mut self) -> bool {
        let next = !self.dock_enabled;
        self.set_dock_enabled(next);
        next
    }

    /// Syncs Stage Manager active state so the Dock right-click menu checkmark stays accurate.
    pub fn set_stage_manager_active(&mut self, active: bool) {
        self.stage_manager_active = active;
    }

    /// Returns `true` while Intellihide slide, bouncy Drawer, per-icon hover magnification/lift,
    /// or tooltip fade is animating. Automatically returns `false` (0% CPU) once all values settle.
    pub fn has_active_animation(&self) -> bool {
        !self
            .visibility_spring
            .is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS)
            || !self
                .drawer_spring
                .is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS)
            || (self.start_scale - self.start_scale_target).abs() > ICON_ANIM_SETTLE_EPS
            || (self.start_hover_progress - self.start_hover_target).abs() > ICON_ANIM_SETTLE_EPS
            || self.start_is_pressed
            || (self.start_click_scale - 1.0).abs() > ICON_ANIM_SETTLE_EPS
            || self.start_click_velocity.abs() > ICON_ANIM_SETTLE_EPS
            || (self.tooltip_alpha - self.tooltip_target).abs() > ICON_ANIM_SETTLE_EPS
            || (self.explorer_progress_alpha
                - if self.explorer_progress_target.is_some() {
                    1.0
                } else {
                    0.0
                })
            .abs()
                > ICON_ANIM_SETTLE_EPS
            || self.explorer_progress_target.is_some_and(|snap| {
                (self.explorer_progress_value - snap.fraction).abs() > ICON_ANIM_SETTLE_EPS
            })
            || self.apps.iter().any(DockAppItem::is_animating)
            || self.secondary_docks.iter().any(|sec| {
                !sec.visibility_spring
                    .is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS)
            })
    }

    /// Applies `theme` immediately (live redraw) and persists `dock_theme` to `config.toml`.
    pub fn set_theme(&mut self, theme: DockTheme) {
        self.apply_theme(theme, true);
    }

    fn apply_theme(&mut self, theme: DockTheme, persist: bool) {
        self.theme = theme;
        self.config.dock_theme = theme;
        self.preview_popup.set_theme(theme);
        if persist {
            if let Err(err) = self.save_config() {
                tracing::warn!(error = %err, "Failed to persist dock_theme to config.toml");
            }
        }
        self.sync_frosted_backdrop(true);
        if self.dock_enabled {
            let _ = self.render_current(false);
        }
        tracing::info!(theme = self.theme.label(), "Updated Bottom Dock theme");
    }

    /// Synchronizes the dedicated pill-sized frosted backdrop `HWND` placed directly beneath
    /// the main Dock `HWND` in Z-order. Never applies blur or `SetWindowRgn` to the full-width
    /// main Dock `HWND`.
    fn sync_frosted_backdrop(&mut self, force_zorder: bool) {
        if let Some(backdrop) = self.frosted_backdrop.as_mut() {
            backdrop.hide();
        }
        self.frosted_backdrop_active = false;
        let _ = (self.hwnd(), self.layout.pill_rect);
        return;
        #[allow(unreachable_code)]
        let dock_hwnd = self.hwnd();
        let pill = self.layout.pill_rect;
        let want_backdrop = false
            && self.dock_enabled
            && self.is_window_shown
            && !self.overview_active
            && !self.fullscreen_active
            && self.visibility_spring.position() > 0.01
            && pill.right > pill.left
            && pill.bottom > pill.top;

        if !want_backdrop {
            if let Some(backdrop) = self.frosted_backdrop.as_mut() {
                backdrop.hide();
            }
            self.frosted_backdrop_active = false;
            return;
        }

        let win_origin_x = self.mon_rect.left;
        let win_origin_y = self.mon_rect.bottom - DOCK_WINDOW_HEIGHT_PX;
        let screen_x = win_origin_x + pill.left.floor() as i32;
        let screen_y = win_origin_y + pill.top.floor() as i32;
        let w = (pill.right.ceil() as i32 - pill.left.floor() as i32).max(0);
        let h = (pill.bottom.ceil() as i32 - pill.top.floor() as i32).max(0);
        let radius = self.layout.metrics.pill_corner_radius;

        self.frosted_backdrop_active = match self.frosted_backdrop.as_mut() {
            Some(backdrop) => {
                backdrop.sync(dock_hwnd, screen_x, screen_y, w, h, radius, force_zorder)
            }
            None => false,
        };
    }

    /// Cycles across `Dark -> Light -> Acrylic -> Translucent` (`Ctrl+Shift+Alt+D`) and persists.
    pub fn cycle_theme(&mut self) -> DockTheme {
        let next = self.theme.cycle();
        self.set_theme(next);
        next
    }

    /// Applies the authoritative `AppBar` / dock visibility decision from `ShellApp`.
    /// Drives the actual dock window (`SW_HIDE` via `hide_window_completely` when settled hidden,
    /// `SW_SHOWNOACTIVATE` via `show_window_no_activate` when revealing) without stealing focus.
    pub fn set_appbar_visibility(&mut self, mode: VisibilityMode, should_show: bool) {
        let start_menu_changed = self.refresh_start_menu_state();
        let mode_changed = self.visibility_mode != mode;
        let changed = mode_changed || self.appbar_should_show != should_show;
        self.visibility_mode = mode;
        self.appbar_should_show = should_show;
        if changed || start_menu_changed {
            tracing::debug!(
                target_hwnd = ?self.hwnd(),
                class = DOCK_CLASS_NAME_STR,
                ?mode,
                should_show,
                start_menu_open = self.start_menu_open,
                drawer_expanded = self.drawer_expanded,
                context_menu_open = self.context_menu_open,
                preview_visible = self.preview_popup.is_visible(),
                spring_pos = self.visibility_spring.position(),
                spring_target = self.visibility_spring.target(),
                "set_appbar_visibility"
            );
            self.edge_revealed = false;
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
            self.update_visibility_target();
            if self.start_menu_open && self.dock_enabled && !self.overview_active {
                self.show_window_no_activate();
            }
        }
        // Keep every secondary monitor dock & its AppBar synchronized with the active visibility policy.
        self.sync_secondary_appbars();
        self.sync_secondary_docks_visibility(false);
        if (mode_changed || start_menu_changed) && !self.has_active_animation() {
            self.recompute_layout_and_hit_rect();
            let _ = self.render_current(false);
        }
    }

    /// Refreshes and returns whether the Windows Start Menu or Search overlay is currently open.
    pub fn refresh_and_is_start_menu_open(&mut self) -> bool {
        let _ = self.refresh_start_menu_state();
        self.start_menu_open
    }

    /// Arms the short fast-recheck window after the user triggers Start Menu (e.g. dock Start
    /// button or Windows key) so the dock reveals immediately once Start Menu uncloaks.
    pub fn notify_start_menu_triggered(&mut self) {
        self.start_menu_recheck_until = Some(Instant::now() + START_MENU_RECHECK_WINDOW);
        self.last_start_menu_poll = None;
        if self.refresh_start_menu_state() && self.start_menu_open {
            self.update_visibility_target();
            if self.dock_enabled && !self.overview_active {
                self.show_window_no_activate();
            }
        }
    }

    /// Hides the Bottom Dock cleanly while GNOME Overview is active (avoiding overlap with
    /// Overview's own bottom App Pill Dock) and re-evaluates Intellihide once Overview closes.
    pub fn set_overview_active(&mut self, active: bool) {
        if self.overview_active == active {
            return;
        }
        self.overview_active = active;
        if active {
            self.cancel_pressed_icon();
            self.close_preview_popup();
            self.sync_frosted_backdrop(false);
            self.edge_revealed = false;
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
            self.set_hover_target(DockHoverTarget::None);
        }
        self.update_visibility_target();
        self.sync_secondary_docks_visibility(false);
        self.sync_edge_poll_timer();
    }

    /// Advances Dock springs by `dt` seconds and presents a DirectComposition frame.
    /// Returns `true` if springs are still moving, `false` once settled (0% CPU).
    pub fn tick_and_render(&mut self, dt: f32, wait_for_vblank: bool) -> bool {
        if !self.has_active_animation() {
            return false;
        }

        if !self
            .visibility_spring
            .is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS)
        {
            self.visibility_spring.step(dt);
            if self
                .visibility_spring
                .is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS)
            {
                self.visibility_spring.snap_to_target();
            }
        }
        for sec in &mut self.secondary_docks {
            sec.step_spring(dt);
        }

        if !self
            .drawer_spring
            .is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS)
        {
            self.drawer_spring.step(dt);
            if self
                .drawer_spring
                .is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS)
            {
                self.drawer_spring.snap_to_target();
            }
        }

        // Frame-rate-independent smooth exponential lerp for per-icon magnification, lift, and tooltip fade.
        let lerp_alpha = if dt > 0.0 {
            1.0 - (1.0 - ICON_HOVER_LERP_60HZ).powf(dt * 60.0)
        } else {
            0.0
        };
        if lerp_alpha > 0.0 {
            if (self.start_scale - self.start_scale_target).abs() > ICON_ANIM_SETTLE_EPS {
                self.start_scale += (self.start_scale_target - self.start_scale) * lerp_alpha;
                if (self.start_scale - self.start_scale_target).abs() <= ICON_ANIM_SETTLE_EPS {
                    self.start_scale = self.start_scale_target;
                }
            }
            if (self.start_hover_progress - self.start_hover_target).abs() > ICON_ANIM_SETTLE_EPS {
                self.start_hover_progress +=
                    (self.start_hover_target - self.start_hover_progress) * lerp_alpha;
                if (self.start_hover_progress - self.start_hover_target).abs()
                    <= ICON_ANIM_SETTLE_EPS
                {
                    self.start_hover_progress = self.start_hover_target;
                }
            }
            step_click_scale_spring(
                &mut self.start_click_scale,
                &mut self.start_click_velocity,
                self.start_is_pressed,
                dt,
            );
            for app in &mut self.apps {
                if app.is_animating() {
                    app.step_animation(dt, lerp_alpha);
                }
            }

            let prog_alpha_target = if self.explorer_progress_target.is_some() {
                1.0
            } else {
                0.0
            };
            if (self.explorer_progress_alpha - prog_alpha_target).abs() > ICON_ANIM_SETTLE_EPS {
                self.explorer_progress_alpha +=
                    (prog_alpha_target - self.explorer_progress_alpha) * lerp_alpha;
                if (self.explorer_progress_alpha - prog_alpha_target).abs() <= ICON_ANIM_SETTLE_EPS
                {
                    self.explorer_progress_alpha = prog_alpha_target;
                }
            }
            if let Some(snap) = self.explorer_progress_target {
                if (self.explorer_progress_value - snap.fraction).abs() > ICON_ANIM_SETTLE_EPS {
                    self.explorer_progress_value +=
                        (snap.fraction - self.explorer_progress_value) * lerp_alpha;
                    if (self.explorer_progress_value - snap.fraction).abs() <= ICON_ANIM_SETTLE_EPS
                    {
                        self.explorer_progress_value = snap.fraction;
                    }
                }
            } else if self.explorer_progress_alpha <= ICON_ANIM_SETTLE_EPS {
                self.explorer_progress_value = 0.0;
            }

            // Prune `Exiting` items only after their smooth slot weight has collapsed below `0.02`.
            let mut idx = 0;
            while idx < self.apps.len() {
                if self.apps[idx].lifecycle == DockItemLifecycle::Exiting
                    && self.apps[idx].slot_weight < EXIT_PRUNE_WEIGHT
                {
                    self.apps.remove(idx);
                    if idx < self.pinned_count {
                        self.pinned_count = self.pinned_count.saturating_sub(1);
                    }
                    match self.tooltip_item {
                        Some(TooltipItem::App(t)) if t == idx => {
                            self.tooltip_item = None;
                            self.tooltip_alpha = 0.0;
                            self.tooltip_target = 0.0;
                        }
                        Some(TooltipItem::App(t)) if t > idx => {
                            self.tooltip_item = Some(TooltipItem::App(t - 1));
                        }
                        _ => {}
                    }
                    match self.hover {
                        DockHoverTarget::App(h) if h == idx => {
                            self.hover = DockHoverTarget::None;
                        }
                        DockHoverTarget::App(h) if h > idx => {
                            self.hover = DockHoverTarget::App(h - 1);
                        }
                        _ => {}
                    }
                } else {
                    idx += 1;
                }
            }
            if (self.tooltip_alpha - self.tooltip_target).abs() > ICON_ANIM_SETTLE_EPS {
                self.tooltip_alpha += (self.tooltip_target - self.tooltip_alpha) * lerp_alpha;
                if (self.tooltip_alpha - self.tooltip_target).abs() <= ICON_ANIM_SETTLE_EPS {
                    self.tooltip_alpha = self.tooltip_target;
                    if self.tooltip_alpha == 0.0 {
                        self.tooltip_item = None;
                    }
                }
            }
        }

        self.recompute_layout_and_hit_rect();
        let _ = self.render_current(wait_for_vblank);
        if self.visibility_spring.target() <= 0.001 && self.visibility_spring.position() <= 0.001 {
            self.hide_window_completely();
        } else {
            self.sync_primary_click_through();
        }
        for sec in &mut self.secondary_docks {
            if sec.visibility_spring.target() <= 0.001 && sec.visibility_spring.position() <= 0.001
            {
                sec.hide_window_completely();
            } else {
                let keep_interactive = (self.context_menu_open || self.pressed_target.is_some())
                    && self.active_dock_hwnd == sec.hwnd();
                sec.sync_click_through_with_cursor(keep_interactive, self.overview_active);
            }
        }
        self.sync_edge_poll_timer();
        self.sync_tray_timers();
        self.has_active_animation()
    }

    /// Toggles OS-level cross-process click-through (`WS_EX_TRANSPARENT` on our `WS_EX_LAYERED`
    /// Dock HWND) by always reading the live `GWL_EXSTYLE` and flushing Win32's cached window
    /// style & topmost Z-order via `SetWindowPos(..., SWP_FRAMECHANGED)` whenever it changes.
    fn set_click_through(&mut self, click_through: bool) {
        let hwnd = self.hwnd();
        // SAFETY: Reads & updates `WS_EX_TRANSPARENT` on our own layered Dock window.
        let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let actual_is_ct = (current & WS_EX_TRANSPARENT.0) != 0;
        self.is_click_through = click_through;

        if actual_is_ct != click_through {
            let next = if click_through {
                current | WS_EX_TRANSPARENT.0
            } else {
                current & !WS_EX_TRANSPARENT.0
            };
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
        // Only clear shared hover / tray tooltip state if the primary dock is the active surface;
        // otherwise `sync_primary_click_through()` while hovering a secondary monitor would wipe
        // out the secondary dock's hover & magnification on every frame.
        if click_through && self.active_dock_hwnd == hwnd {
            if self.hover != DockHoverTarget::None {
                self.set_hover_target(DockHoverTarget::None);
            }
            self.clear_tray_tooltip(false);
        }
    }

    fn clear_tray_tooltip(&mut self, rerender_if_visible: bool) {
        let was_visible = self.tray_tooltip_visible;
        self.hovered_tray_item = None;
        self.hovered_tray_since = None;
        self.tray_tooltip_visible = false;
        if rerender_if_visible && was_visible && !self.has_active_animation() {
            let _ = self.render_current(false);
        }
    }

    /// Synchronizes `WS_EX_TRANSPARENT` across primary and all secondary Dock HWNDs against
    /// the live cursor position converted via `ScreenToClient` and per-monitor `dpi_scale`.
    fn sync_click_through_with_cursor(&mut self) {
        self.sync_primary_click_through();
        let overview = self.overview_active;
        let keep_active = self.context_menu_open || self.pressed_target.is_some();
        let active_hwnd = self.active_dock_hwnd;
        for sec in &mut self.secondary_docks {
            sec.sync_click_through_with_cursor(keep_active && sec.hwnd() == active_hwnd, overview);
        }
    }

    fn sync_primary_click_through(&mut self) {
        if (self.context_menu_open || self.pressed_target.is_some())
            && self.active_dock_hwnd == self.hwnd()
        {
            self.set_click_through(false);
            return;
        }
        let dock_visible = !self.overview_active
            && self.is_window_shown
            && self.visibility_spring.position() > 0.15;
        if !dock_visible {
            self.set_click_through(true);
            return;
        }

        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        let mut client_pt = pt;
        if !unsafe { ScreenToClient(self.hwnd(), &mut client_pt) }.as_bool() {
            return;
        }

        let (cx, cy) = self.primary_mon.client_px_to_dip(client_pt.x, client_pt.y);
        let pill = self.layout.pill_rect;
        let bottom_limit = (DOCK_WINDOW_HEIGHT_PX as f32).max(pill.bottom);
        let inside_pill = pill.right > pill.left
            && cx >= pill.left - 4.0
            && cx <= pill.right + 4.0
            && cy >= pill.top - 4.0
            && cy <= bottom_limit + 4.0;
        self.set_click_through(!inside_pill);
    }

    fn show_window_no_activate(&mut self) {
        let hwnd = self.hwnd();
        let was_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        let mut sw_ret = BOOL(0);
        if !self.is_window_shown || !was_visible {
            self.is_window_shown = true;
            sw_ret = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
        let swp_ok = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .is_ok()
        };
        tracing::debug!(
            target_hwnd = ?hwnd,
            class = DOCK_CLASS_NAME_STR,
            action = "show",
            was_visible,
            show_window_ret = sw_ret.0,
            set_window_pos_ok = swp_ok,
            "Dock ShowWindow/SetWindowPos"
        );
        self.sync_click_through_with_cursor();
        self.sync_frosted_backdrop(true);
    }

    fn hide_window_completely(&mut self) {
        self.cancel_pressed_icon();
        self.close_preview_popup();
        self.set_click_through(true);
        let hwnd = self.hwnd();
        let was_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        if self.is_window_shown || was_visible {
            self.is_window_shown = false;
            self.primary_hit_state.disable();
            self.sync_frosted_backdrop(false);
            let sw_ret = unsafe { ShowWindow(hwnd, SW_HIDE) };
            tracing::debug!(
                target_hwnd = ?hwnd,
                class = DOCK_CLASS_NAME_STR,
                action = "hide",
                was_visible,
                show_window_ret = sw_ret.0,
                "Dock ShowWindow"
            );
        }
    }

    pub fn active_hwnd(&self) -> HWND {
        if self.active_dock_hwnd.is_invalid() {
            self.hwnd()
        } else {
            self.active_dock_hwnd
        }
    }

    fn active_mon_and_layout(&self) -> (multimon::DockMonitorInfo, &DockLayout) {
        let active_raw = self.active_dock_hwnd.0 as isize;
        if active_raw != 0 && active_raw != self.hwnd().0 as isize {
            if let Some(sec) = self
                .secondary_docks
                .iter()
                .find(|s| s.hwnd().0 as isize == active_raw)
            {
                return (sec.mon, &sec.layout);
            }
        }
        (self.primary_mon, &self.layout)
    }

    fn resolve_event_surface(
        &self,
        hwnd_raw: isize,
    ) -> Option<(HWND, multimon::DockMonitorInfo, DockLayout)> {
        if hwnd_raw == 0 || hwnd_raw == self.hwnd().0 as isize {
            return Some((self.hwnd(), self.primary_mon, self.layout.clone()));
        }
        self.secondary_docks
            .iter()
            .find(|s| s.hwnd().0 as isize == hwnd_raw)
            .map(|s| (s.hwnd(), s.mon, s.layout.clone()))
    }

    fn set_active_dock_hwnd(&mut self, next_hwnd: HWND) {
        if next_hwnd.is_invalid() || self.active_dock_hwnd == next_hwnd {
            return;
        }
        let prev = self.active_dock_hwnd;
        if let Some(st) = unsafe { multimon::hit_state_for_hwnd(prev) } {
            st.hovering_interactive.store(false, Ordering::Relaxed);
        }
        self.active_dock_hwnd = next_hwnd;
        self.recompute_layout_and_hit_rect();
    }

    fn set_click_through_for_hwnd(&mut self, target_hwnd: HWND, click_through: bool) {
        if target_hwnd == self.hwnd() {
            self.set_click_through(click_through);
            return;
        }
        if let Some(sec) = self
            .secondary_docks
            .iter_mut()
            .find(|s| s.hwnd() == target_hwnd)
        {
            sec.set_click_through(click_through);
        }
    }

    fn sync_secondary_appbars(&mut self) {
        let dock_enabled = self.dock_enabled;
        let mode = self.visibility_mode;
        let size = self.config.dock_size;
        for sec in &mut self.secondary_docks {
            sec.sync_appbar(dock_enabled, mode, size, WM_DOCK_APPBAR_CALLBACK);
        }
    }

    fn sync_secondary_docks_visibility(&mut self, snap_immediately: bool) {
        if self.secondary_docks.is_empty() {
            return;
        }
        let dock_enabled = self.dock_enabled;
        let overview_active = self.overview_active;
        let start_menu_open = self.start_menu_open;
        let mode = self.visibility_mode;
        let menu_open = self.context_menu_open;
        let active_hwnd = self.active_dock_hwnd;
        let overlay_hwnd = self.overlay_hwnd_cached;
        let size = self.config.dock_size;
        for sec in &mut self.secondary_docks {
            let menu_here = menu_open && sec.hwnd() == active_hwnd;
            sec.update_visibility(
                dock_enabled,
                overview_active,
                start_menu_open,
                mode,
                menu_here,
                overlay_hwnd,
                size,
                snap_immediately,
            );
        }
    }

    /// Processes a single queued [`DockEvent`] and returns any shell-level [`DockAction`].
    pub fn handle_event(
        &mut self,
        event: DockEvent,
        overlay_hwnd: HWND,
        defer_heavy_poll: bool,
    ) -> DockAction {
        self.overlay_hwnd_cached = overlay_hwnd;
        match event {
            DockEvent::Repaint { .. } => {
                let _ = self.render_current(false);
                DockAction::None
            }
            DockEvent::MouseMove {
                hwnd_raw,
                x_px,
                y_px,
            } => {
                let Some((ev_hwnd, ev_mon, _)) = self.resolve_event_surface(hwnd_raw) else {
                    return DockAction::None;
                };
                self.set_active_dock_hwnd(ev_hwnd);
                let (_, active_layout) = self.active_mon_and_layout();
                let (x, y) = ev_mon.client_px_to_dip(x_px, y_px);
                let drawer_interactive = self.drawer_spring.position() > 0.35;
                let raw_hit = active_layout.hit_test(x, y, drawer_interactive);
                let hit = match raw_hit {
                    DockHoverTarget::App(idx)
                        if self
                            .apps
                            .get(idx)
                            .is_none_or(|a| a.lifecycle == DockItemLifecycle::Exiting) =>
                    {
                        DockHoverTarget::None
                    }
                    other => other,
                };
                let in_icons_zone = x >= active_layout.start_rect.left - 8.0
                    && x <= active_layout.apps_zone_right + 8.0
                    && y >= active_layout.pill_rect.top - 12.0
                    && y <= active_layout.pill_rect.bottom + 4.0;
                let mag_cursor_x = if in_icons_zone { Some(x) } else { None };
                let hover_changed = hit != self.hover;
                let next_tray_hover =
                    match active_layout.hit_test_tray_context(x, y, drawer_interactive) {
                        Some(TrayContextTarget::Network) => Some(TrayTooltipTarget::Network),
                        Some(TrayContextTarget::Volume) => Some(TrayTooltipTarget::Volume),
                        Some(TrayContextTarget::Battery) => Some(TrayTooltipTarget::Battery),
                        _ => None,
                    };
                let mut tray_tip_changed = false;
                if next_tray_hover != self.hovered_tray_item {
                    self.hovered_tray_item = next_tray_hover;
                    self.hovered_tray_since = next_tray_hover.map(|_| Instant::now());
                    if self.tray_tooltip_visible {
                        self.tray_tooltip_visible = false;
                        tray_tip_changed = true;
                    }
                }
                // Visually release tactile press highlight if cursor drags outside the pressed icon,
                // without erasing `last_left_down` so micro-jitter during magnification never drops clicks.
                if let Some(ref pressed) = self.pressed_target {
                    let still_over_pressed = match (pressed, hit) {
                        (PressedDockTarget::Start, DockHoverTarget::Start) => true,
                        (PressedDockTarget::App(key), DockHoverTarget::App(idx)) => self
                            .apps
                            .get(idx)
                            .is_some_and(|a| a.stable_key == *key && a.lifecycle != DockItemLifecycle::Exiting),
                        _ => false,
                    };
                    if !still_over_pressed {
                        self.release_all_pressed_flags();
                    }
                }
                self.update_hover_and_magnification(hit, mag_cursor_x);
                if (hover_changed || tray_tip_changed) && !self.has_active_animation() {
                    let _ = self.render_current(false);
                }
                DockAction::None
            }
            DockEvent::MouseLeave { hwnd_raw } => {
                if hwnd_raw == 0 || hwnd_raw == self.active_dock_hwnd.0 as isize {
                    let lbutton_held = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
                    if !(self.pressed_target.is_some() && lbutton_held) {
                        self.cancel_pressed_icon();
                    }
                    self.clear_tray_tooltip(false);
                    self.update_hover_and_magnification(DockHoverTarget::None, None);
                    if !self.has_active_animation() {
                        let _ = self.render_current(false);
                    }
                }
                DockAction::None
            }
            DockEvent::CaptureChanged { hwnd_raw } => {
                if hwnd_raw == 0 || hwnd_raw == self.active_dock_hwnd.0 as isize {
                    // On `WS_EX_NOACTIVATE` dock windows, Win32 can deliver `WM_CAPTURECHANGED`
                    // synchronously before `WM_LBUTTONUP` is dequeued. Only release visual press
                    // flags; keep `last_left_down` intact so `LeftUp` still commits the click.
                    let lbutton_held = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
                    if !lbutton_held && !has_queued_left_up_for(hwnd_raw) {
                        self.cancel_pressed_icon();
                    }
                }
                DockAction::None
            }
            DockEvent::LeftDown {
                hwnd_raw,
                x_px,
                y_px,
            } => {
                let Some((ev_hwnd, ev_mon, _)) = self.resolve_event_surface(hwnd_raw) else {
                    tracing::debug!(hwnd_raw, x_px, y_px, "Dock LeftDown ignored: unknown surface");
                    return DockAction::None;
                };
                self.set_active_dock_hwnd(ev_hwnd);
                self.close_preview_popup();
                self.clear_tray_tooltip(true);
                self.cancel_pressed_icon();
                self.last_left_down = None;
                let (x, y) = ev_mon.client_px_to_dip(x_px, y_px);
                let drawer_interactive = self.drawer_spring.position() > 0.35;
                let hit = {
                    let (_, active_layout) = self.active_mon_and_layout();
                    active_layout.hit_test(x, y, drawer_interactive)
                };
                tracing::debug!(
                    hwnd_raw,
                    x_px,
                    y_px,
                    x_dip = x,
                    y_dip = y,
                    ?hit,
                    drawer_interactive,
                    "Dock LeftDown"
                );
                match hit {
                    DockHoverTarget::Start => {
                        self.start_is_pressed = true;
                        self.pressed_target = Some(PressedDockTarget::Start);
                        self.last_left_down =
                            Some((Instant::now(), ev_hwnd.0 as isize, PressedDockTarget::Start));
                        DockAction::None
                    }
                    DockHoverTarget::App(idx) => {
                        if let Some(app) = self.apps.get_mut(idx) {
                            if app.lifecycle != DockItemLifecycle::Exiting {
                                app.is_pressed = true;
                                let target = PressedDockTarget::App(app.stable_key.clone());
                                self.pressed_target = Some(target.clone());
                                self.last_left_down =
                                    Some((Instant::now(), ev_hwnd.0 as isize, target));
                            }
                        }
                        DockAction::None
                    }
                    DockHoverTarget::Chevron => {
                        self.toggle_drawer();
                        DockAction::None
                    }
                    DockHoverTarget::HiddenIcons => {
                        let recently_visible = self
                            .last_overflow_seen_at
                            .is_some_and(|t| t.elapsed() < FLYOUT_TOGGLE_DEBOUNCE);
                        if try_close_windows_hidden_icons_if_open() || recently_visible {
                            self.pending_overflow_reposition_until = None;
                            self.last_overflow_seen_at = None;
                            // Ignore transient still-visible polls while Explorer finishes async
                            // dismiss (~15-50 ms) so the arrow icon never bounces `^ -> v -> ^`.
                            self.overflow_closing_until =
                                Some(Instant::now() + Duration::from_millis(180));
                            if self.active_flyout_reposition == Some(ActiveTrayFlyout::HiddenIcons)
                            {
                                self.active_flyout_reposition = None;
                                self.reposition_control_center_until = None;
                                self.stop_cc_reposition_timer();
                            }
                            self.is_overflow_open = false;
                            let _ = self.render_current(false);
                            DockAction::None
                        } else {
                            self.overflow_closing_until = None;
                            // Pre-position the persistent overflow HWND while still hidden/cloaked
                            // so frame 1 opens directly above `^` without flashing on the right.
                            if let Some(overflow_hwnd) = find_hidden_icons_overflow_hwnd(true) {
                                self.reposition_hidden_icons_to_anchor(overflow_hwnd);
                            }
                            let deadline = Instant::now() + OVERFLOW_REPOSITION_WINDOW;
                            self.pending_overflow_reposition_until = Some(deadline);
                            self.active_flyout_reposition = Some(ActiveTrayFlyout::HiddenIcons);
                            self.reposition_control_center_until = Some(deadline);
                            self.start_cc_reposition_timer();
                            DockAction::OpenHiddenIcons
                        }
                    }
                    DockHoverTarget::QuickSettings => {
                        // Pre-position the persistent `ControlCenterWindow` HWND while it is still
                        // hidden/cloaked so the very first visible frame opens centered above the
                        // dock without blinking from the bottom-right corner.
                        if let Some(cc_hwnd) = find_control_center_hwnd(true) {
                            if !is_hwnd_visible_and_uncloaked(cc_hwnd) {
                                self.reposition_control_center_to_anchor(cc_hwnd);
                            }
                        }
                        self.active_flyout_reposition = Some(ActiveTrayFlyout::QuickSettings);
                        self.reposition_control_center_until =
                            Some(Instant::now() + CONTROL_CENTER_REPOSITION_WINDOW);
                        self.start_cc_reposition_timer();
                        DockAction::OpenQuickSettings
                    }
                    DockHoverTarget::NotificationCenter => {
                        self.active_flyout_reposition = Some(ActiveTrayFlyout::NotificationCenter);
                        self.reposition_control_center_until =
                            Some(Instant::now() + CONTROL_CENTER_REPOSITION_WINDOW);
                        self.start_cc_reposition_timer();
                        DockAction::OpenNotificationCenter
                    }
                    DockHoverTarget::None => DockAction::None,
                }
            }
            DockEvent::LeftUp {
                hwnd_raw,
                x_px,
                y_px,
            } => {
                release_dock_capture_for(HWND(hwnd_raw as *mut c_void));
                let Some((ev_hwnd, ev_mon, ev_layout)) = self.resolve_event_surface(hwnd_raw)
                else {
                    self.pressed_target = None;
                    self.last_left_down = None;
                    self.release_all_pressed_flags();
                    return DockAction::None;
                };
                let (x, y) = ev_mon.client_px_to_dip(x_px, y_px);
                let drawer_interactive = self.drawer_spring.position() > 0.35;
                let hit = ev_layout.hit_test(x, y, drawer_interactive);

                let recent_down = self.last_left_down.take().and_then(|(at, down_hwnd, tgt)| {
                    if (down_hwnd == 0 || down_hwnd == ev_hwnd.0 as isize)
                        && at.elapsed() <= Duration::from_millis(1500)
                    {
                        Some(tgt)
                    } else {
                        None
                    }
                });
                let pressed = self.pressed_target.take().or(recent_down);
                tracing::debug!(
                    hwnd_raw,
                    x_px,
                    y_px,
                    x_dip = x,
                    y_dip = y,
                    ?hit,
                    has_pressed = pressed.is_some(),
                    "Dock LeftUp"
                );
                let Some(pressed) = pressed else {
                    self.release_all_pressed_flags();
                    return DockAction::None;
                };

                // Allow ±8 DIP release tolerance around the pressed icon in case cosine hover
                // magnification shifted icon slot boundaries slightly between `LeftDown` and `LeftUp`.
                let effective_hit = if hit == DockHoverTarget::None {
                    let y_ok = y >= ev_layout.pill_rect.top - 8.0
                        && y <= (DOCK_WINDOW_HEIGHT_PX as f32).max(ev_layout.pill_rect.bottom) + 8.0;
                    match &pressed {
                        PressedDockTarget::Start
                            if y_ok
                                && x >= ev_layout.start_rect.left - 8.0
                                && x <= ev_layout.start_rect.right + 8.0 =>
                        {
                            DockHoverTarget::Start
                        }
                        PressedDockTarget::App(key) if y_ok => self
                            .apps
                            .iter()
                            .position(|a| {
                                a.stable_key == *key && a.lifecycle != DockItemLifecycle::Exiting
                            })
                            .filter(|&idx| {
                                ev_layout.app_rects.get(idx).is_some_and(|rc| {
                                    x >= rc.left - 8.0 && x <= rc.right + 8.0
                                })
                            })
                            .map_or(DockHoverTarget::None, DockHoverTarget::App),
                        _ => DockHoverTarget::None,
                    }
                } else {
                    hit
                };

                match (pressed, effective_hit) {
                    (PressedDockTarget::Start, DockHoverTarget::Start) => {
                        self.start_is_pressed = false;
                        self.start_click_velocity = CLICK_BOUNCE_IMPULSE;
                        DockAction::OpenStartMenu
                    }
                    (PressedDockTarget::App(key), DockHoverTarget::App(idx)) => {
                        let valid_match = self.apps.get(idx).is_some_and(|a| {
                            a.stable_key == key && a.lifecycle != DockItemLifecycle::Exiting
                        });
                        if valid_match {
                            let app = {
                                let slot = &mut self.apps[idx];
                                slot.is_pressed = false;
                                slot.click_velocity = CLICK_BOUNCE_IMPULSE;
                                slot.clone()
                            };
                            // Dismiss temporary edge-reveal smoothly after launching/switching.
                            if self.edge_revealed && !self.drawer_expanded {
                                self.edge_revealed = false;
                                self.edge_dwell_start = None;
                                self.edge_leave_start = None;
                            }
                            if app.windows.len() > 1 {
                                // Multi-window group click:
                                // - If one window in the group is already focused -> cycle to next window.
                                // - Otherwise -> focus the last active window in this group.
                                let target_hwnd = if let Some(fg_pos) =
                                    app.windows.iter().position(|w| w.is_foreground)
                                {
                                    app.windows[(fg_pos + 1) % app.windows.len()].hwnd
                                } else {
                                    self.last_active_group_hwnd
                                        .get(&app.stable_key)
                                        .copied()
                                        .filter(|last| app.windows.iter().any(|w| w.hwnd == *last))
                                        .or(app.hwnd)
                                        .unwrap_or(app.windows[0].hwnd)
                                };
                                self.last_active_group_hwnd
                                    .insert(app.stable_key.clone(), target_hwnd);
                                DockAction::ActivatePreviewWindow(target_hwnd)
                            } else if let Some(target_hwnd) = app.hwnd {
                                DockAction::ClickApp(target_hwnd)
                            } else if let DockSlotKind::Pinned {
                                path, args, aumid, ..
                            } = app.kind
                            {
                                launch_pinned_target(&path, args.as_deref(), aumid.as_deref());
                                DockAction::None
                            } else {
                                DockAction::None
                            }
                        } else {
                            self.release_all_pressed_flags();
                            DockAction::None
                        }
                    }
                    _ => {
                        self.release_all_pressed_flags();
                        DockAction::None
                    }
                }
            }
            DockEvent::MiddleDown {
                hwnd_raw,
                x_px,
                y_px,
            } => {
                let Some((ev_hwnd, ev_mon, ev_layout)) = self.resolve_event_surface(hwnd_raw)
                else {
                    return DockAction::None;
                };
                self.set_active_dock_hwnd(ev_hwnd);
                self.close_preview_popup();
                let (x, y) = ev_mon.client_px_to_dip(x_px, y_px);
                let drawer_interactive = self.drawer_spring.position() > 0.35;
                if let DockHoverTarget::App(idx) = ev_layout.hit_test(x, y, drawer_interactive) {
                    if let Some(app) = self.apps.get(idx).cloned() {
                        if app.lifecycle != DockItemLifecycle::Exiting {
                            match app.kind {
                                DockSlotKind::Pinned {
                                    path, args, aumid, ..
                                } => {
                                    launch_pinned_target(&path, args.as_deref(), aumid.as_deref());
                                }
                                DockSlotKind::Unpinned {
                                    exe_path, aumid, ..
                                } => {
                                    if aumid.is_some() {
                                        launch_pinned_target("", None, aumid.as_deref());
                                    } else if let Some(path) = exe_path {
                                        launch_app_shell_execute(&path, None);
                                    }
                                }
                            }
                        }
                    }
                }
                DockAction::None
            }
            DockEvent::RightUp {
                hwnd_raw,
                x_px,
                y_px,
            } => {
                let Some((ev_hwnd, ev_mon, ev_layout)) = self.resolve_event_surface(hwnd_raw)
                else {
                    return DockAction::None;
                };
                self.set_active_dock_hwnd(ev_hwnd);
                self.close_preview_popup();
                self.clear_tray_tooltip(true);
                let (x, y) = ev_mon.client_px_to_dip(x_px, y_px);
                let drawer_interactive = self.drawer_spring.position() > 0.35;
                let hit = ev_layout.hit_test(x, y, drawer_interactive);
                tracing::debug!(
                    hwnd_raw,
                    x_px,
                    y_px,
                    x_dip = x,
                    y_dip = y,
                    ?hit,
                    drawer_interactive,
                    "Dock RightUp"
                );
                if let Some(tray_target) =
                    ev_layout.hit_test_tray_context(x, y, drawer_interactive)
                {
                    self.handle_tray_context_menu(tray_target);
                    return DockAction::None;
                }
                match hit {
                    DockHoverTarget::App(idx) => {
                        if self
                            .apps
                            .get(idx)
                            .is_some_and(|a| a.lifecycle != DockItemLifecycle::Exiting)
                        {
                            self.handle_app_context_menu(idx, overlay_hwnd);
                        }
                        DockAction::None
                    }
                    DockHoverTarget::None => {
                        // Also allow right-click on empty pill background / dividers inside the pill.
                        let pill = ev_layout.pill_rect;
                        let hit_bottom = (DOCK_WINDOW_HEIGHT_PX as f32).max(pill.bottom);
                        if x >= pill.left - 2.0
                            && x <= pill.right + 2.0
                            && y >= pill.top - 2.0
                            && y <= hit_bottom + 2.0
                        {
                            self.handle_dock_context_menu()
                        } else {
                            DockAction::None
                        }
                    }
                    // Start, Chevron, HiddenIcons, etc. -> Dock menu.
                    _ => self.handle_dock_context_menu(),
                }
            }
            DockEvent::EdgePollTick => {
                self.poll_bottom_edge_cursor();
                DockAction::None
            }
            DockEvent::ControlCenterRepositionTick => {
                self.reposition_control_center_tick();
                DockAction::None
            }
            DockEvent::ConfigPollTick => {
                if !defer_heavy_poll {
                    let latest_progress = poll_explorer_transfer_progress();
                    let progress_changed = latest_progress != self.explorer_progress_target;
                    if progress_changed {
                        if let Some(snap) = latest_progress {
                            self.explorer_progress_status = snap.status;
                            if self.explorer_progress_target.is_none()
                                && self.explorer_progress_alpha <= ICON_ANIM_SETTLE_EPS
                            {
                                self.explorer_progress_value = snap.fraction;
                            }
                        }
                        self.explorer_progress_target = latest_progress;
                        if !self.has_active_animation() {
                            let _ = self.render_current(false);
                        }
                    }
                }
                return self.poll_and_reload_config(overlay_hwnd);
            }
            DockEvent::RestartShell => {
                return DockAction::RestartShell;
            }
            DockEvent::PreviewHoverTick => {
                self.on_preview_hover_timer_fired();
                DockAction::None
            }
            DockEvent::PreviewWatchTick => {
                self.on_preview_watch_tick();
                DockAction::None
            }
            DockEvent::TaskbarCreated => {
                sync_windows_taskbar(self.dock_enabled);
                self.sync_taskbar_watchdog_timer();
                DockAction::None
            }
            DockEvent::AppsSyncTick => {
                if !defer_heavy_poll && !self.overview_active {
                    let apps_changed = self.refresh_running_apps(overlay_hwnd, true);
                    self.evaluate_intellihide_immediate();
                    if apps_changed && !self.has_active_animation() {
                        self.recompute_layout_and_hit_rect();
                        let _ = self.render_current(false);
                    }
                }
                DockAction::None
            }
            DockEvent::TaskbarPinsSyncTick => {
                if !defer_heavy_poll {
                    let latest_sig = compute_taskbar_pins_signature();
                    if latest_sig != self.taskbar_pins_sig {
                        self.taskbar_pins_sig = latest_sig;
                        self.taskbar_pins = scan_windows_taskbar_pins();
                        let apps_changed = self.refresh_running_apps(overlay_hwnd, true);
                        if apps_changed && !self.has_active_animation() {
                            self.recompute_layout_and_hit_rect();
                            let _ = self.render_current(false);
                        }
                    }
                }
                DockAction::None
            }
            DockEvent::DesktopChanged => {
                enforce_windows_taskbar_hidden();
                self.start_menu_recheck_until = Some(Instant::now() + START_MENU_RECHECK_WINDOW);
                self.last_start_menu_poll = None;
                let apps_changed = self.refresh_running_apps(overlay_hwnd, true);
                self.evaluate_intellihide_immediate();
                if apps_changed && !self.has_active_animation() {
                    self.recompute_layout_and_hit_rect();
                    let _ = self.render_current(false);
                }
                DockAction::None
            }
            DockEvent::TrayClockTick => {
                if self.drawer_expanded || self.drawer_spring.position() > 0.01 {
                    let (t, d) = query_dock_clock_lines();
                    if t != self.clock_time || d != self.clock_date {
                        self.clock_time = t;
                        self.clock_date = d;
                        self.clock_time_utf16 = self.clock_time.encode_utf16().collect();
                        self.clock_date_utf16 = self.clock_date.encode_utf16().collect();
                        if !self.has_active_animation() {
                            let _ = self.render_current(false);
                        }
                    }
                }
                DockAction::None
            }
            DockEvent::TrayStatusTick => {
                if !defer_heavy_poll
                    && (self.drawer_expanded || self.drawer_spring.position() > 0.01)
                {
                    let latest = self.status_monitor.poll();
                    if latest != self.status {
                        let battery_presence_changed = matches!(
                            (&self.status.battery, &latest.battery),
                            (BatteryStatus::NoBattery, BatteryStatus::Present { .. })
                                | (BatteryStatus::Present { .. }, BatteryStatus::NoBattery)
                        );
                        self.status = latest;
                        if battery_presence_changed {
                            self.recompute_layout_and_hit_rect();
                        }
                        if !self.has_active_animation() {
                            let _ = self.render_current(false);
                        }
                    }
                }
                DockAction::None
            }
            DockEvent::DisplayChanged => {
                self.handle_display_changed();
                DockAction::DisplayChanged
            }
            DockEvent::SecondaryAppBarPosChanged { hwnd_raw } => {
                let size = self.config.dock_size;
                let dock_enabled = self.dock_enabled;
                let mode = self.visibility_mode;
                if let Some(sec) = self
                    .secondary_docks
                    .iter_mut()
                    .find(|s| s.hwnd().0 as isize == hwnd_raw)
                {
                    sec.sync_appbar(dock_enabled, mode, size, WM_DOCK_APPBAR_CALLBACK);
                }
                DockAction::None
            }
        }
    }

    fn set_hover_target(&mut self, target: DockHoverTarget) {
        self.update_hover_and_magnification(target, None);
    }

    /// Applies the exact Task View / GNOME Overview cosine magnification wave across all
    /// running app icons using continuous pointer `cursor_x` vs each icon's resting center X.
    fn update_hover_and_magnification(
        &mut self,
        target: DockHoverTarget,
        mag_cursor_x: Option<f32>,
    ) {
        self.hover = target;
        if let Some(st) = unsafe { multimon::hit_state_for_hwnd(self.active_dock_hwnd) } {
            st.hovering_interactive
                .store(target != DockHoverTarget::None, Ordering::Relaxed);
        }

        let (start_rest_cx, app_rest_cxs) = {
            let (_, active_layout) = self.active_mon_and_layout();
            (
                active_layout.start_rest_center_x,
                active_layout.app_rest_centers_x.clone(),
            )
        };

        let mag_pct = normalize_dock_magnification(self.config.dock_magnification);
        self.start_scale_target = match mag_cursor_x {
            Some(cx) => compute_cosine_mag_target(cx, start_rest_cx, mag_pct),
            None => 1.0,
        };
        self.start_hover_target = if target == DockHoverTarget::Start {
            1.0
        } else {
            0.0
        };

        let hovered_app = match target {
            DockHoverTarget::App(idx) if idx < self.apps.len() => Some(idx),
            _ => None,
        };

        for (idx, app) in self.apps.iter_mut().enumerate() {
            if app.lifecycle == DockItemLifecycle::Exiting {
                app.scale_target = 1.0;
                app.lift_target = 0.0;
                app.hover_target = 0.0;
                continue;
            }
            let scale_target = match (mag_cursor_x, app_rest_cxs.get(idx)) {
                (Some(cx), Some(&rest_cx)) => compute_cosine_mag_target(cx, rest_cx, mag_pct),
                _ => 1.0,
            };
            app.scale_target = scale_target;
            // Bottom-aligned icons naturally lift as `ICON_BASE_SIZE * scale` grows (matching Task View).
            app.lift_target = 0.0;
            app.hover_target = if hovered_app == Some(idx) { 1.0 } else { 0.0 };
        }

        match target {
            DockHoverTarget::Start => {
                self.tooltip_item = Some(TooltipItem::Start);
                self.tooltip_target = 1.0;
            }
            DockHoverTarget::App(h) if h < self.apps.len() => {
                let suppress_tooltip = self.preview_popup.is_visible()
                    && !self.apps[h].windows.is_empty();
                if suppress_tooltip {
                    self.tooltip_target = 0.0;
                    self.tooltip_alpha = 0.0;
                } else {
                    self.tooltip_item = Some(TooltipItem::App(h));
                    self.tooltip_target = 1.0;
                }
            }
            _ => {
                self.tooltip_target = 0.0;
            }
        }

        self.sync_preview_on_hover_target(target);
    }

    /// Processes an event from `LycoShellDockPreviewWindow` (hover, leave, card click, or `×` close).
    pub fn handle_preview_event(&mut self, event: DockPreviewEvent) -> DockAction {
        if matches!(event, DockPreviewEvent::MouseMove { .. }) {
            self.preview_grace_deadline = None;
        }

        match self.preview_popup.handle_event(event) {
            DockPreviewOutcome::None => DockAction::None,
            DockPreviewOutcome::ActivateWindow(target_hwnd) => {
                self.close_preview_popup();
                if self.edge_revealed && !self.drawer_expanded {
                    self.edge_revealed = false;
                    self.edge_dwell_start = None;
                    self.edge_leave_start = None;
                }
                DockAction::ActivatePreviewWindow(target_hwnd)
            }
            DockPreviewOutcome::ClosedWindow(_) => {
                if !self.preview_popup.is_visible() {
                    self.stop_preview_watch_timer();
                    self.preview_grace_deadline = None;
                }
                notify_desktop_changed();
                DockAction::None
            }
        }
    }

    fn sync_preview_on_hover_target(&mut self, target: DockHoverTarget) {
        if !self.dock_enabled
            || self.fullscreen_active
            || self.overview_active
            || self.context_menu_open
        {
            self.close_preview_popup();
            return;
        }

        let valid_running_app = match target {
            DockHoverTarget::App(idx) => self.apps.get(idx).and_then(|app| {
                if app.lifecycle != DockItemLifecycle::Exiting && !app.windows.is_empty() {
                    Some((idx, app.stable_key.clone()))
                } else {
                    None
                }
            }),
            _ => None,
        };

        if let Some((idx, app_key)) = valid_running_app {
            self.preview_grace_deadline = None;
            if self.preview_popup.is_visible() {
                self.stop_preview_hover_timer();
                if self.preview_popup.current_app_key() != Some(app_key.as_str()) {
                    // Direct app-to-app transition: update preview cards immediately without delay.
                    self.open_preview_for_app(idx);
                }
            } else if self.preview_hover_pending_key.as_deref() != Some(app_key.as_str()) {
                self.preview_hover_pending_key = Some(app_key);
                unsafe {
                    let _ = SetTimer(
                        Some(self.hwnd()),
                        TIMER_ID_PREVIEW_HOVER,
                        PREVIEW_HOVER_DELAY_MS,
                        None,
                    );
                }
                self.preview_hover_timer_active = true;
            }
        } else {
            self.stop_preview_hover_timer();
            if self.preview_popup.is_visible() && self.preview_grace_deadline.is_none() {
                // Bridge grace timer (~250ms): give the cursor time to cross the 8px gap
                // onto the preview popup (or switch directly to another running Dock icon).
                self.preview_grace_deadline =
                    Some(Instant::now() + PREVIEW_BRIDGE_GRACE_DURATION);
            }
        }
    }

    fn on_preview_hover_timer_fired(&mut self) {
        let pending_key = self.preview_hover_pending_key.clone();
        self.stop_preview_hover_timer();

        if !self.dock_enabled
            || self.fullscreen_active
            || self.overview_active
            || self.context_menu_open
        {
            return;
        }

        let Some(expected_key) = pending_key else {
            return;
        };
        let DockHoverTarget::App(idx) = self.hover else {
            return;
        };
        let Some(app) = self.apps.get(idx) else {
            return;
        };
        if app.lifecycle == DockItemLifecycle::Exiting
            || app.stable_key != expected_key
            || app.windows.is_empty()
        {
            return;
        }

        // Re-verify Fullscreen Game Hands-Off on the hovered monitor right before showing popup.
        let (active_mon, _) = self.active_mon_and_layout();
        let (is_fs, _) = evaluate_foreground_obstruction(active_mon.rect, active_mon.dpi_scale);
        if is_fs {
            if active_mon.primary {
                self.fullscreen_active = true;
            }
            return;
        }

        self.open_preview_for_app(idx);
        self.tooltip_target = 0.0;
        self.tooltip_alpha = 0.0;
        if !self.has_active_animation() {
            let _ = self.render_current(false);
        }
    }

    fn open_preview_for_app(&mut self, idx: usize) {
        let Some(app) = self.apps.get(idx) else {
            return;
        };
        if app.windows.is_empty() {
            self.close_preview_popup();
            return;
        }

        let (active_mon, active_layout) = self.active_mon_and_layout();
        let icon_client_cx_dip = active_layout
            .app_rects
            .get(idx)
            .map(|rc| (rc.left + rc.right) * 0.5)
            .or_else(|| active_layout.app_rest_centers_x.get(idx).copied())
            .unwrap_or((active_layout.pill_rect.left + active_layout.pill_rect.right) * 0.5);

        let (win_origin_x, win_origin_y) = active_mon.win_origin();
        let icon_screen_cx = win_origin_x + active_mon.dip_to_px(icon_client_cx_dip);
        let extra_lift_px = active_mon.dip_to_px(self.preview_magnification_lift_px() as f32);
        let pill_top_screen_y =
            win_origin_y + active_mon.dip_to_px(active_layout.pill_rect.top) - extra_lift_px;

        let app_key = app.stable_key.clone();
        let specs = app.windows.clone();
        self.preview_popup.show_for_app(
            &app_key,
            &specs,
            icon_screen_cx,
            pill_top_screen_y,
            active_mon.rect,
            self.theme,
        );

        if self.preview_popup.is_visible() {
            self.preview_grace_deadline = None;
            self.preview_outside_mouse_was_down = is_any_mouse_button_down();
            self.start_preview_watch_timer();
        } else {
            self.stop_preview_watch_timer();
        }
    }

    fn on_preview_watch_tick(&mut self) {
        if !self.preview_popup.is_visible() {
            self.stop_preview_watch_timer();
            return;
        }
        if !self.dock_enabled
            || self.overview_active
            || self.fullscreen_active
            || self.context_menu_open
        {
            self.close_preview_popup();
            return;
        }

        if self.preview_popup.prune_closed_windows() {
            self.stop_preview_watch_timer();
            self.preview_grace_deadline = None;
            return;
        }

        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }

        let on_preview = self.preview_popup.contains_screen_point(pt);
        let on_active_icon = self.is_screen_point_on_active_preview_icon(pt);

        let mouse_down = is_any_mouse_button_down();
        if mouse_down && !self.preview_outside_mouse_was_down && !on_preview {
            self.close_preview_popup();
            return;
        }
        self.preview_outside_mouse_was_down = mouse_down;

        if on_preview || on_active_icon {
            self.preview_grace_deadline = None;
        } else {
            let now = Instant::now();
            match self.preview_grace_deadline {
                None => {
                    self.preview_grace_deadline = Some(now + PREVIEW_BRIDGE_GRACE_DURATION);
                }
                Some(deadline) if now >= deadline => {
                    self.close_preview_popup();
                }
                Some(_) => {}
            }
        }
    }

    /// Computes the dynamic upward Y-offset (in px) for the floating preview popup when
    /// Dock magnification exceeds `50%`, preventing magnified icons from overlapping the thumbnail.
    ///
    /// - `magnification <= 50%`: returns `0` (keeps default preview position).
    /// - `magnification > 50%`: derives the steady `peak_magnified_icon_top` from `icon_base_size`
    ///   and the active magnification factor so the popup never jitters on micro mouse movement,
    ///   lifting proportionally to the overlap plus a `10 px` clearance gap.
    fn preview_magnification_lift_px(&self) -> i32 {
        let mag_pct = normalize_dock_magnification(self.config.dock_magnification);
        if mag_pct <= 50 {
            return 0;
        }
        let metrics = DockMetrics::for_size(self.config.dock_size);
        let extra_scale =
            ((ICON_MAX_SIZE / ICON_BASE_SIZE) - 1.0) * (mag_pct as f32 / 100.0) * DOCK_MAG_GAIN_MULTIPLIER;
        let peak_icon_h = metrics.icon_base_size * (1.0 + extra_scale);
        let pill_top = self.layout.pill_rect.top;
        let pill_bottom = self.layout.pill_rect.bottom;
        let peak_icon_top = (pill_bottom - 8.0) - peak_icon_h - 4.0;
        let default_preview_bottom = pill_top - 8.0;
        let safe_preview_bottom = peak_icon_top - 10.0;
        (default_preview_bottom - safe_preview_bottom)
            .max(0.0)
            .ceil() as i32
    }

    fn is_screen_point_on_active_preview_icon(&self, pt: POINT) -> bool {
        let Some(active_key) = self.preview_popup.current_app_key() else {
            return false;
        };
        let Some(idx) = self
            .apps
            .iter()
            .position(|a| a.stable_key == active_key && a.lifecycle != DockItemLifecycle::Exiting)
        else {
            return false;
        };
        let (active_mon, active_layout) = self.active_mon_and_layout();
        let Some(&rc) = active_layout.app_rects.get(idx) else {
            return false;
        };

        let (win_origin_x, win_origin_y) = active_mon.win_origin();
        let (client_x, client_y) =
            active_mon.client_px_to_dip(pt.x - win_origin_x, pt.y - win_origin_y);
        let bridge_top =
            active_layout.pill_rect.top - 8.0 - (self.preview_magnification_lift_px() as f32);
        client_x >= rc.left - 4.0
            && client_x <= rc.right + 4.0
            && client_y >= bridge_top
            && client_y <= (DOCK_WINDOW_HEIGHT_PX as f32) + 4.0
    }

    fn stop_preview_hover_timer(&mut self) {
        self.preview_hover_pending_key = None;
        if self.preview_hover_timer_active {
            self.preview_hover_timer_active = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd()), TIMER_ID_PREVIEW_HOVER);
            }
        }
    }

    fn start_preview_watch_timer(&mut self) {
        if !self.preview_watch_timer_active {
            self.preview_watch_timer_active = true;
            unsafe {
                let _ = SetTimer(
                    Some(self.hwnd()),
                    TIMER_ID_PREVIEW_WATCH,
                    PREVIEW_WATCH_INTERVAL_MS,
                    None,
                );
            }
        }
    }

    fn stop_preview_watch_timer(&mut self) {
        if self.preview_watch_timer_active {
            self.preview_watch_timer_active = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd()), TIMER_ID_PREVIEW_WATCH);
            }
        }
    }

    pub fn close_preview_popup(&mut self) {
        self.stop_preview_hover_timer();
        self.stop_preview_watch_timer();
        self.preview_grace_deadline = None;
        self.preview_popup.hide();
    }

    fn toggle_drawer(&mut self) {
        self.drawer_expanded = !self.drawer_expanded;
        if self.drawer_expanded {
            // Immediately refresh clock & system status on expand so the drawer opens with fresh data.
            let (t, d) = query_dock_clock_lines();
            self.clock_time = t;
            self.clock_date = d;
            self.clock_time_utf16 = self.clock_time.encode_utf16().collect();
            self.clock_date_utf16 = self.clock_date.encode_utf16().collect();
            self.status = self.status_monitor.poll();
            self.drawer_spring.set_target(1.0);
        } else {
            self.drawer_spring.set_target(0.0);
        }
        self.recompute_layout_and_hit_rect();
        self.sync_click_through_with_cursor();
        self.sync_tray_timers();
        self.sync_edge_poll_timer();
    }

    /// Displays a native Win32 popup context menu (`CreatePopupMenu` + `TrackPopupMenuEx`)
    /// for a Pinned App (`"Open New Window"`, `"Unpin from Dock"`) or Unpinned Running App
    /// (`"Pin to Dock"`), persisting changes to `config.toml` and immediately refreshing the Dock.
    fn handle_app_context_menu(&mut self, idx: usize, overlay_hwnd: HWND) {
        let Some(app) = self.apps.get(idx).cloned() else {
            return;
        };

        const CMD_OPEN_NEW_WINDOW: usize = 1;
        const CMD_UNPIN_FROM_DOCK: usize = 2;
        const CMD_PIN_TO_DOCK: usize = 3;

        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let _menu_guard = MenuGuard(hmenu);

        match &app.kind {
            DockSlotKind::Pinned { .. } => {
                unsafe {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_OPEN_NEW_WINDOW,
                        w!("Open New Window"),
                    );
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_UNPIN_FROM_DOCK,
                        w!("Unpin from Dock"),
                    );
                }
            }
            DockSlotKind::Unpinned { .. } => {
                unsafe {
                    let _ = AppendMenuW(hmenu, MF_STRING, CMD_PIN_TO_DOCK, w!("Pin to Dock"));
                }
            }
        }

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };

        self.context_menu_open = true;
        let hwnd = if self.active_dock_hwnd.is_invalid() {
            self.hwnd()
        } else {
            self.active_dock_hwnd
        };
        self.set_click_through_for_hwnd(hwnd, false);
        // Per MSDN: `SetForegroundWindow` before `TrackPopupMenuEx` + `PostMessageW(WM_NULL)` after
        // ensures clicking outside the context menu immediately dismisses it.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        let flags = (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_NONOTIFY).0;
        let cmd = unsafe { TrackPopupMenuEx(hmenu, flags, pt.x, pt.y, hwnd, None) }.0 as usize;
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        self.context_menu_open = false;

        match cmd {
            CMD_OPEN_NEW_WINDOW => {
                if let DockSlotKind::Pinned {
                    path, args, aumid, ..
                } = app.kind
                {
                    launch_pinned_target(&path, args.as_deref(), aumid.as_deref());
                }
            }
            CMD_UNPIN_FROM_DOCK => {
                if let DockSlotKind::Pinned { source, .. } = app.kind {
                    let unpinned_name = match source {
                        PinnedSource::Manual(pinned_index) => self
                            .config
                            .unpin_app_at(pinned_index)
                            .map(|removed| removed.name),
                        PinnedSource::TaskbarLnk(dedup_key) => {
                            self.config.hide_taskbar_pin(dedup_key);
                            Some(String::from_utf16_lossy(&app.title_utf16))
                        }
                    };
                    if let Some(name) = unpinned_name {
                        if let Err(err) = self.save_config() {
                            tracing::warn!(error = %err, "Failed to save config.toml after Unpin");
                        } else {
                            tracing::info!(name = %name, "Unpinned app from Bottom Dock");
                        }
                        self.set_hover_target(DockHoverTarget::None);
                        self.refresh_running_apps(overlay_hwnd, true);
                        if !self.has_active_animation() {
                            self.recompute_layout_and_hit_rect();
                            let _ = self.render_current(false);
                        }
                    }
                }
            }
            CMD_PIN_TO_DOCK => {
                if let DockSlotKind::Unpinned {
                    exe_path,
                    exe_name_lower,
                    aumid,
                    ..
                } = app.kind
                {
                    let resolved_path = exe_path
                        .or_else(|| app.hwnd.and_then(query_process_exe_path_string));
                    let resolved_aumid = aumid
                        .or_else(|| {
                            app.hwnd
                                .and_then(|h| self.hwnd_aumid_cache.get(&(h.0 as isize)).cloned())
                        })
                        .or_else(|| app.hwnd.and_then(query_window_aumid));
                    let new_pin = if let Some(aumid_val) = resolved_aumid {
                        let clean_title = String::from_utf16_lossy(&app.title_utf16)
                            .trim()
                            .to_owned();
                        let name = if !clean_title.is_empty() {
                            clean_title
                        } else {
                            resolved_path
                                .as_deref()
                                .map(derive_pinned_display_name)
                                .unwrap_or_else(|| "App".to_owned())
                        };
                        let filtered_match_exe = exe_name_lower
                            .filter(|e| e != "applicationframehost.exe");
                        let stored_path = resolved_path
                            .filter(|p| extract_exe_filename_lower(p) != "applicationframehost.exe")
                            .unwrap_or_default();
                        Some(PinnedApp {
                            name,
                            path: stored_path,
                            args: None,
                            match_exe: filtered_match_exe,
                            aumid: Some(aumid_val),
                        })
                    } else if let Some(path) = resolved_path {
                        let match_exe = exe_name_lower
                            .or_else(|| Some(extract_exe_filename_lower(&path)));
                        let name = derive_pinned_display_name(&path);
                        Some(PinnedApp {
                            name,
                            path,
                            args: None,
                            match_exe,
                            aumid: None,
                        })
                    } else {
                        None
                    };

                    if let Some(pin_entry) = new_pin {
                        let pin_name = pin_entry.name.clone();
                        if self.config.pin_app(pin_entry) {
                            if let Err(err) = self.save_config() {
                                tracing::warn!(error = %err, "Failed to save config.toml after Pin");
                            } else {
                                tracing::info!(name = %pin_name, "Pinned app to Bottom Dock");
                            }
                            self.set_hover_target(DockHoverTarget::None);
                            self.refresh_running_apps(overlay_hwnd, true);
                            if !self.has_active_animation() {
                                self.recompute_layout_and_hit_rect();
                                let _ = self.render_current(false);
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        // Immediately re-sync `WS_EX_TRANSPARENT` with live cursor position after `TrackPopupMenuEx`.
        self.sync_click_through_with_cursor();
    }

    /// Displays a Taskbar-style native Win32 popup context menu when right-clicking on
    /// empty Dock pill space, dividers, Start, or the Tray area.
    fn handle_dock_context_menu(&mut self) -> DockAction {
        const CMD_TASK_MANAGER: usize = 1;
        const CMD_TASKBAR_SETTINGS: usize = 2;
        const CMD_STAGE_MANAGER: usize = 3;
        const CMD_HIDE_TASKBAR: usize = 4;
        const CMD_OPEN_CONFIG: usize = 6;
        const CMD_QUIT_SHELL: usize = 7;
        const CMD_UNSTUCK_WINDOWS: usize = 8;
        const CMD_THEME_DARK: usize = 20;
        const CMD_THEME_LIGHT: usize = 21;
        const CMD_THEME_ACRYLIC: usize = 22;
        const CMD_THEME_TRANSLUCENT: usize = 23;

        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return DockAction::None;
        };
        let _menu_guard = MenuGuard(hmenu);

        let stage_flags = MF_STRING
            | if self.stage_manager_active {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let taskbar_flags = MF_STRING
            | if self.dock_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let theme_flag = |t: DockTheme| {
            MF_STRING | if self.theme == t { MF_CHECKED } else { MF_UNCHECKED }
        };

        unsafe {
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_TASK_MANAGER, w!("Task Manager"));
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_TASKBAR_SETTINGS,
                w!("Windows Taskbar Settings"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, stage_flags, CMD_STAGE_MANAGER, w!("Stage Manager"));
            let _ = AppendMenuW(
                hmenu,
                taskbar_flags,
                CMD_HIDE_TASKBAR,
                w!("Hide Windows Taskbar"),
            );

            // Cascading "Dock Theme" submenu (`Dark` / `Light` / `Acrylic` / `Translucent`).
            // Once attached via `MF_POPUP`, `DestroyMenu(hmenu)` owns and destroys `theme_menu`.
            if let Ok(theme_menu) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    theme_menu,
                    theme_flag(DockTheme::Dark),
                    CMD_THEME_DARK,
                    w!("Dark"),
                );
                let _ = AppendMenuW(
                    theme_menu,
                    theme_flag(DockTheme::Light),
                    CMD_THEME_LIGHT,
                    w!("Light"),
                );
                let _ = AppendMenuW(
                    theme_menu,
                    theme_flag(DockTheme::Acrylic),
                    CMD_THEME_ACRYLIC,
                    w!("Acrylic"),
                );
                let _ = AppendMenuW(
                    theme_menu,
                    theme_flag(DockTheme::Translucent),
                    CMD_THEME_TRANSLUCENT,
                    w!("Translucent"),
                );
                let _ = AppendMenuW(
                    hmenu,
                    MF_POPUP,
                    theme_menu.0 as usize,
                    w!("Dock Theme"),
                );
            }

            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_UNSTUCK_WINDOWS,
                w!("Unstuck Windows"),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_OPEN_CONFIG,
                w!("Open Config (config.toml)"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_QUIT_SHELL, w!("Quit lyco-shell"));
        }

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };

        self.context_menu_open = true;
        let hwnd = if self.active_dock_hwnd.is_invalid() {
            self.hwnd()
        } else {
            self.active_dock_hwnd
        };
        self.set_click_through_for_hwnd(hwnd, false);
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        let flags = (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_NONOTIFY).0;
        let cmd = unsafe { TrackPopupMenuEx(hmenu, flags, pt.x, pt.y, hwnd, None) }.0 as usize;
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        self.context_menu_open = false;

        let action = match cmd {
            CMD_TASK_MANAGER => {
                launch_app_shell_execute("taskmgr.exe", None);
                DockAction::None
            }
            CMD_TASKBAR_SETTINGS => {
                launch_app_shell_execute("ms-settings:taskbar", None);
                DockAction::None
            }
            CMD_STAGE_MANAGER => DockAction::ToggleStageManager,
            CMD_UNSTUCK_WINDOWS => DockAction::UnstuckWindows,
            CMD_HIDE_TASKBAR => DockAction::ToggleHideWindowsTaskbar,
            CMD_THEME_DARK => {
                self.set_theme(DockTheme::Dark);
                DockAction::None
            }
            CMD_THEME_LIGHT => {
                self.set_theme(DockTheme::Light);
                DockAction::None
            }
            CMD_THEME_ACRYLIC => {
                self.set_theme(DockTheme::Acrylic);
                DockAction::None
            }
            CMD_THEME_TRANSLUCENT => {
                self.set_theme(DockTheme::Translucent);
                DockAction::None
            }
            CMD_OPEN_CONFIG => {
                let path_str = self.config_path.to_string_lossy().into_owned();
                launch_app_shell_execute(&path_str, None);
                DockAction::None
            }
            CMD_QUIT_SHELL => {
                emergency_restore_windows_taskbar();
                DockAction::QuitShell
            }
            _ => DockAction::None,
        };

        self.sync_click_through_with_cursor();
        action
    }

    /// Displays a contextual native Win32 popup menu specific to the right-clicked tray icon
    /// (Network/Wi-Fi, Volume/Sound, Battery, Clock/Date, or Notification Bell).
    fn handle_tray_context_menu(&mut self, target: TrayContextTarget) {
        const CMD_PRIMARY: usize = 1;
        const CMD_SECONDARY: usize = 2;

        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let _menu_guard = MenuGuard(hmenu);

        unsafe {
            match target {
                TrayContextTarget::Volume => {
                    let _ = AppendMenuW(hmenu, MF_STRING, CMD_PRIMARY, w!("Sound settings"));
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_SECONDARY,
                        w!("Open volume mixer"),
                    );
                }
                TrayContextTarget::Network => {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_PRIMARY,
                        w!("Network and Internet settings"),
                    );
                    let _ = AppendMenuW(hmenu, MF_STRING, CMD_SECONDARY, w!("Wi-Fi settings"));
                }
                TrayContextTarget::Battery => {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_PRIMARY,
                        w!("Power and battery settings"),
                    );
                }
                TrayContextTarget::Clock => {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_PRIMARY,
                        w!("Adjust date and time"),
                    );
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_SECONDARY,
                        w!("Notification settings"),
                    );
                }
                TrayContextTarget::Bell => {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_PRIMARY,
                        w!("Notification settings"),
                    );
                }
            }
        }

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };

        self.context_menu_open = true;
        let hwnd = if self.active_dock_hwnd.is_invalid() {
            self.hwnd()
        } else {
            self.active_dock_hwnd
        };
        self.set_click_through_for_hwnd(hwnd, false);
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        let flags = (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_NONOTIFY).0;
        let cmd = unsafe { TrackPopupMenuEx(hmenu, flags, pt.x, pt.y, hwnd, None) }.0 as usize;
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        self.context_menu_open = false;

        let uri = match (target, cmd) {
            (TrayContextTarget::Volume, CMD_PRIMARY) => Some("ms-settings:sound"),
            (TrayContextTarget::Volume, CMD_SECONDARY) => Some("ms-settings:apps-volume"),
            (TrayContextTarget::Network, CMD_PRIMARY) => Some("ms-settings:network"),
            (TrayContextTarget::Network, CMD_SECONDARY) => Some("ms-settings:network-wifi"),
            (TrayContextTarget::Battery, CMD_PRIMARY) => Some("ms-settings:powersleep"),
            (TrayContextTarget::Clock, CMD_PRIMARY) => Some("ms-settings:dateandtime"),
            (TrayContextTarget::Clock, CMD_SECONDARY) => Some("ms-settings:notifications"),
            (TrayContextTarget::Bell, CMD_PRIMARY) => Some("ms-settings:notifications"),
            _ => None,
        };
        if let Some(target_uri) = uri {
            launch_app_shell_execute(target_uri, None);
        }

        self.sync_click_through_with_cursor();
    }

    /// Merges manual `config.toml` Pinned Apps, live-synced Windows Taskbar `.lnk` Pinned Apps,
    /// and currently running desktop windows (`enum_windows.rs`), matching by AUMID (UWP/Store)
    /// first and executable filename second, while preserving smooth `Entering`/`Present`/`Exiting`
    /// lifecycle animations and per-icon hover magnification state.
    fn refresh_running_apps(&mut self, overlay_hwnd: HWND, animate_changes: bool) -> bool {
        let fg = unsafe { GetForegroundWindow() };
        let entries: Vec<WindowEntry> = enumerate_switcher_windows(overlay_hwnd);

        struct RunningMeta<'a> {
            entry: &'a WindowEntry,
            exe_path: Option<String>,
            exe_name_lower: Option<String>,
            aumid: Option<String>,
            aumid_key: Option<String>,
        }

        // Prune sticky `hwnd_aumid_cache` entries ONLY when the window is genuinely closed.
        let live_hwnds: HashSet<isize> = entries.iter().map(|e| e.hwnd.0 as isize).collect();
        self.hwnd_aumid_cache.retain(|&raw, _| {
            live_hwnds.contains(&raw)
                && unsafe { IsWindow(Some(HWND(raw as *mut c_void))) }.as_bool()
        });

        // Native DWM rounded corners (`DWMWCP_ROUND`): drop closed or maximized windows from
        // `rounded_hwnds` so restored windows re-receive rounded corners automatically.
        self.rounded_hwnds.retain(|&raw| {
            if !live_hwnds.contains(&raw) {
                return false;
            }
            let h = HWND(raw as *mut c_void);
            unsafe { IsWindow(Some(h)) }.as_bool() && !unsafe { IsZoomed(h) }.as_bool()
        });
        for entry in &entries {
            let raw = entry.hwnd.0 as isize;
            if raw != 0 && !self.rounded_hwnds.contains(&raw) && apply_rounded_corners(entry.hwnd) {
                self.rounded_hwnds.insert(raw);
            }
        }

        let running_meta: Vec<RunningMeta<'_>> = entries
            .iter()
            .map(|entry| {
                let hwnd_key = entry.hwnd.0 as isize;
                let exe_path = query_process_exe_path_string(entry.hwnd);
                let exe_name_lower = exe_path.as_deref().map(extract_exe_filename_lower);
                let fresh_aumid = query_window_aumid(entry.hwnd);
                if let Some(ref resolved) = fresh_aumid {
                    self.hwnd_aumid_cache.insert(hwnd_key, resolved.clone());
                }
                // Sticky: never downgrade a previously known AUMID to `None` on minimize.
                let aumid = fresh_aumid.or_else(|| self.hwnd_aumid_cache.get(&hwnd_key).cloned());
                let aumid_key = aumid.as_deref().map(|s| s.to_ascii_lowercase());
                RunningMeta {
                    entry,
                    exe_path,
                    exe_name_lower,
                    aumid,
                    aumid_key,
                }
            })
            .collect();

        #[derive(Clone, Copy)]
        struct PrevAnim {
            lifecycle: DockItemLifecycle,
            slot_weight: f32,
            opacity: f32,
            entry_y: f32,
            entry_vel: f32,
            hover_progress: f32,
            hover_target: f32,
            scale: f32,
            scale_target: f32,
            lift_y: f32,
            lift_target: f32,
            click_scale: f32,
            click_velocity: f32,
            is_pressed: bool,
            icon_retry_count: u8,
            next_icon_retry_at: Option<Instant>,
        }

        let prev_pinned_count = self.pinned_count.min(self.apps.len());
        let prev_anim: HashMap<String, PrevAnim> = self
            .apps
            .iter()
            .map(|a| {
                (
                    a.stable_key.clone(),
                    PrevAnim {
                        lifecycle: a.lifecycle,
                        slot_weight: a.slot_weight,
                        opacity: a.opacity,
                        entry_y: a.entry_y,
                        entry_vel: a.entry_vel,
                        hover_progress: a.hover_progress,
                        hover_target: a.hover_target,
                        scale: a.scale,
                        scale_target: a.scale_target,
                        lift_y: a.lift_y,
                        lift_target: a.lift_target,
                        click_scale: a.click_scale,
                        click_velocity: a.click_velocity,
                        is_pressed: a.is_pressed,
                        icon_retry_count: a.icon_retry_count,
                        next_icon_retry_at: a.next_icon_retry_at,
                    },
                )
            })
            .collect();

        let apply_prev_or_enter = |item: &mut DockAppItem| {
            if let Some(prev) = prev_anim.get(&item.stable_key) {
                item.hover_progress = prev.hover_progress;
                item.hover_target = prev.hover_target;
                item.scale = prev.scale;
                item.scale_target = prev.scale_target;
                item.lift_y = prev.lift_y;
                item.lift_target = prev.lift_target;
                item.click_scale = prev.click_scale;
                item.click_velocity = prev.click_velocity;
                item.is_pressed = prev.is_pressed;
                item.slot_weight = prev.slot_weight;
                item.opacity = prev.opacity;
                item.entry_y = prev.entry_y;
                item.entry_vel = prev.entry_vel;
                if item.aumid_pair().0.is_none() {
                    item.icon_retry_count = prev.icon_retry_count;
                    item.next_icon_retry_at = prev.next_icon_retry_at;
                } else {
                    item.icon_retry_count = 0;
                    item.next_icon_retry_at = None;
                }
                item.lifecycle = if prev.lifecycle == DockItemLifecycle::Exiting {
                    DockItemLifecycle::Entering
                } else {
                    prev.lifecycle
                };
            } else if animate_changes {
                item.lifecycle = DockItemLifecycle::Entering;
                item.slot_weight = 0.0;
                item.opacity = 0.0;
                item.entry_y = ENTRY_OFFSET_Y_PX;
                item.entry_vel = 0.0;
            } else {
                item.lifecycle = DockItemLifecycle::Present;
                item.slot_weight = 1.0;
                item.opacity = 1.0;
                item.entry_y = 0.0;
                item.entry_vel = 0.0;
            }
        };

        // 1. Build deduplicated effective pinned list: manual `config.toml` + live Windows Taskbar `.lnk`.
        let mut effective_pins: Vec<(PinnedSource, PinnedApp, String)> = Vec::new();
        let mut seen_pin_keys: HashSet<String> = HashSet::new();

        for (idx, pin) in self.config.pinned_apps.iter().enumerate() {
            let dedup_key = pin.dedup_key();
            if seen_pin_keys.insert(dedup_key.clone()) {
                effective_pins.push((PinnedSource::Manual(idx), pin.clone(), dedup_key));
            }
        }
        for pin in &self.taskbar_pins {
            let dedup_key = pin.dedup_key();
            if self.config.is_taskbar_pin_hidden(&dedup_key) {
                continue;
            }
            if seen_pin_keys.insert(dedup_key.clone()) {
                effective_pins.push((
                    PinnedSource::TaskbarLnk(dedup_key.clone()),
                    pin.clone(),
                    dedup_key,
                ));
            }
        }

        let mut claimed_hwnds: HashSet<isize> = HashSet::new();
        let mut new_pinned: Vec<DockAppItem> = Vec::with_capacity(MAX_DOCK_APPS);
        let mut active_pinned_keys: HashSet<String> = HashSet::new();
        let mut active_count: usize = 0;
        let mut config_healed = false;
        let mut healed_taskbar_aumids: Vec<(String, String)> = Vec::new();

        for (source, pin, dedup_key) in effective_pins {
            if active_count >= MAX_DOCK_APPS {
                break;
            }
            let pin_aumid_lower = pin.effective_aumid_lower();
            let pin_match_exe = pin
                .effective_match_exe_lower()
                .filter(|e| e != "applicationframehost.exe");

            let mut best: Option<&RunningMeta<'_>> = None;
            let mut matched_windows: Vec<PreviewWindowSpec> = Vec::new();
            for rm in &running_meta {
                let is_match = if let Some(ref expected_aumid) = pin_aumid_lower {
                    rm.aumid_key.as_deref() == Some(expected_aumid.as_str())
                } else if let Some(ref expected_exe) = pin_match_exe {
                    rm.exe_name_lower.as_deref() == Some(expected_exe.as_str())
                } else {
                    false
                };
                if !is_match {
                    continue;
                }
                claimed_hwnds.insert(rm.entry.hwnd.0 as isize);
                matched_windows.push(PreviewWindowSpec {
                    hwnd: rm.entry.hwnd,
                    title_utf16: rm.entry.display_title_utf16().to_vec(),
                    is_foreground: rm.entry.hwnd == fg && !rm.entry.is_minimized,
                });
                let better = match best {
                    None => true,
                    Some(cur) => {
                        let rm_fg = rm.entry.hwnd == fg && !rm.entry.is_minimized;
                        let cur_fg = cur.entry.hwnd == fg && !cur.entry.is_minimized;
                        if rm_fg != cur_fg {
                            rm_fg
                        } else if rm.entry.is_minimized != cur.entry.is_minimized {
                            !rm.entry.is_minimized
                        } else {
                            false
                        }
                    }
                };
                if better {
                    best = Some(rm);
                }
            }

            let path_key = pin.path.trim().to_ascii_lowercase();
            let stable_key = format!("pin:{dedup_key}");
            let matched_aumid = best.and_then(|m| m.aumid.clone());

            // Auto-heal: if an existing PinnedApp in `config.toml` (or Taskbar `.lnk`) had
            // `aumid: None` and matched a running MSIX/Store app with a valid AUMID, persist
            // `aumid` so its icon stays crisp even after the app is closed.
            if pin.effective_aumid_lower().is_none() {
                if let Some(ref healed_aumid) = matched_aumid {
                    match &source {
                        PinnedSource::Manual(manual_idx) => {
                            if let Some(cfg_pin) = self.config.pinned_apps.get_mut(*manual_idx) {
                                if cfg_pin.effective_aumid_lower().is_none() {
                                    cfg_pin.aumid = Some(healed_aumid.clone());
                                    config_healed = true;
                                }
                            }
                        }
                        PinnedSource::TaskbarLnk(lnk_key) => {
                            healed_taskbar_aumids.push((lnk_key.clone(), healed_aumid.clone()));
                        }
                    }
                }
            }

            matched_windows.sort_by_key(|w| w.hwnd.0 as usize);
            let inherited_aumid = pin.aumid.clone().or(matched_aumid);
            let mut item = make_pinned_dock_item(
                source,
                &pin,
                path_key,
                inherited_aumid,
                stable_key.clone(),
                best.map(|m| m.entry),
                matched_windows,
                fg,
            );
            apply_prev_or_enter(&mut item);
            active_pinned_keys.insert(stable_key);
            new_pinned.push(item);
            active_count += 1;
        }

        if config_healed {
            if let Err(err) = self.save_config() {
                tracing::warn!(error = %err, "Failed to save auto-healed AUMID to config.toml");
            } else {
                tracing::info!("Auto-healed missing AUMID in config.toml for pinned Store/MSIX app");
            }
        }
        for (lnk_key, healed_aumid) in healed_taskbar_aumids {
            if let Some(tp) = self
                .taskbar_pins
                .iter_mut()
                .find(|p| p.dedup_key() == lnk_key && p.effective_aumid_lower().is_none())
            {
                tp.aumid = Some(healed_aumid);
            }
        }

        // Preserve recently removed Pinned items in `Exiting` state until their slot collapses smoothly.
        if animate_changes {
            for prev in &self.apps[..prev_pinned_count] {
                if !active_pinned_keys.contains(&prev.stable_key)
                    && prev.slot_weight >= EXIT_PRUNE_WEIGHT
                {
                    let mut exiting = prev.clone();
                    exiting.lifecycle = DockItemLifecycle::Exiting;
                    exiting.hwnd = None;
                    exiting.windows.clear();
                    exiting.is_foreground = false;
                    exiting.hover_target = 0.0;
                    exiting.scale_target = 1.0;
                    exiting.lift_target = 0.0;
                    new_pinned.push(exiting);
                }
            }
        }

        let pinned_count = new_pinned.len();

        // 2. Unpinned Running Apps grouped by normalized app key (AUMID -> lowercase exe -> HWND)
        // so multiple windows/processes of the same app (e.g. normal + Admin powershell.exe)
        // collapse into a single Dock icon with `windows: Vec<PreviewWindowSpec>`.
        let unpinned_meta: Vec<&RunningMeta<'_>> = running_meta
            .iter()
            .filter(|rm| !claimed_hwnds.contains(&(rm.entry.hwnd.0 as isize)))
            .collect();

        let mut unpinned_groups: HashMap<String, Vec<&RunningMeta<'_>>> = HashMap::new();
        let mut unpinned_group_order: Vec<String> = Vec::new();
        for rm in unpinned_meta {
            let gkey = unpinned_group_key(
                rm.aumid_key.as_deref(),
                rm.exe_name_lower.as_deref(),
                rm.entry.hwnd,
            );
            if !unpinned_groups.contains_key(&gkey) {
                unpinned_group_order.push(gkey.clone());
            }
            unpinned_groups.entry(gkey).or_default().push(rm);
        }

        let build_unpinned_group_item = |gkey: &str, members: &[&RunningMeta<'_>]| -> DockAppItem {
            let mut best: Option<&RunningMeta<'_>> = None;
            let mut matched_windows: Vec<PreviewWindowSpec> = Vec::with_capacity(members.len());
            for &rm in members {
                matched_windows.push(PreviewWindowSpec {
                    hwnd: rm.entry.hwnd,
                    title_utf16: rm.entry.display_title_utf16().to_vec(),
                    is_foreground: rm.entry.hwnd == fg && !rm.entry.is_minimized,
                });
                let better = match best {
                    None => true,
                    Some(cur) => {
                        let rm_fg = rm.entry.hwnd == fg && !rm.entry.is_minimized;
                        let cur_fg = cur.entry.hwnd == fg && !cur.entry.is_minimized;
                        if rm_fg != cur_fg {
                            rm_fg
                        } else if rm.entry.is_minimized != cur.entry.is_minimized {
                            !rm.entry.is_minimized
                        } else {
                            false
                        }
                    }
                };
                if better {
                    best = Some(rm);
                }
            }
            matched_windows.sort_by_key(|w| w.hwnd.0 as usize);
            let rep = best.expect("unpinned group is non-empty");
            make_unpinned_dock_item(
                rep.entry,
                gkey.to_owned(),
                rep.exe_path.clone(),
                rep.exe_name_lower.clone(),
                rep.aumid.clone(),
                matched_windows,
                fg,
            )
        };

        let mut new_unpinned: Vec<DockAppItem> = Vec::new();
        let mut placed_group_keys: HashSet<String> = HashSet::new();

        for prev in &self.apps[prev_pinned_count..] {
            if let Some(members) = unpinned_groups.get(&prev.stable_key) {
                if !placed_group_keys.contains(&prev.stable_key) && active_count < MAX_DOCK_APPS {
                    let mut item = build_unpinned_group_item(&prev.stable_key, members);
                    apply_prev_or_enter(&mut item);
                    placed_group_keys.insert(prev.stable_key.clone());
                    new_unpinned.push(item);
                    active_count += 1;
                    continue;
                }
            }
            // Previous unpinned group closed (or was already exiting): keep in `Exiting` until pruned.
            if animate_changes && prev.slot_weight >= EXIT_PRUNE_WEIGHT {
                let mut exiting = prev.clone();
                exiting.lifecycle = DockItemLifecycle::Exiting;
                exiting.hwnd = None;
                exiting.windows.clear();
                exiting.is_foreground = false;
                exiting.is_pressed = false;
                exiting.hover_target = 0.0;
                exiting.scale_target = 1.0;
                exiting.lift_target = 0.0;
                new_unpinned.push(exiting);
            }
        }

        for gkey in unpinned_group_order {
            if active_count >= MAX_DOCK_APPS {
                break;
            }
            if !placed_group_keys.contains(&gkey) {
                if let Some(members) = unpinned_groups.get(&gkey) {
                    let mut item = build_unpinned_group_item(&gkey, members);
                    apply_prev_or_enter(&mut item);
                    placed_group_keys.insert(gkey);
                    new_unpinned.push(item);
                    active_count += 1;
                }
            }
        }

        let mut new_apps = Vec::with_capacity(new_pinned.len() + new_unpinned.len());
        new_apps.extend(new_pinned);
        new_apps.extend(new_unpinned);

        // Remember the most recently foregrounded window per group for smart click restoration.
        for item in &new_apps {
            if let Some(fg_win) = item.windows.iter().find(|w| w.is_foreground) {
                self.last_active_group_hwnd
                    .insert(item.stable_key.clone(), fg_win.hwnd);
            }
        }
        self.last_active_group_hwnd
            .retain(|k, _| new_apps.iter().any(|a| a.stable_key == *k && !a.windows.is_empty()));

        let changed = self.pinned_count != pinned_count
            || self.apps.len() != new_apps.len()
            || self.apps.iter().zip(new_apps.iter()).any(|(a, b)| {
                a.stable_key != b.stable_key
                    || a.hwnd != b.hwnd
                    || a.windows.len() != b.windows.len()
                    || a.is_foreground != b.is_foreground
                    || a.is_minimized != b.is_minimized
                    || a.lifecycle != b.lifecycle
                    || a.aumid_pair().1 != b.aumid_pair().1
            });

        self.pinned_count = pinned_count;
        self.apps = new_apps;
        if let Some(TooltipItem::App(t_idx)) = self.tooltip_item {
            if self
                .apps
                .get(t_idx)
                .is_none_or(|a| a.lifecycle == DockItemLifecycle::Exiting)
            {
                self.tooltip_item = None;
                self.tooltip_alpha = 0.0;
                self.tooltip_target = 0.0;
            }
        }
        if changed && self.preview_popup.is_visible() {
            if let Some(active_key) = self
                .preview_popup
                .current_app_key()
                .map(std::borrow::ToOwned::to_owned)
            {
                match self.apps.iter().position(|a| {
                    a.stable_key == active_key
                        && a.lifecycle != DockItemLifecycle::Exiting
                        && !a.windows.is_empty()
                }) {
                    Some(idx) => self.open_preview_for_app(idx),
                    None => self.close_preview_popup(),
                }
            }
        }
        let mut icons_loaded = self.renderer.warm_icons(&self.apps);
        for sec in &mut self.secondary_docks {
            if sec.renderer.warm_icons(&self.apps) {
                icons_loaded = true;
            }
        }
        changed || icons_loaded
    }

    fn refresh_start_menu_state(&mut self) -> bool {
        let fg = unsafe { GetForegroundWindow() };
        if fg != self.last_fg_hwnd_checked {
            self.last_fg_hwnd_checked = fg;
            self.last_fg_was_start_menu = is_start_menu_or_search_hwnd_identity(fg);
        }
        let open_now = self.last_fg_was_start_menu && is_hwnd_visible_and_uncloaked(fg);

        if open_now == self.start_menu_open {
            return false;
        }

        self.start_menu_open = open_now;
        tracing::debug!(
            start_menu_open = open_now,
            ?fg,
            fullscreen_active = self.fullscreen_active,
            appbar_should_show = self.appbar_should_show,
            "Start Menu / Search overlay visibility state changed"
        );
        true
    }

    fn poll_start_menu_override(&mut self) {
        let now = Instant::now();
        let in_recheck_window = match self.start_menu_recheck_until {
            Some(deadline) if now <= deadline => true,
            Some(_) => {
                self.start_menu_recheck_until = None;
                false
            }
            None => false,
        };

        let should_poll = in_recheck_window
            || self.start_menu_open
            || self.fullscreen_active
            || !self.appbar_should_show
            || self.visibility_mode != VisibilityMode::AlwaysVisible;
        if !should_poll {
            return;
        }

        let interval = if in_recheck_window {
            START_MENU_RECHECK_INTERVAL
        } else {
            START_MENU_POLL_INTERVAL
        };
        if let Some(last) = self.last_start_menu_poll {
            if now.duration_since(last) < interval {
                return;
            }
        }
        self.last_start_menu_poll = Some(now);

        if self.refresh_start_menu_state() {
            let opening = self.start_menu_open;
            self.evaluate_intellihide_immediate();
            if opening && self.dock_enabled && !self.overview_active {
                self.show_window_no_activate();
            }
        }
    }

    fn evaluate_intellihide_immediate(&mut self) {
        let start_menu_changed = self.refresh_start_menu_state();
        let (is_fullscreen, is_obstructed) =
            evaluate_foreground_obstruction(self.mon_rect, self.primary_mon.dpi_scale);
        self.fullscreen_active = is_fullscreen;
        self.intellihide_obstructed = is_obstructed;

        if is_fullscreen && !self.start_menu_open {
            self.close_preview_popup();
            self.edge_revealed = false;
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
        } else if !is_obstructed {
            // Desktop is clear or active window doesn't reach the bottom dock zone.
            self.edge_revealed = false;
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
        }

        self.update_visibility_target();
        self.sync_secondary_docks_visibility(false);
        if start_menu_changed && self.start_menu_open && self.dock_enabled && !self.overview_active
        {
            // Re-assert `HWND_TOPMOST` with `SWP_NOACTIVATE | SWP_SHOWWINDOW` so the Dock rises
            // cleanly above borderless fullscreen windows without stealing Start Menu focus.
            self.show_window_no_activate();
            for sec in &mut self.secondary_docks {
                sec.show_window_no_activate();
            }
        }
        self.sync_edge_poll_timer();
    }

    fn update_visibility_target(&mut self) {
        let should_show = if !self.dock_enabled || self.overview_active {
            false
        } else if self.start_menu_open {
            // Override fullscreen suppression and auto-hide while Windows Start Menu / Search
            // is actively open so the Dock rises cleanly above fullscreen apps.
            true
        } else if self.fullscreen_active {
            false
        } else {
            match self.visibility_mode {
                VisibilityMode::AlwaysVisible => self.appbar_should_show,
                VisibilityMode::AutoHideOnMaximize | VisibilityMode::AutoHide => {
                    // Only keep the dock pinned while a right-click context menu is actively open;
                    // do not let an expanded tray drawer or hover preview block auto-hide forever.
                    self.appbar_should_show || self.context_menu_open
                }
            }
        };

        let target = if should_show { 1.0 } else { 0.0 };
        if (self.visibility_spring.target() - target).abs() > 0.001 {
            self.visibility_spring.set_target(target);
            if !should_show {
                self.close_preview_popup();
                self.set_hover_target(DockHoverTarget::None);
                self.set_click_through(true);
            } else {
                // Ensure the Dock window is shown (`SW_SHOWNOACTIVATE`) & topmost before sliding up.
                self.show_window_no_activate();
            }
        } else if should_show && !self.is_window_shown {
            self.show_window_no_activate();
        } else if !should_show && self.visibility_spring.position() <= 0.001 {
            self.hide_window_completely();
        }
    }

    fn poll_bottom_edge_cursor(&mut self) {
        enforce_windows_taskbar_hidden();
        if self.context_menu_open {
            return;
        }
        if !self.dock_enabled || self.overview_active {
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
            self.pending_overflow_reposition_until = None;
            self.is_overflow_open = false;
            self.set_click_through(true);
            for sec in &mut self.secondary_docks {
                sec.set_click_through(true);
            }
            return;
        }

        // Re-check Start Menu / Search overlay state so pressing `Win` over a fullscreen app
        // reliably overrides fullscreen suppression even if `GetForegroundWindow()` settled late.
        self.poll_start_menu_override();
        self.sync_secondary_docks_visibility(false);

        // 1. Track Hidden Icons popup visibility so a second click on `^` toggles it closed even
        //    when Windows already light-dismissed it on mouse-down (< 250 ms debounce).
        //    While an explicit close is settling (`overflow_closing_until`), suppress bouncing
        //    `is_overflow_open` back to `true` until Explorer finishes hiding the XAML island.
        let now = Instant::now();
        let visible_overflow = find_visible_hidden_icons_overflow_hwnd();
        if let Some(until) = self.overflow_closing_until {
            if visible_overflow.is_none() || now >= until {
                self.overflow_closing_until = None;
            }
        }
        let closing_settled = self.overflow_closing_until.is_none();
        if closing_settled && visible_overflow.is_some() {
            self.last_overflow_seen_at = Some(now);
        }

        // 2. Reposition newly opened Windows Hidden Icons overflow popup using the active anchor.
        if let Some(deadline) = self.pending_overflow_reposition_until {
            if now > deadline {
                self.pending_overflow_reposition_until = None;
            } else if let Some(overflow_hwnd) = visible_overflow {
                self.reposition_hidden_icons_to_anchor(overflow_hwnd);
                self.pending_overflow_reposition_until = None;
            }
        }

        // 3. Track Hidden Icons popup visibility only while Tray Drawer is expanded (`^` <-> `v`).
        if self.drawer_expanded {
            let open_now = closing_settled && visible_overflow.is_some();
            if open_now != self.is_overflow_open {
                self.is_overflow_open = open_now;
                if !self.has_active_animation() {
                    let _ = self.render_current(false);
                }
            }
        } else if self.is_overflow_open {
            self.is_overflow_open = false;
        }

        // Clear any stale pressed-icon state if the user released the mouse outside the Dock.
        if self.pressed_target.is_some()
            && unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } >= 0
            && !has_queued_left_up_for(0)
        {
            self.cancel_pressed_icon();
            if !self.has_active_animation() {
                let _ = self.render_current(false);
            }
        }

        // Cross-process click-through sync via `ScreenToClient` + live `GWL_EXSTYLE` check.
        self.sync_click_through_with_cursor();

        // Retry deferred UWP / ApplicationFrameHost AUMID resolution (up to 5x every ~280 ms).
        self.poll_uwp_icon_retries();

        // Activate native-style tray hover tooltip after ~350 ms dwell.
        if !self.tray_tooltip_visible {
            if let (Some(_), Some(since)) = (self.hovered_tray_item, self.hovered_tray_since) {
                if self.drawer_expanded && since.elapsed() >= TRAY_TOOLTIP_HOVER_DELAY {
                    self.tray_tooltip_visible = true;
                    if !self.has_active_animation() {
                        let _ = self.render_current(false);
                    }
                }
            }
        }

        // Visibility for AlwaysVisible / AutoHideOnMaximize / AutoHide is driven centrally by
        // `ShellApp::update_dock_visibility()` via `set_appbar_visibility()`.
        if self.visibility_mode != VisibilityMode::AlwaysVisible {
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
            return;
        }

        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }

        if !self.intellihide_obstructed && !self.edge_revealed {
            self.edge_dwell_start = None;
            self.edge_leave_start = None;
            return;
        }

        let on_primary_x = pt.x >= self.mon_rect.left && pt.x <= self.mon_rect.right;
        let at_bottom_edge =
            on_primary_x && pt.y >= self.mon_rect.bottom - EDGE_TRIGGER_THICKNESS_PX;

        if !self.edge_revealed {
            self.edge_leave_start = None;
            if at_bottom_edge {
                // Re-verify fullscreen status right before edge-reveal so genuine fullscreen
                // games/videos stay uninterrupted while Maximized apps allow hover-to-wake.
                let (is_fs, is_obs) =
                    evaluate_foreground_obstruction(self.mon_rect, self.primary_mon.dpi_scale);
                self.fullscreen_active = is_fs;
                self.intellihide_obstructed = is_obs;
                if is_fs {
                    self.edge_dwell_start = None;
                    return;
                }

                let now = Instant::now();
                match self.edge_dwell_start {
                    None => self.edge_dwell_start = Some(now),
                    Some(start) if now.duration_since(start) >= EDGE_DWELL_DURATION => {
                        self.edge_revealed = true;
                        self.edge_dwell_start = None;
                        self.edge_leave_start = None;
                        self.update_visibility_target();
                    }
                    Some(_) => {}
                }
            } else {
                self.edge_dwell_start = None;
            }
        } else {
            // Hold Dock open while cursor stays inside the Dock / bottom trigger band (or drawer open).
            // Once cursor moves above `pill_top - 12`, wait ~250 ms before sliding back down.
            let (_, win_origin_y) = self.primary_mon.win_origin();
            let pill_rest_top = DockMetrics::for_size(self.config.dock_size).pill_rest_top;
            let pill_top_screen = win_origin_y + self.primary_mon.dip_to_px(pill_rest_top);
            let inside_dock_band =
                on_primary_x && pt.y >= pill_top_screen - self.primary_mon.dip_to_px(12.0);

            if inside_dock_band || self.drawer_expanded || self.preview_popup.is_visible() {
                self.edge_leave_start = None;
            } else {
                let now = Instant::now();
                match self.edge_leave_start {
                    None => self.edge_leave_start = Some(now),
                    Some(start) if now.duration_since(start) >= EDGE_LEAVE_DELAY => {
                        self.edge_revealed = false;
                        self.edge_dwell_start = None;
                        self.edge_leave_start = None;
                        self.evaluate_intellihide_immediate();
                    }
                    Some(_) => {}
                }
            }
        }
    }

    /// Retries AUMID + icon resolution for `ApplicationFrameHost.exe` windows whose child
    /// `CoreWindow` was not yet attached at initial window creation (e.g. Windows Settings).
    fn poll_uwp_icon_retries(&mut self) {
        if !self
            .apps
            .iter()
            .any(|a| a.next_icon_retry_at.is_some())
        {
            return;
        }

        let now = Instant::now();
        let mut needs_warm_and_render = false;
        for app in &mut self.apps {
            let Some(due) = app.next_icon_retry_at else {
                continue;
            };
            if now < due {
                continue;
            }
            if app.lifecycle == DockItemLifecycle::Exiting {
                app.next_icon_retry_at = None;
                continue;
            }

            let Some(hwnd) = app.hwnd else {
                app.next_icon_retry_at = None;
                continue;
            };

            app.icon_retry_count = app.icon_retry_count.saturating_add(1);
            if let Some(aumid) = query_window_aumid(hwnd) {
                self.hwnd_aumid_cache.insert(hwnd.0 as isize, aumid.clone());
                app.set_aumid(aumid);
                app.next_icon_retry_at = None;
                self.renderer.icon_cache.remove(&(hwnd.0 as isize));
                for sec in &mut self.secondary_docks {
                    sec.renderer.icon_cache.remove(&(hwnd.0 as isize));
                }
                needs_warm_and_render = true;
            } else if app.icon_retry_count >= UWP_ICON_MAX_RETRIES {
                app.next_icon_retry_at = None;
                needs_warm_and_render = true;
            } else {
                app.next_icon_retry_at = Some(now + UWP_ICON_RETRY_INTERVAL);
            }
        }

        if needs_warm_and_render {
            let mut icons_loaded = self.renderer.warm_icons(&self.apps);
            for sec in &mut self.secondary_docks {
                if sec.renderer.warm_icons(&self.apps) {
                    icons_loaded = true;
                }
            }
            if (icons_loaded || needs_warm_and_render) && !self.has_active_animation() {
                let _ = self.render_current(false);
            }
        }
    }

    fn start_cc_reposition_timer(&mut self) {
        if self.cc_reposition_timer_active {
            return;
        }
        self.cc_reposition_timer_active = true;
        unsafe {
            let _ = SetTimer(
                Some(self.hwnd()),
                TIMER_ID_CC_REPOSITION,
                CC_REPOSITION_INTERVAL_MS,
                None,
            );
        }
    }

    fn stop_cc_reposition_timer(&mut self) {
        if !self.cc_reposition_timer_active {
            return;
        }
        self.cc_reposition_timer_active = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_ID_CC_REPOSITION);
        }
    }

    /// Repositions the Windows 11 Quick Settings / Control Center panel (`Win+A`):
    /// - `dock_enabled == true`: centered directly above the active monitor's Floating Bottom Dock.
    /// - `dock_enabled == false`: aligned to bottom-right above the native Windows Taskbar.
    fn reposition_control_center_to_anchor(&self, cc_hwnd: HWND) {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(cc_hwnd, &mut rc) }.is_err() {
            return;
        }
        let cc_w = rc.right - rc.left;
        let cc_h = rc.bottom - rc.top;
        if cc_w <= 100 || cc_h <= 100 {
            return;
        }

        let (mon, layout) = self.active_mon_and_layout();
        let min_x = mon.rect.left + 8;
        let max_x = (mon.rect.right - cc_w - 8).max(min_x);

        let (target_x, target_y) = if self.dock_enabled {
            let (win_origin_x, win_origin_y) = mon.win_origin();
            let pill_center_x = win_origin_x
                + mon.dip_to_px((layout.pill_rect.left + layout.pill_rect.right) * 0.5);
            let dock_pill_screen_top = win_origin_y + mon.dip_to_px(layout.pill_rect.top);
            (
                (pill_center_x - (cc_w / 2)).clamp(min_x, max_x),
                (dock_pill_screen_top - cc_h - 10).max(mon.rect.top + 8),
            )
        } else {
            let taskbar_top = query_native_taskbar_anchor_top(mon.rect);
            (
                (mon.rect.right - cc_w - 12).clamp(min_x, max_x),
                (taskbar_top - cc_h - 12).max(mon.rect.top + 8),
            )
        };

        if (rc.left - target_x).abs() > 2 || (rc.top - target_y).abs() > 2 {
            let _ = unsafe {
                SetWindowPos(
                    cc_hwnd,
                    None,
                    target_x,
                    target_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
    }

    /// Repositions the Windows 11 Notification Center / Calendar panel (`Win+N`) to the
    /// **bottom-right** corner of the active monitor with standard Windows 11 margin (12 DIP).
    fn reposition_notification_center_to_anchor(&self, nc_hwnd: HWND) {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(nc_hwnd, &mut rc) }.is_err() {
            return;
        }
        let nc_w = rc.right - rc.left;
        let nc_h = rc.bottom - rc.top;
        if nc_w <= 120 || nc_h <= 120 {
            return;
        }

        let (mon, layout) = self.active_mon_and_layout();
        let margin_px = mon.dip_to_px(12.0).max(8);
        let min_x = mon.rect.left + 8;
        let max_x = (mon.rect.right - nc_w - margin_px).max(min_x);
        let target_x = (mon.rect.right - nc_w - margin_px).clamp(min_x, max_x);

        let target_y = if self.dock_enabled {
            let (win_origin_x, win_origin_y) = mon.win_origin();
            let dock_pill_screen_right = win_origin_x + mon.dip_to_px(layout.pill_rect.right);
            if dock_pill_screen_right > target_x - 8 {
                let dock_pill_screen_top = win_origin_y + mon.dip_to_px(layout.pill_rect.top);
                (dock_pill_screen_top - nc_h - 10).max(mon.rect.top + 8)
            } else {
                (mon.rect.bottom - nc_h - margin_px).max(mon.rect.top + 8)
            }
        } else {
            let taskbar_top = query_native_taskbar_anchor_top(mon.rect);
            (taskbar_top - nc_h - margin_px).max(mon.rect.top + 8)
        };

        if (rc.left - target_x).abs() > 2 || (rc.top - target_y).abs() > 2 {
            let _ = unsafe {
                SetWindowPos(
                    nc_hwnd,
                    None,
                    target_x,
                    target_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
    }

    /// Locks the active Windows 11 flyout (`QuickSettings` centered above dock, or
    /// `NotificationCenter` at bottom-right of the active monitor) during its entrance window.
    fn reposition_control_center_tick(&mut self) {
        let Some(deadline) = self.reposition_control_center_until else {
            self.active_flyout_reposition = None;
            self.stop_cc_reposition_timer();
            return;
        };
        if Instant::now() > deadline {
            self.reposition_control_center_until = None;
            self.active_flyout_reposition = None;
            self.stop_cc_reposition_timer();
            return;
        }

        match self.active_flyout_reposition {
            Some(ActiveTrayFlyout::QuickSettings) => {
                if let Some(cc_hwnd) = find_control_center_hwnd(true) {
                    self.reposition_control_center_to_anchor(cc_hwnd);
                }
            }
            Some(ActiveTrayFlyout::NotificationCenter) => {
                if let Some(nc_hwnd) = find_visible_notification_center_hwnd(true) {
                    self.reposition_notification_center_to_anchor(nc_hwnd);
                }
            }
            Some(ActiveTrayFlyout::HiddenIcons) => {
                if let Some(overflow_hwnd) = find_hidden_icons_overflow_hwnd(true) {
                    self.reposition_hidden_icons_to_anchor(overflow_hwnd);
                }
            }
            None => {
                self.reposition_control_center_until = None;
                self.stop_cc_reposition_timer();
            }
        }
    }

    /// Repositions the Windows Hidden Icons overflow popup (v1.2.0 behaviour, relative to the
    /// currently active dock monitor):
    /// - `dock_enabled == true`: centered directly above the clicked Dock's `^` button.
    /// - `dock_enabled == false`: aligned above the native Windows Taskbar tray.
    fn reposition_hidden_icons_to_anchor(&self, overflow_hwnd: HWND) {
        let mut popup_rc = RECT::default();
        if unsafe { GetWindowRect(overflow_hwnd, &mut popup_rc) }.is_err() {
            return;
        }
        let popup_w = popup_rc.right - popup_rc.left;
        let popup_h = popup_rc.bottom - popup_rc.top;
        if popup_w <= 0 || popup_h <= 0 {
            return;
        }

        let (mon, layout) = self.active_mon_and_layout();
        let min_x = mon.rect.left + 8;
        let max_x = (mon.rect.right - popup_w - 8).max(min_x);

        let (target_x, target_y) = if self.dock_enabled {
            let (win_origin_x, win_origin_y) = mon.win_origin();
            let btn_rc = layout.hidden_icons_rect;
            let btn_center_screen_x =
                win_origin_x + mon.dip_to_px((btn_rc.left + btn_rc.right) * 0.5);
            let dock_pill_screen_top = win_origin_y + mon.dip_to_px(layout.pill_rect.top);
            (
                (btn_center_screen_x - (popup_w / 2)).clamp(min_x, max_x),
                (dock_pill_screen_top - popup_h - 8).max(mon.rect.top + 8),
            )
        } else {
            let taskbar_top = query_native_taskbar_anchor_top(mon.rect);
            (
                (mon.rect.right - popup_w - 80).clamp(min_x, max_x),
                (taskbar_top - popup_h - 8).max(mon.rect.top + 8),
            )
        };

        if (popup_rc.left - target_x).abs() > 2 || (popup_rc.top - target_y).abs() > 2 {
            let _ = unsafe {
                SetWindowPos(
                    overflow_hwnd,
                    None,
                    target_x,
                    target_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
    }

    fn sync_edge_poll_timer(&mut self) {
        // Keep the lightweight ~28ms `GetCursorPos` timer permanently active for the entire
        // lifetime of the Dock (only killed in `Drop`) so click-through & hover-to-wake never stall.
        if self.edge_timer_active {
            return;
        }
        self.edge_timer_active = true;
        unsafe {
            let _ = SetTimer(
                Some(self.hwnd()),
                TIMER_ID_EDGE_POLL,
                EDGE_POLL_INTERVAL_MS,
                None,
            );
        }
    }

    /// Starts or stops the lightweight `100 ms` Taskbar hide watchdog timer strictly matching
    /// whether `Ctrl+Shift+Alt+T` Hide Taskbar mode is currently active.
    pub fn sync_taskbar_watchdog_timer(&mut self) {
        let need_watchdog = WINDOWS_TASKBAR_HIDDEN.load(Ordering::Acquire);
        if need_watchdog == self.taskbar_watchdog_active {
            return;
        }
        self.taskbar_watchdog_active = need_watchdog;
        unsafe {
            if need_watchdog {
                let _ = SetTimer(
                    Some(self.hwnd()),
                    TIMER_ID_TASKBAR_WATCHDOG,
                    TASKBAR_WATCHDOG_INTERVAL_MS,
                    None,
                );
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_ID_TASKBAR_WATCHDOG);
            }
        }
    }

    fn sync_tray_timers(&mut self) {
        let need_tray = self.drawer_expanded || self.drawer_spring.position() > 0.01;
        if need_tray == self.tray_timers_active {
            return;
        }
        self.tray_timers_active = need_tray;
        unsafe {
            if need_tray {
                let _ = SetTimer(
                    Some(self.hwnd()),
                    TIMER_ID_TRAY_CLOCK,
                    TRAY_CLOCK_INTERVAL_MS,
                    None,
                );
                let _ = SetTimer(
                    Some(self.hwnd()),
                    TIMER_ID_TRAY_STATUS,
                    TRAY_STATUS_INTERVAL_MS,
                    None,
                );
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_ID_TRAY_CLOCK);
                let _ = KillTimer(Some(self.hwnd()), TIMER_ID_TRAY_STATUS);
            }
        }
    }

    fn handle_display_changed(&mut self) {
        let monitors = multimon::enumerate_dock_monitors();
        let Some(next_primary) = monitors.first().copied() else {
            return;
        };

        // 1. Reconcile primary monitor geometry & per-monitor DPI (even when `rcMonitor` is
        //    unchanged, e.g. live DPI scaling change or HWND drift).
        let win_w = next_primary.win_width_px();
        let win_h = next_primary.win_height_px();
        let (win_x, win_y) = next_primary.win_origin();
        let primary_changed = self.primary_mon != next_primary
            || !multimon::hwnd_matches_bounds(self.hwnd(), win_x, win_y, win_w, win_h);
        if primary_changed {
            self.primary_mon = next_primary;
            self.mon_rect = next_primary.rect;
            let flags = if self.is_window_shown {
                SWP_NOACTIVATE | SWP_SHOWWINDOW
            } else {
                SWP_NOACTIVATE
            };
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd(),
                    Some(HWND_TOPMOST),
                    win_x,
                    win_y,
                    win_w,
                    win_h,
                    flags,
                );
            }
            let _ = self
                .renderer
                .resize(win_w as u32, win_h as u32, next_primary.dpi_scale);
        }

        // 2. Reconcile secondary monitors dynamically (add newly attached, drop unplugged,
        //    and resize/reposition existing secondary docks on resolution/DPI changes).
        let desired_secondaries = &monitors[1..];
        self.secondary_docks.retain(|sec| {
            desired_secondaries
                .iter()
                .any(|m| m.hmonitor == sec.mon.hmonitor)
        });
        for sec in &mut self.secondary_docks {
            if let Some(&next_mon) = desired_secondaries
                .iter()
                .find(|m| m.hmonitor == sec.mon.hmonitor)
            {
                let _ = sec.sync_monitor_geometry(next_mon);
            }
        }
        for &sec_mon in desired_secondaries {
            if !self
                .secondary_docks
                .iter()
                .any(|s| s.mon.hmonitor == sec_mon.hmonitor)
            {
                match multimon::SecondaryDock::create(
                    sec_mon,
                    Rc::clone(&self.gpu),
                    self.dock_enabled,
                ) {
                    Ok(mut sec) => {
                        let _ = sec.renderer.warm_icons(&self.apps);
                        self.secondary_docks.push(sec);
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            monitor = ?sec_mon.hmonitor,
                            "Failed to create SecondaryDock on WM_DISPLAYCHANGE"
                        );
                    }
                }
            }
        }

        // Ensure `active_dock_hwnd` always points to a live dock HWND.
        let active_valid = self.active_dock_hwnd == self.hwnd()
            || self
                .secondary_docks
                .iter()
                .any(|s| s.hwnd() == self.active_dock_hwnd);
        if !active_valid {
            self.active_dock_hwnd = self.hwnd();
            self.set_hover_target(DockHoverTarget::None);
        }

        sync_windows_taskbar(self.dock_enabled);
        self.sync_secondary_appbars();
        self.evaluate_intellihide_immediate();
        self.sync_secondary_docks_visibility(true);
        self.recompute_layout_and_hit_rect();
        self.sync_click_through_with_cursor();
        let _ = self.render_current(false);
    }

    fn drawer_full_width(&self) -> f32 {
        let qs_w = QUICK_SETTINGS_BASE_W
            + if matches!(self.status.battery, BatteryStatus::Present { .. }) {
                QUICK_SETTINGS_BATTERY_EXTRA_W
            } else {
                0.0
            };
        HIDDEN_ICONS_BTN_W + 2.0 + qs_w + DRAWER_DIVIDER_W + CLOCK_NOTIFY_W + DRAWER_PAD_RIGHT
    }

    fn recompute_layout_and_hit_rect(&mut self) {
        let active_hwnd = self.active_dock_hwnd;
        let primary_vis = self.visibility_spring.position().clamp(0.0, 1.0);
        let primary_magnified = active_hwnd == self.hwnd();
        self.layout = self.compute_layout_for_width(
            self.primary_mon.win_width_dip(),
            primary_vis,
            primary_magnified,
        );
        self.primary_hit_state.update_from_pill(
            primary_vis > 0.15 && self.dock_enabled && !self.overview_active,
            self.layout.pill_rect,
            self.primary_mon.dpi_scale,
            self.primary_mon.win_height_px(),
        );

        let sec_specs: Vec<(f32, f32, bool)> = self
            .secondary_docks
            .iter()
            .map(|sec| {
                (
                    sec.mon.win_width_dip(),
                    sec.visibility_spring.position().clamp(0.0, 1.0),
                    active_hwnd == sec.hwnd(),
                )
            })
            .collect();
        let sec_layouts: Vec<DockLayout> = sec_specs
            .into_iter()
            .map(|(w_dip, vis, mag)| self.compute_layout_for_width(w_dip, vis, mag))
            .collect();
        let dock_enabled = self.dock_enabled;
        let overview_active = self.overview_active;
        for (sec, layout) in self.secondary_docks.iter_mut().zip(sec_layouts) {
            let vis = sec.visibility_spring.position().clamp(0.0, 1.0);
            sec.hit_state.update_from_pill(
                vis > 0.15 && dock_enabled && !overview_active,
                layout.pill_rect,
                sec.mon.dpi_scale,
                sec.mon.win_height_px(),
            );
            sec.layout = layout;
        }

        self.sync_frosted_backdrop(false);
    }

    fn compute_layout_for_width(
        &self,
        win_w: f32,
        vis: f32,
        apply_magnification: bool,
    ) -> DockLayout {
        let metrics = DockMetrics::for_size(self.config.dock_size);
        let pill_height = metrics.pill_height;
        let pill_rest_top = metrics.pill_rest_top;
        let pill_pad_x = metrics.pill_pad_x;
        let icon_base = metrics.icon_base_size;
        let icon_gap = metrics.icon_slot_gap;

        let win_w = win_w.max(120.0);
        let slide_down_y = (1.0 - vis) * (pill_height + PILL_BOTTOM_MARGIN + 14.0);
        let pill_top = pill_rest_top + slide_down_y;
        let pill_bottom = pill_top + pill_height;

        let app_count = self.apps.len();
        let pinned_count = self.pinned_count.min(app_count);

        // Smooth lifecycle weights per group so pill width, inter-icon gaps, and the optional
        // Pinned|Unpinned divider expand and collapse continuously (zero snapping).
        let group_stats = |slice: &[DockAppItem]| -> (f32, f32) {
            let mut sum_w = 0.0_f32;
            let mut max_w = 0.0_f32;
            for a in slice {
                let w = a.slot_weight.clamp(0.0, 1.0);
                sum_w += w;
                if w > max_w {
                    max_w = w;
                }
            }
            ((sum_w - max_w).max(0.0), max_w)
        };
        let (pinned_gap_units, pinned_max_w) = group_stats(&self.apps[..pinned_count]);
        let (unpinned_gap_units, unpinned_max_w) = group_stats(&self.apps[pinned_count..]);
        let total_gap_units = pinned_gap_units + unpinned_gap_units;
        let pinned_div_weight = pinned_max_w.min(unpinned_max_w);
        let pinned_div_extra = DIVIDER_SECTION_W * pinned_div_weight;

        let drawer_full_w = self.drawer_full_width();
        // Preserve natural damped-spring overshoot (> 1.0) while preventing negative widths.
        let drawer_anim_w = (self.drawer_spring.position() * drawer_full_w).max(0.0);

        let chrome_w = pill_pad_x
            + DIVIDER_SECTION_W // Start | Apps divider
            + pinned_div_extra // Pinned | Unpinned divider (scales smoothly 0..DIVIDER_SECTION_W)
            + DIVIDER_SECTION_W // Apps | Chevron divider
            + CHEVRON_BTN_W
            + drawer_anim_w
            + pill_pad_x;
        let max_icons_w = (win_w - 24.0 - chrome_w).max(60.0);

        let total_app_weights: f32 = self
            .apps
            .iter()
            .map(|a| a.slot_weight.clamp(0.0, 1.0))
            .sum();

        // Compute resting (unmagnified) centers for Start + Pinned + Unpinned so cosine magnification is rock-steady.
        let rest_raw_w = icon_base
            + total_app_weights * icon_base
            + total_gap_units * icon_gap;
        let rest_shrink = (max_icons_w / rest_raw_w).min(1.0);
        let rest_unit_icon_w = (icon_base * rest_shrink).max(18.0);
        let rest_gap = (icon_gap * rest_shrink).max(4.0);
        let rest_icons_w = rest_unit_icon_w
            + total_app_weights * rest_unit_icon_w
            + total_gap_units * rest_gap;
        let rest_pill_left = ((win_w - (rest_icons_w + chrome_w)) * 0.5).max(12.0);
        let start_rest_center_x = rest_pill_left + pill_pad_x + rest_unit_icon_w * 0.5;
        let mut rx = rest_pill_left + pill_pad_x + rest_unit_icon_w + DIVIDER_SECTION_W;
        let mut app_rest_centers_x = Vec::with_capacity(app_count);
        let mut prev_max_rest_w = 0.0_f32;
        for (idx, app) in self.apps.iter().enumerate() {
            if idx == pinned_count {
                if pinned_div_extra > 0.01 {
                    rx += pinned_div_extra;
                }
                prev_max_rest_w = 0.0;
            }
            let w = app.slot_weight.clamp(0.0, 1.0);
            if idx != 0 && idx != pinned_count {
                rx += rest_gap * w.min(prev_max_rest_w);
            }
            let item_w = rest_unit_icon_w * w;
            app_rest_centers_x.push(rx + item_w * 0.5);
            rx += item_w;
            prev_max_rest_w = prev_max_rest_w.max(w);
        }

        // Dynamic spacing: Start + every Pinned & Unpinned app icon occupies `icon_base * scale * slot_weight`
        // so entering/exiting apps and hover magnification both grow/shrink the Dock pill seamlessly.
        let safe_start_s = if apply_magnification && self.start_scale.is_finite() {
            self.start_scale.clamp(1.0, 2.0)
        } else {
            1.0
        };
        let mut raw_scaled_sum = icon_base * safe_start_s;
        for app in &self.apps {
            let s = if apply_magnification && app.scale.is_finite() {
                app.scale.clamp(1.0, 2.0)
            } else {
                1.0
            };
            let w = app.slot_weight.clamp(0.0, 1.0);
            raw_scaled_sum += icon_base * s * w;
        }
        let raw_total_icons_w = raw_scaled_sum + total_gap_units * icon_gap;
        let shrink = (max_icons_w / raw_total_icons_w.max(1.0)).min(1.0);
        let min_slot_w = ((max_icons_w / (1.0 + total_app_weights).max(1.0)) * 0.65).clamp(8.0, 18.0);
        let gap = (icon_gap * shrink).clamp(2.0, icon_gap);
        let start_w = (icon_base * safe_start_s * shrink).max(min_slot_w);
        let mut actual_apps_w = 0.0_f32;
        for app in &self.apps {
            let s = if apply_magnification && app.scale.is_finite() {
                app.scale.clamp(1.0, 2.0)
            } else {
                1.0
            };
            let w = app.slot_weight.clamp(0.0, 1.0);
            actual_apps_w += (icon_base * s * shrink).max(min_slot_w) * w;
        }
        let icons_w = start_w + actual_apps_w + total_gap_units * gap;

        // Guarantee `pill_right` always encloses `icons_w + chrome_w` so right-side chevron/tray/bell
        // can never overflow outside `pill_rect.right` even with many apps on a HiDPI monitor.
        let total_pill_w = icons_w + chrome_w;
        let pill_left = ((win_w - total_pill_w) * 0.5).max(8.0);
        let pill_right = pill_left + total_pill_w;
        let pill_rect = D2D_RECT_F {
            left: pill_left,
            top: pill_top,
            right: pill_right,
            bottom: pill_bottom,
        };

        // 0. Windows 11 Start button + 1px divider on the left end of the pill.
        let start_left = pill_left + pill_pad_x;
        let start_rect = D2D_RECT_F {
            left: (start_left - 4.0).max(pill_left),
            top: pill_top,
            right: start_left + start_w + 4.0,
            bottom: pill_bottom,
        };
        let start_divider_x = (start_left + start_w + 5.0).floor();

        // 1. Pinned Apps -> optional 1px divider -> Unpinned Running Apps.
        let mut app_rects = Vec::with_capacity(app_count);
        let mut x = start_divider_x + 6.0;
        let half_pad_max = (gap * 0.5).min(5.0);
        let mut pinned_divider_x: Option<f32> = None;
        let mut prev_max_w = 0.0_f32;

        for (idx, app) in self.apps.iter().enumerate() {
            if idx == pinned_count {
                if pinned_div_extra > 0.01 {
                    if pinned_div_weight > 0.25 {
                        pinned_divider_x = Some((x + pinned_div_extra * 0.45).floor());
                    }
                    x += pinned_div_extra;
                }
                prev_max_w = 0.0;
            }
            let w = app.slot_weight.clamp(0.0, 1.0);
            if idx != 0 && idx != pinned_count {
                x += gap * w.min(prev_max_w);
            }
            let s = if apply_magnification && app.scale.is_finite() {
                app.scale.clamp(1.0, 2.0)
            } else {
                1.0
            };
            let icon_w = (icon_base * s * shrink).max(min_slot_w) * w;
            let slot_cx = x + icon_w * 0.5;
            let half_hit = icon_w * 0.5 + half_pad_max * w;
            app_rects.push(D2D_RECT_F {
                left: slot_cx - half_hit,
                top: pill_top,
                right: slot_cx + half_hit,
                bottom: pill_bottom,
            });
            x += icon_w;
            prev_max_w = prev_max_w.max(w);
        }
        let apps_zone_right = x;

        let divider_x = (x + 5.0).floor();
        let chevron_left = divider_x + 6.0;
        let chevron_rect = D2D_RECT_F {
            left: chevron_left,
            top: pill_top + 6.0,
            right: chevron_left + CHEVRON_BTN_W,
            bottom: pill_bottom - 6.0,
        };

        let drawer_start_x = chevron_rect.right + 2.0;
        let drawer_clip_rect = D2D_RECT_F {
            left: drawer_start_x,
            top: pill_top + 2.0,
            right: (pill_right - pill_pad_x + 4.0).max(drawer_start_x),
            bottom: pill_bottom - 2.0,
        };

        let hidden_icons_rect = D2D_RECT_F {
            left: drawer_start_x,
            top: pill_top + 6.0,
            right: drawer_start_x + HIDDEN_ICONS_BTN_W,
            bottom: pill_bottom - 6.0,
        };

        let has_battery = matches!(self.status.battery, BatteryStatus::Present { .. });
        let qs_w = QUICK_SETTINGS_BASE_W
            + if has_battery {
                QUICK_SETTINGS_BATTERY_EXTRA_W
            } else {
                0.0
            };
        let qs_left = hidden_icons_rect.right + 2.0;
        let quick_settings_rect = D2D_RECT_F {
            left: qs_left,
            top: pill_top + 6.0,
            right: qs_left + qs_w,
            bottom: pill_bottom - 6.0,
        };
        let net_left = quick_settings_rect.left + 3.0;
        let network_rect = D2D_RECT_F {
            left: net_left,
            top: quick_settings_rect.top,
            right: net_left + 20.0,
            bottom: quick_settings_rect.bottom,
        };
        let vol_left = net_left + 20.0;
        let volume_rect = D2D_RECT_F {
            left: vol_left,
            top: quick_settings_rect.top,
            right: vol_left + 20.0,
            bottom: quick_settings_rect.bottom,
        };
        let battery_rect = if has_battery {
            let batt_left = vol_left + 21.0;
            Some(D2D_RECT_F {
                left: batt_left,
                top: quick_settings_rect.top,
                right: batt_left + 20.0,
                bottom: quick_settings_rect.bottom,
            })
        } else {
            None
        };

        let drawer_divider_x = (quick_settings_rect.right + 5.0).floor();
        let cn_left = drawer_divider_x + 6.0;
        let clock_notify_rect = D2D_RECT_F {
            left: cn_left,
            top: pill_top + 4.0,
            right: cn_left + CLOCK_NOTIFY_W,
            bottom: pill_bottom - 4.0,
        };
        let bell_rect = D2D_RECT_F {
            left: clock_notify_rect.right - 20.0,
            top: clock_notify_rect.top,
            right: clock_notify_rect.right - 2.0,
            bottom: clock_notify_rect.bottom,
        };
        let clock_rect = D2D_RECT_F {
            left: clock_notify_rect.left,
            top: clock_notify_rect.top,
            right: bell_rect.left,
            bottom: clock_notify_rect.bottom,
        };

        DockLayout {
            metrics,
            pill_rect,
            start_rect,
            start_rest_center_x,
            start_divider_x,
            pinned_divider_x,
            app_rects,
            app_rest_centers_x,
            apps_zone_right,
            divider_x,
            chevron_rect,
            drawer_clip_rect,
            hidden_icons_rect,
            quick_settings_rect,
            network_rect,
            volume_rect,
            battery_rect,
            drawer_divider_x,
            clock_notify_rect,
            clock_rect,
            bell_rect,
        }
    }

    fn release_all_pressed_flags(&mut self) {
        self.start_is_pressed = false;
        for app in &mut self.apps {
            app.is_pressed = false;
        }
    }

    fn cancel_pressed_icon(&mut self) {
        if self.pressed_target.take().is_some() {
            release_dock_capture_for(self.active_dock_hwnd);
        }
        self.release_all_pressed_flags();
    }

    fn render_current(&self, wait_for_vblank: bool) -> Result<(), String> {
        let primary_active = self.active_dock_hwnd == self.hwnd();
        let primary_res = if self.is_window_shown || self.visibility_spring.position() > 0.001 {
            self.renderer.render_frame(
                self.theme,
                self.frosted_backdrop_active,
                self.visibility_spring.position(),
                self.drawer_spring.position(),
                self.drawer_expanded,
                self.is_overflow_open,
                if primary_active { self.start_scale } else { 1.0 },
                self.start_click_scale,
                if primary_active {
                    self.start_hover_progress
                } else {
                    0.0
                },
                &self.layout,
                &self.apps,
                if primary_active {
                    self.hover
                } else {
                    DockHoverTarget::None
                },
                if primary_active {
                    self.tooltip_item
                } else {
                    None
                },
                if primary_active {
                    self.tooltip_alpha
                } else {
                    0.0
                },
                if primary_active && self.tray_tooltip_visible {
                    self.hovered_tray_item
                } else {
                    None
                },
                &self.status,
                &self.clock_time_utf16,
                &self.clock_date_utf16,
                ExplorerProgressRender {
                    fraction: self.explorer_progress_value,
                    alpha: self.explorer_progress_alpha,
                    status: self.explorer_progress_status,
                },
                primary_active,
                wait_for_vblank && self.secondary_docks.is_empty(),
            )
        } else {
            Ok(())
        };

        let last_sec_idx = self.secondary_docks.len().saturating_sub(1);
        for (idx, sec) in self.secondary_docks.iter().enumerate() {
            if !sec.is_window_shown && sec.visibility_spring.position() <= 0.001 {
                continue;
            }
            let sec_active = self.active_dock_hwnd == sec.hwnd();
            let vblank_here = wait_for_vblank && idx == last_sec_idx;
            let _ = sec.renderer.render_frame(
                self.theme,
                false,
                sec.visibility_spring.position(),
                self.drawer_spring.position(),
                self.drawer_expanded,
                self.is_overflow_open,
                if sec_active { self.start_scale } else { 1.0 },
                self.start_click_scale,
                if sec_active {
                    self.start_hover_progress
                } else {
                    0.0
                },
                &sec.layout,
                &self.apps,
                if sec_active {
                    self.hover
                } else {
                    DockHoverTarget::None
                },
                if sec_active { self.tooltip_item } else { None },
                if sec_active { self.tooltip_alpha } else { 0.0 },
                if sec_active && self.tray_tooltip_visible {
                    self.hovered_tray_item
                } else {
                    None
                },
                &self.status,
                &self.clock_time_utf16,
                &self.clock_date_utf16,
                ExplorerProgressRender {
                    fraction: self.explorer_progress_value,
                    alpha: self.explorer_progress_alpha,
                    status: self.explorer_progress_status,
                },
                sec_active,
                vblank_here,
            );
        }

        primary_res
    }
}

impl Drop for FloatingDock {
    fn drop(&mut self) {
        release_dock_capture_for(HWND::default());
        self.primary_hit_state.disable();
        for sec in &self.secondary_docks {
            sec.hit_state.disable();
        }
        clear_pending_events();

        self.preview_popup.hide();
        if let Some(backdrop) = self.frosted_backdrop.as_mut() {
            backdrop.hide();
        }

        let hwnd = self.hwnd();
        if !hwnd.is_invalid() {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_EDGE_POLL);
                let _ = KillTimer(Some(hwnd), TIMER_ID_APPS_SYNC);
                let _ = KillTimer(Some(hwnd), TIMER_ID_TRAY_CLOCK);
                let _ = KillTimer(Some(hwnd), TIMER_ID_TRAY_STATUS);
                let _ = KillTimer(Some(hwnd), TIMER_ID_TASKBAR_WATCHDOG);
                let _ = KillTimer(Some(hwnd), TIMER_ID_TASKBAR_PINS_SYNC);
                let _ = KillTimer(Some(hwnd), TIMER_ID_CC_REPOSITION);
                let _ = KillTimer(Some(hwnd), TIMER_ID_CONFIG_POLL);
                let _ = KillTimer(Some(hwnd), TIMER_ID_PREVIEW_HOVER);
                let _ = KillTimer(Some(hwnd), TIMER_ID_PREVIEW_WATCH);
                let _ = KillTimer(Some(hwnd), TIMER_ID_DISPLAY_SETTLE);
            }
        }

        // Safety restore: always bring back native Windows Taskbar if hidden.
        emergency_restore_windows_taskbar();
        // `self.renderer` drops next, followed by `self.hwnd_guard` calling `DestroyWindow`.
    }
}

/// RAII guard guaranteeing `DestroyMenu` is always invoked on popup context menus.
struct MenuGuard(HMENU);

impl Drop for MenuGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DestroyMenu(self.0);
            }
        }
    }
}

/// Launches a pinned application: uses `explorer.exe shell:AppsFolder\<AUMID>` for Store/UWP
/// apps when `aumid` is present, otherwise falls back to direct `ShellExecuteW("open", path, args)`.
fn launch_pinned_target(path: &str, args: Option<&str>, aumid: Option<&str>) {
    if let Some(aumid_str) = aumid.map(str::trim).filter(|s| !s.is_empty()) {
        let arg = format!("shell:AppsFolder\\{aumid_str}");
        launch_app_shell_execute("explorer.exe", Some(&arg));
    } else {
        launch_app_shell_execute(path, args);
    }
}

/// Launches an application via `ShellExecuteW("open", path, args, ...)`.
fn launch_app_shell_execute(path: &str, args: Option<&str>) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    let path_wide: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    let args_wide: Option<Vec<u16>> = args
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(|a| a.encode_utf16().chain(std::iter::once(0)).collect());
    let params_pcwstr = args_wide
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());

    // SAFETY: All wide pointers are NUL-terminated and live across the synchronous `ShellExecuteW` call.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path_wide.as_ptr()),
            params_pcwstr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        tracing::warn!(
            path = trimmed,
            code = res.0 as isize,
            "ShellExecuteW failed to launch pinned app"
        );
    } else {
        tracing::info!(path = trimmed, "Launched application via ShellExecuteW from Dock");
    }
}

fn derive_pinned_display_name(exe_path: &str) -> String {
    let file_lower = extract_exe_filename_lower(exe_path);
    if file_lower == "explorer.exe" {
        return "File Explorer".to_owned();
    }
    let file_part = exe_path
        .trim()
        .trim_matches('"')
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(exe_path);
    let stem = file_part
        .strip_suffix(".exe")
        .or_else(|| file_part.strip_suffix(".EXE"))
        .unwrap_or(file_part)
        .trim();
    if stem.is_empty() {
        return "App".to_owned();
    }
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {
            format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
        }
        _ => stem.to_owned(),
    }
}

fn first_initial_utf16(text: &str) -> [u16; 1] {
    let ch = text
        .trim()
        .chars()
        .next()
        .unwrap_or('A')
        .to_ascii_uppercase();
    let mut initial_utf16 = [b'A' as u16; 1];
    let mut tmp = [0u16; 2];
    if let Some(&first) = ch.encode_utf16(&mut tmp).first() {
        initial_utf16[0] = first;
    }
    initial_utf16
}

fn make_pinned_dock_item(
    source: PinnedSource,
    pin: &PinnedApp,
    path_key: String,
    aumid: Option<String>,
    stable_key: String,
    matched_entry: Option<&WindowEntry>,
    matched_windows: Vec<PreviewWindowSpec>,
    fg_hwnd: HWND,
) -> DockAppItem {
    let aumid_key = aumid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let (hwnd, title_utf16, is_minimized, is_foreground) = match matched_entry {
        Some(entry) => (
            Some(entry.hwnd),
            entry.display_title_utf16().to_vec(),
            entry.is_minimized,
            entry.hwnd == fg_hwnd && !entry.is_minimized,
        ),
        None => (None, pin.name.encode_utf16().collect(), false, false),
    };

    DockAppItem {
        kind: DockSlotKind::Pinned {
            source,
            path: pin.path.clone(),
            path_key,
            args: pin.args.clone(),
            aumid,
            aumid_key,
        },
        hwnd,
        windows: matched_windows,
        stable_key,
        title_utf16,
        initial_utf16: first_initial_utf16(&pin.name),
        is_minimized,
        is_foreground,
        icon_retry_count: 0,
        next_icon_retry_at: None,
        lifecycle: DockItemLifecycle::Present,
        slot_weight: 1.0,
        opacity: 1.0,
        entry_y: 0.0,
        entry_vel: 0.0,
        hover_progress: 0.0,
        hover_target: 0.0,
        scale: 1.0,
        scale_target: 1.0,
        lift_y: 0.0,
        lift_target: 0.0,
        click_scale: 1.0,
        click_velocity: 0.0,
        is_pressed: false,
    }
}

/// Normalized grouping key for unpinned running windows so multiple windows/processes
/// of the same application (e.g. normal + elevated `powershell.exe` or multi-window UWP)
/// merge into a single Dock icon.
fn unpinned_group_key(
    aumid_key: Option<&str>,
    exe_name_lower: Option<&str>,
    hwnd: HWND,
) -> String {
    if let Some(aumid) = aumid_key {
        if !aumid.is_empty() {
            return format!("app:aumid:{aumid}");
        }
    }
    if let Some(exe) = exe_name_lower {
        if !exe.is_empty() && exe != "applicationframehost.exe" {
            return format!("app:exe:{exe}");
        }
    }
    format!("hwnd:{}", hwnd.0 as isize)
}

fn make_unpinned_dock_item(
    entry: &WindowEntry,
    stable_key: String,
    exe_path: Option<String>,
    exe_name_lower: Option<String>,
    aumid: Option<String>,
    matched_windows: Vec<PreviewWindowSpec>,
    fg_hwnd: HWND,
) -> DockAppItem {
    let aumid_key = aumid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let label = if entry.title.trim().is_empty() {
        entry.class_name.as_str()
    } else {
        entry.title.as_str()
    };

    let needs_uwp_retry = aumid_key.is_none()
        && exe_name_lower.as_deref() == Some("applicationframehost.exe");

    DockAppItem {
        kind: DockSlotKind::Unpinned {
            exe_path,
            exe_name_lower,
            aumid,
            aumid_key,
        },
        hwnd: Some(entry.hwnd),
        windows: matched_windows,
        stable_key,
        title_utf16: entry.display_title_utf16().to_vec(),
        initial_utf16: first_initial_utf16(label),
        is_minimized: entry.is_minimized,
        is_foreground: entry.hwnd == fg_hwnd && !entry.is_minimized,
        icon_retry_count: 0,
        next_icon_retry_at: if needs_uwp_retry {
            Some(Instant::now() + UWP_ICON_RETRY_INTERVAL)
        } else {
            None
        },
        lifecycle: DockItemLifecycle::Present,
        slot_weight: 1.0,
        opacity: 1.0,
        entry_y: 0.0,
        entry_vel: 0.0,
        hover_progress: 0.0,
        hover_target: 0.0,
        scale: 1.0,
        scale_target: 1.0,
        lift_y: 0.0,
        lift_target: 0.0,
        click_scale: 1.0,
        click_velocity: 0.0,
        is_pressed: false,
    }
}

fn query_process_exe_path_string(hwnd: HWND) -> Option<String> {
    let wide = query_process_exe_path_wide(hwnd)?;
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    let path = String::from_utf16_lossy(&wide[..end]).trim().to_owned();
    if path.is_empty() { None } else { Some(path) }
}

fn measure_tooltip_width(
    factory: &IDWriteFactory,
    format: &IDWriteTextFormat,
    utf16: &[u16],
) -> f32 {
    if utf16.is_empty() {
        return 60.0;
    }
    let Ok(layout) = (unsafe {
        factory.CreateTextLayout(utf16, format, 320.0, TOOLTIP_HEIGHT)
    }) else {
        return (utf16.len() as f32) * 6.5;
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        metrics.widthIncludingTrailingWhitespace.ceil()
    } else {
        (utf16.len() as f32) * 6.5
    }
}

fn measure_multiline_tooltip_size(
    factory: &IDWriteFactory,
    format: &IDWriteTextFormat,
    utf16: &[u16],
    max_width: f32,
) -> (f32, f32) {
    if utf16.is_empty() {
        return (60.0, 16.0);
    }
    let Ok(layout) = (unsafe { factory.CreateTextLayout(utf16, format, max_width, 64.0) }) else {
        return (140.0, 30.0);
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        (
            metrics.widthIncludingTrailingWhitespace.ceil(),
            metrics.height.ceil(),
        )
    } else {
        (140.0, 30.0)
    }
}

/// Evaluates whether the active foreground window triggers Intellihide:
/// returns `(is_genuine_fullscreen, is_obstructed)`.
/// - Ignores empty desktop (`Progman`, `WorkerW`), Windows shell/taskbar, and `lyco-shell` itself.
/// - Treats Fullscreen, Maximized (`IsZoomed`), or any active window covering `screen_h - 66`
///   on the primary monitor as obstructed.
fn evaluate_foreground_obstruction(mon_rect: RECT, dpi_scale: f32) -> (bool, bool) {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || !unsafe { IsWindow(Some(fg)) }.as_bool() || unsafe { IsIconic(fg) }.as_bool() {
        return (false, false);
    }

    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(fg, Some(&mut pid));
    }
    if pid != 0 && pid == std::process::id() {
        return (false, false);
    }

    let mut class_buf = [0u16; 257];
    let class_len = unsafe { GetClassNameW(fg, &mut class_buf) };
    if class_len > 0 {
        let class_name =
            String::from_utf16_lossy(&class_buf[..(class_len as usize).min(class_buf.len())]);
        if is_ignored_shell_or_desktop_class(&class_name) {
            return (false, false);
        }
    }
    if is_start_menu_or_search_window(fg) {
        return (false, false);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(fg, &mut rect) }.is_err()
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return (false, false);
    }

    // Match the foreground window to `mon_rect` via its center point so windows on adjacent
    // horizontal or vertically stacked monitors never obstruct this monitor's dock.
    let cx = rect.left + (rect.right - rect.left) / 2;
    let cy = rect.top + (rect.bottom - rect.top) / 2;
    let belongs_to_monitor = cx >= mon_rect.left
        && cx < mon_rect.right
        && cy >= mon_rect.top
        && cy < mon_rect.bottom;
    if !belongs_to_monitor {
        return (false, false);
    }

    let is_zoomed = unsafe { IsZoomed(fg) }.as_bool();
    let style = unsafe { GetWindowLongPtrW(fg, GWL_STYLE) } as u32;
    let has_caption_or_frame = (style & (WS_CAPTION.0 | WS_THICKFRAME.0)) != 0;

    let covers_full_monitor = rect.left <= mon_rect.left
        && rect.top <= mon_rect.top
        && rect.right >= mon_rect.right
        && rect.bottom >= mon_rect.bottom;

    // Genuine Fullscreen ONLY when covering `rcMonitor` AND not a normal maximized/framed window
    // (prevents false positives when `Shell_TrayWnd` is hidden and maximized apps span `rcMonitor`).
    if covers_full_monitor && !is_zoomed && !has_caption_or_frame {
        return (true, true);
    }

    if is_zoomed {
        return (false, true);
    }

    let margin_px = ((INTELLIHIDE_OVERLAP_MARGIN_PX as f32) * dpi_scale.max(0.5)).round() as i32;
    let covers_bottom_dock_band = rect.bottom >= mon_rect.bottom - margin_px;
    (false, covers_bottom_dock_band)
}

#[inline]
fn is_any_mouse_button_down() -> bool {
    let left = (unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } as u16 & 0x8000) != 0;
    let right = (unsafe { GetAsyncKeyState(i32::from(VK_RBUTTON.0)) } as u16 & 0x8000) != 0;
    left || right
}

/// Dedicated borderless backdrop `HWND` positioned directly beneath the main Dock `HWND`
/// solely when `DockTheme::Frosted` is active. Created WITHOUT `WS_EX_NOREDIRECTIONBITMAP`
/// so Win32 `SetWindowCompositionAttribute` backdrop blur + `SetWindowRgn` rounded-pill
/// clipping stay strictly bounded to `pill_rect` with zero full-width blur bleed.
struct FrostedBackdropWindow {
    hwnd: HWND,
    shown: bool,
    blur_enabled: bool,
    last_bounds: Option<(i32, i32, i32, i32)>,
    last_rgn: Option<(i32, i32, i32)>,
}

impl FrostedBackdropWindow {
    fn create(hinstance: HINSTANCE) -> Option<Self> {
        let mut class_failed = false;
        REGISTER_DOCK_BACKDROP_CLASS_ONCE.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(frosted_backdrop_wnd_proc),
                hInstance: hinstance,
                lpszClassName: DOCK_BACKDROP_CLASS_NAME,
                ..Default::default()
            };
            if unsafe { RegisterClassExW(&wc) } == 0 {
                class_failed = true;
            }
        });
        if class_failed {
            tracing::warn!("RegisterClassExW(DockFrostedBackdrop) failed; frosted theme will use D2D fallback");
            return None;
        }

        let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        let hwnd = match unsafe {
            CreateWindowExW(
                ex_style,
                DOCK_BACKDROP_CLASS_NAME,
                w!("lyco-shell dock backdrop"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinstance),
                None,
            )
        } {
            Ok(h) if !h.is_invalid() => h,
            Ok(_) => {
                tracing::warn!("CreateWindowExW(DockFrostedBackdrop) returned invalid HWND; using D2D fallback");
                return None;
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "CreateWindowExW(DockFrostedBackdrop) failed; frosted theme will use D2D fallback"
                );
                return None;
            }
        };

        Some(Self {
            hwnd,
            shown: false,
            blur_enabled: false,
            last_bounds: None,
            last_rgn: None,
        })
    }

    fn sync(
        &mut self,
        dock_hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        w: i32,
        h: i32,
        corner_radius: f32,
        force_zorder: bool,
    ) -> bool {
        if self.hwnd.is_invalid() || dock_hwnd.is_invalid() || w <= 0 || h <= 0 {
            self.hide();
            return false;
        }

        if !self.blur_enabled {
            if !set_window_frosted_blur(self.hwnd, true) {
                self.hide();
                return false;
            }
            self.blur_enabled = true;
        }

        let bounds = (screen_x, screen_y, w, h);
        if force_zorder || !self.shown || self.last_bounds != Some(bounds) {
            let swp_ok = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(dock_hwnd),
                    screen_x,
                    screen_y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
                .is_ok()
            };
            if !swp_ok {
                self.hide();
                return false;
            }
            self.last_bounds = Some(bounds);
            self.shown = true;
        }

        let ellipse = (corner_radius * 2.0).round().max(2.0) as i32;
        let rgn_key = (w, h, ellipse);
        if self.last_rgn != Some(rgn_key) {
            // SAFETY: On successful `SetWindowRgn` (non-zero return), Windows takes ownership
            // of `hrgn`; otherwise we free `hrgn` via `DeleteObject`.
            let hrgn: HRGN = unsafe { CreateRoundRectRgn(0, 0, w + 1, h + 1, ellipse, ellipse) };
            if !hrgn.is_invalid() {
                let applied = unsafe { SetWindowRgn(self.hwnd, Some(hrgn), true) };
                if applied != 0 {
                    self.last_rgn = Some(rgn_key);
                } else {
                    unsafe {
                        let _ = DeleteObject(HGDIOBJ(hrgn.0));
                    }
                }
            }
        }

        true
    }

    fn hide(&mut self) {
        if self.hwnd.is_invalid() {
            self.shown = false;
            self.blur_enabled = false;
            self.last_bounds = None;
            self.last_rgn = None;
            return;
        }

        if self.blur_enabled {
            let _ = set_window_frosted_blur(self.hwnd, false);
            self.blur_enabled = false;
        }
        if self.last_rgn.take().is_some() {
            unsafe {
                let _ = SetWindowRgn(self.hwnd, None, true);
            }
        }
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
        }
        self.last_bounds = None;
    }
}

impl Drop for FrostedBackdropWindow {
    fn drop(&mut self) {
        self.hide();
        if !self.hwnd.is_invalid() {
            let _ = unsafe { DestroyWindow(self.hwnd) };
            self.hwnd = HWND::default();
        }
    }
}

unsafe extern "system" fn frosted_backdrop_wnd_proc(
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
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Enables or disables Win32 backdrop blur (`SetWindowCompositionAttribute`) on `hwnd`
/// for `DockTheme::Frosted`. Returns `true` if the call succeeded.
fn set_window_frosted_blur(hwnd: HWND, enabled: bool) -> bool {
    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_DISABLED: u32 = 0;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    if hwnd.is_invalid() {
        return false;
    }

    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;

    let Ok(user32) = (unsafe { LoadLibraryW(w!("user32.dll")) }) else {
        return false;
    };
    let Some(proc_addr) =
        (unsafe { GetProcAddress(user32, PCSTR(b"SetWindowCompositionAttribute\0".as_ptr())) })
    else {
        return false;
    };
    let set_wca: SetWindowCompositionAttributeFn = unsafe { std::mem::transmute(proc_addr) };

    // AABBGGRR tint (`#18181B` at ~56% alpha `0x90`) so real desktop blur shines through cleanly.
    let mut policy = if enabled {
        AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: 2,
            gradient_color: 0x901B_1818,
            animation_id: 0,
        }
    } else {
        AccentPolicy {
            accent_state: ACCENT_DISABLED,
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        }
    };

    let mut data = WindowCompositionAttribData {
        attrib: WCA_ACCENT_POLICY,
        pv_data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
        cb_data: size_of::<AccentPolicy>(),
    };

    unsafe { set_wca(hwnd, &mut data) }.as_bool()
}

fn is_hwnd_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked != 0
}

fn is_start_menu_or_search_exe_name(exe_name_lower: &str) -> bool {
    matches!(
        exe_name_lower,
        "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "searchapp.exe"
            | "shellexperiencehost.exe"
    )
}

fn is_hwnd_visible_and_uncloaked(hwnd: HWND) -> bool {
    !hwnd.is_invalid()
        && unsafe { IsWindow(Some(hwnd)) }.as_bool()
        && unsafe { IsWindowVisible(hwnd) }.as_bool()
        && !unsafe { IsIconic(hwnd) }.as_bool()
        && !is_hwnd_cloaked(hwnd)
}

fn is_start_menu_or_search_hwnd_identity(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return false;
    }
    query_process_exe_path_string(hwnd)
        .is_some_and(|path| is_start_menu_or_search_exe_name(&extract_exe_filename_lower(&path)))
}

/// Returns `true` when `hwnd` is a visible, uncloaked Windows Start Menu or Search overlay
/// (`StartMenuExperienceHost.exe`, `SearchHost.exe`, `SearchApp.exe`, or `ShellExperienceHost.exe`).
pub(crate) fn is_start_menu_or_search_window(hwnd: HWND) -> bool {
    is_hwnd_visible_and_uncloaked(hwnd) && is_start_menu_or_search_hwnd_identity(hwnd)
}

fn is_ignored_shell_or_desktop_class(class_name: &str) -> bool {
    const IGNORED: &[&str] = &[
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Windows.UI.Core.CoreWindow",
    ];
    IGNORED
        .iter()
        .any(|c| class_name.eq_ignore_ascii_case(c))
}

/// Applies Windows 11 native DWM rounded corners (`DWMWCP_ROUND`) to legacy/unrounded desktop
/// windows. Skips hidden, minimized, maximized, or fullscreen windows, and silently ignores
/// access errors (e.g. `E_ACCESSDENIED` on elevated windows). Returns `true` when applied.
fn apply_rounded_corners(hwnd: HWND) -> bool {
    if hwnd.is_invalid()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
        || unsafe { IsIconic(hwnd) }.as_bool()
        || unsafe { IsZoomed(hwnd) }.as_bool()
    {
        return false;
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err()
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return false;
    }

    // Skip genuine fullscreen windows (spanning full monitor without caption/thick frame).
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let has_caption_or_frame = (style & (WS_CAPTION.0 | WS_THICKFRAME.0)) != 0;
    if !has_caption_or_frame {
        let center = POINT {
            x: (rect.left + rect.right) / 2,
            y: (rect.top + rect.bottom) / 2,
        };
        let hmon = unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
            let mon = info.rcMonitor;
            if rect.left <= mon.left
                && rect.top <= mon.top
                && rect.right >= mon.right
                && rect.bottom >= mon.bottom
            {
                return false;
            }
        }
    }

    let pref = DWMWCP_ROUND;
    // SAFETY: Passes a valid stack-local `DWM_WINDOW_CORNER_PREFERENCE` to `DwmSetWindowAttribute`.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast::<c_void>(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
    true
}

// --- Icon Extraction (WM_GETICON -> GCLP_HICON -> SHGetFileInfoW -> WIC -> ID2D1Bitmap1) ---

enum ExtractedIcon {
    Borrowed(HICON),
    Owned(HICON),
}

impl ExtractedIcon {
    const fn hicon(&self) -> HICON {
        match *self {
            Self::Borrowed(h) | Self::Owned(h) => h,
        }
    }
}

impl Drop for ExtractedIcon {
    fn drop(&mut self) {
        if let Self::Owned(h) = *self {
            if !h.is_invalid() {
                unsafe {
                    let _ = DestroyIcon(h);
                }
            }
        }
    }
}

struct ProcessHandleGuard(HANDLE);

impl Drop for ProcessHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct HBitmapGuard(HBITMAP);

impl Drop for HBitmapGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0.0));
            }
        }
    }
}

struct ChildPidSearch {
    host_pid: u32,
    found_pid: u32,
}

unsafe extern "system" fn find_uwp_child_pid_proc(child_hwnd: HWND, lparam: LPARAM) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        // SAFETY: `lparam` points to stack-local `ChildPidSearch` alive for `EnumChildWindows`.
        let state = unsafe { &mut *(lparam.0 as *mut ChildPidSearch) };
        let mut child_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(child_hwnd, Some(&mut child_pid));
        }
        if child_pid == 0 || child_pid == state.host_pid {
            return BOOL(1);
        }

        let mut class_buf = [0u16; 128];
        let len = unsafe { GetClassNameW(child_hwnd, &mut class_buf) };
        if len > 0 {
            let cls = String::from_utf16_lossy(&class_buf[..(len as usize).min(class_buf.len())]);
            if cls.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow") {
                state.found_pid = child_pid;
                return BOOL(0);
            }
        }
        if state.found_pid == 0 {
            state.found_pid = child_pid;
        }
        BOOL(1)
    }));
    outcome.unwrap_or(BOOL(0))
}

/// Resolves `(effective_pid, is_app_frame_host, child_attached)` for a window.
/// For UWP windows hosted inside `ApplicationFrameHost.exe`, enumerates child windows to locate
/// the hosted `Windows.UI.Core.CoreWindow` (or any child with a different PID).
fn resolve_window_pid_info(hwnd: HWND) -> (u32, bool, bool) {
    let mut host_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut host_pid));
    }
    if host_pid == 0 {
        return (0, false, false);
    }

    let is_app_frame_host = query_pid_exe_path_wide(host_pid).is_some_and(|wide| {
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        let path = String::from_utf16_lossy(&wide[..end]);
        extract_exe_filename_lower(&path) == "applicationframehost.exe"
    });
    if !is_app_frame_host {
        return (host_pid, false, true);
    }

    let mut search = ChildPidSearch {
        host_pid,
        found_pid: 0,
    };
    let _ = unsafe {
        EnumChildWindows(
            Some(hwnd),
            Some(find_uwp_child_pid_proc),
            LPARAM(&mut search as *mut ChildPidSearch as isize),
        )
    };
    if search.found_pid != 0 {
        (search.found_pid, true, true)
    } else {
        (host_pid, true, false)
    }
}

/// Queries the packaged AppUserModelID (`GetApplicationUserModelId`) for a process PID.
/// Succeeds for UWP (`ApplicationFrameHost` child) and MSIX / WinUI 3 apps (WhatsApp, Calculator, Settings).
fn query_process_aumid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let guard = ProcessHandleGuard(handle);

    let mut len: u32 = 0;
    let first = unsafe { GetApplicationUserModelId(guard.0, &mut len, None) };
    if first != ERROR_INSUFFICIENT_BUFFER || len == 0 || len > 512 {
        return None;
    }

    let mut buf = vec![0u16; len as usize];
    let second = unsafe {
        GetApplicationUserModelId(guard.0, &mut len, Some(PWSTR(buf.as_mut_ptr())))
    };
    if second != ERROR_SUCCESS {
        return None;
    }

    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let aumid = String::from_utf16_lossy(&buf[..end]).trim().to_owned();
    if aumid.is_empty() { None } else { Some(aumid) }
}

fn query_window_aumid(hwnd: HWND) -> Option<String> {
    let (effective_pid, is_app_frame_host, child_attached) = resolve_window_pid_info(hwnd);
    if is_app_frame_host && !child_attached {
        return None;
    }
    query_process_aumid(effective_pid)
}

/// Loads a crisp 256×256 icon for any UWP / Microsoft Store / Inbox app via
/// `SHCreateItemFromParsingName("shell:AppsFolder\\<AUMID>")` -> `IShellItemImageFactory::GetImage`.
/// Tries `SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY` first, then retries once with `SIIGBF_BIGGERSIZEOK`
/// alone (needed by several Windows inbox apps such as Settings and Microsoft Store).
fn load_aumid_icon_bitmap(
    d2d_context: &ID2D1DeviceContext,
    aumid: &str,
) -> Result<ID2D1Bitmap1, String> {
    let trimmed = aumid.trim();
    if trimmed.is_empty() {
        return Err("empty AUMID".to_owned());
    }
    let parsing_name: Vec<u16> = format!("shell:AppsFolder\\{trimmed}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let image_factory: IShellItemImageFactory = unsafe {
        SHCreateItemFromParsingName::<_, Option<&IBindCtx>, IShellItemImageFactory>(
            PCWSTR(parsing_name.as_ptr()),
            None,
        )
    }
    .map_err(|err| format!("SHCreateItemFromParsingName({trimmed}) failed: {err}"))?;

    let hbitmap = unsafe {
        image_factory
            .GetImage(
                SIZE { cx: 256, cy: 256 },
                SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY,
            )
            .or_else(|_| image_factory.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_BIGGERSIZEOK))
    }
    .map_err(|err| format!("IShellItemImageFactory::GetImage({trimmed}) failed: {err}"))?;

    let bmp_guard = HBitmapGuard(hbitmap);
    hbitmap_to_d2d_bitmap(d2d_context, bmp_guard.0)
}

/// Loads a high-resolution 256×256 Shell icon directly from an executable or `.lnk` file path
/// via `SHCreateItemFromParsingName` -> `IShellItemImageFactory::GetImage`.
fn load_path_shell_icon_bitmap(
    d2d_context: &ID2D1DeviceContext,
    path: &str,
) -> Result<ID2D1Bitmap1, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("empty path".to_owned());
    }
    let wide: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    let image_factory: IShellItemImageFactory = unsafe {
        SHCreateItemFromParsingName::<_, Option<&IBindCtx>, IShellItemImageFactory>(
            PCWSTR(wide.as_ptr()),
            None,
        )
    }
    .map_err(|err| format!("SHCreateItemFromParsingName({trimmed}) failed: {err}"))?;

    let hbitmap = unsafe {
        image_factory.GetImage(
            SIZE { cx: 256, cy: 256 },
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
        )
    }
    .map_err(|err| format!("IShellItemImageFactory::GetImage({trimmed}) failed: {err}"))?;

    let bmp_guard = HBitmapGuard(hbitmap);
    hbitmap_to_d2d_bitmap(d2d_context, bmp_guard.0)
}

fn hbitmap_to_d2d_bitmap(
    d2d_context: &ID2D1DeviceContext,
    hbitmap: HBITMAP,
) -> Result<ID2D1Bitmap1, String> {
    unsafe {
        let wic_factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| format!("Dock WIC factory failed: {err}"))?;
        let wic_bmp = wic_factory
            .CreateBitmapFromHBITMAP(hbitmap, HPALETTE::default(), WICBitmapUseAlpha)
            .map_err(|err| format!("Dock CreateBitmapFromHBITMAP failed: {err}"))?;
        let converter: IWICFormatConverter = wic_factory
            .CreateFormatConverter()
            .map_err(|err| format!("Dock CreateFormatConverter failed: {err}"))?;
        converter
            .Initialize(
                &wic_bmp,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .map_err(|err| format!("Dock WIC converter init failed: {err}"))?;
        d2d_context
            .CreateBitmapFromWicBitmap(&converter, None)
            .map_err(|err| format!("Dock CreateBitmapFromWicBitmap failed: {err}"))
    }
}

/// Computes the exact macOS / GNOME Overview cosine magnification target scale
/// (`1.0 ..= 1.0 + ((ICON_MAX_SIZE / ICON_BASE_SIZE) - 1.0) * (mag_pct / 100.0) * 2.0`)
/// given horizontal cursor distance `|cursor_x - rest_center_x|` and discrete magnification %.
fn compute_cosine_mag_target(cursor_x: f32, rest_center_x: f32, mag_pct: u8) -> f32 {
    let pct = normalize_dock_magnification(mag_pct);
    if pct == 0 {
        return 1.0;
    }
    let dx = (cursor_x - rest_center_x).abs();
    if dx < DOCK_MAG_INFLUENCE_RADIUS {
        let factor = 0.5 * (1.0 + (std::f32::consts::PI * dx / DOCK_MAG_INFLUENCE_RADIUS).cos());
        let max_gain =
            ((ICON_MAX_SIZE / ICON_BASE_SIZE) - 1.0) * (pct as f32 / 100.0) * DOCK_MAG_GAIN_MULTIPLIER;
        1.0 + max_gain * factor
    } else {
        1.0
    }
}

fn is_file_explorer_window(hwnd: HWND, exe_wide: Option<&[u16]>) -> bool {
    let mut class_buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    if len > 0 {
        let class_name =
            String::from_utf16_lossy(&class_buf[..(len as usize).min(class_buf.len())]);
        if class_name.eq_ignore_ascii_case("CabinetWClass") {
            return true;
        }
    }
    if let Some(wide) = exe_wide {
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        let path_lower = String::from_utf16_lossy(&wide[..end]).to_ascii_lowercase();
        if path_lower.ends_with("\\explorer.exe") || path_lower == "explorer.exe" {
            return true;
        }
    }
    false
}

fn extract_exe_hicon(exe_wide: &[u16]) -> Option<ExtractedIcon> {
    let mut sfi = SHFILEINFOW::default();
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(exe_wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if res != 0 && !sfi.hIcon.is_invalid() {
        Some(ExtractedIcon::Owned(sfi.hIcon))
    } else {
        None
    }
}

/// Multi-stage universal icon extractor for a running window:
/// - Stage 1 (AUMID): handled first via `load_aumid_icon_bitmap` (and skipped here if unattached `ApplicationFrameHost`).
/// - Stage 2 (Executable Shell Icon): `SHCreateItemFromParsingName` (256x256 `IShellItemImageFactory`)
///   so HiDPI and magnified Dock icons stay crisp instead of pulling 32x32 `WM_GETICON` handles first.
/// - Stage 3 (HWND Icon Messages): `WM_GETICON` (`ICON_BIG`) -> `GCLP_HICON` -> `WM_GETICON` (`ICON_SMALL2`).
/// - Stage 4 (Shell Fallback): `SHGetFileInfoW` (`SHGFI_LARGEICON`).
fn load_running_window_icon_bitmap(
    d2d_context: &ID2D1DeviceContext,
    hwnd: HWND,
) -> Option<ID2D1Bitmap1> {
    if hwnd.is_invalid() {
        return None;
    }

    let (effective_pid, is_app_frame_host, child_attached) = resolve_window_pid_info(hwnd);
    // Never extract or cache the generic host icon when `ApplicationFrameHost.exe` has no child yet.
    if is_app_frame_host && !child_attached {
        return None;
    }

    let exe_wide = query_pid_exe_path_wide(effective_pid);
    let exe_path_str = exe_wide.as_deref().map(|w| {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    });

    // Stage 2: Executable high-res 256x256 Shell icon (`IShellItemImageFactory`) first.
    if let Some(ref path) = exe_path_str {
        if extract_exe_filename_lower(path) != "applicationframehost.exe" {
            if let Ok(bmp) = load_path_shell_icon_bitmap(d2d_context, path) {
                return Some(bmp);
            }
        }
    }

    // For File Explorer (`CabinetWClass` / `explorer.exe`), fall back to its canonical executable icon
    // instead of the dynamic folder icon returned by `WM_GETICON`.
    if is_file_explorer_window(hwnd, exe_wide.as_deref()) {
        if let Some(exe) = exe_wide.as_deref() {
            if let Some(icon) = extract_exe_hicon(exe) {
                if let Ok(bmp) = hicon_to_d2d_bitmap(d2d_context, icon.hicon()) {
                    return Some(bmp);
                }
            }
        }
    }

    // Stage 3: HWND icon messages (`ICON_BIG` -> `GCLP_HICON` -> `ICON_SMALL2`), skipped for unattached host above.
    if !is_app_frame_host {
        let mut raw_big: usize = 0;
        let ok_big = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut raw_big),
            )
        };
        if ok_big != LRESULT(0) && raw_big != 0 {
            let icon = ExtractedIcon::Borrowed(HICON(raw_big as *mut c_void));
            if let Ok(bmp) = hicon_to_d2d_bitmap(d2d_context, icon.hicon()) {
                return Some(bmp);
            }
        }

        let class_icon = unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) };
        if class_icon != 0 {
            let icon = ExtractedIcon::Borrowed(HICON(class_icon as *mut c_void));
            if let Ok(bmp) = hicon_to_d2d_bitmap(d2d_context, icon.hicon()) {
                return Some(bmp);
            }
        }

        let mut raw_small: usize = 0;
        let ok_small = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(ICON_SMALL2 as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut raw_small),
            )
        };
        if ok_small != LRESULT(0) && raw_small != 0 {
            let icon = ExtractedIcon::Borrowed(HICON(raw_small as *mut c_void));
            if let Ok(bmp) = hicon_to_d2d_bitmap(d2d_context, icon.hicon()) {
                return Some(bmp);
            }
        }
    }

    // Stage 4: Executable `SHGetFileInfoW` (`SHGFI_LARGEICON`) fallback.
    if let Some(ref path) = exe_path_str {
        if extract_exe_filename_lower(path) != "applicationframehost.exe" {
            if let Some(exe) = exe_wide.as_deref() {
                if let Some(icon) = extract_exe_hicon(exe) {
                    if let Ok(bmp) = hicon_to_d2d_bitmap(d2d_context, icon.hicon()) {
                        return Some(bmp);
                    }
                }
            }
        }
    }

    None
}

fn query_pid_exe_path_wide(pid: u32) -> Option<Vec<u16>> {
    if pid == 0 {
        return None;
    }

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let guard = ProcessHandleGuard(handle);

    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            guard.0,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;

    let used = (len as usize).min(buf.len());
    if used == 0 {
        return None;
    }
    buf.truncate(used);
    buf.push(0);
    Some(buf)
}

fn query_process_exe_path_wide(hwnd: HWND) -> Option<Vec<u16>> {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    query_pid_exe_path_wide(pid)
}

fn hicon_to_d2d_bitmap(
    d2d_context: &ID2D1DeviceContext,
    hicon: HICON,
) -> Result<ID2D1Bitmap1, String> {
    unsafe {
        let wic_factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| format!("Dock WIC factory failed: {err}"))?;
        let wic_bmp = wic_factory
            .CreateBitmapFromHICON(hicon)
            .map_err(|err| format!("Dock CreateBitmapFromHICON failed: {err}"))?;
        let converter: IWICFormatConverter = wic_factory
            .CreateFormatConverter()
            .map_err(|err| format!("Dock CreateFormatConverter failed: {err}"))?;
        converter
            .Initialize(
                &wic_bmp,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .map_err(|err| format!("Dock WIC converter init failed: {err}"))?;
        d2d_context
            .CreateBitmapFromWicBitmap(&converter, None)
            .map_err(|err| format!("Dock CreateBitmapFromWicBitmap failed: {err}"))
    }
}

// --- Direct2D / DirectWrite Setup Helpers ---

fn create_target_bitmap(
    d2d_context: &ID2D1DeviceContext,
    swap_chain: &IDXGISwapChain1,
) -> Result<ID2D1Bitmap1, String> {
    let dxgi_surface: IDXGISurface = unsafe { swap_chain.GetBuffer(0) }
        .map_err(|err| format!("Dock IDXGISwapChain1::GetBuffer(0) failed: {err}"))?;
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        colorContext: ManuallyDrop::new(None),
    };
    unsafe { d2d_context.CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&props)) }
        .map_err(|err| format!("Dock CreateBitmapFromDxgiSurface failed: {err}"))
}

fn create_multiline_text_format(
    factory: &IDWriteFactory,
    size_px: f32,
    weight: DWRITE_FONT_WEIGHT,
    alignment: DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    let format = unsafe {
        factory.CreateTextFormat(
            w!("Segoe UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size_px,
            w!("en-us"),
        )
    }
    .map_err(|err| format!("Dock CreateTextFormat(multiline) failed: {err}"))?;

    unsafe {
        let _ = format.SetTextAlignment(alignment);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    }
    Ok(format)
}

fn create_text_format(
    factory: &IDWriteFactory,
    size_px: f32,
    weight: DWRITE_FONT_WEIGHT,
    alignment: DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    create_text_format_with_family(factory, w!("Segoe UI"), size_px, weight, alignment)
}

fn create_text_format_with_family(
    factory: &IDWriteFactory,
    font_family: PCWSTR,
    size_px: f32,
    weight: DWRITE_FONT_WEIGHT,
    alignment: DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    let format = unsafe {
        factory.CreateTextFormat(
            font_family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size_px,
            w!("en-us"),
        )
    }
    .map_err(|err| format!("Dock CreateTextFormat failed: {err}"))?;

    unsafe {
        let _ = format.SetTextAlignment(alignment);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        let _ = format.SetTrimming(&trimming, None);
    }
    Ok(format)
}

#[inline]
const fn unpack_signed_lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let x = ((lparam.0 & 0xFFFF) as u16 as i16) as i32;
    let y = (((lparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
    (x, y)
}

/// Thin Win32 window procedure for the Floating Bottom Dock with per-HWND client-space click-through.
unsafe extern "system" fn dock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let outcome = catch_unwind(AssertUnwindSafe(|| match msg {
        WM_NCHITTEST => {
            let (sx, sy) = unpack_signed_lparam_xy(lparam);
            let hit = unsafe { multimon::hit_state_for_hwnd(hwnd) }
                .is_some_and(|st| st.hit_test_screen_pt(hwnd, sx, sy));
            if hit {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_PAINT => {
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            push_dock_event(DockEvent::Repaint {
                hwnd_raw: hwnd.0 as isize,
            });
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SYSCOMMAND => {
            // Protect the floating Dock from Win+D / Show Desktop minimize requests.
            if ((wparam.0 as u32) & 0xFFF0) == SC_MINIMIZE {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            let hit_test = (lparam.0 & 0xFFFF) as u32;
            if hit_test == HTCLIENT {
                let hovering = unsafe { multimon::hit_state_for_hwnd(hwnd) }
                    .is_some_and(|st| st.hovering_interactive.load(Ordering::Relaxed));
                let cursor_id = if hovering { IDC_HAND } else { IDC_ARROW };
                if let Ok(hcursor) = unsafe { LoadCursorW(None, cursor_id) } {
                    unsafe {
                        let _ = SetCursor(Some(hcursor));
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            multimon::ensure_mouse_leave_tracked(hwnd);
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_dock_event(DockEvent::MouseMove {
                hwnd_raw: hwnd.0 as isize,
                x_px,
                y_px,
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            if let Some(st) = unsafe { multimon::hit_state_for_hwnd(hwnd) } {
                st.tracking_leave.store(false, Ordering::Relaxed);
                st.hovering_interactive.store(false, Ordering::Relaxed);
            }
            push_dock_event(DockEvent::MouseLeave {
                hwnd_raw: hwnd.0 as isize,
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_dock_event(DockEvent::LeftDown {
                hwnd_raw: hwnd.0 as isize,
                x_px,
                y_px,
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            // Queue `LeftUp` before releasing capture so capture release never outruns `LeftUp`.
            push_dock_event(DockEvent::LeftUp {
                hwnd_raw: hwnd.0 as isize,
                x_px,
                y_px,
            });
            release_dock_capture_for(hwnd);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if RELEASING_CAPTURE_INTERNALLY.load(Ordering::Acquire) {
                return LRESULT(0);
            }
            if lparam.0 == hwnd.0 as isize {
                return LRESULT(0);
            }
            release_dock_capture_for(hwnd);
            push_dock_event(DockEvent::CaptureChanged {
                hwnd_raw: hwnd.0 as isize,
            });
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_dock_event(DockEvent::MiddleDown {
                hwnd_raw: hwnd.0 as isize,
                x_px,
                y_px,
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => LRESULT(0),
        WM_RBUTTONUP => {
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_dock_event(DockEvent::RightUp {
                hwnd_raw: hwnd.0 as isize,
                x_px,
                y_px,
            });
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_ID_EDGE_POLL => push_dock_event(DockEvent::EdgePollTick),
                TIMER_ID_APPS_SYNC => push_dock_event(DockEvent::AppsSyncTick),
                TIMER_ID_TRAY_CLOCK => push_dock_event(DockEvent::TrayClockTick),
                TIMER_ID_TRAY_STATUS => push_dock_event(DockEvent::TrayStatusTick),
                TIMER_ID_TASKBAR_WATCHDOG => enforce_windows_taskbar_hidden(),
                TIMER_ID_TASKBAR_PINS_SYNC => push_dock_event(DockEvent::TaskbarPinsSyncTick),
                TIMER_ID_CC_REPOSITION => push_dock_event(DockEvent::ControlCenterRepositionTick),
                TIMER_ID_CONFIG_POLL => push_dock_event(DockEvent::ConfigPollTick),
                TIMER_ID_PREVIEW_HOVER => push_dock_event(DockEvent::PreviewHoverTick),
                TIMER_ID_PREVIEW_WATCH => push_dock_event(DockEvent::PreviewWatchTick),
                TIMER_ID_DISPLAY_SETTLE => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_ID_DISPLAY_SETTLE);
                    }
                    push_dock_event(DockEvent::DisplayChanged);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DOCK_APPBAR_CALLBACK => {
            if wparam.0 as u32 == ABN_POSCHANGED {
                push_dock_event(DockEvent::SecondaryAppBarPosChanged {
                    hwnd_raw: hwnd.0 as isize,
                });
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            unsafe {
                let _ = SetTimer(
                    Some(hwnd),
                    TIMER_ID_DISPLAY_SETTLE,
                    DISPLAY_SETTLE_DELAY_MS,
                    None,
                );
            }
            push_dock_event(DockEvent::DisplayChanged);
            LRESULT(0)
        }
        WM_QUERYENDSESSION => {
            let _ = crate::shell::restore_all_staged_windows();
            emergency_restore_windows_taskbar();
            unsafe { PostQuitMessage(0) };
            LRESULT(1)
        }
        WM_CLOSE => {
            let _ = crate::shell::restore_all_staged_windows();
            emergency_restore_windows_taskbar();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = crate::shell::restore_all_staged_windows();
            emergency_restore_windows_taskbar();
            LRESULT(0)
        }
        other => {
            let reload_msg = WM_LYCO_RELOAD_CONFIG.load(Ordering::Acquire);
            if reload_msg != 0 && other == reload_msg {
                push_dock_event(DockEvent::ConfigPollTick);
                return LRESULT(0);
            }
            let restart_msg = WM_LYCO_RESTART_PROCESS.load(Ordering::Acquire);
            if restart_msg != 0 && other == restart_msg {
                push_dock_event(DockEvent::RestartShell);
                return LRESULT(0);
            }
            let taskbar_created = WM_TASKBAR_CREATED.load(Ordering::Acquire);
            if taskbar_created != 0 && other == taskbar_created {
                push_dock_event(DockEvent::TaskbarCreated);
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }));

    match outcome {
        Ok(res) => res,
        Err(_) => {
            tracing::error!(msg, "Caught panic in dock_wnd_proc FFI callback");
            LRESULT(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bouncy_drawer_spring_exhibits_gentle_overshoot_and_settles() {
        let mut spring = Spring::new(drawer_bouncy_spring_config(), 0.0);
        spring.set_target(1.0);

        let mut max_pos = 0.0_f32;
        let mut settled = false;
        for _ in 0..180 {
            spring.step(1.0 / 60.0);
            max_pos = max_pos.max(spring.position());
            if spring.is_settled(DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS) {
                settled = true;
                break;
            }
        }

        assert!(settled, "bouncy drawer spring should settle cleanly");
        assert!(
            max_pos > 1.03 && max_pos < 1.18,
            "expected natural subtle overshoot (1.03..1.18), got {max_pos}"
        );
    }

    #[test]
    fn dock_theme_cycles_all_four_variants() {
        assert_eq!(DockTheme::default(), DockTheme::Dark);
        assert_eq!(DockTheme::Dark.cycle(), DockTheme::Light);
        assert_eq!(DockTheme::Light.cycle(), DockTheme::Acrylic);
        assert_eq!(DockTheme::Acrylic.cycle(), DockTheme::Translucent);
        assert_eq!(DockTheme::Translucent.cycle(), DockTheme::Dark);
    }
}
