//! Multi-monitor & per-monitor DPI support for the Floating Bottom Dock.
//!
//! * Enumerates every active display dynamically via `EnumDisplayMonitors` + `GetMonitorInfoW`
//!   + `GetDpiForMonitor(MDT_EFFECTIVE_DPI)`, ordered primary-first (`MONITORINFOF_PRIMARY`).
//! * Stores per-HWND client-space hit-test state in `GWLP_USERDATA` (`DockWindowHitState`) so
//!   `WM_NCHITTEST`, `ScreenToClient` click-through toggling, and mouse button client coordinates
//!   always agree 1-to-1 on every monitor, negative coordinate offset, and mixed-DPI setup.
//! * Manages full interactive secondary dock windows (`SecondaryDock`) synchronized with the
//!   primary dock's apps, theme, size, magnification, bouncy tray drawer, clock, and visibility mode.

use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, RECT, TRUE};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW,
    GetWindowRect, HWND_TOPMOST, IsWindowVisible, MONITORINFOF_PRIMARY, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};
use windows::core::{BOOL, w};

use super::{
    DOCK_CLASS_NAME, DOCK_CLASS_NAME_STR, DOCK_SPRING_POS_EPS, DOCK_SPRING_VEL_EPS,
    DOCK_WINDOW_HEIGHT_PX, DockHwndGuard, DockLayout, DockRenderer, evaluate_foreground_obstruction,
    visibility_spring_config,
};
use crate::anim::Spring;
use crate::config::DockSize;
use crate::win32::appbar::{
    AppBarGuard, VisibilityMode, any_window_overlapping_dock, is_cursor_in_bottom_hotzone,
};
use crate::win32::gpu_context::SharedGpuContext;

/// Hover-to-wake hotzone height (in DIPs) and dwell/leave timings for secondary monitors,
/// matching `ShellApp::update_dock_visibility` on the primary monitor.
const SEC_HOTZONE_TRIGGER_DIP: f32 = 4.0;
const SEC_HOVER_DWELL: Duration = Duration::from_millis(120);
const SEC_HOVER_LEAVE: Duration = Duration::from_millis(380);

/// Geometry and effective DPI scale of a single active display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockMonitorInfo {
    pub hmonitor: HMONITOR,
    pub rect: RECT,
    pub work_rect: RECT,
    pub dpi_scale: f32,
    pub primary: bool,
}

impl DockMonitorInfo {
    #[inline]
    pub fn win_width_px(&self) -> i32 {
        (self.rect.right - self.rect.left).max(1)
    }

    #[inline]
    pub fn win_height_px(&self) -> i32 {
        ((DOCK_WINDOW_HEIGHT_PX as f32) * self.dpi_scale)
            .round()
            .max(64.0) as i32
    }

    #[inline]
    pub fn win_origin(&self) -> (i32, i32) {
        (self.rect.left, self.rect.bottom - self.win_height_px())
    }

    #[inline]
    pub fn win_width_dip(&self) -> f32 {
        (self.win_width_px() as f32) / self.dpi_scale.max(0.5)
    }

    #[inline]
    pub fn client_px_to_dip(&self, x_px: i32, y_px: i32) -> (f32, f32) {
        let s = self.dpi_scale.max(0.5);
        ((x_px as f32) / s, (y_px as f32) / s)
    }

    #[inline]
    pub fn dip_to_px(&self, dip: f32) -> i32 {
        (dip * self.dpi_scale.max(0.5)).round() as i32
    }

    /// Returns the visual AppBar reservation height in physical pixels for this monitor:
    /// `(pill_height + bottom_margin * 2)` scaled **once** by `self.dpi_scale`.
    /// Never uses `DOCK_WINDOW_HEIGHT_PX` (which includes transparent hover/tooltip headroom).
    #[inline]
    pub fn appbar_height_px(&self, size: DockSize) -> i32 {
        let base_dip = super::DockMetrics::for_size(size).appbar_height_px as f32;
        (base_dip * self.dpi_scale.max(0.5)).round().max(24.0) as i32
    }
}

pub(super) fn query_monitor_info(hmon: HMONITOR) -> Option<DockMonitorInfo> {
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
        return None;
    }
    if info.rcMonitor.right <= info.rcMonitor.left || info.rcMonitor.bottom <= info.rcMonitor.top {
        return None;
    }

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let dpi_scale =
        if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
            && dpi_x > 0
        {
            (dpi_x as f32 / 96.0).clamp(0.75, 4.0)
        } else {
            1.0
        };

    Some(DockMonitorInfo {
        hmonitor: hmon,
        rect: info.rcMonitor,
        work_rect: info.rcWork,
        dpi_scale,
        primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
    })
}

