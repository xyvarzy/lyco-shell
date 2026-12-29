//! Multi-monitor support for `lyco-notch`.
//!
//! * Monitor enumeration is always **primary-first** (`MONITORINFOF_PRIMARY`), never the raw
//!   `EnumDisplayMonitors` order, so `monitor_index = 0` is reliably the primary display.
//! * `WM_DISPLAYCHANGE` re-validates the target monitor and falls back to the primary monitor
//!   when the previous target disappeared (or when the primary display itself moved).
//! * `monitor_mode = "primary_follow_hover"`: a single notch lives on the primary monitor and
//!   follows the cursor when it dwells on the top edge of another monitor (~250 ms debounce),
//!   unless the user is typing in Notepad / Translate / Ask Gemini / Spotlight.
//! * `monitor_mode = "all_monitors"`: a lightweight, render-only *mirror* window is created on
//!   every other monitor so all displays show the exact same notch state in lock-step. Hovering a
//!   mirror hands the interactive notch over to that monitor.

use std::time::Duration;

use windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONULL;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GA_ROOT, GetSystemMetrics, SM_CMONITORS, WindowFromPoint,
};

use super::*;
use crate::notch::config::NotchMonitorMode;
use crate::notch::fullscreen::is_monitor_fullscreen;

pub(super) const MONITOR_FOLLOW_TIMER_ID: usize = 15;
pub(super) const DISPLAY_SETTLE_TIMER_ID: usize = 16;
const FOLLOW_TICK_MS: u32 = 60;
const DISPLAY_SETTLE_MS: u32 = 700;
/// Debounce before the notch hops to another monitor after the cursor dwells on its top edge.
const FOLLOW_DWELL: Duration = Duration::from_millis(250);
/// How often (in follow ticks) mirror visibility / z-order housekeeping runs (~300 ms).
const MIRROR_UPKEEP_EVERY_TICKS: u32 = 5;

const MIRROR_WINDOW_CLASS: PCWSTR = w!("LycoNotchMirrorWindow");
const MIRROR_WINDOW_TITLE: PCWSTR = w!("LycoNotchMirror");
static MIRROR_CLASS_REGISTRATION: OnceLock<Result<(), String>> = OnceLock::new();

// ---------------------------------------------------------------------------------------------
// Monitor enumeration
// ---------------------------------------------------------------------------------------------

/// Builds a [`MonitorGeometry`] for `hmon` from `rcMonitor` / `rcWork` and its per-monitor DPI.
pub(super) fn monitor_geometry(hmon: HMONITOR) -> Option<MonitorGeometry> {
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

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let dpi_scale =
        if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
            && dpi_x > 0
        {
            (dpi_x as f32 / 96.0).clamp(0.5, 4.0)
        } else {
            1.0
        };

    Some(MonitorGeometry {
        hmonitor: hmon,
        rect: info.rcMonitor,
        work_rect: info.rcWork,
        dpi_scale,
        primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
    })
}

/// Enumerates every active monitor (`EnumDisplayMonitors` + `GetMonitorInfoW`), ordered
/// **primary first**, then left-to-right / top-to-bottom.
pub(super) fn enumerate_monitor_geometries() -> Vec<MonitorGeometry> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    let lparam = LPARAM((&mut handles as *mut Vec<HMONITOR>) as isize);
    // SAFETY: `handles` outlives the synchronous enumeration.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(enum_monitors_proc), lparam) };

    let mut geoms: Vec<MonitorGeometry> = handles
        .into_iter()
        .filter_map(monitor_geometry)
        .collect();
    geoms.sort_by_key(|g| (!g.primary, g.rect.left, g.rect.top));
    geoms
}

fn fallback_primary_geometry() -> MonitorGeometry {
    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_geometry(hmon).unwrap_or(MonitorGeometry {
        hmonitor: hmon,
        rect: RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        },
        work_rect: RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        },
        dpi_scale: 1.0,
        primary: true,
    })
}

/// Picks the "home" monitor from a primary-first list: `index` when valid, otherwise primary.
pub(super) fn home_from_list(geoms: &[MonitorGeometry], index: usize) -> MonitorGeometry {
    geoms
        .get(index)
        .or_else(|| geoms.first())
        .copied()
        .unwrap_or_else(fallback_primary_geometry)
}

/// Resolves the configured home monitor (`monitor_index`, `0` = primary).
pub(super) fn resolve_home_monitor(index: usize) -> MonitorGeometry {
    home_from_list(&enumerate_monitor_geometries(), index)
}

