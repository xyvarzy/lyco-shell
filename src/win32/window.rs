use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetForegroundWindow,
    HWND_TOPMOST, IDC_ARROW, LoadCursorW, MA_NOACTIVATE, PostQuitMessage, RegisterClassExW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetWindowPos, ShowWindow, WM_CLOSE, WM_DESTROY,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::win32::keyboard_hook::{
    WM_APP_ALTTAB_CANCEL, WM_APP_ALTTAB_COMMIT, WM_APP_ALTTAB_STEP,
};

const OVERLAY_CLASS_NAME: PCWSTR = w!("LycoShellOverlayWindow");

/// Standard Win32 `WM_MOUSELEAVE` message constant (`0x02A3`, emitted by `TrackMouseEvent(TME_LEAVE)`).
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

/// Static overlay host width in DIPs (`410.0` DIPs fits magnified `1.10x` cards shifted `+12 DIP`
/// plus their soft drop shadows without clipping).
pub const OVERLAY_WIDTH_DIP: f32 = 410.0;

static REGISTER_CLASS_ONCE: Once = Once::new();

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

/// Physical pixel geometry and DPI of the static overlay window on the active monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayPlacement {
    pub x: i32,
    pub y: i32,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u32,
}

impl OverlayPlacement {
    /// Computes the static left-edge overlay placement matching the active monitor's `rcWork`.
    pub fn for_active_monitor() -> Result<Self, String> {
        let hmon = active_monitor_handle();

        let mut monitor_info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `monitor_info` is properly sized and initialized on stack.
        if !unsafe { GetMonitorInfoW(hmon, &mut monitor_info) }.as_bool() {
            return Err("GetMonitorInfoW failed for active monitor".to_owned());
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
        let scale = (dpi as f32) / 96.0;

        let work = monitor_info.rcWork;
        let work_width = (work.right - work.left).max(1) as u32;
        let work_height = (work.bottom - work.top).max(1) as u32;
        let overlay_width = ((OVERLAY_WIDTH_DIP * scale).round() as u32).clamp(1, work_width);

        Ok(Self {
            x: work.left,
            y: work.top,
            width_px: overlay_width,
            height_px: work_height,
            dpi,
        })
    }
}

fn active_monitor_handle() -> HMONITOR {
    let mut cursor = POINT::default();
    // SAFETY: `cursor` is a valid stack pointer.
    if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
        // SAFETY: `MonitorFromPoint` always returns a valid `HMONITOR` with `MONITOR_DEFAULTTOPRIMARY`.
        let hmon = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY) };
        if !hmon.0.is_null() {
            return hmon;
        }
    }

    // SAFETY: Querying foreground window and its nearest/primary monitor is read-only.
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() {
        let hmon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY) };
        if !hmon.0.is_null() {
            return hmon;
        }
    }

    // SAFETY: Fallback to primary monitor at origin.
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

    /// Updates the static window placement ONLY while hidden (before an animation starts)
    /// if the active monitor or resolution changed. Never called per-frame.
    ///
    /// Returns `Ok(true)` if pixel dimensions or DPI changed so the GPU swapchain can resize.
    pub fn sync_placement_while_hidden(
        &mut self,
        new_placement: OverlayPlacement,
    ) -> Result<bool, String> {
        if self.placement == new_placement {
            return Ok(false);
        }

        let buffer_changed = self.placement.width_px != new_placement.width_px
            || self.placement.height_px != new_placement.height_px
            || self.placement.dpi != new_placement.dpi;

        // SAFETY: Repositions the hidden static host window once before showing it.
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
        .map_err(|err| format!("SetWindowPos while hidden failed: {err}"))?;

        self.placement = new_placement;
        tracing::debug!(?new_placement, "Updated static overlay placement for active monitor");
        Ok(buffer_changed)
    }

    pub fn show_no_activate(&self) {
        // SAFETY: `self.hwnd` is valid for the lifetime of `OverlayWindow`.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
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
        if !self.hwnd.0.is_null() {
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