unsafe extern "system" fn enum_monitors_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 != 0 {
            // SAFETY: `lparam` points to `Vec<HMONITOR>` alive on `enumerate_dock_monitors`'s stack.
            let list = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
            list.push(hmonitor);
        }
        TRUE
    }));
    outcome.unwrap_or(BOOL(0))
}

/// Enumerates all active monitors dynamically, ordered **primary monitor first**, then left-to-right.
pub fn enumerate_dock_monitors() -> Vec<DockMonitorInfo> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    let lparam = LPARAM((&mut handles as *mut Vec<HMONITOR>) as isize);
    // SAFETY: `handles` lives for the entire synchronous `EnumDisplayMonitors` call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(enum_monitors_proc), lparam) };

    let mut monitors: Vec<DockMonitorInfo> = handles
        .into_iter()
        .filter_map(query_monitor_info)
        .collect();
    monitors.sort_by_key(|m| (!m.primary, m.rect.left, m.rect.top));

    if monitors.is_empty() {
        let fallback_hmon =
            unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        if let Some(info) = query_monitor_info(fallback_hmon) {
            monitors.push(info);
        }
    }
    monitors
}

/// Lock-free per-HWND client-space hit-test and hover state read by `dock_wnd_proc` via `GWLP_USERDATA`.
#[derive(Default)]
pub(super) struct DockWindowHitState {
    enabled: AtomicBool,
    client_left: AtomicI32,
    client_top: AtomicI32,
    client_right: AtomicI32,
    client_bottom: AtomicI32,
    pub(super) hovering_interactive: AtomicBool,
    pub(super) tracking_leave: AtomicBool,
}

impl DockWindowHitState {
    pub(super) fn new_boxed() -> Box<Self> {
        Box::new(Self::default())
    }

    pub(super) fn attach_to_hwnd(&self, hwnd: HWND) {
        if !hwnd.is_invalid() {
            let ptr = (self as *const Self) as isize;
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
            }
        }
    }

    pub(super) fn disable(&self) {
        self.enabled.store(false, Ordering::Release);
        self.hovering_interactive.store(false, Ordering::Relaxed);
    }

    /// Updates client-space interactive bounds in physical pixels from DIP `pill_rect`,
    /// using the exact same `±4 DIP` lead-in margin as `WS_EX_TRANSPARENT` hit-testing.
    pub(super) fn update_from_pill(
        &self,
        enabled: bool,
        pill_dip: D2D_RECT_F,
        dpi_scale: f32,
        win_h_px: i32,
    ) {
        let s = dpi_scale.max(0.5);
        let pad = (4.0 * s).ceil() as i32;
        let left = (pill_dip.left * s).floor() as i32 - pad;
        let top = (pill_dip.top * s).floor() as i32 - pad;
        let right = (pill_dip.right * s).ceil() as i32 + pad;
        let bottom = ((pill_dip.bottom * s).ceil() as i32).max(win_h_px) + pad;
        self.client_left.store(left, Ordering::Relaxed);
        self.client_top.store(top, Ordering::Relaxed);
        self.client_right.store(right, Ordering::Relaxed);
        self.client_bottom.store(bottom, Ordering::Relaxed);
        self.enabled.store(enabled, Ordering::Release);
    }

    /// Converts screen point `(sx, sy)` into `hwnd` client coordinates via `ScreenToClient`
    /// so hit-testing never diverges from mouse event coordinates across multi-monitor / mixed-DPI.
    pub(super) fn hit_test_screen_pt(&self, hwnd: HWND, sx: i32, sy: i32) -> bool {
        if !self.enabled.load(Ordering::Acquire) {
            return false;
        }
        let mut pt = POINT { x: sx, y: sy };
        if !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
            return false;
        }
        let left = self.client_left.load(Ordering::Relaxed);
        let top = self.client_top.load(Ordering::Relaxed);
        let right = self.client_right.load(Ordering::Relaxed);
        let bottom = self.client_bottom.load(Ordering::Relaxed);
        pt.x >= left && pt.x <= right && pt.y >= top && pt.y <= bottom
    }
}