/// Highest raw per-monitor DPI scale among all attached monitors. The fixed-size notch canvas
/// is sized for this value so the notch can hop to any monitor without clipping or recreation.
pub(super) fn max_raw_dpi_scale() -> f32 {
    enumerate_monitor_geometries()
        .iter()
        .map(|g| g.dpi_scale)
        .fold(1.0_f32, f32::max)
}

/// Returns the primary monitor handle (or a null handle when unknown).
pub(super) fn primary_monitor_handle() -> HMONITOR {
    enumerate_monitor_geometries()
        .first()
        .map(|g| g.hmonitor)
        .unwrap_or_default()
}

/// Decides the target monitor when `[notch]` is reloaded: the configured home monitor when
/// `monitor_index` / `monitor_mode` changed, otherwise the current monitor if it still exists
/// (so a hover-followed notch is not yanked back to primary on every unrelated settings save).
pub(super) fn resolve_monitor_for_reload(
    current: HMONITOR,
    prev: &NotchConfig,
    next: &NotchConfig,
) -> MonitorGeometry {
    let geoms = enumerate_monitor_geometries();
    let home = home_from_list(&geoms, next.monitor_index);
    if prev.monitor_index != next.monitor_index || prev.monitor_mode != next.monitor_mode {
        return home;
    }
    geoms
        .iter()
        .find(|g| g.hmonitor == current)
        .copied()
        .unwrap_or(home)
}

/// Window origin that centres a canvas of `canvas_w_px` on `rect` (may start left of the
/// monitor when the shared canvas is wider than the display; the window region clips it).
pub(super) fn centered_origin(rect: RECT, canvas_w_px: i32) -> (i32, i32) {
    let mon_w = rect.right - rect.left;
    (rect.left + (mon_w - canvas_w_px) / 2, rect.top)
}

// ---------------------------------------------------------------------------------------------
// Mirror windows (`all_monitors`)
// ---------------------------------------------------------------------------------------------

/// Render-only replica of the primary notch on another monitor.
pub(super) struct MirrorWindow {
    renderer: NotchRenderer,
    hwnd: HWND,
    monitor: HMONITOR,
    mon_rect: RECT,
    raw_dpi: f32,
    scale: f32,
    width_px: u32,
    height_px: u32,
    last_rgn_rect: Option<(i32, i32, i32, i32)>,
    shown: bool,
    render_failed: bool,
}

impl MirrorWindow {
    fn render(&mut self, state: &NotchState, cfg: &NotchConfig) {
        if self.render_failed {
            return;
        }
        if state.is_home_visible() {
            // Mirrors always use the lightweight static Lycoduck icon (no 24 fps sprite sheet).
            self.renderer
                .ensure_lycoduck_asset(state.active_lycoduck_mode(), false);
        }
        if let Err(err) = self.renderer.render(state, cfg, self.scale) {
            tracing::warn!(error = %err, monitor = ?self.monitor, "Notch mirror render failed; disabling this mirror");
            self.render_failed = true;
        }
    }

    fn set_shown(&mut self, show: bool) {
        if self.shown == show {
            return;
        }
        self.shown = show;
        if show {
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            ensure_notch_topmost(self.hwnd);
        } else {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }
}

impl Drop for MirrorWindow {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

unsafe extern "system" fn mirror_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(hwnd), None) };
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn ensure_mirror_class_registered() -> Result<(), String> {
    MIRROR_CLASS_REGISTRATION
        .get_or_init(|| {
            let hmodule = unsafe { GetModuleHandleW(None) }
                .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
            let hcursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(mirror_wnd_proc),
                hInstance: HINSTANCE(hmodule.0),
                hCursor: hcursor,
                lpszClassName: MIRROR_WINDOW_CLASS,
                ..Default::default()
            };
            if unsafe { RegisterClassExW(&wc) } == 0 {
                return Err("RegisterClassExW(LycoNotchMirrorWindow) returned 0".to_owned());
            }
            Ok(())
        })
        .clone()
}

fn mirror_canvas_px(cfg: &NotchConfig, geom: &MonitorGeometry) -> (i32, i32) {
    let (lw, lh) = canvas_logical_size(cfg);
    (
        ((lw * geom.dpi_scale).ceil() as i32).max(64),
        ((lh * geom.dpi_scale).ceil() as i32).max(32),
    )
}

