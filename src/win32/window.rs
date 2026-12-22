use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, HWND_TOPMOST, IDC_ARROW,
    KillTimer, LoadCursorW, MA_NOACTIVATE, PostQuitMessage, RegisterClassExW, SPI_SETWORKAREA,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetWindowPos, ShowWindow, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::win32::keyboard_hook::{
    WM_APP_ALTTAB_CANCEL, WM_APP_ALTTAB_COMMIT, WM_APP_ALTTAB_STEP,
};

const OVERLAY_CLASS_NAME: PCWSTR = w!("LycoShellOverlayWindow");

/// Custom Win32 callback message registered with `SHAppBarMessage(ABM_NEW)`.
pub const WM_APPBAR_CALLBACK: u32 = WM_APP + 20;

/// Lightweight 50 ms timer used to poll `GetForegroundWindow` & `GetCursorPos` for top-edge
/// notch visibility ONLY when `VisibilityMode != AlwaysVisible`.
pub const TIMER_ID_NOTCH_POLL: usize = 30;
pub const NOTCH_POLL_INTERVAL_MS: u32 = 50;

/// Standard Win32 `WM_MOUSELEAVE` message constant (`0x02A3`, emitted by `TrackMouseEvent(TME_LEAVE)`).
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

static REGISTER_CLASS_ONCE: Once = Once::new();

/// AppBar / top-edge notch visibility notifications forwarded from `overlay_wnd_proc` and WinEvent hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppBarEvent {
    PosChanged,
    FullscreenApp(bool),
    WorkAreaChanged,
    NotchPollTick,
    ForegroundOrLocationChanged,
}

/// Pointer and scroll events captured by `overlay_wnd_proc` in physical client pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEvent {
    Move { x_px: i32, y_px: i32 },
    Leave,
    LeftDown { x_px: i32, y_px: i32 },
    Wheel { delta: i16 },
}

#[derive(Default)]
struct ThreadMouseState {
    tracking_leave: bool,
    events: VecDeque<MouseEvent>,
}

thread_local! {
    static MOUSE_STATE: RefCell<ThreadMouseState> = RefCell::new(ThreadMouseState::default());
    static APPBAR_EVENTS: RefCell<VecDeque<AppBarEvent>> = RefCell::new(VecDeque::new());
}

/// Pops the next queued [`AppBarEvent`] recorded by `overlay_wnd_proc` or `SetWinEventHook`.
pub fn pop_pending_appbar_event() -> Option<AppBarEvent> {
    APPBAR_EVENTS.with(|cell| cell.borrow_mut().pop_front())
}

/// Signals `ShellApp` from `EVENT_SYSTEM_FOREGROUND` / `EVENT_OBJECT_LOCATIONCHANGE` to
/// re-evaluate top-edge notch visibility.
pub fn notify_appbar_foreground_changed() {
    push_appbar_event(AppBarEvent::ForegroundOrLocationChanged);
}

fn push_appbar_event(event: AppBarEvent) {
    APPBAR_EVENTS.with(|cell| {
        let mut q = cell.borrow_mut();
        let coalesce = match (q.back(), event) {
            (Some(AppBarEvent::PosChanged), AppBarEvent::PosChanged) => true,
            (Some(AppBarEvent::WorkAreaChanged), AppBarEvent::WorkAreaChanged) => true,
            (Some(AppBarEvent::NotchPollTick), AppBarEvent::NotchPollTick) => true,
            (
                Some(AppBarEvent::ForegroundOrLocationChanged),
                AppBarEvent::ForegroundOrLocationChanged,
            ) => true,
            (Some(AppBarEvent::FullscreenApp(_)), AppBarEvent::FullscreenApp(_)) => true,
            _ => false,
        };
        if coalesce {
            q.pop_back();
        }
        q.push_back(event);
    });
}

/// Pops the next queued [`MouseEvent`] recorded by `overlay_wnd_proc`.
pub fn pop_pending_mouse_event() -> Option<MouseEvent> {
    MOUSE_STATE.with(|cell| cell.borrow_mut().events.pop_front())
}

