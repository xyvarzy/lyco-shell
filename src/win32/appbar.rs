use std::cell::Cell;
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

use crate::config::DockVisibilityMode;

/// Visibility policy for the bottom-edge dock (`ABE_BOTTOM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VisibilityMode {
    /// Reserves screen work area at the bottom edge (`ABE_BOTTOM`) via `SHAppBarMessage`.
    #[default]
    AlwaysVisible,
    /// Does not register an AppBar; hides when the foreground window on the same monitor
    /// is maximized or covers the full monitor (fullscreen).
    AutoHideOnMaximize,
    /// Does not register an AppBar; stays hidden unless the cursor enters the bottom hotzone.
    AutoHide,
}

impl From<DockVisibilityMode> for VisibilityMode {
    fn from(mode: DockVisibilityMode) -> Self {
        match mode {
            DockVisibilityMode::AlwaysShow => Self::AlwaysVisible,
            DockVisibilityMode::SmartHide => Self::AutoHideOnMaximize,
            DockVisibilityMode::AutoHide => Self::AutoHide,
        }
    }
}

impl From<VisibilityMode> for DockVisibilityMode {
    fn from(mode: VisibilityMode) -> Self {
        match mode {
            VisibilityMode::AlwaysVisible => Self::AlwaysShow,
            VisibilityMode::AutoHideOnMaximize => Self::SmartHide,
            VisibilityMode::AutoHide => Self::AutoHide,
        }
    }
}

/// RAII wrapper around a Win32 bottom-edge AppBar (`ABE_BOTTOM`).
/// Automatically invokes `SHAppBarMessage(ABM_REMOVE)` on [`Drop`].
#[derive(Debug, Default)]
pub struct AppBarGuard {
    hwnd: HWND,
    registered: bool,
    last_applied_rc: Cell<Option<RECT>>,
}

impl AppBarGuard {
    /// Creates an unregistered [`AppBarGuard`].
    pub fn new() -> Self {
        Self {
            hwnd: HWND::default(),
            registered: false,
            last_applied_rc: Cell::new(None),
        }
    }

    /// Returns `true` when this guard currently owns an active AppBar registration.
    pub const fn is_registered(&self) -> bool {
        self.registered
    }

    /// Registers `hwnd` as a bottom-edge AppBar (`ABM_NEW`), negotiates bounds (`ABM_QUERYPOS`),
    /// and reserves `height_px` at the bottom of `monitor_rect` (`ABM_SETPOS` with `uEdge = ABE_BOTTOM`).
    /// Idempotent when already registered on `hwnd` so re-applying `AlwaysVisible` never bounces
    /// `ABM_REMOVE` + `ABM_SETPOS` or shifts desktop windows unnecessarily.
    pub fn register(
        &mut self,
        hwnd: HWND,
        callback_msg: u32,
        monitor_rect: RECT,
        height_px: i32,
    ) -> bool {
        if hwnd.is_invalid() || height_px <= 0 {
            return false;
        }
        if self.registered && self.hwnd == hwnd {
            let _ = self.update_pos(monitor_rect, height_px);
            return true;
        }
        if self.registered {
            self.unregister();
        }

        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: callback_msg,
            ..Default::default()
        };

        // SAFETY: `abd` is a valid stack-allocated `APPBARDATA` with `cbSize` initialized.
        let ok = unsafe { SHAppBarMessage(ABM_NEW, &mut abd) } != 0;
        if !ok {
            return false;
        }