fn create_mirror(
    gpu: &Rc<SharedGpuContext>,
    cfg: &NotchConfig,
    geom: &MonitorGeometry,
) -> Result<MirrorWindow, String> {
    ensure_mirror_class_registered()?;
    let (w, h) = mirror_canvas_px(cfg, geom);
    let (x, y) = centered_origin(geom.rect, w);

    let hmodule = unsafe { GetModuleHandleW(None) }
        .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
    let ex_style =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
    // SAFETY: Creates a passive popup window for DirectComposition on the UI thread.
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            MIRROR_WINDOW_CLASS,
            MIRROR_WINDOW_TITLE,
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(HINSTANCE(hmodule.0)),
            None::<*const c_void>,
        )
    }
    .map_err(|err| format!("CreateWindowExW (LycoNotchMirror) failed: {err}"))?;

    let renderer = match NotchRenderer::new(Rc::clone(gpu), hwnd, w as u32, h as u32) {
        Ok(r) => r,
        Err(err) => {
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(err);
        }
    };

    Ok(MirrorWindow {
        renderer,
        hwnd,
        monitor: geom.hmonitor,
        mon_rect: geom.rect,
        raw_dpi: geom.dpi_scale,
        scale: ui_scale(geom.dpi_scale),
        width_px: w as u32,
        height_px: h as u32,
        last_rgn_rect: None,
        shown: false,
        render_failed: false,
    })
}