/// Safely borrows the [`DockWindowHitState`] attached to `hwnd` via `GWLP_USERDATA`.
///
/// # Safety
/// Must only be called on the UI thread for a live `LycoShellBottomDockWindow` whose
/// `GWLP_USERDATA` is zeroed in `DockHwndGuard::drop` before `DestroyWindow`.
pub(super) unsafe fn hit_state_for_hwnd<'a>(hwnd: HWND) -> Option<&'a DockWindowHitState> {
    if hwnd.is_invalid() {
        return None;
    }
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if raw == 0 {
        None
    } else {
        Some(unsafe { &*(raw as *const DockWindowHitState) })
    }
}

pub(super) fn ensure_mouse_leave_tracked(hwnd: HWND) {
    let should_track = unsafe { hit_state_for_hwnd(hwnd) }
        .map(|st| !st.tracking_leave.swap(true, Ordering::Relaxed))
        .unwrap_or(false);
    if should_track {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        if unsafe { TrackMouseEvent(&mut tme) }.is_err() {
            if let Some(st) = unsafe { hit_state_for_hwnd(hwnd) } {
                st.tracking_leave.store(false, Ordering::Relaxed);
            }
        }
    }
}

/// Checks whether `hwnd`'s actual screen rectangle matches `(win_x, win_y, win_w, win_h)`.
pub(super) fn hwnd_matches_bounds(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) -> bool {
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
        return false;
    }
    rc.left == x && rc.top == y && (rc.right - rc.left) == w && (rc.bottom - rc.top) == h
}

/// Interactive Bottom Dock instance hosted on a secondary monitor.
pub(super) struct SecondaryDock {
    pub(super) mon: DockMonitorInfo,
    pub(super) renderer: DockRenderer,
    pub(super) layout: DockLayout,
    pub(super) visibility_spring: Spring,
    pub(super) should_show: bool,
    pub(super) fullscreen_active: bool,
    pub(super) hotzone_dwell_since: Option<Instant>,
    pub(super) hover_leave_since: Option<Instant>,
    pub(super) is_window_shown: bool,
    pub(super) is_click_through: bool,
    pub(super) hit_state: Box<DockWindowHitState>,
    /// Per-monitor bottom-edge AppBar guard (declared before `hwnd_guard` so `ABM_REMOVE` runs
    /// before `DestroyWindow`).
    pub(super) appbar_guard: AppBarGuard,
    hwnd_guard: DockHwndGuard,
}

impl SecondaryDock {
    pub(super) fn create(
        mon: DockMonitorInfo,
        gpu: Rc<SharedGpuContext>,
        dock_enabled: bool,
    ) -> Result<Self, String> {
        let win_w = mon.win_width_px();
        let win_h = mon.win_height_px();
        let (win_x, win_y) = mon.win_origin();

        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW(SecondaryDock) failed: {err}"))?;
        let hinstance = HINSTANCE::from(hmodule);

        let style = WS_POPUP | WS_VISIBLE;
        let ex_style = WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT;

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
        .map_err(|err| format!("CreateWindowExW(SecondaryDock) failed: {err}"))?;

        let renderer = match DockRenderer::new(
            hwnd,
            win_w as u32,
            win_h as u32,
            mon.dpi_scale,
            gpu,
        ) {
            Ok(r) => r,
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(err);
            }
        };

        let hit_state = DockWindowHitState::new_boxed();
        hit_state.attach_to_hwnd(hwnd);