        self.hwnd = hwnd;
        self.registered = true;
        self.last_applied_rc.set(None);
        let _ = self.update_pos(monitor_rect, height_px);
        true
    }

    /// Re-negotiates and applies the bottom-edge AppBar rectangle (`ABM_QUERYPOS` + `ABM_SETPOS`)
    /// in response to `ABN_POSCHANGED`, DPI changes, or monitor resolution updates.
    ///
    /// Uses `compute_appbar_rect` so the reserved band only covers the visual dock pill + margin
    /// (`monitor_rect.bottom - height_px .. monitor_rect.bottom`) and never stacks on top of a
    /// hidden native Windows Taskbar (`Shell_TrayWnd` / `Shell_SecondaryTrayWnd`).
    /// Skips `ABM_SETPOS` when the negotiated reservation rectangle has not changed.
    pub fn update_pos(&self, monitor_rect: RECT, height_px: i32) -> Option<RECT> {
        if !self.registered || self.hwnd.is_invalid() || height_px <= 0 {
            return None;
        }

        let clamped_h = height_px.clamp(1, (monitor_rect.bottom - monitor_rect.top).max(1));
        let desired_top = (monitor_rect.bottom - clamped_h).max(monitor_rect.top);
        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uEdge: ABE_BOTTOM,
            rc: RECT {
                left: monitor_rect.left,
                top: desired_top,
                right: monitor_rect.right,
                bottom: monitor_rect.bottom,
            },
            ..Default::default()
        };

        // SAFETY: `abd` is valid stack storage with `cbSize`, `hWnd`, `uEdge`, and `rc` populated.
        unsafe {
            let _ = SHAppBarMessage(ABM_QUERYPOS, &mut abd);
            abd.rc = compute_appbar_rect(monitor_rect, abd.rc, clamped_h);
            let prev = self.last_applied_rc.get();
            let unchanged = prev.is_some_and(|p| {
                p.left == abd.rc.left
                    && p.top == abd.rc.top
                    && p.right == abd.rc.right
                    && p.bottom == abd.rc.bottom
            });
            let is_empty = abd.rc.top >= abd.rc.bottom;
            let had_non_empty = prev.is_some_and(|p| p.top < p.bottom);
            if !unchanged && (!is_empty || had_non_empty) {
                let _ = SHAppBarMessage(ABM_SETPOS, &mut abd);
                self.last_applied_rc.set(Some(abd.rc));
            } else if prev.is_none() && is_empty {
                self.last_applied_rc.set(Some(abd.rc));
            }
        }

        Some(abd.rc)
    }

    /// Unregisters the AppBar (`ABM_REMOVE`) idempotently, restoring the monitor work area.
    pub fn unregister(&mut self) {
        if !self.registered {
            return;
        }
        self.registered = false;
        self.last_applied_rc.set(None);
        let hwnd = std::mem::take(&mut self.hwnd);
        if hwnd.is_invalid() {
            return;
        }

        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            ..Default::default()
        };
        // SAFETY: Balances `ABM_NEW` for `hwnd` with a valid `APPBARDATA` struct.
        unsafe {
            let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
    }
}

impl Drop for AppBarGuard {
    fn drop(&mut self) {
        self.unregister();
    }
}