fn rects_equal(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

/// Reconciles mirror windows with the current policy: one mirror on every monitor except the
/// interactive notch's monitor in `all_monitors` mode, none otherwise. Idempotent and cheap
/// when nothing changed; never touches the primary notch window.
pub(super) fn sync_mirrors(hwnd: HWND, inner: &mut NotchWindowInner) {
    let _ = hwnd;
    let wanted = inner.config.enabled
        && !inner.state.faulted
        && inner.config.monitor_mode == NotchMonitorMode::AllMonitors;
    if !wanted {
        if !inner.mirrors.is_empty() {
            inner.mirrors.clear();
        }
        return;
    }

    let desired: Vec<MonitorGeometry> = enumerate_monitor_geometries()
        .into_iter()
        .filter(|g| g.hmonitor != inner.target_monitor)
        .collect();

    // Drop mirrors whose monitor vanished or whose geometry / DPI / canvas size changed.
    let cfg = inner.config.clone();
    inner.mirrors.retain(|m| {
        desired.iter().any(|g| {
            let (w, h) = mirror_canvas_px(&cfg, g);
            g.hmonitor == m.monitor
                && rects_equal(g.rect, m.mon_rect)
                && (g.dpi_scale - m.raw_dpi).abs() < 0.001
                && w as u32 == m.width_px
                && h as u32 == m.height_px
        })
    });

    for geom in &desired {
        if inner.mirrors.iter().any(|m| m.monitor == geom.hmonitor) {
            continue;
        }
        match create_mirror(&inner.gpu, &inner.config, geom) {
            Ok(mirror) => inner.mirrors.push(mirror),
            Err(err) => {
                tracing::warn!(error = %err, monitor = ?geom.hmonitor, "Failed to create notch mirror window");
            }
        }
    }

    sync_mirror_regions(inner);
    render_mirrors(inner);
    upkeep_mirrors(inner);
}

/// Re-renders every mirror from the primary notch state (called after each primary frame).
pub(super) fn render_mirrors(inner: &mut NotchWindowInner) {
    if inner.mirrors.is_empty() {
        return;
    }
    for mirror in inner.mirrors.iter_mut() {
        mirror.render(&inner.state, &inner.config);
    }
}

/// Mirrors the primary notch's hit region onto each mirror window (clips to the pill).
pub(super) fn sync_mirror_regions(inner: &mut NotchWindowInner) {
    if inner.mirrors.is_empty() {
        return;
    }
    for mirror in inner.mirrors.iter_mut() {
        sync_window_region(
            mirror.hwnd,
            &inner.state,
            inner.config.enabled,
            mirror.scale,
            mirror.width_px,
            mirror.height_px,
            &mut mirror.last_rgn_rect,
        );
    }
}

/// Shows / hides mirrors per monitor (a true fullscreen app on that monitor hides its mirror
/// when `auto_hide_fullscreen` is on) and re-asserts topmost z-order.
fn upkeep_mirrors(inner: &mut NotchWindowInner) {
    let hide_on_fullscreen = inner.config.auto_hide_fullscreen;
    let overview = inner.state.overview_active;
    for mirror in inner.mirrors.iter_mut() {
        let fullscreen = hide_on_fullscreen && is_monitor_fullscreen(mirror.monitor);
        let show = !fullscreen && !overview && !mirror.render_failed;
        mirror.set_shown(show);
        if mirror.shown {
            ensure_notch_topmost(mirror.hwnd);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Re-targeting (follow hover / display changes)
// ---------------------------------------------------------------------------------------------

/// `true` while the user is typing / interacting in a way that must not be interrupted by the
/// notch hopping to another monitor.
fn is_notch_busy_for_follow(inner: &NotchWindowInner) -> bool {
    inner.state.overview_active
        || matches!(
            inner.state.mode,
            NotchMode::Spotlight | NotchMode::AskGemini
        )
        || inner.state.translate.editing
        || inner.state.notepad_editing
        || inner.state.is_adding_task
        || inner.state.drag_hover_active
        || inner.focus_manager.is_active()
}

/// Applies `geom` as the active monitor: DPI / logical size, window origin, hit region.
fn apply_monitor_geometry(hwnd: HWND, inner: &mut NotchWindowInner, geom: &MonitorGeometry) {
    let (cur_w, cur_h) = inner.renderer.canvas_size_px();
    let (lw, lh) = canvas_logical_size(&inner.config);
    // Never let the effective scale outgrow the fixed swapchain (e.g. a hot-plugged denser monitor).
    let max_raw = (cur_w as f32 / lw.max(1.0)).min(cur_h as f32 / lh.max(1.0));
    let raw = geom.dpi_scale.min(max_raw.max(0.5));

    inner.raw_dpi_scale = raw;
    inner.dpi_scale = ui_scale(raw);
    inner.target_monitor = geom.hmonitor;

    let fitted = MonitorGeometry {
        dpi_scale: raw,
        ..*geom
    };
    let (mon_logical_w, mon_logical_h) = work_area_logical_size(&fitted);
    inner.state.monitor_logical_width = mon_logical_w;
    inner.state.monitor_logical_height = mon_logical_h;

    let (x, y) = centered_origin(geom.rect, cur_w as i32);
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
    inner.last_rgn_rect = None;
}

/// Moves the interactive notch to `geom`.
///
/// When `close_first` is set the notch on the previous monitor is closed (collapsed and snapped
/// to nothing) and then springs open again on the new monitor. Otherwise only the geometry is
/// refreshed in place (used for display / DPI changes of the *same* monitor) and the current
/// mode, including an in-progress typing session, is preserved.
pub(super) fn retarget_to_monitor(
    hwnd: HWND,
    inner: &mut NotchWindowInner,
    geom: MonitorGeometry,
    close_first: bool,
) {
    if inner.state.faulted || !inner.config.enabled {
        return;
    }

    if close_first {
        if inner.focus_manager.is_active() {
            inner.focus_manager.exit_active_mode(false);
        }
        stop_auto_collapse_timer(hwnd, inner);
        stop_peek_reveal_timer(hwnd, inner);
        inner
            .state
            .set_hidden_with_behavior(HiddenBehavior::CompletelyHidden, &inner.config);
        for spring in [
            &mut inner.state.width,
            &mut inner.state.height,
            &mut inner.state.corner_radius,
            &mut inner.state.opacity,
        ] {
            spring.value = 0.0;
            spring.velocity = 0.0;
        }
    }

    apply_monitor_geometry(hwnd, inner, &geom);

    if close_first {
        let occlusion = detect_window_occlusion(
            inner.target_monitor,
            inner.config.compact_width,
            inner.config.compact_height,
            inner.dpi_scale,
            false,
        );
        inner.current_occlusion = occlusion;
        let hidden_behavior = inner
            .state
            .effective_hidden_behavior(occlusion, &inner.config);
        inner.state.is_maximized_topbar = inner
            .state
            .should_force_non_floating_on_maximized(occlusion, hidden_behavior);
        if let Some(behavior) = hidden_behavior {
            inner
                .state
                .set_hidden_with_behavior(behavior, &inner.config);
        } else {
            let next = inner.state.resting_mode();
            inner.state.set_mode(next, &inner.config);
        }
        inner.state.sync_compact_width(&inner.config);
    }

    sync_inner_window_region(hwnd, inner);
    sync_anim_timer(hwnd, inner);
    sync_lyrics_timer(hwnd, inner);
    let faulted = render_now_or_fault(hwnd, inner);
    if faulted || should_hide_hwnd_after_settle(inner) {
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    } else {
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        ensure_notch_topmost(hwnd);
    }

    sync_mirrors(hwnd, inner);
}

/// Starts / stops the follow-hover poll timer. Idle (no timer) on single-monitor setups.
pub(super) fn sync_follow_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    let multi = unsafe { GetSystemMetrics(SM_CMONITORS) } >= 2;
    let want = inner.config.enabled && !inner.state.faulted && multi;
    if want == inner.follow_timer_active {
        return;
    }
    inner.follow_timer_active = want;
    if want {
        let _ = unsafe { SetTimer(Some(hwnd), MONITOR_FOLLOW_TIMER_ID, FOLLOW_TICK_MS, None) };
    } else {
        let _ = unsafe { KillTimer(Some(hwnd), MONITOR_FOLLOW_TIMER_ID) };
        inner.follow_dwell = None;
    }
}

/// Kills multi-monitor timers and drops mirror windows (window teardown / disable).
pub(super) fn shutdown(hwnd: HWND, inner: &mut NotchWindowInner) {
    let _ = unsafe { KillTimer(Some(hwnd), MONITOR_FOLLOW_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), DISPLAY_SETTLE_TIMER_ID) };
    inner.follow_timer_active = false;
    inner.follow_dwell = None;
    inner.mirrors.clear();
}

/// `WM_TIMER` handler for [`MONITOR_FOLLOW_TIMER_ID`].
pub(super) fn handle_follow_tick(hwnd: HWND) {
    let mut trigger_drag_expand = false;
    let _ = with_window_inner(hwnd, |rc| {
        let Ok(mut guard) = rc.try_borrow_mut() else {
            return;
        };
        trigger_drag_expand = follow_tick(hwnd, &mut guard);
    });
    if trigger_drag_expand {
        super::begin_wm_dropfiles_drag_hover(hwnd);
    }
}

fn follow_tick(hwnd: HWND, inner: &mut NotchWindowInner) -> bool {
    if inner.state.faulted || !inner.config.enabled {
        inner.follow_dwell = None;
        return false;
    }
    if unsafe { GetSystemMetrics(SM_CMONITORS) } < 2 {
        inner.follow_dwell = None;
        return false;
    }

    inner.follow_tick_count = inner.follow_tick_count.wrapping_add(1);
    if !inner.mirrors.is_empty() && inner.follow_tick_count % MIRROR_UPKEEP_EVERY_TICKS == 0 {
        upkeep_mirrors(inner);
    }

    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        inner.follow_dwell = None;
        return false;
    }
    let file_drag = super::is_shell_file_drag_in_progress();
    // Never hop while a mouse button is held for window drags or text selections; allow
    // immediate handoff during an active Shell file drag so dropping works on any monitor.
    if !file_drag
        && (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0
            || unsafe { GetAsyncKeyState(VK_RBUTTON.0 as i32) } < 0)
    {
        inner.follow_dwell = None;
        return false;
    }

    let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONULL) };
    if hmon.is_invalid() {
        inner.follow_dwell = None;
        return false;
    }
    if hmon == inner.target_monitor {
        inner.follow_dwell = None;
        if file_drag && !inner.drop_target_registered && !inner.state.drag_hover_active {
            if let Some(geom) = monitor_geometry(hmon) {
                let scale = ui_scale(geom.dpi_scale);
                let top_band = (inner.config.compact_height.max(36.0) * scale + 16.0).ceil() as i32;
                let center_x = geom.rect.left + (geom.rect.right - geom.rect.left) / 2;
                let half_band = ((inner.config.compact_width * 0.5 + 48.0) * scale).ceil() as i32;
                if pt.y < geom.rect.top + top_band && (pt.x - center_x).abs() <= half_band {
                    return true;
                }
            }
        }
        return false;
    }
    let Some(geom) = monitor_geometry(hmon) else {
        inner.follow_dwell = None;
        return false;
    };

    // Trigger 1: cursor rests on the top edge of another monitor (central band where the notch
    // would appear). Trigger 2 (`all_monitors`): cursor hovers a visible mirror pill.
    let scale = ui_scale(geom.dpi_scale);
    let edge_px = if file_drag {
        (inner.config.compact_height.max(36.0) * scale + 16.0).ceil() as i32
    } else {
        (4.0 * geom.dpi_scale).ceil().max(3.0) as i32
    };
    let center_x = geom.rect.left + (geom.rect.right - geom.rect.left) / 2;
    let half_band = ((inner.config.compact_width * 0.5 + 160.0) * scale).ceil() as i32;
    let on_top_edge = pt.y < geom.rect.top + edge_px && (pt.x - center_x).abs() <= half_band;

    let over_mirror = if inner.mirrors.is_empty() {
        false
    } else {
        let under = unsafe { WindowFromPoint(pt) };
        let root = if under.is_invalid() {
            under
        } else {
            let r = unsafe { GetAncestor(under, GA_ROOT) };
            if r.is_invalid() { under } else { r }
        };
        inner
            .mirrors
            .iter()
            .any(|m| m.monitor == hmon && (m.hwnd == under || m.hwnd == root))
    };

    if !(on_top_edge || over_mirror) || (!file_drag && is_notch_busy_for_follow(inner)) {
        inner.follow_dwell = None;
        return false;
    }

    // During an active Shell file drag, immediately move the interactive notch to the cursor's
    // monitor (no 250 ms dwell) so `IDropTarget` / `WM_DROPFILES` expands into Clipboard right away.
    if file_drag {
        inner.follow_dwell = None;
        tracing::debug!(monitor = ?hmon, "Notch handing interactive focus to monitor during file drag");
        retarget_to_monitor(hwnd, inner, geom, false);
        return !inner.drop_target_registered && !inner.state.drag_hover_active;
    }

    // In `all_monitors` mode every monitor already shows a live synchronized notch, so hovering
    // a mirror hands interactive ownership to that monitor seamlessly without collapsing first.
    if inner.config.monitor_mode == NotchMonitorMode::AllMonitors {
        inner.follow_dwell = None;
        tracing::debug!(monitor = ?hmon, "Notch handing interactive focus to hovered mirror monitor");
        retarget_to_monitor(hwnd, inner, geom, false);
        return false;
    }

    let now = Instant::now();
    match inner.follow_dwell {
        Some((mon, since)) if mon == hmon => {
            if now.duration_since(since) >= FOLLOW_DWELL {
                inner.follow_dwell = None;
                tracing::debug!(monitor = ?hmon, "Notch following cursor to another monitor");
                retarget_to_monitor(hwnd, inner, geom, true);
            }
        }
        _ => inner.follow_dwell = Some((hmon, now)),
    }
    false
}