fn reset_mouse_tracking_state() {
    MOUSE_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.tracking_leave = false;
        st.events.clear();
    });
}

fn push_mouse_event(event: MouseEvent) {
    MOUSE_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        // Coalesce back-to-back high-frequency `WM_MOUSEMOVE` events (e.g. 1000Hz mice)
        // so hit-testing always evaluates the freshest cursor coordinates without backlog.
        if let MouseEvent::Move { .. } = event {
            if let Some(MouseEvent::Move { .. }) = st.events.back() {
                st.events.pop_back();
            }
        }
        st.events.push_back(event);
    });
}

/// Permanent physical pixel geometry and DPI of the overlay window covering the primary
/// monitor's Work Area (`MONITORINFO::rcWork`) so the Windows Taskbar is never covered
/// and no `SetWindowPos` resize or `ResizeBuffers` is needed between strip and Dual-Swap modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayPlacement {
    pub x: i32,
    pub y: i32,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u32,
    pub monitor_rect: RECT,
    pub monitor_work_rect: RECT,
}

impl OverlayPlacement {
    /// Queries the primary monitor's Work Area (`MONITORINFO::rcWork`) and effective DPI.
    pub fn for_primary_work_area() -> Result<Self, String> {
        let hmon = primary_monitor_handle();

        let mut monitor_info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `monitor_info` is properly sized and initialized on stack.
        if !unsafe { GetMonitorInfoW(hmon, &mut monitor_info) }.as_bool() {
            return Err("GetMonitorInfoW failed for primary monitor".to_owned());
        }

        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        // SAFETY: `dpi_x` and `dpi_y` are valid writable out-pointers.
        if let Err(err) =
            unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
        {
            tracing::warn!(error = %err, "GetDpiForMonitor failed; falling back to 96 DPI");
            dpi_x = 96;
        }
        let dpi = dpi_x.max(48);

        let work = monitor_info.rcWork;
        let work_width = (work.right - work.left).max(1) as u32;
        let work_height = (work.bottom - work.top).max(1) as u32;

        Ok(Self {
            x: work.left,
            y: work.top,
            width_px: work_width,
            height_px: work_height,
            dpi,
            monitor_rect: monitor_info.rcMonitor,
            monitor_work_rect: work,
        })
    }

    /// Queries the primary monitor's FULL rectangle (`MONITORINFO::rcMonitor`) and effective DPI.
    /// Used while Overview is active so Overview fills edge-to-edge even when an AppBar reserves
    /// space at the bottom (`AlwaysVisible`).
    pub fn for_primary_monitor() -> Result<Self, String> {
        let hmon = primary_monitor_handle();

        let mut monitor_info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `monitor_info` is properly sized and initialized on stack.
        if !unsafe { GetMonitorInfoW(hmon, &mut monitor_info) }.as_bool() {
            return Err("GetMonitorInfoW failed for primary monitor".to_owned());
        }

        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        // SAFETY: `dpi_x` and `dpi_y` are valid writable out-pointers.
        if let Err(err) =
            unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
        {
            tracing::warn!(error = %err, "GetDpiForMonitor failed; falling back to 96 DPI");
            dpi_x = 96;
        }
        let dpi = dpi_x.max(48);

        let mon = monitor_info.rcMonitor;
        let mon_width = (mon.right - mon.left).max(1) as u32;
        let mon_height = (mon.bottom - mon.top).max(1) as u32;

        Ok(Self {
            x: mon.left,
            y: mon.top,
            width_px: mon_width,
            height_px: mon_height,
            dpi,
            monitor_rect: mon,
            monitor_work_rect: mon,
        })
    }
}

/// Converts a screen-space `RECT` into physical client coordinates of the `rcWork` overlay
/// by subtracting `(rcWork.left, rcWork.top)`.
pub const fn screen_rect_to_overlay_client(
    screen_rect: RECT,
    origin_x: i32,
    origin_y: i32,
) -> RECT {
    RECT {
        left: screen_rect.left - origin_x,
        top: screen_rect.top - origin_y,
        right: screen_rect.right - origin_x,
        bottom: screen_rect.bottom - origin_y,
    }
}