/// Computes the exact bottom-edge AppBar reservation rectangle from:
/// - `monitor_rect`: full physical bounds (`MONITORINFO::rcMonitor`) of the target monitor,
/// - `queried_rect`: rectangle returned by `SHAppBarMessage(ABM_QUERYPOS, ...)`,
/// - `height_px`: desired total bottom reservation height in physical pixels (already scaled
///   once by the target monitor's `dpi_scale`, e.g. `pill_height + margin * 2`).
///
/// Never stacks another `height_px` on top of an already-reserved hidden system taskbar
/// (`Shell_TrayWnd` / `Shell_SecondaryTrayWnd`): if `queried_rect.bottom` is already at or above
/// `monitor_rect.bottom - height_px`, returns a zero-height rect so the work area is not carved
/// out twice. Otherwise reserves only `[monitor_rect.bottom - height_px, queried_rect.bottom]`.
pub fn compute_appbar_rect(monitor_rect: RECT, queried_rect: RECT, height_px: i32) -> RECT {
    let mon_h = (monitor_rect.bottom - monitor_rect.top).max(0);
    let clamped_h = height_px.clamp(0, mon_h);
    let desired_top = (monitor_rect.bottom - clamped_h).max(monitor_rect.top);
    let bottom = queried_rect
        .bottom
        .clamp(monitor_rect.top, monitor_rect.bottom);
    let top = desired_top.min(bottom);
    let left = queried_rect.left.max(monitor_rect.left);
    let right = queried_rect.right.min(monitor_rect.right).max(left);
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

/// Returns `true` if `hwnd` is a visible, non-desktop window on `monitor_rect` that is either
/// maximized (`IsZoomed`) or completely covers `monitor_rect` (fullscreen).
/// Always ignores `self_hwnd`, invalid/hidden/minimized windows, and Windows shell desktop classes.
pub fn is_window_maximized_or_fullscreen(
    hwnd: HWND,
    self_hwnd: HWND,
    monitor_rect: RECT,
) -> bool {
    if hwnd.is_invalid()
        || hwnd == self_hwnd
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
        || unsafe { IsIconic(hwnd) }.as_bool()
    {
        return false;
    }

    if is_ignored_desktop_or_tray_class(hwnd)
        || crate::win32::dock::is_start_menu_or_search_window(hwnd)
    {
        return false;
    }

    // Never treat any window belonging to `lyco-shell` itself (overlay, scrim, notch, dock)
    // as a maximized/fullscreen app obstructing the dock.
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid != 0 && pid == std::process::id() {
        return false;
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err()
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return false;
    }

    // Confirm the window belongs to `monitor_rect` via its center point.
    let cx = rect.left + (rect.right - rect.left) / 2;
    let cy = rect.top + (rect.bottom - rect.top) / 2;
    let on_same_monitor = cx >= monitor_rect.left
        && cx < monitor_rect.right
        && cy >= monitor_rect.top
        && cy < monitor_rect.bottom;
    if !on_same_monitor {
        return false;
    }

    if unsafe { IsZoomed(hwnd) }.as_bool() {
        return true;
    }

    rect.left <= monitor_rect.left
        && rect.top <= monitor_rect.top
        && rect.right >= monitor_rect.right
        && rect.bottom >= monitor_rect.bottom
}

/// Returns the visible window bounds in screen coordinates using
/// `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` (excluding invisible resize shadows),
/// falling back to `GetWindowRect` if DWM fails.
pub fn get_visible_window_rect(hwnd: HWND) -> Option<RECT> {
    if hwnd.is_invalid() {
        return None;
    }

    let mut rect = RECT::default();
    // SAFETY: `rect` is valid writable stack storage matching `size_of::<RECT>()`.
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    }
    .is_ok();

    if !dwm_ok && unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return None;
    }

    if rect.right <= rect.left || rect.bottom <= rect.top {
        return None;
    }
    Some(rect)
}

/// Pure rectangle intersection test (strict overlap; touching edges do not overlap).
#[inline]
pub const fn rects_overlap(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

/// Returns `true` if DWM reports the window as cloaked (e.g. UWP app on another virtual desktop
/// or suspended background host).
fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    }
    .is_ok();
    ok && cloaked != 0
}

/// Returns `true` when `hwnd` is a visible, non-cloaked, non-desktop window on `monitor_rect`
/// that is either maximized/fullscreen OR whose visible bounds overlap `dock_rect`.
pub fn is_window_overlapping_dock(
    hwnd: HWND,
    self_hwnd: HWND,
    dock_hwnd: HWND,
    dock_rect: RECT,
    monitor_rect: RECT,
) -> bool {
    if hwnd.is_invalid()
        || hwnd == self_hwnd
        || hwnd == dock_hwnd
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
        || unsafe { IsIconic(hwnd) }.as_bool()
        || is_window_cloaked(hwnd)
    {
        return false;
    }

    if is_ignored_desktop_or_tray_class(hwnd)
        || crate::win32::dock::is_start_menu_or_search_window(hwnd)
    {
        return false;
    }

    // Never treat any window belonging to `lyco-shell` itself (overlay, scrim, notch, dock)
    // as a maximized/fullscreen app obstructing the dock.
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid != 0 && pid == std::process::id() {
        return false;
    }

    if is_window_maximized_or_fullscreen(hwnd, self_hwnd, monitor_rect) {
        return true;
    }

    let Some(win_rect) = get_visible_window_rect(hwnd) else {
        return false;
    };

    let cx = win_rect.left + (win_rect.right - win_rect.left) / 2;
    let cy = win_rect.top + (win_rect.bottom - win_rect.top) / 2;
    let on_same_monitor = cx >= monitor_rect.left
        && cx < monitor_rect.right
        && cy >= monitor_rect.top
        && cy < monitor_rect.bottom;
    if !on_same_monitor {
        return false;
    }

    rects_overlap(win_rect, dock_rect)
}