// ---------------------------------------------------------------------------------------------
// Display changes
// ---------------------------------------------------------------------------------------------

/// `WM_DISPLAYCHANGE`: re-validates the target monitor immediately and once more after the
/// display topology settles (work areas / DPI often update a moment later).
pub(super) fn handle_display_change(hwnd: HWND) {
    refresh_after_display_change(hwnd);
    let _ = unsafe { SetTimer(Some(hwnd), DISPLAY_SETTLE_TIMER_ID, DISPLAY_SETTLE_MS, None) };
}

/// One-shot settle pass (`DISPLAY_SETTLE_TIMER_ID`).
pub(super) fn handle_display_settle(hwnd: HWND) {
    let _ = unsafe { KillTimer(Some(hwnd), DISPLAY_SETTLE_TIMER_ID) };
    refresh_after_display_change(hwnd);
}

fn refresh_after_display_change(hwnd: HWND) {
    let _ = with_window_inner(hwnd, |rc| {
        let Ok(mut guard) = rc.try_borrow_mut() else {
            return;
        };
        let inner = &mut *guard;
        if inner.state.faulted {
            return;
        }

        let geoms = enumerate_monitor_geometries();
        if geoms.is_empty() {
            return;
        }
        let primary = geoms[0];
        let primary_changed = inner.known_primary != primary.hmonitor;
        inner.known_primary = primary.hmonitor;

        let home = home_from_list(&geoms, inner.config.monitor_index);
        let current = geoms
            .iter()
            .find(|g| g.hmonitor == inner.target_monitor)
            .copied();
        let follow_primary = inner.config.monitor_mode == NotchMonitorMode::PrimaryFollowHover
            && inner.config.monitor_index == 0;

        let target = match current {
            // Primary display moved while the notch is meant to live on it: follow it.
            Some(_) if primary_changed && follow_primary => home,
            Some(g) => g,
            // Previous monitor is gone: always fall back to a valid monitor (home / primary).
            None => home,
        };
        let close_first = target.hmonitor != inner.target_monitor;
        inner.follow_dwell = None;
        retarget_to_monitor(hwnd, inner, target, close_first);
        sync_follow_timer(hwnd, inner);
    });
}