/// Checks whether `target` is currently the Win32 foreground window (`GetForegroundWindow() == target`).
pub fn is_foreground_window(target: HWND) -> bool {
    !target.is_invalid() && unsafe { GetForegroundWindow() } == target
}

fn primary_monitor_handle() -> HMONITOR {
    // SAFETY: In Win32 virtual screen coordinates, `(0, 0)` is always the primary monitor origin.
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

/// Static transparent DirectComposition host window positioned at the left edge of `rcWork`.
pub struct OverlayWindow {
    hwnd: HWND,
    placement: OverlayPlacement,
}

impl OverlayWindow {
    pub fn create(initial_placement: OverlayPlacement) -> Result<Self, String> {
        // SAFETY: `GetModuleHandleW(None)` retrieves the current executable module handle.
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
        let hinstance = HINSTANCE::from(hmodule);

        let mut class_err: Option<String> = None;
        REGISTER_CLASS_ONCE.call_once(|| {
            // SAFETY: Loads system standard arrow cursor so hovering floating cards shows a crisp pointer.
            let arrow_cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();

            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance,
                hCursor: arrow_cursor,
                lpszClassName: OVERLAY_CLASS_NAME,
                ..Default::default()
            };
            // SAFETY: `wc` points to a valid `WNDCLASSEXW` with a static wide class name.
            let atom = unsafe { RegisterClassExW(&wc) };
            if atom == 0 {
                class_err = Some("RegisterClassExW returned 0".to_owned());
            }
        });
        if let Some(err) = class_err {
            return Err(err);
        }

        let ex_style =
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;

        // SAFETY: Class is registered and window starts hidden (`WS_POPUP` without `WS_VISIBLE`).
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                OVERLAY_CLASS_NAME,
                w!("lyco-shell overlay"),
                WS_POPUP,
                initial_placement.x,
                initial_placement.y,
                initial_placement.width_px as i32,
                initial_placement.height_px as i32,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|err| format!("CreateWindowExW failed: {err}"))?;

        // Refresh effective window DPI once created.
        // SAFETY: `hwnd` is a valid newly created window handle.
        let actual_dpi = unsafe { GetDpiForWindow(hwnd) };
        let placement = if actual_dpi > 0 {
            OverlayPlacement {
                dpi: actual_dpi,
                ..initial_placement
            }
        } else {
            initial_placement
        };

        tracing::info!(
            x = placement.x,
            y = placement.y,
            width_px = placement.width_px,
            height_px = placement.height_px,
            dpi = placement.dpi,
            "Created static DirectComposition overlay window"
        );

        Ok(Self { hwnd, placement })
    }

    pub const fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub const fn placement(&self) -> OverlayPlacement {
        self.placement
    }

    /// Updates the `rcWork` bounds ONLY while hidden if the user changed display resolution,
    /// DPI scaling, or Taskbar position/size in Windows Settings. Never called during Alt+Tab
    /// or `Transitioning`.
    pub fn sync_work_area_while_hidden(
        &mut self,
        new_placement: OverlayPlacement,
    ) -> Result<bool, String> {
        if self.placement == new_placement {
            return Ok(false);
        }

        let buffer_changed = self.placement.width_px != new_placement.width_px
            || self.placement.height_px != new_placement.height_px
            || self.placement.dpi != new_placement.dpi;

        // SAFETY: Hidden work-area sync when OS display/taskbar geometry changed.
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                new_placement.x,
                new_placement.y,
                new_placement.width_px as i32,
                new_placement.height_px as i32,
                SWP_NOACTIVATE,
            )
        }
        .map_err(|err| format!("SetWindowPos(rcWork sync) failed: {err}"))?;

        self.placement = new_placement;
        tracing::info!(?new_placement, "Updated permanent rcWork overlay placement");
        Ok(buffer_changed)
    }

    /// Shows the permanent `rcWork` overlay and asserts `HWND_TOPMOST` without resizing or
    /// stealing focus (`SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE`).
    pub fn show_no_activate(&self) {
        // SAFETY: `self.hwnd` is valid for the lifetime of `OverlayWindow`.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
    }

    pub fn hide(&self) {
        reset_mouse_tracking_state();
        // SAFETY: `self.hwnd` is valid for the lifetime of `OverlayWindow`.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        reset_mouse_tracking_state();
        APPBAR_EVENTS.with(|cell| cell.borrow_mut().clear());
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ID_NOTCH_POLL);
            }
            // SAFETY: `OverlayWindow` uniquely owns `self.hwnd`.
            if let Err(err) = unsafe { DestroyWindow(self.hwnd) } {
                tracing::warn!(error = %err, "DestroyWindow returned an error during cleanup");
            } else {
                tracing::debug!("Destroyed overlay window");
            }
        }
    }
}