/// Lightweight top-level window enumeration for `smart_hide`: returns `true` as soon as any
/// visible, non-minimized, non-cloaked, non-tool, non-desktop, non-`lyco-shell` window on
/// `monitor_rect` is maximized/fullscreen or overlaps `dock_rect`.
pub fn any_window_overlapping_dock(
    self_hwnd: HWND,
    dock_hwnd: HWND,
    dock_rect: RECT,
    monitor_rect: RECT,
) -> bool {
    struct OverlapCtx {
        self_hwnd: HWND,
        dock_hwnd: HWND,
        dock_rect: RECT,
        monitor_rect: RECT,
        found: bool,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            if lparam.0 == 0 {
                return BOOL(0);
            }
            let ctx = unsafe { &mut *(lparam.0 as *mut OverlapCtx) };
            let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
            if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
                return BOOL(1);
            }
            if is_window_overlapping_dock(
                hwnd,
                ctx.self_hwnd,
                ctx.dock_hwnd,
                ctx.dock_rect,
                ctx.monitor_rect,
            ) {
                ctx.found = true;
                return BOOL(0); // Stop early on first overlapping window.
            }
            BOOL(1)
        }));
        outcome.unwrap_or(BOOL(0))
    }

    let mut ctx = OverlapCtx {
        self_hwnd,
        dock_hwnd,
        dock_rect,
        monitor_rect,
        found: false,
    };
    let _ = unsafe {
        EnumWindows(
            Some(enum_proc),
            LPARAM((&mut ctx as *mut OverlapCtx) as isize),
        )
    };
    ctx.found
}

/// Returns `true` when `cursor` lies inside the bottom hotzone strip of `monitor_rect`
/// (`[monitor_rect.bottom - trigger_height_px, monitor_rect.bottom]`), optionally constrained
/// horizontally to `span_x = Some((min_x, max_x))`.
pub fn is_cursor_in_bottom_hotzone(
    cursor: POINT,
    monitor_rect: RECT,
    trigger_height_px: i32,
    span_x: Option<(i32, i32)>,
) -> bool {
    if trigger_height_px <= 0 {
        return false;
    }
    if cursor.x < monitor_rect.left || cursor.x >= monitor_rect.right {
        return false;
    }
    if cursor.y < monitor_rect.bottom - trigger_height_px || cursor.y > monitor_rect.bottom {
        return false;
    }
    if let Some((min_x, max_x)) = span_x {
        if min_x > max_x || cursor.x < min_x || cursor.x > max_x {
            return false;
        }
    }
    true
}