        let initial_vis = if dock_enabled { 1.0 } else { 0.0 };
        Ok(Self {
            mon,
            renderer,
            layout: DockLayout::default(),
            visibility_spring: Spring::new(visibility_spring_config(), initial_vis),
            should_show: dock_enabled,
            fullscreen_active: false,
            hotzone_dwell_since: None,
            hover_leave_since: None,
            is_window_shown: true,
            is_click_through: true,
            hit_state,
            appbar_guard: AppBarGuard::new(),
            hwnd_guard: DockHwndGuard(hwnd),
        })
    }

    /// Synchronizes this secondary monitor's bottom-edge AppBar reservation using **this**
    /// monitor's `rect` and `dpi_scale` (never the primary monitor's DPI).
    pub(super) fn sync_appbar(
        &mut self,
        dock_enabled: bool,
        mode: VisibilityMode,
        size: DockSize,
        callback_msg: u32,
    ) {
        if dock_enabled && mode == VisibilityMode::AlwaysVisible {
            let h_px = self.mon.appbar_height_px(size);
            let _ = self
                .appbar_guard
                .register(self.hwnd(), callback_msg, self.mon.rect, h_px);
        } else {
            self.appbar_guard.unregister();
        }
    }

    #[inline]
    pub(super) const fn hwnd(&self) -> HWND {
        self.hwnd_guard.0
    }

    pub(super) fn pill_screen_rect(&self, size: DockSize) -> RECT {
        let appbar_h = self.mon.appbar_height_px(size);
        let pill = self.layout.pill_rect;
        let s = self.mon.dpi_scale.max(0.5);
        if pill.right > pill.left {
            RECT {
                left: self.mon.rect.left + (pill.left * s).floor() as i32,
                top: self.mon.rect.bottom - appbar_h,
                right: self.mon.rect.left + (pill.right * s).ceil() as i32,
                bottom: self.mon.rect.bottom,
            }
        } else {
            RECT {
                left: self.mon.rect.left,
                top: self.mon.rect.bottom - appbar_h,
                right: self.mon.rect.right,
                bottom: self.mon.rect.bottom,
            }
        }
    }

    /// Ensures the secondary dock HWND bounds and D2D DPI/swapchain strictly match `next_mon`.
    pub(super) fn sync_monitor_geometry(&mut self, next_mon: DockMonitorInfo) -> bool {
        let win_w = next_mon.win_width_px();
        let win_h = next_mon.win_height_px();
        let (win_x, win_y) = next_mon.win_origin();
        let mon_changed = self.mon != next_mon
            || !hwnd_matches_bounds(self.hwnd(), win_x, win_y, win_w, win_h);
        if !mon_changed {
            return false;
        }
        self.mon = next_mon;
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
            .resize(win_w as u32, win_h as u32, next_mon.dpi_scale);
        true
    }

    pub(super) fn set_click_through(&mut self, click_through: bool) {
        let hwnd = self.hwnd();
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
    }

    pub(super) fn sync_click_through_with_cursor(
        &mut self,
        context_menu_on_this_hwnd: bool,
        overview_active: bool,
    ) {
        if context_menu_on_this_hwnd {
            self.set_click_through(false);
            return;
        }
        let dock_visible = !overview_active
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

        let (cx, cy) = self.mon.client_px_to_dip(client_pt.x, client_pt.y);
        let pill = self.layout.pill_rect;
        let bottom_limit = (DOCK_WINDOW_HEIGHT_PX as f32).max(pill.bottom);
        // +4 DIP lead-in margin ensures `WS_EX_TRANSPARENT` clears immediately as the pointer
        // enters any edge (including the right-hand chevron / tray / notification bell).
        let inside_pill = pill.right > pill.left
            && cx >= pill.left - 4.0
            && cx <= pill.right + 4.0
            && cy >= pill.top - 4.0
            && cy <= bottom_limit + 4.0;
        self.set_click_through(!inside_pill);
    }

    pub(super) fn show_window_no_activate(&mut self) {
        let hwnd = self.hwnd();
        let was_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        if !self.is_window_shown || !was_visible {
            self.is_window_shown = true;
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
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
        self.sync_click_through_with_cursor(false, false);
        tracing::debug!(target_hwnd = ?hwnd, class = DOCK_CLASS_NAME_STR, "SecondaryDock show");
    }

    pub(super) fn hide_window_completely(&mut self) {
        self.hit_state.disable();
        self.set_click_through(true);
        let hwnd = self.hwnd();
        let was_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        if self.is_window_shown || was_visible {
            self.is_window_shown = false;
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    /// Evaluates per-monitor visibility (`AlwaysVisible`, `AutoHideOnMaximize`, `AutoHide`)
    /// synchronously with the global visibility policy.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update_visibility(
        &mut self,
        dock_enabled: bool,
        overview_active: bool,
        start_menu_open: bool,
        mode: VisibilityMode,
        context_menu_on_this_hwnd: bool,
        overlay_hwnd: HWND,
        size: DockSize,
        snap_immediately: bool,
    ) {
        if !dock_enabled || overview_active {
            self.hotzone_dwell_since = None;
            self.hover_leave_since = None;
            self.should_show = false;
            self.apply_spring_target(false, snap_immediately);
            return;
        }

        let (is_fs, _) = evaluate_foreground_obstruction(self.mon.rect, self.mon.dpi_scale);
        self.fullscreen_active = is_fs;

        let mut cursor_pt = POINT::default();
        let cursor = unsafe { GetCursorPos(&mut cursor_pt) }.ok().map(|()| cursor_pt);
        let hotzone_px = (SEC_HOTZONE_TRIGGER_DIP * self.mon.dpi_scale)
            .round()
            .max(3.0) as i32;
        let appbar_h = self.mon.appbar_height_px(size);

        let in_hotzone = cursor
            .is_some_and(|pt| is_cursor_in_bottom_hotzone(pt, self.mon.rect, hotzone_px, None));
        let in_dock_area = cursor
            .is_some_and(|pt| is_cursor_in_bottom_hotzone(pt, self.mon.rect, appbar_h, None));
        let now = Instant::now();

        let next_show = if start_menu_open {
            self.hotzone_dwell_since = None;
            self.hover_leave_since = None;
            true
        } else if is_fs {
            self.hotzone_dwell_since = None;
            self.hover_leave_since = None;
            false
        } else if context_menu_on_this_hwnd {
            self.hover_leave_since = None;
            true
        } else {
            match mode {
                VisibilityMode::AlwaysVisible => {
                    self.hotzone_dwell_since = None;
                    self.hover_leave_since = None;
                    true
                }
                VisibilityMode::AutoHideOnMaximize => {
                    let pill_rc = self.pill_screen_rect(size);
                    let is_max = any_window_overlapping_dock(
                        overlay_hwnd,
                        self.hwnd(),
                        pill_rc,
                        self.mon.rect,
                    );
                    if !is_max {
                        self.hotzone_dwell_since = None;
                        self.hover_leave_since = None;
                        true
                    } else if snap_immediately {
                        self.hotzone_dwell_since = None;
                        self.hover_leave_since = None;
                        in_dock_area
                    } else if in_dock_area {
                        self.hover_leave_since = None;
                        if self.should_show {
                            self.hotzone_dwell_since = None;
                            true
                        } else if in_hotzone {
                            let since = *self.hotzone_dwell_since.get_or_insert(now);
                            if now.duration_since(since) >= SEC_HOVER_DWELL {
                                self.hotzone_dwell_since = None;
                                true
                            } else {
                                false
                            }
                        } else {
                            self.hotzone_dwell_since = None;
                            false
                        }
                    } else {
                        self.hotzone_dwell_since = None;
                        if self.should_show {
                            let since = *self.hover_leave_since.get_or_insert(now);
                            if now.duration_since(since) >= SEC_HOVER_LEAVE {
                                self.hover_leave_since = None;
                                false
                            } else {
                                true
                            }
                        } else {
                            self.hover_leave_since = None;
                            false
                        }
                    }
                }
                VisibilityMode::AutoHide => {
                    if snap_immediately {
                        self.hotzone_dwell_since = None;
                        self.hover_leave_since = None;
                        in_hotzone
                    } else if self.should_show {
                        self.hotzone_dwell_since = None;
                        if in_dock_area {
                            self.hover_leave_since = None;
                            true
                        } else {
                            let since = *self.hover_leave_since.get_or_insert(now);
                            if now.duration_since(since) >= SEC_HOVER_LEAVE {
                                self.hover_leave_since = None;
                                false
                            } else {
                                true
                            }
                        }
                    } else {
                        self.hover_leave_since = None;
                        if in_hotzone {
                            let since = *self.hotzone_dwell_since.get_or_insert(now);
                            if now.duration_since(since) >= SEC_HOVER_DWELL {
                                self.hotzone_dwell_since = None;
                                true
                            } else {
                                false
                            }
                        } else {
                            self.hotzone_dwell_since = None;
                            false
                        }
                    }
                }
            }
        };

        self.should_show = next_show;
        self.apply_spring_target(next_show, snap_immediately);
    }

    fn apply_spring_target(&mut self, should_show: bool, snap_immediately: bool) {
        let target = if should_show { 1.0 } else { 0.0 };
        if snap_immediately {
            self.visibility_spring.set_target(target);
            self.visibility_spring.snap_to_target();
            if should_show {
                self.show_window_no_activate();
            } else {
                self.hide_window_completely();
            }
            return;
        }

        if (self.visibility_spring.target() - target).abs() > 0.001 {
            self.visibility_spring.set_target(target);
            if should_show {
                self.show_window_no_activate();
            } else {
                self.set_click_through(true);
            }
        } else if should_show && !self.is_window_shown {
            self.show_window_no_activate();
        } else if !should_show && self.visibility_spring.position() <= 0.001 {
            self.hide_window_completely();
        }
    }

    pub(super) fn step_spring(&mut self, dt: f32) {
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
    }
}