#[inline]
const fn unpack_signed_lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let x = ((lparam.0 & 0xFFFF) as u16 as i16) as i32;
    let y = (((lparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
    (x, y)
}

#[inline]
const fn unpack_wheel_delta(wparam: WPARAM) -> i16 {
    (((wparam.0 >> 16) & 0xFFFF) as u16) as i16
}

fn ensure_mouse_leave_tracked(hwnd: HWND) {
    let needs_arm = MOUSE_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.tracking_leave {
            false
        } else {
            st.tracking_leave = true;
            true
        }
    });

    if needs_arm {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: Registers `WM_MOUSELEAVE` delivery when the cursor exits `hwnd`.
        if unsafe { TrackMouseEvent(&mut tme) }.is_err() {
            MOUSE_STATE.with(|cell| {
                cell.borrow_mut().tracking_leave = false;
            });
        }
    }
}

/// Win32 window procedure wrapped in `catch_unwind` to prevent unwinding across FFI.
unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| match msg {
        WM_PAINT => {
            // Validate dirty region immediately so a `WS_EX_NOREDIRECTIONBITMAP` window
            // never triggers repeated `WM_PAINT` wakeups when idle.
            // SAFETY: `hwnd` is the window receiving `WM_PAINT`.
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            ensure_mouse_leave_tracked(hwnd);
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_mouse_event(MouseEvent::Move { x_px, y_px });
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            MOUSE_STATE.with(|cell| {
                cell.borrow_mut().tracking_leave = false;
            });
            push_mouse_event(MouseEvent::Leave);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_mouse_event(MouseEvent::LeftDown { x_px, y_px });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = unpack_wheel_delta(wparam);
            if delta != 0 {
                push_mouse_event(MouseEvent::Wheel { delta });
            }
            LRESULT(0)
        }
        WM_APP_ALTTAB_STEP | WM_APP_ALTTAB_COMMIT | WM_APP_ALTTAB_CANCEL => LRESULT(0),
        WM_APPBAR_CALLBACK => {
            match wparam.0 as u32 {
                ABN_POSCHANGED => push_appbar_event(AppBarEvent::PosChanged),
                ABN_FULLSCREENAPP => push_appbar_event(AppBarEvent::FullscreenApp(lparam.0 != 0)),
                _ => {}
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wparam.0 == SPI_SETWORKAREA.0 as usize {
                push_appbar_event(AppBarEvent::WorkAreaChanged);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ID_NOTCH_POLL {
                push_appbar_event(AppBarEvent::NotchPollTick);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // Request clean loop shutdown; `OverlayWindow::drop` owns `DestroyWindow`.
            // SAFETY: Posts `WM_QUIT` to the current UI thread message queue.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => {
            // SAFETY: Forwards unhandled messages to default Win32 processing.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }));

    match result {
        Ok(lresult) => lresult,
        Err(_) => {
            tracing::error!(msg, "Caught panic in overlay_wnd_proc FFI callback; requesting exit");
            // SAFETY: Safely signals the message loop to exit after catching a panic.
            unsafe { PostQuitMessage(1) };
            LRESULT(0)
        }
    }
}