fn is_ignored_desktop_or_tray_class(hwnd: HWND) -> bool {
    const IGNORED: &[&str] = &[
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ];
    let mut class_buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    if len <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&class_buf[..(len as usize).min(class_buf.len())]);
    IGNORED
        .iter()
        .any(|ignored| class_name.eq_ignore_ascii_case(ignored))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_hotzone_checks_vertical_band_and_optional_span() {
        let mon = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };

        assert!(is_cursor_in_bottom_hotzone(POINT { x: 960, y: 1080 }, mon, 4, None));
        assert!(is_cursor_in_bottom_hotzone(POINT { x: 960, y: 1076 }, mon, 4, None));
        assert!(!is_cursor_in_bottom_hotzone(POINT { x: 960, y: 1075 }, mon, 4, None));
        assert!(!is_cursor_in_bottom_hotzone(POINT { x: -1, y: 1080 }, mon, 4, None));
        assert!(!is_cursor_in_bottom_hotzone(POINT { x: 960, y: 1080 }, mon, 0, None));

        let span = Some((800, 1120));
        assert!(is_cursor_in_bottom_hotzone(POINT { x: 800, y: 1078 }, mon, 4, span));
        assert!(is_cursor_in_bottom_hotzone(POINT { x: 1120, y: 1078 }, mon, 4, span));
        assert!(!is_cursor_in_bottom_hotzone(POINT { x: 799, y: 1078 }, mon, 4, span));
        assert!(!is_cursor_in_bottom_hotzone(POINT { x: 1121, y: 1078 }, mon, 4, span));
    }

    #[test]
    fn rects_overlap_uses_strict_intersection() {
        let dock = RECT {
            left: 600,
            top: 1028,
            right: 1320,
            bottom: 1080,
        };
        assert!(rects_overlap(
            RECT {
                left: 700,
                top: 800,
                right: 1200,
                bottom: 1040,
            },
            dock
        ));
        // Touching edge only -> no overlap
        assert!(!rects_overlap(
            RECT {
                left: 700,
                top: 800,
                right: 1200,
                bottom: 1028,
            },
            dock
        ));
        // Disjoint horizontally (next to pill, not covering it)
        assert!(!rects_overlap(
            RECT {
                left: 100,
                top: 800,
                right: 590,
                bottom: 1080,
            },
            dock
        ));
    }

    #[test]
    fn compute_appbar_rect_does_not_stack_above_hidden_native_taskbar() {
        let mon = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // Case 1: Native Windows Taskbar is hidden via SW_HIDE but still reserves 48px (1032..1080).
        // Dock Small wants 52px total (1028..1080) -> AppBar only reserves the 4px delta (1028..1032).
        let queried_with_taskbar = RECT {
            left: 0,
            top: 1028,
            right: 1920,
            bottom: 1032,
        };
        let rc = compute_appbar_rect(mon, queried_with_taskbar, 52);
        assert_eq!(rc.left, 0);
        assert_eq!(rc.right, 1920);
        assert_eq!(rc.top, 1028);
        assert_eq!(rc.bottom, 1032);

        // Case 2: Native Windows Taskbar is auto-hide (reserves 0px -> bottom stays 1080).
        // AppBar reserves the full 52px (1028..1080).
        let queried_no_taskbar = RECT {
            left: 0,
            top: 1028,
            right: 1920,
            bottom: 1080,
        };
        let rc2 = compute_appbar_rect(mon, queried_no_taskbar, 52);
        assert_eq!(rc2.top, 1028);
        assert_eq!(rc2.bottom, 1080);

        // Case 3: Native Taskbar already reserves >= dock height (e.g. 60px -> bottom = 1020).
        // AppBar returns zero-height rect so it never carves out extra work area.
        let queried_tall_taskbar = RECT {
            left: 0,
            top: 1020,
            right: 1920,
            bottom: 1020,
        };
        let rc3 = compute_appbar_rect(mon, queried_tall_taskbar, 52);
        assert_eq!(rc3.top, 1020);
        assert_eq!(rc3.bottom, 1020);
    }

    #[test]
    fn compute_appbar_rect_handles_negative_offset_secondary_monitor() {
        let sec_mon = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let queried = RECT {
            left: -1920,
            top: 1028,
            right: 0,
            bottom: 1080,
        };
        let rc = compute_appbar_rect(sec_mon, queried, 52);
        assert_eq!(rc.left, -1920);
        assert_eq!(rc.right, 0);
        assert_eq!(rc.top, 1028);
        assert_eq!(rc.bottom, 1080);
    }
}
