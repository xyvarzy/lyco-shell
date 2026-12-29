use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static RESTART_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Signals that `lyco-shell` should spawn a fresh instance after graceful shutdown completes.
pub fn request_restart() {
    RESTART_REQUESTED.store(true, Ordering::Release);
}

/// Consumes and returns whether a full process restart was requested during this session.
pub fn take_restart_requested() -> bool {
    RESTART_REQUESTED.swap(false, Ordering::AcqRel)
}
use std::sync::{Mutex, Once, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetForegroundWindow, GetShellWindow,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, IsZoomed, KillTimer, SW_MINIMIZE, SW_SHOWMAXIMIZED,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetTimer,
    SetWindowPos, ShowWindow, WINDOWPLACEMENT, WM_QUIT, WPF_RESTORETOMAXIMIZED, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

use crate::anim::{
    GridDirection, OVERVIEW_TITLE_GAP_DIP, OVERVIEW_TITLE_HEIGHT_DIP, OverviewGridConfig,
    OverviewGridSlot, RectF, Spring, SpringConfig, compute_overview_search_bar_rect,
    compute_overview_spread_layout, compute_overview_workspace_rect, hit_test_overview_grid,
    navigate_overview_grid, scale_rect_around_center,
};
use crate::win32::appbar::{
    AppBarGuard, VisibilityMode, any_window_overlapping_dock, is_cursor_in_bottom_hotzone,
};
use crate::win32::desktops::{self, VirtualDesktopState};
use crate::win32::dock::{self, DockAction, FloatingDock};
use crate::win32::gpu_context::SharedGpuContext;
use crate::win32::tray::{self, SystemTray, TrayAction, TrayEvent};
use crate::win32::enum_windows::{
    StagedWindow, activate_window, capture_foreground_outgoing_window,
    clamp_window_onto_visible_screen_if_offscreen, default_selected_index,
    enumerate_switcher_windows, get_window_target_rect, is_fullscreen_game_or_elevated,
    set_dwm_transitions_disabled, should_keep_hands_off, stage_window_offscreen,
    unstage_all_windows, unstage_window,
};
use crate::win32::hotkey::{HotkeyAction, HotkeyGuard, OverviewNavHotkeysGuard};
use crate::win32::keyboard_hook::{self, KeyboardHookGuard, SwitcherEvent};
use crate::win32::renderer::{
    APP_DOCK_BASE_ICON_SIZE_DIP, APP_DOCK_INFLUENCE_RADIUS_DIP, APP_DOCK_MAX_ICON_SIZE_DIP,
    AppDockLayout, BASE_CARD_GAP_DIP, BASE_MARGIN_LEFT_DIP, CardLayoutDip, DesktopStripPill,
    DesktopStripTarget, DualSwapOutgoingRenderItem, EMPHASIS_SCALE_GAIN, EMPHASIS_SHIFT_X_DIP,
    FALLBACK_THUMB_HEIGHT_DIP, FALLBACK_THUMB_WIDTH_DIP, GpuRenderer, LIST_PADDING_Y_DIP,
    MAX_THUMB_HEIGHT_DIP, MAX_THUMB_WIDTH_DIP, OverviewRenderItem, PresentOutcome, SwitcherCard,
    TITLE_PILL_GAP_DIP, TITLE_PILL_HEIGHT_DIP, compute_app_dock_layout,
    compute_desktop_strip_pills, compute_slide_offset_x_dip, hit_test_desktop_strip,
    preview_slot_to_physical_rect, spring_progress_to_opacity,
};
use crate::win32::system_status;
use crate::win32::thumbnail::{
    DwmThumbnail, fit_aspect_ratio_rect, fit_aspect_ratio_size_dip,
};
use crate::win32::window::{
    AppBarEvent, MouseEvent, NOTCH_POLL_INTERVAL_MS, OverlayPlacement, OverlayWindow,
    TIMER_ID_NOTCH_POLL, WM_APPBAR_CALLBACK, is_foreground_window,
    notify_appbar_foreground_changed, screen_rect_to_overlay_client,
};
use crate::win32::{self, ComGuard, PumpEvent};

/// Sub-pixel settling thresholds for normalized `[0.0, 1.0]` slide & emphasis springs.
const SETTLE_POS_EPS: f32 = 0.0005;
const SETTLE_VEL_EPS: f32 = 0.005;

/// Bottom-edge dock hover hot-zone timings (`DOCK_APPBAR_HEIGHT_PX` = `pill_h + margin * 2` = `52 px`).
const DOCK_HOTZONE_TRIGGER_PX: i32 = 3;
const DOCK_HOVER_DWELL_DURATION: Duration = Duration::from_millis(100);
const DOCK_HOVER_LEAVE_DURATION: Duration = Duration::from_millis(400);

/// Sub-pixel settling thresholds for `scroll_offset_dip` (measured in DIPs).
const SCROLL_SETTLE_POS_EPS: f32 = 0.15;
const SCROLL_SETTLE_VEL_EPS: f32 = 1.0;

/// Maximum per-frame time delta (`1/60 s` = `16.67 ms`) passed into the render loop so micro-stalls
/// on 144Hz+ displays never cause spring position jumps.
pub const MAX_FRAME_DT_SECS: f32 = 1.0 / 60.0;

/// Clamps raw wall-clock frame delta seconds into `0.0..=MAX_FRAME_DT_SECS`.
#[inline]
pub fn clamp_frame_dt(raw_dt_secs: f32) -> f32 {
    if !raw_dt_secs.is_finite() || raw_dt_secs <= 0.0 {
        return 0.0;
    }
    raw_dt_secs.min(MAX_FRAME_DT_SECS)
}

/// Silky, critically damped (`zeta = 1.0`, zero overshoot) spring stiffnesses (`c = 2 * sqrt(k)`):
/// - Dual-Swap `Transitioning`: `k = 195.0` (~415 ms natural visual settle, graceful & unhurried).
/// - Left-strip `Opening` / `Closing`: `k = 220.0` (smooth, harmonious with Dual-Swap).
/// - Per-card Dock `emphasis` (hover/select): `k = 260.0` (responsive yet soft, zero DWM bounce).
/// - Vertical smooth `scroll_offset_dip`: `k = 320.0` (critically damped).
const DUAL_SWAP_SPRING_STIFFNESS: f32 = 195.0;
const STRIP_SLIDE_SPRING_STIFFNESS: f32 = 220.0;
const CARD_EMPHASIS_SPRING_STIFFNESS: f32 = 260.0;
const SCROLL_SPRING_STIFFNESS: f32 = 320.0;
const OVERVIEW_OPEN_SPRING_STIFFNESS: f32 = 200.0;
const OVERVIEW_CLOSE_TO_STRIP_SPRING_STIFFNESS: f32 = 360.0;
const OVERVIEW_RELAYOUT_SPRING_STIFFNESS: f32 = 220.0;
const OVERVIEW_SELECT_SPRING_STIFFNESS: f32 = 190.0;

/// Threshold at which `ClosingOverview` hands off seamlessly to the Alt+Tab left strip
/// without waiting for the long sub-pixel tail (visually locked to full desktop).
const OVERVIEW_HANDOFF_CLOSE_EPS: f32 = 0.012;

/// Subtle hover/selection scale lift (`1.00x -> 1.035x`) on Overview grid cards.
const OVERVIEW_HOVER_SCALE_GAIN: f32 = 0.035;
/// Starting scale relative to grid slot for staged/minimized windows fading in/out in place.
const OVERVIEW_OFFSCREEN_START_SCALE: f32 = 0.92;
/// Starting scale relative to target slot when a filtered-out window re-appears on Backspace.
const OVERVIEW_REAPPEAR_START_SCALE: f32 = 0.84;
/// Maximum character length accepted in the Overview live search pill.
const MAX_OVERVIEW_SEARCH_LEN: usize = 64;
/// Settling epsilon for macOS-style Bottom App Dock icon magnification scales.
const DOCK_MAG_SETTLE_EPS: f32 = 0.002;
/// Exponential smoothing factor per 60Hz frame (`~0.22`) for silky Dock icon magnification.
const DOCK_MAG_LERP_60HZ: f32 = 0.22;

/// Progress threshold (`t >= 0.999`) at which Dual-Swap locks `incoming` at 100% target rect
/// and hands off cleanly to the real foreground window B.
const DUAL_SWAP_COMPLETE_PROGRESS: f32 = 0.999;
/// Tight settling position epsilon for Dual-Swap spring completion.
const DUAL_SWAP_SETTLE_POS_EPS: f32 = 0.001;

/// Normal Mode (`stage_manager_enabled == false`) subtle Pop-In parameters:
/// - Fast ~140 ms cubic ease-out (`0.97 -> 1.0` scale centered on target rect, `60 -> 255` opacity).
/// - Floating Dock strip fades out quickly during the first 65% of the Pop-In curve.
const POP_IN_DURATION_SECS: f32 = 0.14;
#[allow(dead_code)]
const POP_IN_START_SCALE: f32 = 0.97;
const POP_IN_START_OPACITY: f32 = 60.0;
const POP_IN_STRIP_FADE_END_T: f32 = 0.65;

/// Minimized-window wake mask timing (~270 ms total):
/// - `0..=180 ms` (Hold phase): solid `#18181B` (`alpha = 1.0`) covering `target_rect` while the
///   restored app wakes its GPU surface behind the overlay.
/// - `180..=270 ms` (Fade-out phase): cubic ease-out fade from `1.0` to `0.0`.
const WAKE_MASK_HOLD_SECS: f32 = 0.18;
const WAKE_MASK_FADE_SECS: f32 = 0.09;
const WAKE_MASK_TOTAL_SECS: f32 = WAKE_MASK_HOLD_SECS + WAKE_MASK_FADE_SECS;

/// Maximum `DwmFlush()` cycles (~41 ms at 144Hz) while confirming `GetForegroundWindow() == incoming_hwnd`
/// after `activate_window` before hiding the overlay.
const MAX_FOREGROUND_HANDOFF_VBLANKS: u32 = 6;
/// Extended `DwmFlush()` cap when restoring a previously minimized window (`SW_RESTORE` + foreground).
const MAX_MINIMIZED_HANDOFF_VBLANKS: u32 = 10;
/// Minimum confirmed foreground `DwmFlush()` cycles (within `MAX_FOREGROUND_HANDOFF_VBLANKS`)
/// so `dwm.exe` finishes compositing the newly promoted window behind the overlay before `SW_HIDE`.
const MIN_CONFIRMED_FOREGROUND_VBLANKS: u32 = 2;

#[inline]
fn dual_swap_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(DUAL_SWAP_SPRING_STIFFNESS, 1.0)
}

#[inline]
fn strip_slide_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(STRIP_SLIDE_SPRING_STIFFNESS, 1.0)
}

#[inline]
fn card_emphasis_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(CARD_EMPHASIS_SPRING_STIFFNESS, 1.0)
}

#[inline]
fn smooth_scroll_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(SCROLL_SPRING_STIFFNESS, 1.0)
}

#[inline]
fn overview_open_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(OVERVIEW_OPEN_SPRING_STIFFNESS, 1.0)
}

#[inline]
fn overview_close_to_strip_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(OVERVIEW_CLOSE_TO_STRIP_SPRING_STIFFNESS, 1.0)
}

#[inline]
fn overview_relayout_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(OVERVIEW_RELAYOUT_SPRING_STIFFNESS, 1.0)
}

#[inline]
fn overview_select_spring_config() -> SpringConfig {
    SpringConfig::critically_damped(OVERVIEW_SELECT_SPRING_STIFFNESS, 1.0)
}

/// Scroll distance in DIPs per standard `120` (`WHEEL_DELTA`) mouse wheel notch.
const WHEEL_SCROLL_STEP_DIP: f32 = 104.0;

/// Safe upper bound on simultaneous DWM live thumbnail registrations in strip mode.
const MAX_SWITCHER_CARDS: usize = 32;

/// Emphasis targets for macOS-like Dock Magnification.
pub const FOCUS_CARD_EMPHASIS: f32 = 1.0;
pub const NEIGHBOR_CARD_EMPHASIS: f32 = 0.32;

/// Lifecycle states of the overlay (left-strip Floating Dock, Stage-Manager Dual-Swap,
/// and Fullscreen Mission-Control Overview).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayState {
    Hidden,
    Opening,
    Open,
    Closing,
    PoppingIn,
    Transitioning,
    MinimizedWakeMask,
    OpeningOverview,
    Overview,
    ClosingOverview,
    TransitioningOverview,
}

impl OverlayState {
    pub const fn is_strip_slide_animating(self) -> bool {
        matches!(self, Self::Opening | Self::Closing)
    }

    pub const fn is_overview_mode(self) -> bool {
        matches!(
            self,
            Self::OpeningOverview
                | Self::Overview
                | Self::ClosingOverview
                | Self::TransitioningOverview
        )
    }

    pub const fn is_overview_interactive(self) -> bool {
        matches!(self, Self::OpeningOverview | Self::Overview)
    }
}

/// Immediate side-effect required when [`OverlayController::toggle`] transitions state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToggleTransition {
    ShowAndAnimate,
    StartClosing,
    ReversedMidFlight,
    CanceledDualSwapToHidden,
}

/// Side-effect returned when handling `AltTabStep` on an already non-hidden controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AltTabStepOutcome {
    ReopenedFromClosing,
    SteppedSelection,
}

/// Decision returned when committing a selection (`Alt` release or left-click on card).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitOutcome {
    /// Normal Mode (`stage_manager_enabled == false`): subtle Pop-In of `incoming` only + strip fade-out.
    BeginPopIn {
        incoming_index: usize,
        was_idle: bool,
    },
    /// Stage Manager Mode (`stage_manager_enabled == true`): selected window differs from valid
    /// `outgoing_id`, so run fullscreen Stage-Manager Dual-Swap.
    BeginDualSwap {
        incoming_index: usize,
        was_idle: bool,
    },
    /// Selected window equals `outgoing_id` (or `outgoing_id` is absent in Stage Manager mode):
    /// activate directly and slide strip out (`Closing -> Hidden`).
    DirectActivateAndClose {
        target_index: Option<usize>,
        was_idle: bool,
    },
    Ignored,
}

/// Side-effect returned when handling `AltTabCancel` (`Esc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CancelOutcome {
    StartClosing { was_idle: bool },
    Ignored,
}

/// Outcome of advancing one VSync frame on [`OverlayController`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum TickOutcome {
    /// Strip mode is animating (`slide_progress` in `0.0..=1.0`, or scroll/card emphasis moving).
    AnimatingStrip(f32),
    /// All strip springs settled in `Open`: render 1 final crisp strip frame & sleep at 0% CPU/GPU.
    SettledOpen,
    /// Strip slide-out settled at `0.0` (`Closing -> Hidden`): unregister thumbnails & `SW_HIDE`.
    SettledHidden,
    /// Normal Mode subtle Pop-In is animating at eased progress `t` (`0.0..=1.0`).
    AnimatingPopIn(f32),
    /// Normal Mode Pop-In finished (`t >= 0.999`): lock `t = 1.0`, activate `incoming_index`,
    /// confirm foreground (`DwmFlush`), `SW_HIDE`, unregister thumbnails, and enter `Hidden`.
    CompletedPopIn { incoming_index: Option<usize> },
    /// Fullscreen Stage-Manager Dual-Swap is animating at progress `t`.
    AnimatingDualSwap(f32),
    /// Dual-Swap finished (`t >= 0.999` or settled): activate `incoming_index`, drop thumbnails,
    /// `SW_HIDE`, restore strip dimensions, and enter `Hidden` at 0% CPU/GPU.
    CompletedDualSwap { incoming_index: Option<usize> },
    /// Minimized-window dark wake mask is holding (`0..180 ms`) or fading out (`180..270 ms`).
    AnimatingWakeMask,
    /// Fullscreen Overview grid is opening, closing, or hovering (`progress` in `0.0..=1.0`).
    AnimatingOverview(f32),
    /// All Overview springs settled in `Overview`: render 1 final crisp frame & sleep at 0% CPU/GPU.
    SettledOverview,
    /// Overview close settled at `0.0` (`ClosingOverview -> Hidden`): unregister thumbnails & `SW_HIDE`.
    SettledOverviewHidden,
    /// Overview close settled for an in-flight `Alt+Tab` handoff: keep overlay visible (no `SW_HIDE`)
    /// and immediately slide in the Floating Dock left strip.
    SettledOverviewToAltTab,
    /// Overview selected window is zooming toward its target `DWMWA_EXTENDED_FRAME_BOUNDS`.
    AnimatingOverviewTransition(f32),
    /// Overview window selection finished (`t >= 0.999` or settled): lock `t=1.0`, activate,
    /// confirm foreground (max 6 `DwmFlush`), `SW_HIDE`, unregister all thumbnails.
    CompletedOverviewTransition { incoming_index: Option<usize> },
    /// Already idle with nothing to advance.
    Idle,
}

/// Linearly interpolates each edge of a physical-pixel `RECT` between `from` (`t = 0.0`) and `to` (`t = 1.0`).
pub fn lerp_rect(from: RECT, to: RECT, t: f32) -> RECT {
    let lerp_edge = |a: i32, b: i32| -> i32 { ((a as f32) + ((b - a) as f32) * t).round() as i32 };
    RECT {
        left: lerp_edge(from.left, to.left),
        top: lerp_edge(from.top, to.top),
        right: lerp_edge(from.right, to.right),
        bottom: lerp_edge(from.bottom, to.bottom),
    }
}

/// Smoothly fades Outgoing (A) thumbnail opacity from `255` (`t = 0.0`) down to `0` (`t = 1.0`).
pub fn compute_outgoing_opacity(t: f32) -> u8 {
    if !t.is_finite() {
        return 0;
    }
    let remaining = (1.0 - t.clamp(0.0, 1.0)).powf(1.15);
    (remaining * 255.0).round() as u8
}

/// Cubic ease-out curve (`0.0 -> 1.0`) for Normal Mode's fast subtle Pop-In transition.
#[inline]
pub fn ease_out_cubic(u: f32) -> f32 {
    if !u.is_finite() {
        return 1.0;
    }
    let c = u.clamp(0.0, 1.0);
    let inv = 1.0 - c;
    1.0 - inv * inv * inv
}

/// Scales a physical-pixel `RECT` uniformly around its center point.
pub fn scale_physical_rect_around_center(rect: RECT, scale: f32) -> RECT {
    let w = (rect.right - rect.left).max(1) as f32;
    let h = (rect.bottom - rect.top).max(1) as f32;
    let cx = (rect.left as f32) + w * 0.5;
    let cy = (rect.top as f32) + h * 0.5;
    let new_w = (w * scale).round().max(1.0) as i32;
    let new_h = (h * scale).round().max(1.0) as i32;
    let left = (cx - (new_w as f32) * 0.5).round() as i32;
    let top = (cy - (new_h as f32) * 0.5).round() as i32;
    RECT {
        left,
        top,
        right: left + new_w,
        bottom: top + new_h,
    }
}

/// Maps Normal Mode Pop-In eased progress `t` (`0.0..=1.0`) to incoming thumbnail opacity (`60..=255`).
#[inline]
pub fn compute_pop_in_opacity(t: f32) -> u8 {
    if !t.is_finite() {
        return u8::MAX;
    }
    let tc = t.clamp(0.0, 1.0);
    (POP_IN_START_OPACITY + (255.0 - POP_IN_START_OPACITY) * tc).round() as u8
}

/// Quickly fades the Floating Dock strip alpha from `start_alpha` down to `0.0` during Pop-In.
#[inline]
pub fn compute_pop_in_strip_alpha(start_alpha: f32, t: f32) -> f32 {
    if !t.is_finite() || !start_alpha.is_finite() {
        return 0.0;
    }
    let fade = 1.0 - (t.clamp(0.0, 1.0) / POP_IN_STRIP_FADE_END_T).clamp(0.0, 1.0);
    (start_alpha.clamp(0.0, 1.0) * fade).clamp(0.0, 1.0)
}

/// Computes the dark wake mask opacity (`1.0` during `0..=180 ms` hold, cubic ease-out `1.0 -> 0.0`
/// across `180..=270 ms`).
#[inline]
pub fn compute_wake_mask_opacity(elapsed_secs: f32) -> f32 {
    if !elapsed_secs.is_finite() || elapsed_secs <= WAKE_MASK_HOLD_SECS {
        return 1.0;
    }
    if elapsed_secs >= WAKE_MASK_TOTAL_SECS {
        return 0.0;
    }
    let u = ((elapsed_secs - WAKE_MASK_HOLD_SECS) / WAKE_MASK_FADE_SECS).clamp(0.0, 1.0);
    (1.0 - ease_out_cubic(u)).clamp(0.0, 1.0)
}

/// Target per-card emphasis in Fullscreen Overview (`1.0` for focused card, `0.0` for others).
pub const fn target_overview_emphasis(card_index: usize, focus_index: Option<usize>) -> f32 {
    match focus_index {
        Some(focus) if focus == card_index => 1.0,
        _ => 0.0,
    }
}

/// Computes the macOS-style cosine magnification target scale (`1.0 ..= max_size / base_size`)
/// for a Bottom App Dock icon given horizontal cursor distance `|cursor_x - icon_center_x|`.
pub fn compute_dock_magnification_target(cursor_x: f32, icon_center_x: f32) -> f32 {
    let dx = (cursor_x - icon_center_x).abs();
    if dx < APP_DOCK_INFLUENCE_RADIUS_DIP {
        let factor =
            0.5 * (1.0 + (std::f32::consts::PI * dx / APP_DOCK_INFLUENCE_RADIUS_DIP).cos());
        let max_gain = (APP_DOCK_MAX_ICON_SIZE_DIP / APP_DOCK_BASE_ICON_SIZE_DIP) - 1.0;
        1.0 + max_gain * factor
    } else {
        1.0
    }
}

/// Smoothly fades non-selected Overview sibling thumbnails from `start_opacity` down to `0`
/// during `TransitioningOverview`.
pub fn compute_overview_sibling_opacity(start_opacity: u8, t: f32) -> u8 {
    if !t.is_finite() || start_opacity == 0 {
        return 0;
    }
    let progress = (t / 0.72).clamp(0.0, 1.0);
    let remaining = (1.0 - progress).powf(1.25);
    (f32::from(start_opacity) * remaining).round() as u8
}

/// Smoothly fades the GNOME Overview canvas & Workspace Card from `start_canvas_alpha`
/// down to `0.0` before foreground handoff at `t = 0.995`.
pub fn compute_overview_transition_canvas_alpha(start_canvas_alpha: f32, t: f32) -> f32 {
    if !t.is_finite() || !start_canvas_alpha.is_finite() {
        return 0.0;
    }
    let tc = t.clamp(0.0, 1.0);
    let envelope = if tc < 0.20 {
        1.0
    } else if tc < 0.995 {
        let u = (tc - 0.20) / (0.995 - 0.20);
        1.0 - (u * u * (3.0 - 2.0 * u))
    } else {
        0.0
    };
    (start_canvas_alpha.clamp(0.0, 1.0) * envelope).clamp(0.0, 1.0)
}

/// Case-insensitive multi-token live search matcher against window title & Win32 class name.
pub fn matches_overview_search(title_lower: &str, class_lower: &str, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let query_lower = trimmed.to_lowercase();
    query_lower
        .split_whitespace()
        .all(|token| title_lower.contains(token) || class_lower.contains(token))
}

fn query_window_class_name_lower(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a valid mutable UTF-16 slice; Win32 bounds writes to `buf.len()`.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    let slice = &buf[..(len as usize).min(buf.len())];
    String::from_utf16_lossy(slice).to_lowercase()
}

#[inline]
fn rect_f_to_d2d_rect(rect: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

#[inline]
fn rect_f_to_physical_rect(rect: RectF, dpi_scale: f32) -> RECT {
    let left = (rect.left * dpi_scale + 0.5).floor() as i32;
    let top = (rect.top * dpi_scale + 0.5).floor() as i32;
    let width = (rect.width() * dpi_scale).round().max(0.0) as i32;
    let height = (rect.height() * dpi_scale).round().max(0.0) as i32;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

#[inline]
fn physical_rect_to_d2d_rect(rect: RECT, dpi_scale: f32) -> D2D_RECT_F {
    let inv = 1.0 / dpi_scale.max(0.1);
    D2D_RECT_F {
        left: (rect.left as f32) * inv,
        top: (rect.top as f32) * inv,
        right: (rect.right as f32) * inv,
        bottom: (rect.bottom as f32) * inv,
    }
}

/// Computes the target `emphasis` (`0.0..=1.0`) for card `card_index` given `focus_index`:
/// - `1.0` when `Some(card_index) == focus_index` (`1.10x` scale, `+12.0 DIP` rightward pop).
/// - `0.32` for immediate neighbors `|card_index - focus| == 1` (`~1.032x` scale, `~+3.84 DIP` pop).
/// - `0.0` for all other cards.
pub const fn target_card_emphasis(card_index: usize, focus_index: Option<usize>) -> f32 {
    let Some(focus) = focus_index else {
        return 0.0;
    };
    match card_index.abs_diff(focus) {
        0 => FOCUS_CARD_EMPHASIS,
        1 => NEIGHBOR_CARD_EMPHASIS,
        _ => 0.0,
    }
}

/// Minimum base card dimensions (in DIPs) for the left Alt+Tab floating strip.
/// Cards never shrink below this floor; when total card height exceeds the viewport,
/// overflow is handled entirely by clamped vertical scrolling.
pub const MIN_STRIP_CARD_WIDTH: f32 = 112.0;
pub const MIN_STRIP_CARD_HEIGHT: f32 = 63.0;

#[inline]
fn clamp_strip_card_base_size(base_w: f32, base_h: f32) -> (f32, f32) {
    (
        base_w.max(MIN_STRIP_CARD_WIDTH),
        base_h.max(MIN_STRIP_CARD_HEIGHT),
    )
}

/// Computes the unmagnified `(width_dip, height_dip)` of a card's `thumb_rect` from its
/// DWM source window dimensions (`DwmQueryThumbnailSourceSize`), respecting the minimum
/// strip card size floor (`MIN_STRIP_CARD_WIDTH` × `MIN_STRIP_CARD_HEIGHT`).
pub fn base_thumb_size_dip(source_size: Option<(i32, i32)>) -> (f32, f32) {
    let (w, h) = fit_aspect_ratio_size_dip(
        MAX_THUMB_WIDTH_DIP,
        MAX_THUMB_HEIGHT_DIP,
        FALLBACK_THUMB_WIDTH_DIP,
        FALLBACK_THUMB_HEIGHT_DIP,
        source_size,
    );
    clamp_strip_card_base_size(w, h)
}

#[inline]
fn scaled_item_total_height(base_thumb_h: f32, emphasis: f32) -> f32 {
    let e = emphasis.max(0.0);
    let thumb_h = base_thumb_h * (1.0 + EMPHASIS_SCALE_GAIN * e);
    thumb_h + TITLE_PILL_GAP_DIP + TITLE_PILL_HEIGHT_DIP
}

/// Computes the dynamic, non-overlapping DIP layout of every pure floating window preview
/// (`thumb_rect`) + its compact floating title pill (`pill_rect`) from instantaneous per-card
/// `emphasis` values, per-window aspect-ratio base sizes, and `scroll_offset_dip`.
pub fn compute_dock_layouts(
    emphases: &[f32],
    base_thumb_sizes: &[(f32, f32)],
    viewport_h_dip: f32,
    scroll_offset_dip: f32,
    out: &mut Vec<CardLayoutDip>,
) {
    compute_dock_layouts_with_margin(
        emphases,
        base_thumb_sizes,
        viewport_h_dip,
        scroll_offset_dip,
        LIST_PADDING_Y_DIP,
        out,
    );
}

/// Same as [`compute_dock_layouts`], reserving `safe_bottom_margin_dip` at the bottom edge
/// (e.g. for an `AlwaysVisible` `ABE_BOTTOM` dock). Cards keep their full base size (clamped
/// to `MIN_STRIP_CARD_WIDTH` × `MIN_STRIP_CARD_HEIGHT`); when the stack exceeds `viewport_h_dip`,
/// overflow is handled entirely by strictly clamped vertical scrolling (`0.0..=max_scroll`).
pub fn compute_dock_layouts_with_margin(
    emphases: &[f32],
    base_thumb_sizes: &[(f32, f32)],
    viewport_h_dip: f32,
    scroll_offset_dip: f32,
    safe_bottom_margin_dip: f32,
    out: &mut Vec<CardLayoutDip>,
) {
    out.clear();
    let count = emphases.len().min(base_thumb_sizes.len());
    if count == 0 {
        return;
    }
    out.reserve(count);

    let top_pad = LIST_PADDING_Y_DIP;
    let bottom_pad = safe_bottom_margin_dip.max(LIST_PADDING_Y_DIP);
    let available_h = (viewport_h_dip - top_pad - bottom_pad).max(64.0);

    let mut sum_heights = 0.0_f32;
    for idx in 0..count {
        let (_, base_h) = clamp_strip_card_base_size(
            base_thumb_sizes[idx].0,
            base_thumb_sizes[idx].1,
        );
        sum_heights += scaled_item_total_height(base_h, emphases[idx]);
    }
    let total_gaps = ((count.saturating_sub(1)) as f32) * BASE_CARD_GAP_DIP;
    let inner_h = sum_heights + total_gaps;
    let total_content_h = top_pad + inner_h + bottom_pad;
    let max_scroll = (total_content_h - viewport_h_dip).max(0.0);
    let effective_scroll = clamp_scroll_target_dip(scroll_offset_dip, max_scroll);

    let unscrolled_start_y = if available_h > inner_h {
        top_pad + (available_h - inner_h) * 0.5
    } else {
        top_pad
    };

    let mut y = unscrolled_start_y - effective_scroll;
    for idx in 0..count {
        let raw_e = emphases[idx];
        let e = raw_e.max(0.0);
        let scale = 1.0 + EMPHASIS_SCALE_GAIN * e;
        let (base_w, base_h) = clamp_strip_card_base_size(
            base_thumb_sizes[idx].0,
            base_thumb_sizes[idx].1,
        );

        let thumb_w = base_w * scale;
        let thumb_h = base_h * scale;
        let left = BASE_MARGIN_LEFT_DIP + EMPHASIS_SHIFT_X_DIP * e;

        let thumb_top = y;
        let thumb_bottom = thumb_top + thumb_h;
        let pill_top = thumb_bottom + TITLE_PILL_GAP_DIP;
        let pill_bottom = pill_top + TITLE_PILL_HEIGHT_DIP;

        out.push(CardLayoutDip {
            thumb_left: left,
            thumb_top,
            thumb_right: left + thumb_w,
            thumb_bottom,
            pill_left: left,
            pill_top,
            pill_right: left + thumb_w,
            pill_bottom,
            emphasis: raw_e,
            scale,
        });

        y = pill_bottom + BASE_CARD_GAP_DIP;
    }
}

/// Computes the deterministic total list height (including top/bottom padding) at target emphases
/// for `focus_index`, used to clamp `scroll_offset_dip` without mid-spring target drift.
pub fn compute_target_content_height_dip(
    base_thumb_sizes: &[(f32, f32)],
    focus_index: Option<usize>,
) -> f32 {
    compute_target_content_height_dip_with_margin(
        base_thumb_sizes,
        focus_index,
        LIST_PADDING_Y_DIP,
    )
}

/// Same as [`compute_target_content_height_dip`], accounting for `safe_bottom_margin_dip`.
pub fn compute_target_content_height_dip_with_margin(
    base_thumb_sizes: &[(f32, f32)],
    focus_index: Option<usize>,
    safe_bottom_margin_dip: f32,
) -> f32 {
    let count = base_thumb_sizes.len();
    if count == 0 {
        return 0.0;
    }
    let top_pad = LIST_PADDING_Y_DIP;
    let bottom_pad = safe_bottom_margin_dip.max(LIST_PADDING_Y_DIP);
    let mut sum_heights = 0.0_f32;
    for (idx, &(base_w, base_h)) in base_thumb_sizes.iter().enumerate() {
        let (_, clamped_h) = clamp_strip_card_base_size(base_w, base_h);
        let e = target_card_emphasis(idx, focus_index);
        sum_heights += scaled_item_total_height(clamped_h, e);
    }
    let total_gaps = ((count.saturating_sub(1)) as f32) * BASE_CARD_GAP_DIP;
    top_pad + sum_heights + total_gaps + bottom_pad
}

/// Computes the maximum valid `scroll_offset_dip` (`>= 0.0`) for `viewport_h_dip`.
pub fn compute_max_scroll_offset_dip(
    base_thumb_sizes: &[(f32, f32)],
    focus_index: Option<usize>,
    viewport_h_dip: f32,
) -> f32 {
    compute_max_scroll_offset_dip_with_margin(
        base_thumb_sizes,
        focus_index,
        viewport_h_dip,
        LIST_PADDING_Y_DIP,
    )
}

/// Same as [`compute_max_scroll_offset_dip`], accounting for `safe_bottom_margin_dip`.
pub fn compute_max_scroll_offset_dip_with_margin(
    base_thumb_sizes: &[(f32, f32)],
    focus_index: Option<usize>,
    viewport_h_dip: f32,
    safe_bottom_margin_dip: f32,
) -> f32 {
    if base_thumb_sizes.is_empty() || viewport_h_dip <= 0.0 {
        return 0.0;
    }
    let content_h = compute_target_content_height_dip_with_margin(
        base_thumb_sizes,
        focus_index,
        safe_bottom_margin_dip,
    );
    (content_h - viewport_h_dip).max(0.0)
}

/// Clamps a desired scroll offset to `0.0..=max_scroll`.
#[inline]
pub fn clamp_scroll_target_dip(desired_scroll_dip: f32, max_scroll_dip: f32) -> f32 {
    if !desired_scroll_dip.is_finite() {
        return 0.0;
    }
    desired_scroll_dip.clamp(0.0, max_scroll_dip.max(0.0))
}

/// Deterministically computes the vertical scroll target that centers `target_card_index`
/// inside `viewport_h_dip`, strictly clamped to `0.0..=max_scroll`.
pub fn compute_scroll_target_to_reveal_card(
    current_scroll_target_dip: f32,
    base_thumb_sizes: &[(f32, f32)],
    target_card_index: usize,
    viewport_h_dip: f32,
) -> f32 {
    compute_scroll_target_to_reveal_card_with_margin(
        current_scroll_target_dip,
        base_thumb_sizes,
        target_card_index,
        viewport_h_dip,
        LIST_PADDING_Y_DIP,
    )
}

/// Same as [`compute_scroll_target_to_reveal_card`], accounting for `safe_bottom_margin_dip`.
pub fn compute_scroll_target_to_reveal_card_with_margin(
    _current_scroll_target_dip: f32,
    base_thumb_sizes: &[(f32, f32)],
    target_card_index: usize,
    viewport_h_dip: f32,
    safe_bottom_margin_dip: f32,
) -> f32 {
    if target_card_index >= base_thumb_sizes.len() || viewport_h_dip <= 0.0 {
        return 0.0;
    }

    let focus = Some(target_card_index);
    let max_scroll = compute_max_scroll_offset_dip_with_margin(
        base_thumb_sizes,
        focus,
        viewport_h_dip,
        safe_bottom_margin_dip,
    );
    if max_scroll <= 0.0 {
        return 0.0;
    }

    let mut item_top_unscrolled = LIST_PADDING_Y_DIP;
    for (idx, &(base_w, base_h)) in base_thumb_sizes.iter().take(target_card_index).enumerate() {
        let (_, clamped_h) = clamp_strip_card_base_size(base_w, base_h);
        let e = target_card_emphasis(idx, focus);
        item_top_unscrolled += scaled_item_total_height(clamped_h, e) + BASE_CARD_GAP_DIP;
    }
    let (sel_w, sel_h) = base_thumb_sizes[target_card_index];
    let (_, clamped_sel_h) = clamp_strip_card_base_size(sel_w, sel_h);
    let item_h = scaled_item_total_height(clamped_sel_h, FOCUS_CARD_EMPHASIS);
    let selected_card_center_y = item_top_unscrolled + item_h * 0.5;

    let desired = selected_card_center_y - viewport_h_dip * 0.5;
    clamp_scroll_target_dip(desired, max_scroll)
}

/// Hit-tests pointer coordinates `(x_dip, y_dip)` (in overlay client DIPs) against the actual
/// on-screen `thumb_rect` + floating title pill of each item (accounting for `slide_offset_x_dip`).
pub fn hit_test_floating_cards(
    x_dip: f32,
    y_dip: f32,
    slide_offset_x_dip: f32,
    layouts: &[CardLayoutDip],
) -> Option<usize> {
    let local_x = x_dip - slide_offset_x_dip;
    layouts
        .iter()
        .position(|item| item.contains_local_point(local_x, y_dip))
}

/// Computes the initial selected card index when opening via `Alt+Tab` / `Alt+Shift+Tab`:
/// - `1` for forward (`reverse == false`) when `card_count >= 2` (or `0` when `card_count == 1`).
/// - `card_count - 1` for backward (`reverse == true`).
pub const fn initial_alt_tab_index(card_count: usize, reverse: bool) -> Option<usize> {
    if card_count == 0 {
        return None;
    }
    if reverse {
        Some(card_count - 1)
    } else if card_count >= 2 {
        Some(1)
    } else {
        Some(0)
    }
}

/// Advances `current` circularly (wrap-around) across `0..card_count`.
pub const fn wrap_step_index(
    current: Option<usize>,
    card_count: usize,
    reverse: bool,
) -> Option<usize> {
    if card_count == 0 {
        return None;
    }
    let idx = match current {
        Some(i) if i < card_count => i,
        _ => 0,
    };
    if reverse {
        Some(if idx == 0 { card_count - 1 } else { idx - 1 })
    } else {
        Some((idx + 1) % card_count)
    }
}

/// Strategy for handing off live `HTHUMBNAIL` handles from strip mode into `Transitioning`
/// without any `DwmUnregisterThumbnail` / `DwmRegisterThumbnail` blink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualSwapThumbPlan {
    /// Both `outgoing` (`outgoing_card_index`) and `incoming` (`incoming_card_index`) are already
    /// in `cards` with `outgoing_card_index < incoming_card_index` (DWM already composites B above A):
    /// reuse both handles directly and merely set `fVisible = false` on all other cards.
    ReuseBothInPlace {
        outgoing_card_index: usize,
        incoming_card_index: usize,
    },
    /// `outgoing` is in `cards` after `incoming` (`outgoing_card_index > incoming_card_index`):
    /// keep `outgoing` alive and re-register only `incoming` so DWM composites B above A.
    KeepOutgoingReregisterIncoming {
        outgoing_card_index: usize,
        incoming_card_index: usize,
    },
    /// `outgoing` is not in `cards`: register an external `outgoing` thumbnail, and if that
    /// succeeds, re-register `incoming` afterward so DWM composites B above A.
    RegisterExternalOutgoing {
        incoming_card_index: usize,
    },
}

/// Determines the zero-blink DWM thumbnail handoff plan for `Transitioning`.
pub fn plan_dual_swap_thumbnail_handoff(
    card_window_ids: &[usize],
    outgoing_window_id: usize,
    incoming_card_index: usize,
) -> DualSwapThumbPlan {
    match card_window_ids.iter().position(|&id| id == outgoing_window_id) {
        Some(out_idx) if out_idx < incoming_card_index => DualSwapThumbPlan::ReuseBothInPlace {
            outgoing_card_index: out_idx,
            incoming_card_index,
        },
        Some(out_idx) => DualSwapThumbPlan::KeepOutgoingReregisterIncoming {
            outgoing_card_index: out_idx,
            incoming_card_index,
        },
        None => DualSwapThumbPlan::RegisterExternalOutgoing {
            incoming_card_index,
        },
    }
}

/// Pure state machine coupling strip slide-in [`Spring`], smooth scroll [`Spring`], per-card
/// Dock Magnification [`Spring`]s, Stage-Manager Dual-Swap [`Spring`], GNOME-Style Overview
/// [`Spring`]s (open/close, live-search re-layout, and selection zoom), and window identity IDs.
pub struct OverlayController {
    state: OverlayState,
    slide_spring: Spring,
    scroll_spring: Spring,
    transition_spring: Spring,
    pop_in_elapsed: f32,
    overview_spring: Spring,
    overview_relayout_spring: Spring,
    overview_transition_spring: Spring,
    card_springs: Vec<Spring>,
    base_thumb_sizes: Vec<(f32, f32)>,
    card_window_ids: Vec<usize>,
    overview_workspace_rect: RectF,
    overview_search_bar_rect: RectF,
    overview_all_source_sizes: Vec<Option<(i32, i32)>>,
    overview_filtered_indices: Vec<usize>,
    overview_slots: Vec<OverviewGridSlot>,
    dock_current_scales: Vec<f32>,
    dock_target_scales: Vec<f32>,
    outgoing_window_id: Option<usize>,
    transition_target_index: Option<usize>,
    overview_transition_target: Option<usize>,
    overview_handoff_to_alt_tab: bool,
    emphases_scratch: Vec<f32>,
    selected_index: Option<usize>,
    hovered_index: Option<usize>,
    viewport_w_dip: f32,
    viewport_h_dip: f32,
    safe_bottom_margin_dip: f32,
}

impl OverlayController {
    pub fn new() -> Self {
        let workspace_rect = compute_overview_workspace_rect(1920.0, 900.0);
        let search_bar_rect = compute_overview_search_bar_rect(1920.0, workspace_rect);
        Self {
            state: OverlayState::Hidden,
            slide_spring: Spring::new(strip_slide_spring_config(), 0.0),
            scroll_spring: Spring::new(smooth_scroll_spring_config(), 0.0),
            transition_spring: Spring::new(dual_swap_spring_config(), 0.0),
            pop_in_elapsed: 0.0,
            overview_spring: Spring::new(overview_open_spring_config(), 0.0),
            overview_relayout_spring: Spring::new(overview_relayout_spring_config(), 1.0),
            overview_transition_spring: Spring::new(overview_select_spring_config(), 0.0),
            card_springs: Vec::new(),
            base_thumb_sizes: Vec::new(),
            card_window_ids: Vec::new(),
            overview_workspace_rect: workspace_rect,
            overview_search_bar_rect: search_bar_rect,
            overview_all_source_sizes: Vec::new(),
            overview_filtered_indices: Vec::new(),
            overview_slots: Vec::new(),
            dock_current_scales: Vec::new(),
            dock_target_scales: Vec::new(),
            outgoing_window_id: None,
            transition_target_index: None,
            overview_transition_target: None,
            overview_handoff_to_alt_tab: false,
            emphases_scratch: Vec::new(),
            selected_index: None,
            hovered_index: None,
            viewport_w_dip: 1920.0,
            viewport_h_dip: 900.0,
            safe_bottom_margin_dip: LIST_PADDING_Y_DIP,
        }
    }

    pub const fn state(&self) -> OverlayState {
        self.state
    }

    pub const fn slide_progress(&self) -> f32 {
        self.slide_spring.position()
    }

    pub const fn transition_progress(&self) -> f32 {
        self.transition_spring.position()
    }

    pub fn pop_in_progress(&self) -> f32 {
        ease_out_cubic(self.pop_in_elapsed / POP_IN_DURATION_SECS)
    }

    pub const fn overview_progress(&self) -> f32 {
        self.overview_spring.position()
    }

    pub const fn overview_relayout_progress(&self) -> f32 {
        self.overview_relayout_spring.position()
    }

    pub const fn overview_workspace_rect(&self) -> RectF {
        self.overview_workspace_rect
    }

    pub const fn overview_search_bar_rect(&self) -> RectF {
        self.overview_search_bar_rect
    }

    pub fn overview_slots(&self) -> &[OverviewGridSlot] {
        &self.overview_slots
    }

    pub fn dock_current_scales(&self) -> &[f32] {
        &self.dock_current_scales
    }

    pub fn has_active_dock_magnification(&self) -> bool {
        self.dock_current_scales
            .iter()
            .zip(self.dock_target_scales.iter())
            .any(|(&cur, &tgt)| (cur - tgt).abs() > DOCK_MAG_SETTLE_EPS)
    }

    pub fn set_dock_target_scales_from_cursor(
        &mut self,
        cursor_x: Option<f32>,
        rest_centers_x: &[f32],
    ) {
        if let Some(cx) = cursor_x {
            for (idx, tgt) in self.dock_target_scales.iter_mut().enumerate() {
                if let Some(&icon_cx) = rest_centers_x.get(idx) {
                    *tgt = compute_dock_magnification_target(cx, icon_cx);
                } else {
                    *tgt = 1.0;
                }
            }
        } else {
            for tgt in &mut self.dock_target_scales {
                *tgt = 1.0;
            }
        }
    }

    fn step_dock_magnification(&mut self, dt: f32) {
        if self.dock_current_scales.is_empty() || dt <= 0.0 || !dt.is_finite() {
            return;
        }
        let alpha = (1.0 - (1.0 - DOCK_MAG_LERP_60HZ).powf(dt * 60.0)).clamp(0.0, 1.0);
        for (cur, &tgt) in self
            .dock_current_scales
            .iter_mut()
            .zip(self.dock_target_scales.iter())
        {
            if (*cur - tgt).abs() <= DOCK_MAG_SETTLE_EPS {
                *cur = tgt;
            } else {
                *cur += (tgt - *cur) * alpha;
                if (*cur - tgt).abs() <= DOCK_MAG_SETTLE_EPS {
                    *cur = tgt;
                }
            }
        }
    }

    pub fn overview_filtered_indices(&self) -> &[usize] {
        &self.overview_filtered_indices
    }

    pub fn overview_card_index_for_slot(&self, slot_index: usize) -> Option<usize> {
        self.overview_filtered_indices.get(slot_index).copied()
    }

    pub fn overview_focused_card_index(&self) -> Option<usize> {
        self.focus_index()
            .and_then(|slot_idx| self.overview_card_index_for_slot(slot_idx))
    }

    pub fn card_emphasis(&self, index: usize) -> f32 {
        self.card_springs
            .get(index)
            .map_or(0.0, Spring::position)
    }

    pub const fn scroll_offset_dip(&self) -> f32 {
        self.scroll_spring.position()
    }

    pub const fn selected_index(&self) -> Option<usize> {
        self.selected_index
    }

    pub const fn hovered_index(&self) -> Option<usize> {
        self.hovered_index
    }

    /// Active visual focus driving Dock Magnification and Overview highlight: `hovered_index.or(selected_index)`.
    pub const fn focus_index(&self) -> Option<usize> {
        match self.hovered_index {
            Some(idx) => Some(idx),
            None => self.selected_index,
        }
    }

    pub fn set_viewport_height_dip(&mut self, viewport_h_dip: f32) {
        self.viewport_h_dip = viewport_h_dip.max(64.0);
        self.clamp_current_scroll_target();
    }

    pub fn set_viewport_size_dip(&mut self, viewport_w_dip: f32, viewport_h_dip: f32) {
        self.viewport_w_dip = viewport_w_dip.max(64.0);
        self.set_viewport_height_dip(viewport_h_dip);
    }

    pub fn set_safe_bottom_margin_dip(&mut self, margin_dip: f32) {
        self.safe_bottom_margin_dip = margin_dip.max(LIST_PADDING_Y_DIP);
        self.clamp_current_scroll_target();
    }

    /// Returns `true` whenever ANY spring (slide-in/out, Dual-Swap, Overview open/close/select,
    /// scroll, or any card's `emphasis`) has not yet settled.
    pub fn has_active_animation(&self) -> bool {
        match self.state {
            OverlayState::Hidden => false,
            OverlayState::Opening
            | OverlayState::Closing
            | OverlayState::PoppingIn
            | OverlayState::Transitioning
            | OverlayState::MinimizedWakeMask
            | OverlayState::OpeningOverview
            | OverlayState::ClosingOverview
            | OverlayState::TransitioningOverview => true,
            OverlayState::Open => {
                if !self
                    .scroll_spring
                    .is_settled(SCROLL_SETTLE_POS_EPS, SCROLL_SETTLE_VEL_EPS)
                {
                    return true;
                }
                self.card_springs
                    .iter()
                    .any(|s| !s.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS))
            }
            OverlayState::Overview => {
                if !self
                    .overview_relayout_spring
                    .is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS)
                {
                    return true;
                }
                if self.has_active_dock_magnification() {
                    return true;
                }
                self.card_springs
                    .iter()
                    .any(|s| !s.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS))
            }
        }
    }

    /// Populates per-card emphasis springs, aspect-ratio base sizes, and window IDs (`hwnd.0 as usize`).
    pub fn reset_cards(
        &mut self,
        base_thumb_sizes: Vec<(f32, f32)>,
        card_window_ids: Vec<usize>,
        outgoing_window_id: Option<usize>,
        initial_selected: Option<usize>,
    ) {
        let card_count = base_thumb_sizes.len();
        self.base_thumb_sizes = base_thumb_sizes;
        self.card_window_ids = card_window_ids;
        self.outgoing_window_id = outgoing_window_id.filter(|&id| id != 0);
        self.transition_target_index = None;
        self.overview_all_source_sizes.clear();
        self.overview_filtered_indices.clear();
        self.overview_slots.clear();
        self.overview_transition_target = None;
        self.selected_index = if card_count == 0 {
            None
        } else {
            initial_selected.map(|i| i.min(card_count - 1))
        };
        self.hovered_index = None;

        self.card_springs.clear();
        self.card_springs.reserve(card_count);
        let focus = self.focus_index();
        let emphasis_cfg = card_emphasis_spring_config();
        for idx in 0..card_count {
            let target = target_card_emphasis(idx, focus);
            let mut sp = Spring::new(emphasis_cfg, 0.0);
            sp.set_target(target);
            self.card_springs.push(sp);
        }

        self.emphases_scratch.resize(card_count, 0.0);
        let scroll_cfg = smooth_scroll_spring_config();
        self.scroll_spring = Spring::new(scroll_cfg, 0.0);
        if let Some(sel) = self.selected_index {
            let initial_scroll = compute_scroll_target_to_reveal_card_with_margin(
                0.0,
                &self.base_thumb_sizes,
                sel,
                self.viewport_h_dip,
                self.safe_bottom_margin_dip,
            );
            self.scroll_spring = Spring::new(scroll_cfg, initial_scroll);
        }
    }

    /// Fills `out` with the current frame's dynamic non-overlapping floating `thumb_rect` + `pill_rect` layouts.
    pub fn build_current_layouts(&mut self, out: &mut Vec<CardLayoutDip>) {
        self.emphases_scratch.clear();
        self.emphases_scratch
            .extend(self.card_springs.iter().map(Spring::position));
        compute_dock_layouts_with_margin(
            &self.emphases_scratch,
            &self.base_thumb_sizes,
            self.viewport_h_dip,
            self.scroll_spring.position(),
            self.safe_bottom_margin_dip,
            out,
        );
    }

    pub fn set_hovered_index(&mut self, new_hover: Option<usize>) -> bool {
        let clamped = new_hover.filter(|&i| i < self.card_springs.len());
        if self.hovered_index == clamped {
            return false;
        }
        self.hovered_index = clamped;
        self.sync_card_emphasis_targets();
        true
    }

    pub fn scroll_by_dip(&mut self, delta_dip: f32) {
        let max_scroll = compute_max_scroll_offset_dip_with_margin(
            &self.base_thumb_sizes,
            self.focus_index(),
            self.viewport_h_dip,
            self.safe_bottom_margin_dip,
        );
        let next_target =
            clamp_scroll_target_dip(self.scroll_spring.target() + delta_dip, max_scroll);
        self.scroll_spring.set_target(next_target);
    }

    fn sync_card_emphasis_targets(&mut self) {
        let focus = self.focus_index();
        for (idx, sp) in self.card_springs.iter_mut().enumerate() {
            sp.set_target(target_card_emphasis(idx, focus));
        }
        self.clamp_current_scroll_target();
    }

    fn clamp_current_scroll_target(&mut self) {
        let max_scroll = compute_max_scroll_offset_dip_with_margin(
            &self.base_thumb_sizes,
            self.focus_index(),
            self.viewport_h_dip,
            self.safe_bottom_margin_dip,
        );
        let clamped = clamp_scroll_target_dip(self.scroll_spring.target(), max_scroll);
        self.scroll_spring.set_target(clamped);
    }

    fn reveal_selected_card_in_scroll(&mut self) {
        if let Some(sel) = self.selected_index {
            let next_scroll = compute_scroll_target_to_reveal_card_with_margin(
                self.scroll_spring.target(),
                &self.base_thumb_sizes,
                sel,
                self.viewport_h_dip,
                self.safe_bottom_margin_dip,
            );
            self.scroll_spring.set_target(next_scroll);
        }
    }

    fn toggle(&mut self) -> ToggleTransition {
        match self.state {
            OverlayState::Hidden => {
                self.slide_spring = Spring::new(strip_slide_spring_config(), 0.0);
                self.slide_spring.set_target(1.0);
                self.state = OverlayState::Opening;
                ToggleTransition::ShowAndAnimate
            }
            OverlayState::Opening => {
                self.state = OverlayState::Closing;
                self.hovered_index = None;
                self.slide_spring.set_target(0.0);
                ToggleTransition::ReversedMidFlight
            }
            OverlayState::Open => {
                self.state = OverlayState::Closing;
                self.hovered_index = None;
                self.slide_spring.set_target(0.0);
                ToggleTransition::StartClosing
            }
            OverlayState::Closing => {
                self.state = OverlayState::Opening;
                self.slide_spring.set_target(1.0);
                self.sync_card_emphasis_targets();
                ToggleTransition::ReversedMidFlight
            }
            OverlayState::PoppingIn
            | OverlayState::Transitioning
            | OverlayState::MinimizedWakeMask
            | OverlayState::OpeningOverview
            | OverlayState::Overview
            | OverlayState::ClosingOverview
            | OverlayState::TransitioningOverview => {
                self.reset_to_hidden_clean();
                ToggleTransition::CanceledDualSwapToHidden
            }
        }
    }

    fn begin_alt_tab_from_hidden(
        &mut self,
        base_thumb_sizes: Vec<(f32, f32)>,
        card_window_ids: Vec<usize>,
        outgoing_window_id: Option<usize>,
        reverse: bool,
    ) {
        let initial_sel = initial_alt_tab_index(base_thumb_sizes.len(), reverse);
        self.reset_cards(
            base_thumb_sizes,
            card_window_ids,
            outgoing_window_id,
            initial_sel,
        );
        self.slide_spring = Spring::new(strip_slide_spring_config(), 0.0);
        self.slide_spring.set_target(1.0);
        self.state = OverlayState::Opening;
    }

    /// Cancels an in-flight `OverlayState::Transitioning` Dual-Swap or `OverlayState::PoppingIn`
    /// cleanly and immediately opens a fresh left-strip `Opening` session.
    fn interrupt_transition_into_alt_tab(
        &mut self,
        base_thumb_sizes: Vec<(f32, f32)>,
        card_window_ids: Vec<usize>,
        outgoing_window_id: Option<usize>,
        reverse: bool,
    ) {
        self.transition_spring = Spring::new(dual_swap_spring_config(), 0.0);
        self.pop_in_elapsed = 0.0;
        self.transition_target_index = None;
        self.begin_alt_tab_from_hidden(
            base_thumb_sizes,
            card_window_ids,
            outgoing_window_id,
            reverse,
        );
    }

    fn step_non_hidden_alt_tab(&mut self, reverse: bool) -> AltTabStepOutcome {
        let card_count = self.card_springs.len();
        self.hovered_index = None;

        match self.state {
            OverlayState::Closing => {
                self.state = OverlayState::Opening;
                self.slide_spring.set_target(1.0);
                self.selected_index = initial_alt_tab_index(card_count, reverse);
                self.sync_card_emphasis_targets();
                self.reveal_selected_card_in_scroll();
                AltTabStepOutcome::ReopenedFromClosing
            }
            OverlayState::Opening | OverlayState::Open => {
                self.selected_index = wrap_step_index(self.selected_index, card_count, reverse);
                self.sync_card_emphasis_targets();
                self.reveal_selected_card_in_scroll();
                AltTabStepOutcome::SteppedSelection
            }
            OverlayState::Hidden
            | OverlayState::PoppingIn
            | OverlayState::Transitioning
            | OverlayState::MinimizedWakeMask
            | OverlayState::OpeningOverview
            | OverlayState::Overview
            | OverlayState::ClosingOverview
            | OverlayState::TransitioningOverview => {
                let sizes = std::mem::take(&mut self.base_thumb_sizes);
                let ids = std::mem::take(&mut self.card_window_ids);
                let out_id = self.outgoing_window_id;
                self.begin_alt_tab_from_hidden(sizes, ids, out_id, reverse);
                AltTabStepOutcome::ReopenedFromClosing
            }
        }
    }

    fn commit(&mut self, stage_manager_enabled: bool) -> CommitOutcome {
        let target_index = self.focus_index();
        self.commit_target_index(target_index, stage_manager_enabled)
    }

    fn click_card(&mut self, clicked_index: usize, stage_manager_enabled: bool) -> CommitOutcome {
        if clicked_index >= self.card_springs.len() {
            return CommitOutcome::Ignored;
        }
        self.commit_target_index(Some(clicked_index), stage_manager_enabled)
    }

    fn commit_target_index(
        &mut self,
        target_index: Option<usize>,
        stage_manager_enabled: bool,
    ) -> CommitOutcome {
        if !matches!(self.state, OverlayState::Opening | OverlayState::Open) {
            return CommitOutcome::Ignored;
        }

        let was_idle = !self.has_active_animation();
        self.selected_index = target_index;
        self.hovered_index = None;

        if stage_manager_enabled {
            // Stage Manager Mode: enter `Transitioning` whenever a distinct target window is chosen
            // (including when `outgoing_window_id` is `None`, e.g. empty desktop, so staged or
            // minimized windows still fly in smoothly from the left strip).
            if let Some(in_idx) = target_index {
                let in_id = self.card_window_ids.get(in_idx).copied().unwrap_or(0);
                if in_id != 0 && self.outgoing_window_id != Some(in_id) {
                    self.transition_target_index = Some(in_idx);
                    self.transition_spring = Spring::new(dual_swap_spring_config(), 0.0);
                    self.transition_spring.set_target(1.0);
                    self.state = OverlayState::Transitioning;
                    return CommitOutcome::BeginDualSwap {
                        incoming_index: in_idx,
                        was_idle,
                    };
                }
            }
        } else {
            // Normal Mode: animate ONLY `incoming` with a fast subtle Pop-In (~140 ms ease-out)
            // whenever a different window (or any window when no outgoing exists) is chosen.
            if let Some(in_idx) = target_index {
                let in_id = self.card_window_ids.get(in_idx).copied().unwrap_or(0);
                if in_id != 0 && self.outgoing_window_id != Some(in_id) {
                    self.transition_target_index = Some(in_idx);
                    self.pop_in_elapsed = 0.0;
                    self.state = OverlayState::PoppingIn;
                    return CommitOutcome::BeginPopIn {
                        incoming_index: in_idx,
                        was_idle,
                    };
                }
            }
        }

        // Same window (`incoming == outgoing`) or no valid target: activate directly and close strip.
        self.state = OverlayState::Closing;
        self.slide_spring.set_target(0.0);
        CommitOutcome::DirectActivateAndClose {
            target_index,
            was_idle,
        }
    }

    fn abort_transition_to_closing(&mut self) {
        self.transition_target_index = None;
        self.transition_spring = Spring::new(dual_swap_spring_config(), 0.0);
        self.state = OverlayState::Closing;
        self.slide_spring.set_target(0.0);
    }

    /// Arms a direct Stage-Manager Dual-Swap from `Hidden` (e.g. clicking an inactive app icon
    /// on the Floating Bottom Dock while Stage Manager mode is enabled).
    fn begin_direct_dual_swap(&mut self, incoming_index: usize) {
        self.slide_spring = Spring::new(strip_slide_spring_config(), 1.0);
        self.selected_index = Some(incoming_index);
        self.hovered_index = None;
        self.transition_target_index = Some(incoming_index);
        self.transition_spring = Spring::new(dual_swap_spring_config(), 0.0);
        self.transition_spring.set_target(1.0);
        self.state = OverlayState::Transitioning;
    }

    fn cancel(&mut self) -> CancelOutcome {
        match self.state {
            OverlayState::Opening | OverlayState::Open => {
                let was_idle = !self.has_active_animation();
                self.hovered_index = None;
                self.state = OverlayState::Closing;
                self.slide_spring.set_target(0.0);
                CancelOutcome::StartClosing { was_idle }
            }
            OverlayState::Hidden
            | OverlayState::Closing
            | OverlayState::PoppingIn
            | OverlayState::Transitioning
            | OverlayState::MinimizedWakeMask
            | OverlayState::OpeningOverview
            | OverlayState::Overview
            | OverlayState::ClosingOverview
            | OverlayState::TransitioningOverview => CancelOutcome::Ignored,
        }
    }

    /// Enters GNOME-Style Overview (`OpeningOverview -> Overview`), computing the centered
    /// Workspace Card, Search Pill bar, and inner 2D spread layout, and arming the `k = 200.0` spring.
    pub fn begin_overview(&mut self, source_sizes: &[Option<(i32, i32)>]) {
        self.reset_to_hidden_clean();
        self.overview_workspace_rect =
            compute_overview_workspace_rect(self.viewport_w_dip, self.viewport_h_dip);
        self.overview_search_bar_rect =
            compute_overview_search_bar_rect(self.viewport_w_dip, self.overview_workspace_rect);
        self.overview_all_source_sizes = source_sizes.to_vec();
        self.overview_filtered_indices = (0..source_sizes.len()).collect();
        self.overview_slots = compute_overview_spread_layout(
            self.overview_workspace_rect,
            source_sizes,
            OverviewGridConfig::default(),
        );
        let count = source_sizes.len();
        self.selected_index = if count == 0 { None } else { Some(0) };
        self.hovered_index = None;

        self.card_springs.clear();
        self.card_springs.reserve(count);
        let focused_card = self.overview_focused_card_index();
        let emphasis_cfg = card_emphasis_spring_config();
        for idx in 0..count {
            let mut sp = Spring::new(emphasis_cfg, 0.0);
            sp.set_target(target_overview_emphasis(idx, focused_card));
            self.card_springs.push(sp);
        }

        self.overview_spring = Spring::new(overview_open_spring_config(), 0.0);
        self.overview_spring.set_target(1.0);
        self.overview_relayout_spring = Spring::new(overview_relayout_spring_config(), 1.0);
        self.dock_current_scales = vec![1.0; count];
        self.dock_target_scales = vec![1.0; count];
        self.state = OverlayState::OpeningOverview;
    }

    /// Updates the filtered card set for live search and triggers a smooth centered re-layout
    /// inside the Workspace Card (`overview_relayout_spring: 0.0 -> 1.0`).
    pub fn apply_overview_filter(&mut self, matching_card_indices: Vec<usize>) {
        if !self.state.is_overview_interactive() {
            return;
        }
        let prev_focused_card = self.overview_focused_card_index();
        self.hovered_index = None;

        let filtered_sizes: Vec<Option<(i32, i32)>> = matching_card_indices
            .iter()
            .map(|&card_idx| {
                self.overview_all_source_sizes
                    .get(card_idx)
                    .copied()
                    .flatten()
            })
            .collect();

        self.overview_filtered_indices = matching_card_indices;
        self.overview_slots = compute_overview_spread_layout(
            self.overview_workspace_rect,
            &filtered_sizes,
            OverviewGridConfig::default(),
        );

        self.selected_index = if self.overview_filtered_indices.is_empty() {
            None
        } else if let Some(prev_card) = prev_focused_card {
            self.overview_filtered_indices
                .iter()
                .position(|&idx| idx == prev_card)
                .or(Some(0))
        } else {
            Some(0)
        };

        self.overview_relayout_spring = Spring::new(overview_relayout_spring_config(), 0.0);
        self.overview_relayout_spring.set_target(1.0);
        self.sync_overview_emphasis_targets();
    }

    /// Smoothly closes Fullscreen Overview (`OpeningOverview | Overview -> ClosingOverview`).
    pub fn close_overview(&mut self) -> bool {
        if !self.state.is_overview_interactive() {
            return false;
        }
        self.hovered_index = None;
        for sp in &mut self.card_springs {
            sp.set_target(0.0);
        }
        for tgt in &mut self.dock_target_scales {
            *tgt = 1.0;
        }
        self.overview_handoff_to_alt_tab = false;
        self.overview_spring.config = overview_open_spring_config();
        self.overview_spring.set_target(0.0);
        self.state = OverlayState::ClosingOverview;
        true
    }

    /// Smoothly closes Overview (`OpeningOverview | Overview | ClosingOverview -> ClosingOverview`)
    /// with a brisk critically damped spring (`k = 360.0`) and marks a seamless handoff into the
    /// Alt+Tab Floating Dock (left strip) without `SW_HIDE` once Overview finishes zooming in.
    pub fn close_overview_for_alt_tab(&mut self) -> bool {
        if !matches!(
            self.state,
            OverlayState::OpeningOverview
                | OverlayState::Overview
                | OverlayState::ClosingOverview
        ) {
            return false;
        }
        self.hovered_index = None;
        for sp in &mut self.card_springs {
            sp.set_target(0.0);
        }
        for tgt in &mut self.dock_target_scales {
            *tgt = 1.0;
        }
        self.overview_handoff_to_alt_tab = true;
        self.overview_spring.config = overview_close_to_strip_spring_config();
        self.overview_spring.set_target(0.0);
        self.state = OverlayState::ClosingOverview;
        true
    }

    /// Cancels a pending `Overview -> Alt+Tab` handoff while keeping `ClosingOverview` running
    /// cleanly to `Hidden`.
    pub fn cancel_overview_handoff_to_alt_tab(&mut self) {
        self.overview_handoff_to_alt_tab = false;
        self.overview_spring.config = overview_open_spring_config();
    }

    /// Smoothly reverses an in-flight `ClosingOverview` back to `OpeningOverview`.
    pub fn reopen_overview_from_closing(&mut self) -> bool {
        if self.state != OverlayState::ClosingOverview {
            return false;
        }
        self.overview_handoff_to_alt_tab = false;
        self.overview_spring.config = overview_open_spring_config();
        self.state = OverlayState::OpeningOverview;
        self.overview_spring.set_target(1.0);
        self.sync_overview_emphasis_targets();
        true
    }

    pub fn set_overview_hovered_index(&mut self, new_hover: Option<usize>) -> bool {
        let clamped = new_hover.filter(|&i| i < self.overview_slots.len());
        if self.hovered_index == clamped {
            return false;
        }
        self.hovered_index = clamped;
        self.sync_overview_emphasis_targets();
        true
    }

    pub fn navigate_overview(&mut self, direction: GridDirection) -> bool {
        if !self.state.is_overview_interactive() {
            return false;
        }
        self.hovered_index = None;
        let next = navigate_overview_grid(&self.overview_slots, self.selected_index, direction);
        if next.is_none() {
            return false;
        }
        self.selected_index = next;
        self.sync_overview_emphasis_targets();
        true
    }

    pub fn begin_overview_transition(&mut self, incoming_card_index: usize) -> Option<usize> {
        if !self.state.is_overview_interactive()
            || incoming_card_index >= self.overview_all_source_sizes.len()
        {
            return None;
        }
        self.selected_index = self
            .overview_filtered_indices
            .iter()
            .position(|&idx| idx == incoming_card_index);
        self.hovered_index = None;
        self.overview_transition_target = Some(incoming_card_index);
        self.overview_transition_spring = Spring::new(overview_select_spring_config(), 0.0);
        self.overview_transition_spring.set_target(1.0);
        self.state = OverlayState::TransitioningOverview;
        Some(incoming_card_index)
    }

    fn sync_overview_emphasis_targets(&mut self) {
        let focused_card = self.overview_focused_card_index();
        for (card_idx, sp) in self.card_springs.iter_mut().enumerate() {
            sp.set_target(target_overview_emphasis(card_idx, focused_card));
        }
    }

    pub fn begin_minimized_wake_mask(&mut self) {
        self.reset_to_hidden_clean();
        self.state = OverlayState::MinimizedWakeMask;
    }

    pub fn reset_to_hidden_immediate(&mut self) {
        self.reset_to_hidden_clean();
    }

    fn reset_to_hidden_clean(&mut self) {
        self.state = OverlayState::Hidden;
        self.slide_spring = Spring::new(strip_slide_spring_config(), 0.0);
        self.scroll_spring = Spring::new(smooth_scroll_spring_config(), 0.0);
        self.transition_spring = Spring::new(dual_swap_spring_config(), 0.0);
        self.pop_in_elapsed = 0.0;
        self.overview_spring = Spring::new(overview_open_spring_config(), 0.0);
        self.overview_relayout_spring = Spring::new(overview_relayout_spring_config(), 1.0);
        self.overview_transition_spring = Spring::new(overview_select_spring_config(), 0.0);
        self.card_springs.clear();
        self.base_thumb_sizes.clear();
        self.card_window_ids.clear();
        self.overview_all_source_sizes.clear();
        self.overview_filtered_indices.clear();
        self.overview_slots.clear();
        self.dock_current_scales.clear();
        self.dock_target_scales.clear();
        self.outgoing_window_id = None;
        self.transition_target_index = None;
        self.overview_transition_target = None;
        self.overview_handoff_to_alt_tab = false;
        self.emphases_scratch.clear();
        self.selected_index = None;
        self.hovered_index = None;
    }

    fn tick(&mut self, dt: f32) -> TickOutcome {
        if !self.has_active_animation() {
            return TickOutcome::Idle;
        }

        if self.state == OverlayState::TransitioningOverview {
            self.overview_transition_spring.step(dt);
            let t = self.overview_transition_spring.position();
            if t >= DUAL_SWAP_COMPLETE_PROGRESS
                || self
                    .overview_transition_spring
                    .is_settled(DUAL_SWAP_SETTLE_POS_EPS, SETTLE_VEL_EPS)
            {
                let incoming_index = self.overview_transition_target;
                self.reset_to_hidden_clean();
                return TickOutcome::CompletedOverviewTransition { incoming_index };
            }
            return TickOutcome::AnimatingOverviewTransition(t);
        }

        if matches!(
            self.state,
            OverlayState::OpeningOverview
                | OverlayState::Overview
                | OverlayState::ClosingOverview
        ) {
            if matches!(
                self.state,
                OverlayState::OpeningOverview | OverlayState::ClosingOverview
            ) {
                self.overview_spring.step(dt);
            }

            self.overview_relayout_spring.step(dt);
            if self
                .overview_relayout_spring
                .is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS)
            {
                self.overview_relayout_spring.snap_to_target();
            }

            self.step_dock_magnification(dt);

            for sp in &mut self.card_springs {
                sp.step(dt);
                if sp.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS) {
                    sp.snap_to_target();
                }
            }

            return match self.state {
                OverlayState::ClosingOverview => {
                    if self.overview_handoff_to_alt_tab {
                        if self.overview_spring.position() <= OVERVIEW_HANDOFF_CLOSE_EPS
                            || self
                                .overview_spring
                                .is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS)
                        {
                            self.reset_to_hidden_clean();
                            TickOutcome::SettledOverviewToAltTab
                        } else {
                            TickOutcome::AnimatingOverview(self.overview_spring.position())
                        }
                    } else if self
                        .overview_spring
                        .is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS)
                    {
                        self.reset_to_hidden_clean();
                        TickOutcome::SettledOverviewHidden
                    } else {
                        TickOutcome::AnimatingOverview(self.overview_spring.position())
                    }
                }
                OverlayState::OpeningOverview => {
                    if self
                        .overview_spring
                        .is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS)
                    {
                        self.overview_spring.snap_to_target();
                        self.state = OverlayState::Overview;
                        if self.has_active_animation() {
                            TickOutcome::AnimatingOverview(1.0)
                        } else {
                            TickOutcome::SettledOverview
                        }
                    } else {
                        TickOutcome::AnimatingOverview(self.overview_spring.position())
                    }
                }
                OverlayState::Overview => {
                    if self.has_active_animation() {
                        TickOutcome::AnimatingOverview(1.0)
                    } else {
                        TickOutcome::SettledOverview
                    }
                }
                _ => TickOutcome::Idle,
            };
        }

        if self.state == OverlayState::MinimizedWakeMask {
            return TickOutcome::AnimatingWakeMask;
        }

        if self.state == OverlayState::PoppingIn {
            self.pop_in_elapsed += dt.max(0.0);
            let u = (self.pop_in_elapsed / POP_IN_DURATION_SECS).clamp(0.0, 1.0);
            let t = ease_out_cubic(u);
            if t >= DUAL_SWAP_COMPLETE_PROGRESS || u >= 1.0 {
                let incoming_index = self.transition_target_index;
                self.reset_to_hidden_clean();
                return TickOutcome::CompletedPopIn { incoming_index };
            }
            return TickOutcome::AnimatingPopIn(t);
        }

        if self.state == OverlayState::Transitioning {
            self.transition_spring.step(dt);
            let t = self.transition_spring.position();
            if t >= DUAL_SWAP_COMPLETE_PROGRESS
                || self
                    .transition_spring
                    .is_settled(DUAL_SWAP_SETTLE_POS_EPS, SETTLE_VEL_EPS)
            {
                let incoming_index = self.transition_target_index;
                self.reset_to_hidden_clean();
                return TickOutcome::CompletedDualSwap { incoming_index };
            }
            return TickOutcome::AnimatingDualSwap(t);
        }

        if self.state.is_strip_slide_animating() {
            self.slide_spring.step(dt);
        }

        self.clamp_current_scroll_target();
        self.scroll_spring.step(dt);
        if self
            .scroll_spring
            .is_settled(SCROLL_SETTLE_POS_EPS, SCROLL_SETTLE_VEL_EPS)
        {
            self.scroll_spring.snap_to_target();
        }

        for sp in &mut self.card_springs {
            sp.step(dt);
            if sp.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS) {
                sp.snap_to_target();
            }
        }

        match self.state {
            OverlayState::Closing => {
                if self.slide_spring.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS) {
                    self.reset_to_hidden_clean();
                    TickOutcome::SettledHidden
                } else {
                    TickOutcome::AnimatingStrip(self.slide_spring.position())
                }
            }
            OverlayState::Opening => {
                if self.slide_spring.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS) {
                    self.slide_spring.snap_to_target();
                    self.state = OverlayState::Open;
                    if self.has_active_animation() {
                        TickOutcome::AnimatingStrip(1.0)
                    } else {
                        TickOutcome::SettledOpen
                    }
                } else {
                    TickOutcome::AnimatingStrip(self.slide_spring.position())
                }
            }
            OverlayState::Open => {
                if self.has_active_animation() {
                    TickOutcome::AnimatingStrip(1.0)
                } else {
                    TickOutcome::SettledOpen
                }
            }
            OverlayState::Hidden
            | OverlayState::PoppingIn
            | OverlayState::Transitioning
            | OverlayState::MinimizedWakeMask
            | OverlayState::OpeningOverview
            | OverlayState::Overview
            | OverlayState::ClosingOverview
            | OverlayState::TransitioningOverview => TickOutcome::Idle,
        }
    }
}

impl Default for OverlayController {
    fn default() -> Self {
        Self::new()
    }
}

/// Lightweight per-segment VSync telemetry tracker logged at `DEBUG` when springs settle
/// or a transition completes (`frame_count`, `elapsed_ms`, and average `fps`).
#[derive(Debug, Clone, Copy)]
struct AnimPerfTracker {
    phase: &'static str,
    started_at: Instant,
    frame_count: u32,
}

impl AnimPerfTracker {
    fn start(phase: &'static str, started_at: Instant) -> Self {
        Self {
            phase,
            started_at,
            frame_count: 0,
        }
    }

    #[inline]
    fn record_frame(&mut self) {
        self.frame_count = self.frame_count.saturating_add(1);
    }

    fn emit_and_finish(self, outcome: &'static str) {
        let elapsed_secs = self.started_at.elapsed().as_secs_f64();
        let elapsed_ms = elapsed_secs * 1000.0;
        let fps = if elapsed_secs > 0.000_1 && self.frame_count > 0 {
            (self.frame_count as f64) / elapsed_secs
        } else {
            0.0
        };
        // Aggregated once per animation (never per frame) so instrumentation stays off the
        // render loop's critical path.
        let thumb_stats = crate::win32::thumbnail::take_thumbnail_update_stats();
        tracing::debug!(
            phase = self.phase,
            outcome,
            frame_count = self.frame_count,
            elapsed_ms = format_args!("{elapsed_ms:.2}"),
            fps = format_args!("{fps:.1}"),
            thumb_updates = thumb_stats.updates,
            thumb_update_failures = thumb_stats.failures,
            thumb_size_queries = thumb_stats.size_queries,
            thumb_dwm_ms = format_args!("{:.2}", thumb_stats.dwm_micros as f64 / 1000.0),
            "VSync animation settled"
        );
    }
}

/// Single outgoing desktop window flying simultaneously to the left strip during Stage-Manager Dual-Swap.
/// Owns its `DwmThumbnail` via RAII so dropping `ActiveDualSwap` cleanly unregisters every handle.
struct OutgoingSwapWindow {
    hwnd: HWND,
    thumb: Option<DwmThumbnail>,
    start_rect_px: RECT,
    target_strip_rect_px: RECT,
}

/// Active Stage-Manager Dual-Swap session running inside the permanent `rcWork` overlay.
/// Animates all visible outgoing desktop windows simultaneously to the left strip (registered
/// back-to-front in reverse Z-order) and optionally expands `incoming` on top when staged/minimized.
struct ActiveDualSwap {
    incoming_hwnd: HWND,
    animate_incoming: bool,
    outgoing_windows: Vec<OutgoingSwapWindow>,
    incoming_card_index: usize,
    incoming_start_px: RECT,
    incoming_end_px: RECT,
}

/// Active Normal Mode subtle Pop-In session (`stage_manager_enabled == false`) running inside
/// the permanent `rcWork` overlay: animates ONLY `incoming` (`0.97 -> 1.0` scale, `60 -> 255`
/// opacity) while rapidly fading out the remaining Floating Dock strip cards.
struct ActivePopIn {
    incoming_hwnd: HWND,
    incoming_card_index: usize,
    target_rect_px: RECT,
    strip_layouts: Vec<CardLayoutDip>,
    strip_slide_x_dip: f32,
    strip_start_alpha: f32,
    strip_selected_index: Option<usize>,
    strip_focus_index: Option<usize>,
}

/// Active dark wake mask (`OverlayState::MinimizedWakeMask`) covering `target_rect` while a
/// newly restored minimized window (`IsIconic`) wakes its GPU surface behind the overlay:
/// - `0..=180 ms`: solid `#18181B` (`alpha = 1.0`).
/// - `180..=270 ms`: smooth cubic ease-out fade from `1.0` to `0.0`.
/// Restores `DWMWA_TRANSITIONS_FORCEDISABLED = false` unconditionally on drop.
struct ActiveWakeMask {
    hwnd: HWND,
    target_rect: RECT,
    is_maximized: bool,
    start_time: Instant,
}

impl Drop for ActiveWakeMask {
    fn drop(&mut self) {
        set_dwm_transitions_disabled(self.hwnd, false);
    }
}

/// Snapshot of an Overview card's starting geometry and searchable metadata inside `rcWork`.
#[derive(Debug, Clone)]
struct OverviewCardStart {
    start_rect_px: RECT,
    relayout_from_px: RECT,
    was_visible_before_filter: bool,
    is_offscreen_or_minimized: bool,
    search_title_lower: String,
    search_class_lower: String,
}

/// Pending `Alt+Tab` / `Alt+Shift+Tab` (or 3-finger swipe) handoff queued while Overview
/// smoothly finishes `ClosingOverview`, so the overlay never flashes or hides to the desktop.
#[derive(Debug, Clone, Copy)]
struct PendingAltTabFromOverview {
    reverse: bool,
    extra_steps: isize,
    commit_on_open: bool,
}

/// Active GNOME-Style Overview window-selection zoom (`TransitioningOverview`) running inside
/// the permanent `rcWork` overlay.
struct ActiveOverviewTransition {
    incoming_index: usize,
    incoming_hwnd: HWND,
    incoming_was_minimized: bool,
    stage_old_siblings_hwnds: Vec<HWND>,
    start_rects_px: Vec<RECT>,
    end_rects_px: Vec<RECT>,
    start_opacities: Vec<u8>,
    fade_out_sibling: Vec<bool>,
    was_visible: Vec<bool>,
    start_canvas_alpha: f32,
    workspace_rect_dip: D2D_RECT_F,
}

/// Shared Stage-Manager off-screen window registry accessible from:
/// - the main UI thread (`ShellApp`),
/// - `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` auto-unstage callback,
/// - `SetConsoleCtrlHandler` (`Ctrl+C` / `CTRL_CLOSE_EVENT`) emergency restore handler,
/// - `WM_CLOSE` / `WM_DESTROY` / `WM_QUERYENDSESSION`, and
/// - the process-wide panic hook.
static STAGED_WINDOWS: OnceLock<Mutex<HashMap<isize, StagedWindow>>> = OnceLock::new();
static MAIN_UI_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static INSTALL_PANIC_HOOK_ONCE: Once = Once::new();

fn staged_windows_mutex() -> &'static Mutex<HashMap<isize, StagedWindow>> {
    STAGED_WINDOWS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PersistedStagedEntry {
    hwnd: isize,
    pid: u32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    was_maximized: bool,
}

fn staged_state_json_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("APPDATA").filter(|v| !v.is_empty()))?;
    Some(PathBuf::from(base).join("lyco-shell").join("staged_state.json"))
}

fn serialize_staged_entries_json(entries: &[PersistedStagedEntry]) -> String {
    let mut out = String::from("[\n");
    for (idx, e) in entries.iter().enumerate() {
        let comma = if idx + 1 < entries.len() { "," } else { "" };
        out.push_str(&format!(
            "  {{\"hwnd\":{},\"pid\":{},\"left\":{},\"top\":{},\"right\":{},\"bottom\":{},\"was_maximized\":{}}}{}\n",
            e.hwnd, e.pid, e.left, e.top, e.right, e.bottom, e.was_maximized, comma
        ));
    }
    out.push(']');
    out
}

fn parse_staged_entries_json(raw: &str) -> Vec<PersistedStagedEntry> {
    let mut entries = Vec::new();
    let mut rest = raw;
    while let Some(start) = rest.find('{') {
        let after_start = &rest[start + 1..];
        let Some(end) = after_start.find('}') else {
            break;
        };
        let body = &after_start[..end];
        rest = &after_start[end + 1..];

        let mut hwnd = None;
        let mut pid = None;
        let mut left = None;
        let mut top = None;
        let mut right = None;
        let mut bottom = None;
        let mut was_maximized = false;

        for pair in body.split(',') {
            let Some((k_raw, v_raw)) = pair.split_once(':') else {
                continue;
            };
            let key = k_raw.trim().trim_matches('"');
            let val = v_raw.trim().trim_matches('"');
            match key {
                "hwnd" => hwnd = val.parse::<isize>().ok(),
                "pid" => pid = val.parse::<u32>().ok(),
                "left" => left = val.parse::<i32>().ok(),
                "top" => top = val.parse::<i32>().ok(),
                "right" => right = val.parse::<i32>().ok(),
                "bottom" => bottom = val.parse::<i32>().ok(),
                "was_maximized" => was_maximized = val == "true",
                _ => {}
            }
        }

        if let (Some(hwnd), Some(pid), Some(left), Some(top), Some(right), Some(bottom)) =
            (hwnd, pid, left, top, right, bottom)
        {
            entries.push(PersistedStagedEntry {
                hwnd,
                pid,
                left,
                top,
                right,
                bottom,
                was_maximized,
            });
        }
    }
    entries
}

fn clear_persisted_staged_state() {
    if let Some(path) = staged_state_json_path() {
        let _ = fs::remove_file(path);
    }
}

fn persist_staged_state(map: &HashMap<isize, StagedWindow>) {
    let Some(path) = staged_state_json_path() else {
        return;
    };
    if map.is_empty() {
        let _ = fs::remove_file(&path);
        return;
    }

    let mut entries = Vec::with_capacity(map.len());
    for (&hwnd_raw, saved) in map {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let mut pid: u32 = 0;
        // SAFETY: Read-only query for owning process ID.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            continue;
        }
        entries.push(PersistedStagedEntry {
            hwnd: hwnd_raw,
            pid,
            left: saved.window_rect.left,
            top: saved.window_rect.top,
            right: saved.window_rect.right,
            bottom: saved.window_rect.bottom,
            was_maximized: saved.was_maximized,
        });
    }

    if entries.is_empty() {
        let _ = fs::remove_file(&path);
        return;
    }

    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let json = serialize_staged_entries_json(&entries);
    let tmp_path = path.with_extension("json.tmp");
    if fs::write(&tmp_path, &json).is_ok() {
        if fs::rename(&tmp_path, &path).is_err() {
            let _ = fs::write(&path, &json);
            let _ = fs::remove_file(&tmp_path);
        }
    } else {
        let _ = fs::write(&path, &json);
    }
}

/// Recovers any windows left recorded in `%LOCALAPPDATA%\lyco-shell\staged_state.json`
/// (e.g. after a previous crash or force-kill), verifying both `IsWindow(hwnd)` and matching
/// `GetWindowThreadProcessId == pid` to prevent HWND reuse hazards, then clears the file.
pub fn recover_persisted_staged_windows() -> usize {
    let Some(path) = staged_state_json_path() else {
        return 0;
    };
    let Ok(contents) = fs::read_to_string(&path) else {
        return 0;
    };
    let entries = parse_staged_entries_json(&contents);
    clear_persisted_staged_state();

    if entries.is_empty() {
        return 0;
    }

    let self_pid = std::process::id();
    let mut recovered = 0usize;

    for entry in entries {
        if entry.hwnd == 0 || entry.pid == 0 || entry.pid == self_pid {
            continue;
        }
        let hwnd = HWND(entry.hwnd as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            continue;
        }
        let mut actual_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut actual_pid));
        }
        if actual_pid != entry.pid {
            tracing::debug!(
                ?hwnd,
                expected_pid = entry.pid,
                actual_pid,
                "Skipped stale staged_state.json entry (HWND reused by different PID)"
            );
            continue;
        }
        if should_keep_hands_off(hwnd) {
            continue;
        }

        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        if !unsafe { IsIconic(hwnd) }.as_bool() {
            if let Err(err) = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    entry.left,
                    entry.top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            } {
                tracing::debug!(
                    ?hwnd,
                    error = %err,
                    "SetWindowPos failed while recovering persisted staged window"
                );
            }
            if entry.was_maximized && !unsafe { IsZoomed(hwnd) }.as_bool() {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
                }
            }
        }
        recovered += 1;
    }

    if recovered > 0 {
        tracing::info!(
            recovered,
            "Recovered staged windows from previous staged_state.json"
        );
    }
    recovered
}

/// Centralized graceful cleanup restoring every window currently tracked in Stage Manager
/// as well as any leftover entries in `staged_state.json`. Safe to call from `WM_CLOSE`,
/// `WM_DESTROY`, `WM_QUERYENDSESSION`, `Ctrl+C`, panic hook, and normal shutdown.
pub fn restore_all_staged_windows() -> usize {
    let mut restored = 0usize;
    if let Ok(mut map) = staged_windows_mutex().lock() {
        restored += unstage_all_windows(&mut map);
    }
    restored += recover_persisted_staged_windows();
    clear_persisted_staged_state();
    restored
}

/// Installs a one-time process panic hook that restores all staged windows and the native
/// Windows Taskbar as a last-resort safety net on uncaught panics before delegating to the
/// previous panic hook. Caught/recoverable FFI panics skip tray & taskbar teardown.
fn install_cleanup_panic_hook() {
    INSTALL_PANIC_HOOK_ONCE.call_once(|| {
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic_info| {
            if !win32::is_inside_caught_ffi() {
                let _ = restore_all_staged_windows();
                dock::emergency_restore_windows_taskbar();
                tray::emergency_remove_tray_icon();
            }
            prev_hook(panic_info);
        }));
    });
}

fn rects_intersect(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

unsafe extern "system" fn enum_monitor_work_rects_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        let rects = unsafe { &mut *(lparam.0 as *mut Vec<RECT>) };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
            rects.push(mi.rcWork);
        }
        BOOL(1)
    }));
    outcome.unwrap_or(BOOL(0))
}

struct OffscreenRescueContext {
    self_pid: u32,
    monitor_work_rects: Vec<RECT>,
    primary_work: RECT,
    rescued_count: usize,
}

unsafe extern "system" fn rescue_offscreen_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 == 0 || hwnd.is_invalid() {
            return BOOL(1);
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut OffscreenRescueContext) };

        // Strictly ONLY visible, non-minimized windows — NEVER call SW_SHOW on hidden windows.
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 || pid == ctx.self_pid {
            return BOOL(1);
        }

        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }

        // Exclude system shell/desktop classes and protected fullscreen games (`GenshinImpact.exe`).
        let class_lower = query_window_class_name_lower(hwnd);
        if matches!(
            class_lower.as_str(),
            "progman"
                | "workerw"
                | "shell_traywnd"
                | "shell_secondarytraywnd"
                | "windows.ui.core.corewindow"
        ) {
            return BOOL(1);
        }
        if should_keep_hands_off(hwnd) {
            return BOOL(1);
        }

        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
            return BOOL(1);
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 || h <= 0 {
            return BOOL(1);
        }

        // Only rescue windows completely outside ALL active monitors' work areas.
        let intersects_any = ctx
            .monitor_work_rects
            .iter()
            .any(|&work| rects_intersect(rc, work));
        if intersects_any {
            return BOOL(1);
        }

        let work = ctx.primary_work;
        let work_w = (work.right - work.left).max(1);
        let work_h = (work.bottom - work.top).max(1);
        let new_left = work.left + ((work_w - w) / 2).max(0);
        let new_top = work.top + ((work_h - h) / 2).max(0);

        if let Err(err) = unsafe {
            SetWindowPos(
                hwnd,
                None,
                new_left,
                new_top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        } {
            tracing::debug!(
                ?hwnd,
                error = %err,
                "SetWindowPos failed while rescuing off-screen window"
            );
        } else {
            ctx.rescued_count += 1;
            tracing::info!(
                ?hwnd,
                old_left = rc.left,
                old_top = rc.top,
                new_left,
                new_top,
                "Rescued off-screen visible window back to primary monitor"
            );
        }

        BOOL(1)
    }));
    outcome.unwrap_or(BOOL(1))
}

fn rescue_visible_offscreen_user_windows(primary_work: RECT) -> usize {
    let mut monitor_work_rects = Vec::new();
    // SAFETY: Enumerates active display monitors into stack-owned `monitor_work_rects`.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor_work_rects_proc),
            LPARAM((&mut monitor_work_rects as *mut Vec<RECT>) as isize),
        )
    };
    if monitor_work_rects.is_empty() {
        monitor_work_rects.push(primary_work);
    }

    let mut ctx = OffscreenRescueContext {
        self_pid: std::process::id(),
        monitor_work_rects,
        primary_work,
        rescued_count: 0,
    };

    // SAFETY: Synchronous `EnumWindows` over live stack-allocated `ctx`.
    let _ = unsafe {
        EnumWindows(
            Some(rescue_offscreen_windows_proc),
            LPARAM((&mut ctx as *mut OffscreenRescueContext) as isize),
        )
    };
    ctx.rescued_count
}

/// RAII handle owning the lifecycle of `STAGED_WINDOWS`; guarantees `restore_all_staged_windows`
/// runs on drop as a final safety net so no window is ever left off-screen.
struct StagedWindowsGuard;

impl StagedWindowsGuard {
    fn new() -> Self {
        let _ = staged_windows_mutex();
        Self
    }

    fn stage(&self, hwnd: HWND, monitor_rect: RECT) {
        if let Ok(mut map) = staged_windows_mutex().lock() {
            stage_window_offscreen(hwnd, monitor_rect, &mut map);
            persist_staged_state(&map);
        }
    }

    fn unstage(&self, hwnd: HWND) -> bool {
        if let Ok(mut map) = staged_windows_mutex().lock() {
            let changed = unstage_window(hwnd, &mut map);
            if changed {
                persist_staged_state(&map);
            }
            changed
        } else {
            false
        }
    }

    fn unstage_all(&self) -> usize {
        let restored = if let Ok(mut map) = staged_windows_mutex().lock() {
            unstage_all_windows(&mut map)
        } else {
            0
        };
        clear_persisted_staged_state();
        restored
    }

    fn get_rect(&self, hwnd: HWND) -> Option<RECT> {
        staged_windows_mutex()
            .lock()
            .ok()
            .and_then(|map| {
                map.get(&(hwnd.0 as isize))
                    .map(|s| s.thumbnail_target_rect)
            })
    }

    fn len(&self) -> usize {
        staged_windows_mutex()
            .lock()
            .map(|map| map.len())
            .unwrap_or(0)
    }
}

impl Drop for StagedWindowsGuard {
    fn drop(&mut self) {
        let _ = restore_all_staged_windows();
    }
}

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const OBJID_WINDOW: i32 = 0;
const CHILDID_SELF: i32 = 0;
const MINIMIZE_FALLBACK_SUPPRESS_WINDOW: Duration = Duration::from_millis(350);

thread_local! {
    static LAST_MINIMIZE_TIME: Cell<Option<Instant>> = const { Cell::new(None) };
}

type WinEventProc = unsafe extern "system" fn(
    h_win_event_hook: *mut c_void,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    id_event_thread: u32,
    dwms_event_time: u32,
);

/// RAII guard for `SetWinEventHook` (`EVENT_SYSTEM_FOREGROUND`, `EVENT_SYSTEM_MINIMIZESTART`,
/// `EVENT_SYSTEM_MINIMIZEEND`, and `EVENT_OBJECT_LOCATIONCHANGE`) on the main UI message loop thread:
/// - Automatically unstages any staged window activated or restored externally (Taskbar click,
///   `Win+E`, `Ctrl+Shift+Esc`, etc.) and clamps stranded off-screen windows back into view.
/// - Suppresses Windows' automatic Z-order fallback when the user minimizes the active window
///   (within 350 ms of `EVENT_SYSTEM_MINIMIZESTART`), redirecting focus to the desktop instead.
/// - Notifies the Floating Bottom Dock on foreground/location/minimize changes for Intellihide.
/// - Calls `UnhookWinEvent` for all hooks on drop.
struct ForegroundWinEventHookGuard {
    foreground_hook: *mut c_void,
    minimize_hook: *mut c_void,
    minimize_end_hook: *mut c_void,
    location_hook: *mut c_void,
}

impl ForegroundWinEventHookGuard {
    fn install() -> Self {
        windows::core::link!("user32.dll" "system" fn SetWinEventHook(
            eventmin: u32,
            eventmax: u32,
            hmodwineventproc: *mut c_void,
            pfnwineventproc: Option<WinEventProc>,
            idprocess: u32,
            idthread: u32,
            dwflags: u32,
        ) -> *mut c_void);

        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        // SAFETY: Registers out-of-context WinEvent hooks on the current UI thread's message loop.
        let foreground_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(foreground_win_event_proc),
                0,
                0,
                flags,
            )
        };
        let minimize_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_MINIMIZESTART,
                EVENT_SYSTEM_MINIMIZESTART,
                null_mut(),
                Some(foreground_win_event_proc),
                0,
                0,
                flags,
            )
        };
        let minimize_end_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_MINIMIZEEND,
                EVENT_SYSTEM_MINIMIZEEND,
                null_mut(),
                Some(foreground_win_event_proc),
                0,
                0,
                flags,
            )
        };
        let location_hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                null_mut(),
                Some(foreground_win_event_proc),
                0,
                0,
                flags,
            )
        };

        if foreground_hook.is_null() {
            tracing::warn!("SetWinEventHook(EVENT_SYSTEM_FOREGROUND) returned null; external auto-unstage disabled");
        } else {
            tracing::debug!("Installed EVENT_SYSTEM_FOREGROUND auto-unstage WinEvent hook");
        }
        if minimize_hook.is_null() {
            tracing::warn!("SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART) returned null; minimize fallback filter disabled");
        } else {
            tracing::debug!("Installed EVENT_SYSTEM_MINIMIZESTART fallback-filter WinEvent hook");
        }
        if minimize_end_hook.is_null() {
            tracing::warn!("SetWinEventHook(EVENT_SYSTEM_MINIMIZEEND) returned null; taskbar restore clamp disabled");
        } else {
            tracing::debug!("Installed EVENT_SYSTEM_MINIMIZEEND taskbar-restore clamp WinEvent hook");
        }
        if location_hook.is_null() {
            tracing::warn!("SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE) returned null; Dock drag Intellihide fallback active");
        } else {
            tracing::debug!("Installed EVENT_OBJECT_LOCATIONCHANGE Dock Intellihide WinEvent hook");
        }

        Self {
            foreground_hook,
            minimize_hook,
            minimize_end_hook,
            location_hook,
        }
    }
}

impl Drop for ForegroundWinEventHookGuard {
    fn drop(&mut self) {
        windows::core::link!("user32.dll" "system" fn UnhookWinEvent(
            hwineventhook: *mut c_void,
        ) -> BOOL);

        if !self.location_hook.is_null() {
            let _ = unsafe { UnhookWinEvent(self.location_hook) };
            self.location_hook = null_mut();
            tracing::debug!("Unhooked EVENT_OBJECT_LOCATIONCHANGE WinEvent hook");
        }
        if !self.minimize_end_hook.is_null() {
            // SAFETY: Unhooks the handle returned by `SetWinEventHook` on this same thread.
            let _ = unsafe { UnhookWinEvent(self.minimize_end_hook) };
            self.minimize_end_hook = null_mut();
            tracing::debug!("Unhooked EVENT_SYSTEM_MINIMIZEEND WinEvent hook");
        }
        if !self.minimize_hook.is_null() {
            // SAFETY: Unhooks the handle returned by `SetWinEventHook` on this same thread.
            let _ = unsafe { UnhookWinEvent(self.minimize_hook) };
            self.minimize_hook = null_mut();
            tracing::debug!("Unhooked EVENT_SYSTEM_MINIMIZESTART WinEvent hook");
        }
        if !self.foreground_hook.is_null() {
            // SAFETY: Unhooks the handle returned by `SetWinEventHook` on this same thread.
            let _ = unsafe { UnhookWinEvent(self.foreground_hook) };
            self.foreground_hook = null_mut();
            tracing::debug!("Unhooked EVENT_SYSTEM_FOREGROUND WinEvent hook");
        }
        LAST_MINIMIZE_TIME.with(|cell| cell.set(None));
    }
}

unsafe extern "system" fn foreground_win_event_proc(
    _h_win_event_hook: *mut c_void,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if id_object != OBJID_WINDOW || id_child != CHILDID_SELF || hwnd.is_invalid() {
            return;
        }

        if event == EVENT_OBJECT_LOCATIONCHANGE {
            if unsafe { GetForegroundWindow() } == hwnd {
                dock::notify_desktop_changed();
                notify_appbar_foreground_changed();
            }
            return;
        }

        if event == EVENT_SYSTEM_MINIMIZESTART {
            LAST_MINIMIZE_TIME.with(|cell| cell.set(Some(Instant::now())));
            dock::notify_desktop_changed();
            return;
        }

        if event == EVENT_SYSTEM_MINIMIZEEND {
            if let Ok(mut map) = staged_windows_mutex().try_lock() {
                if unstage_window(hwnd, &mut map) {
                    persist_staged_state(&map);
                    tracing::info!(
                        ?hwnd,
                        "Auto-unstaged window restored externally via EVENT_SYSTEM_MINIMIZEEND"
                    );
                }
            }
            clamp_window_onto_visible_screen_if_offscreen(hwnd);
            dock::notify_desktop_changed();
            return;
        }

        if event != EVENT_SYSTEM_FOREGROUND {
            return;
        }

        let mut suppressed_minimize_fallback = false;
        if let Ok(mut map) = staged_windows_mutex().try_lock() {
            if map.contains_key(&(hwnd.0 as isize)) {
                let is_minimize_fallback = LAST_MINIMIZE_TIME.with(|cell| {
                    cell.get()
                        .is_some_and(|t| t.elapsed() < MINIMIZE_FALLBACK_SUPPRESS_WINDOW)
                });

                if is_minimize_fallback {
                    suppressed_minimize_fallback = true;
                    drop(map);
                    // SAFETY: Redirects focus to the desktop shell so the off-screen staged window
                    // does not silently receive keyboard input after the user minimized the active app.
                    let desktop = unsafe { GetShellWindow() };
                    if !desktop.is_invalid() {
                        let _ = unsafe { SetForegroundWindow(desktop) };
                    }
                    tracing::debug!(
                        ?hwnd,
                        "Suppressed auto-unstage on minimize Z-order fallback; focused desktop"
                    );
                } else if unstage_window(hwnd, &mut map) {
                    persist_staged_state(&map);
                    tracing::info!(
                        ?hwnd,
                        "Auto-unstaged window activated externally via EVENT_SYSTEM_FOREGROUND"
                    );
                }
            }
        }

        if !suppressed_minimize_fallback {
            clamp_window_onto_visible_screen_if_offscreen(hwnd);
        }
        dock::notify_desktop_changed();
        notify_appbar_foreground_changed();
    }));
}

const CTRL_C_EVENT: u32 = 0;
const CTRL_BREAK_EVENT: u32 = 1;
const CTRL_CLOSE_EVENT: u32 = 2;
const CTRL_LOGOFF_EVENT: u32 = 5;
const CTRL_SHUTDOWN_EVENT: u32 = 6;

type ConsoleCtrlHandler = unsafe extern "system" fn(ctrl_type: u32) -> BOOL;

/// RAII guard registering `SetConsoleCtrlHandler` so `Ctrl+C` or closing the terminal window
/// always restores all staged windows and posts `WM_QUIT` to the main UI thread.
struct ConsoleCtrlHandlerGuard {
    registered: bool,
}

impl ConsoleCtrlHandlerGuard {
    fn install() -> Self {
        windows::core::link!("kernel32.dll" "system" fn GetCurrentThreadId() -> u32);
        windows::core::link!("kernel32.dll" "system" fn SetConsoleCtrlHandler(
            handlerroutine: Option<ConsoleCtrlHandler>,
            add: BOOL,
        ) -> BOOL);

        let tid = unsafe { GetCurrentThreadId() };
        MAIN_UI_THREAD_ID.store(tid, Ordering::SeqCst);

        // SAFETY: Registers a process-wide console control handler.
        let ok = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler_proc), BOOL(1)) }.as_bool();
        if !ok {
            tracing::warn!("SetConsoleCtrlHandler registration returned false");
        } else {
            tracing::debug!(tid, "Registered console Ctrl+C / close cleanup handler");
        }
        Self { registered: ok }
    }
}

impl Drop for ConsoleCtrlHandlerGuard {
    fn drop(&mut self) {
        MAIN_UI_THREAD_ID.store(0, Ordering::SeqCst);
        if self.registered {
            windows::core::link!("kernel32.dll" "system" fn SetConsoleCtrlHandler(
                handlerroutine: Option<ConsoleCtrlHandler>,
                add: BOOL,
            ) -> BOOL);
            // SAFETY: Balances the successful registration in `install()`.
            let _ = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler_proc), BOOL(0)) };
            self.registered = false;
        }
    }
}

unsafe extern "system" fn console_ctrl_handler_proc(ctrl_type: u32) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        match ctrl_type {
            CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
            | CTRL_SHUTDOWN_EVENT => {
                // Immediately restore all staged windows and native Windows Taskbar in case the OS
                // terminates the process right after `CTRL_CLOSE_EVENT`.
                let _ = restore_all_staged_windows();
                dock::emergency_restore_windows_taskbar();

                // Wake the main UI message loop with `WM_QUIT` for graceful RAII teardown.
                let tid = MAIN_UI_THREAD_ID.load(Ordering::SeqCst);
                if tid != 0 {
                    windows::core::link!("user32.dll" "system" fn PostThreadMessageW(
                        idthread: u32,
                        msg: u32,
                        wparam: usize,
                        lparam: isize,
                    ) -> BOOL);
                    // SAFETY: Posts `WM_QUIT` to the live UI thread's Win32 message queue.
                    let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
                }

                // Handle `Ctrl+C` / `Ctrl+Break` gracefully via `WM_QUIT` so `ShellApp` drops cleanly.
                BOOL(i32::from(matches!(ctrl_type, CTRL_C_EVENT | CTRL_BREAK_EVENT)))
            }
            _ => BOOL(0),
        }
    }));

    outcome.unwrap_or(BOOL(0))
}

/// Top-level shell runtime owning floating preview thumbnails, Stage-Manager Dual-Swap,
/// GNOME-Style Overview, `WH_KEYBOARD_LL` hook, global hotkeys, GPU pipeline,
/// and permanent `rcWork` HWND.
///
/// Field declaration order guarantees safe RAII teardown:
/// console ctrl handler & foreground WinEvent hook unhook -> staged windows restore ->
/// temporary overview nav/search hotkeys & DWM thumbnails unregister -> keyboard hook unhooks ->
/// persistent hotkeys unregister -> GPU/DirectComposition detaches -> HWND destroys -> COM uninitializes.
pub struct ShellApp {
    _console_ctrl_guard: ConsoleCtrlHandlerGuard,
    _foreground_hook: ForegroundWinEventHookGuard,
    staged_windows: StagedWindowsGuard,
    controller: OverlayController,
    stage_manager_enabled: bool,
    cards: Vec<SwitcherCard>,
    dual_swap: Option<ActiveDualSwap>,
    pop_in: Option<ActivePopIn>,
    wake_mask: Option<ActiveWakeMask>,
    captured_outgoing: Option<(HWND, RECT)>,
    layouts_buf: Vec<CardLayoutDip>,
    overview_starts: Vec<OverviewCardStart>,
    overview_items_buf: Vec<OverviewRenderItem>,
    overview_desktops: VirtualDesktopState,
    overview_desktop_pills: Vec<DesktopStripPill>,
    overview_hovered_desktop: Option<DesktopStripTarget>,
    overview_app_dock: AppDockLayout,
    overview_hovered_dock_card: Option<usize>,
    overview_search_query: String,
    overview_search_utf16: Vec<u16>,
    overview_transition: Option<ActiveOverviewTransition>,
    overview_transition_rects_buf: Vec<RECT>,
    overview_transition_opacities_buf: Vec<u8>,
    overview_nav_hotkeys: Option<OverviewNavHotkeysGuard>,
    pending_alt_tab_from_overview: Option<PendingAltTabFromOverview>,
    last_pointer_dip: Option<(f32, f32)>,
    z_order_dirty_from_commit: bool,
    perf_tracker: Option<AnimPerfTracker>,
    visibility_mode: VisibilityMode,
    appbar_guard: AppBarGuard,
    fullscreen_active: bool,
    dock_should_show: bool,
    hotzone_dwell_since: Option<Instant>,
    hover_leave_since: Option<Instant>,
    dock_vis_poll_timer_active: bool,
    _keyboard_hook: KeyboardHookGuard,
    _hotkeys: HotkeyGuard,
    renderer: GpuRenderer,
    window: OverlayWindow,
    dock: FloatingDock,
    tray: SystemTray,
    _com: ComGuard,
}

impl ShellApp {
    pub fn init() -> Result<Self, String> {
        install_cleanup_panic_hook();
        let _ = recover_persisted_staged_windows();

        let com = ComGuard::init_apartment_threaded()?;
        let gpu = SharedGpuContext::new()?;
        let placement = OverlayPlacement::for_primary_monitor()?;
        let window = OverlayWindow::create(placement)?;
        let actual_placement = window.placement();

        let mut renderer = GpuRenderer::new(
            window.hwnd(),
            actual_placement.width_px,
            actual_placement.height_px,
            actual_placement.dpi,
            Rc::clone(&gpu),
        )?;

        let _ = renderer.render_frame(0.0, &[], &[], None, None, false)?;

        let dock = FloatingDock::create(window.hwnd(), Rc::clone(&gpu))?;
        renderer.set_switcher_scrim_enabled(dock.switcher_scrim_enabled());
        let tray = SystemTray::create()?;

        let hotkeys = HotkeyGuard::register_all()?;
        let keyboard_hook = KeyboardHookGuard::install(window.hwnd())?;
        let staged_windows = StagedWindowsGuard::new();
        let foreground_hook = ForegroundWinEventHookGuard::install();
        let console_ctrl_guard = ConsoleCtrlHandlerGuard::install();

        let mut controller = OverlayController::new();
        controller.set_viewport_size_dip(
            renderer.viewport_width_dip(),
            renderer.viewport_height_dip(),
        );

        let mut app = Self {
            _console_ctrl_guard: console_ctrl_guard,
            _foreground_hook: foreground_hook,
            staged_windows,
            controller,
            stage_manager_enabled: dock.config_stage_manager_enabled(),
            cards: Vec::new(),
            dual_swap: None,
            pop_in: None,
            wake_mask: None,
            captured_outgoing: None,
            layouts_buf: Vec::new(),
            overview_starts: Vec::new(),
            overview_items_buf: Vec::new(),
            overview_desktops: VirtualDesktopState::default(),
            overview_desktop_pills: Vec::new(),
            overview_hovered_desktop: None,
            overview_app_dock: AppDockLayout::default(),
            overview_hovered_dock_card: None,
            overview_search_query: String::new(),
            overview_search_utf16: Vec::new(),
            overview_transition: None,
            overview_transition_rects_buf: Vec::new(),
            overview_transition_opacities_buf: Vec::new(),
            overview_nav_hotkeys: None,
            pending_alt_tab_from_overview: None,
            last_pointer_dip: None,
            z_order_dirty_from_commit: false,
            perf_tracker: None,
            visibility_mode: dock.config_dock_visibility(),
            appbar_guard: AppBarGuard::new(),
            fullscreen_active: false,
            dock_should_show: true,
            hotzone_dwell_since: None,
            hover_leave_since: None,
            dock_vis_poll_timer_active: false,
            _keyboard_hook: keyboard_hook,
            _hotkeys: hotkeys,
            renderer,
            window,
            dock,
            tray,
            _com: com,
        };

        // Register bottom-edge AppBar (`ABE_BOTTOM`) immediately when default mode is `AlwaysVisible`.
        app.set_visibility_mode(app.visibility_mode);
        Ok(app)
    }

    /// Switches bottom-edge dock visibility policy (`AlwaysVisible`, `AutoHideOnMaximize`, `AutoHide`),
    /// registering/unregistering `AppBarGuard` (`ABE_BOTTOM`), toggling the lightweight 50 ms poll timer,
    /// and refreshing `monitor_work_rect` + dock visibility immediately.
    pub fn set_visibility_mode(&mut self, mode: VisibilityMode) {
        self.visibility_mode = mode;
        self.hotzone_dwell_since = None;
        self.hover_leave_since = None;

        let monitor_rect = self.dock.primary_monitor_rect();

        if mode == VisibilityMode::AlwaysVisible && self.dock.is_dock_enabled() {
            let appbar_h = self.dock.appbar_height_px();
            let registered = self.appbar_guard.register(
                self.window.hwnd(),
                WM_APPBAR_CALLBACK,
                monitor_rect,
                appbar_h,
            );
            self.stop_dock_vis_poll_timer();
            tracing::info!(
                ?mode,
                registered,
                height_px = appbar_h,
                "Updated bottom-edge dock visibility mode"
            );
        } else {
            self.appbar_guard.unregister();
            if self.dock.is_dock_enabled() {
                self.start_dock_vis_poll_timer();
            } else {
                self.stop_dock_vis_poll_timer();
            }
            tracing::info!(?mode, "Updated bottom-edge dock visibility mode");
        }

        if self.controller.state() == OverlayState::Hidden {
            let _ = self.sync_work_area_while_hidden();
        }
        self.update_strip_safe_bottom_margin();

        // Apply the new policy's resting visibility immediately instead of waiting for a
        // 400 ms hover-leave grace timer when switching away from `AlwaysVisible`.
        match mode {
            VisibilityMode::AlwaysVisible => {
                self.dock_should_show = !self.fullscreen_active;
            }
            VisibilityMode::AutoHide => {
                let mut cursor_pt = POINT::default();
                let in_hotzone = unsafe { GetCursorPos(&mut cursor_pt) }.is_ok()
                    && is_cursor_in_bottom_hotzone(
                        cursor_pt,
                        monitor_rect,
                        DOCK_HOTZONE_TRIGGER_PX,
                        None,
                    );
                self.dock_should_show = !self.fullscreen_active && in_hotzone;
            }
            VisibilityMode::AutoHideOnMaximize => {
                let dock_rect = self.dock.pill_screen_rect();
                let is_max = any_window_overlapping_dock(
                    self.window.hwnd(),
                    self.dock.hwnd(),
                    dock_rect,
                    monitor_rect,
                );
                let mut cursor_pt = POINT::default();
                let in_dock_area = unsafe { GetCursorPos(&mut cursor_pt) }.is_ok()
                    && is_cursor_in_bottom_hotzone(
                        cursor_pt,
                        monitor_rect,
                        self.dock.appbar_height_px(),
                        None,
                    );
                self.dock_should_show = !self.fullscreen_active && (!is_max || in_dock_area);
            }
        }
        self.update_dock_visibility();
    }

    fn update_strip_safe_bottom_margin(&mut self) {
        let margin_dip = if self.visibility_mode == VisibilityMode::AlwaysVisible {
            let scale = self.renderer.dpi_scale().max(0.5);
            LIST_PADDING_Y_DIP + (self.dock.appbar_height_px() as f32) / scale
        } else {
            LIST_PADDING_Y_DIP
        };
        self.controller.set_safe_bottom_margin_dip(margin_dip);
    }

    fn start_dock_vis_poll_timer(&mut self) {
        if self.dock_vis_poll_timer_active {
            return;
        }
        self.dock_vis_poll_timer_active = true;
        unsafe {
            let _ = SetTimer(
                Some(self.window.hwnd()),
                TIMER_ID_NOTCH_POLL,
                NOTCH_POLL_INTERVAL_MS,
                None,
            );
        }
    }

    fn stop_dock_vis_poll_timer(&mut self) {
        if !self.dock_vis_poll_timer_active {
            return;
        }
        self.dock_vis_poll_timer_active = false;
        unsafe {
            let _ = KillTimer(Some(self.window.hwnd()), TIMER_ID_NOTCH_POLL);
        }
    }

    /// Evaluates whether the bottom-edge dock should currently be visible according to
    /// `visibility_mode`, `fullscreen_active`, foreground window state, and cursor dwell/leave timers.
    fn update_dock_visibility(&mut self) {
        let mon = self.dock.primary_monitor_rect();
        let fg_hwnd = unsafe { GetForegroundWindow() };
        let primary_fs = self.dock.is_primary_monitor_fullscreen();
        self.fullscreen_active = primary_fs;
        let dock_rect = self.dock.pill_screen_rect();
        let is_max = if self.visibility_mode == VisibilityMode::AutoHideOnMaximize {
            any_window_overlapping_dock(self.window.hwnd(), self.dock.hwnd(), dock_rect, mon)
        } else {
            false
        };
        let mut cursor_pt = POINT::default();
        let cursor = unsafe { GetCursorPos(&mut cursor_pt) }.ok().map(|()| cursor_pt);

        let in_hotzone = cursor.is_some_and(|pt| {
            is_cursor_in_bottom_hotzone(pt, mon, DOCK_HOTZONE_TRIGGER_PX, None)
        });
        let in_dock_area = cursor.is_some_and(|pt| {
            is_cursor_in_bottom_hotzone(pt, mon, self.dock.appbar_height_px(), None)
        });
        let now = Instant::now();

        let start_menu_open = self.dock.refresh_and_is_start_menu_open();
        let next_show = if start_menu_open {
            // Force-reveal the dock whenever Windows Start Menu / Search is open (never toggle
            // or auto-hide it while Start Menu is active, even over fullscreen/maximized apps).
            self.hotzone_dwell_since = None;
            self.hover_leave_since = None;
            true
        } else if self.fullscreen_active {
            self.hotzone_dwell_since = None;
            self.hover_leave_since = None;
            false
        } else {
            match self.visibility_mode {
                VisibilityMode::AlwaysVisible => {
                    self.hotzone_dwell_since = None;
                    self.hover_leave_since = None;
                    true
                }
                VisibilityMode::AutoHideOnMaximize => {
                    if !is_max {
                        self.hotzone_dwell_since = None;
                        self.hover_leave_since = None;
                        true
                    } else if in_dock_area {
                        self.hover_leave_since = None;
                        if self.dock_should_show {
                            self.hotzone_dwell_since = None;
                            true
                        } else if in_hotzone {
                            let since = *self.hotzone_dwell_since.get_or_insert(now);
                            if now.duration_since(since) >= DOCK_HOVER_DWELL_DURATION {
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
                        if self.dock_should_show {
                            let since = *self.hover_leave_since.get_or_insert(now);
                            if now.duration_since(since) >= DOCK_HOVER_LEAVE_DURATION {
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
                    if self.dock_should_show {
                        self.hotzone_dwell_since = None;
                        if in_dock_area {
                            self.hover_leave_since = None;
                            true
                        } else {
                            let since = *self.hover_leave_since.get_or_insert(now);
                            if now.duration_since(since) >= DOCK_HOVER_LEAVE_DURATION {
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
                            if now.duration_since(since) >= DOCK_HOVER_DWELL_DURATION {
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

        if next_show != self.dock_should_show {
            self.dock_should_show = next_show;
            tracing::debug!(
                mode = ?self.visibility_mode,
                should_show = next_show,
                ?fg_hwnd,
                is_max,
                in_hotzone,
                "Updated bottom-edge dock visibility"
            );
        }
        self.dock
            .set_appbar_visibility(self.visibility_mode, self.dock_should_show);
    }

    pub fn run(&mut self) -> Result<(), String> {
        tracing::info!(
            "lyco-shell ready (Floating Dock + Dual-Swap + GNOME Overview + Intellihide Bottom Dock). Alt+Tab to switch, Ctrl+Shift+Alt+S Stage Manager, Ctrl+Shift+Alt+O Overview, Ctrl+Shift+Alt+D Dock Theme, Ctrl+Shift+Alt+T Hide/Show Windows Taskbar, Ctrl+Shift+Alt+Q quit."
        );

        let mut running = true;
        let mut last_frame_time: Option<Instant> = None;

        while running {
            // Zero-idle path: block in `GetMessageW` when both Overlay and Bottom Dock springs are settled.
            if !self.controller.has_active_animation() && !self.dock.has_active_animation() {
                last_frame_time = None;
                let event = win32::wait_and_dispatch_one();
                if !self.process_pump_event(event, &mut last_frame_time)? {
                    running = false;
                }
                continue;
            }

            // Active animation path: drain all pending Win32 messages via `PeekMessageW(..., PM_REMOVE)`.
            while let Some(event) = win32::poll_and_dispatch_one() {
                if !self.process_pump_event(event, &mut last_frame_time)? {
                    running = false;
                    break;
                }
            }

            if !running {
                break;
            }

            // Coalesce high-frequency (e.g. 1000Hz) mouse moves and moving-card hover checks
            // to once per VSync frame before stepping springs.
            self.refresh_hover_under_stationary_pointer();

            let overlay_anim = self.controller.has_active_animation();
            let dock_anim = self.dock.has_active_animation();
            if !overlay_anim && !dock_anim {
                continue;
            }

            let now = Instant::now();
            let raw_dt = match last_frame_time {
                Some(prev) => (now - prev).as_secs_f32(),
                None => 0.0,
            };
            let dt = clamp_frame_dt(raw_dt);
            last_frame_time = Some(now);

            if dock_anim {
                // Share a single VSync `DwmFlush()` when overlay is also animating this frame.
                let _ = self.dock.tick_and_render(dt, !overlay_anim);
            }
            if !overlay_anim {
                continue;
            }

            match self.controller.tick(dt) {
                TickOutcome::AnimatingStrip(slide_progress) => {
                    self.controller.build_current_layouts(&mut self.layouts_buf);
                    let _ = self.renderer.render_frame(
                        slide_progress,
                        &self.cards,
                        &self.layouts_buf,
                        self.controller.selected_index(),
                        self.controller.focus_index(),
                        true,
                    )?;
                    self.record_vsync_frame();
                }
                TickOutcome::SettledOpen => {
                    self.controller.build_current_layouts(&mut self.layouts_buf);
                    let _ = self.renderer.render_frame(
                        1.0,
                        &self.cards,
                        &self.layouts_buf,
                        self.controller.selected_index(),
                        self.controller.focus_index(),
                        true,
                    )?;
                    self.record_vsync_frame();
                    self.finish_vsync_segment("settled_open", &mut last_frame_time);
                    tracing::debug!(
                        cards = self.cards.len(),
                        focus = ?self.controller.focus_index(),
                        "All dock springs settled in Open state; render loop stopped (0% CPU/GPU)"
                    );
                }
                TickOutcome::SettledHidden => {
                    self.finish_vsync_segment("settled_hidden", &mut last_frame_time);
                    crate::notch::window::notify_shell_overlay_mode(false, false);
                    self.window.hide();
                    self.dual_swap = None;
                    self.pop_in = None;
                    self.wake_mask = None;
                    self.clear_cards_and_thumbnails();
                    self.layouts_buf.clear();
                    self.last_pointer_dip = None;

                    let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
                    self.renderer.shrink_for_idle();
                    tracing::debug!(
                        "Floating dock settled in Hidden state; SW_HIDE, thumbnails unregistered, 0% CPU/GPU"
                    );
                }
                TickOutcome::AnimatingPopIn(t) => {
                    let _ = self.render_active_pop_in_step(t, true)?;
                    self.record_vsync_frame();
                }
                TickOutcome::CompletedPopIn { .. } => {
                    self.finish_vsync_segment("completed_pop_in", &mut last_frame_time);
                    self.finish_pop_in_and_hide(&mut last_frame_time)?;
                }
                TickOutcome::AnimatingDualSwap(t) => {
                    let _ = self.render_active_dual_swap_step(t, true)?;
                    self.record_vsync_frame();
                }
                TickOutcome::CompletedDualSwap { .. } => {
                    self.finish_vsync_segment("completed_dual_swap", &mut last_frame_time);
                    self.finish_dual_swap_and_hide(&mut last_frame_time)?;
                }
                TickOutcome::AnimatingWakeMask => {
                    if let Some((target_rect, is_maximized, elapsed)) = self
                        .wake_mask
                        .as_ref()
                        .map(|m| (m.target_rect, m.is_maximized, m.start_time.elapsed().as_secs_f32()))
                    {
                        if elapsed >= WAKE_MASK_TOTAL_SECS {
                            self.finish_wake_mask_and_hide(&mut last_frame_time)?;
                        } else {
                            let opacity = compute_wake_mask_opacity(elapsed);
                            let _ = self.renderer.render_wake_mask_frame(
                                target_rect,
                                is_maximized,
                                opacity,
                                true,
                            )?;
                            self.record_vsync_frame();
                        }
                    } else {
                        self.finish_wake_mask_and_hide(&mut last_frame_time)?;
                    }
                }
                TickOutcome::AnimatingOverview(progress) => {
                    let _ = self.render_overview_step(progress, true)?;
                    self.record_vsync_frame();
                }
                TickOutcome::SettledOverview => {
                    let _ = self.render_overview_step(1.0, true)?;
                    self.record_vsync_frame();
                    self.finish_vsync_segment("settled_overview", &mut last_frame_time);
                    tracing::debug!(
                        cards = self.cards.len(),
                        focus = ?self.controller.focus_index(),
                        "Overview springs settled; render loop stopped (0% CPU/GPU)"
                    );
                }
                TickOutcome::SettledOverviewHidden => {
                    self.finish_vsync_segment("settled_overview_hidden", &mut last_frame_time);
                    // Render 1 final exact `t = 0.0` frame (fullscreen wallpaper radius 0.0,
                    // windows locked at exact `DWMWA_EXTENDED_FRAME_BOUNDS`) before `SW_HIDE`
                    // so handoff back to the real desktop is 100% seamless without flicker.
                    let _ = self.render_overview_final_close_frame()?;
                    self.window.hide();
                    self.clear_overview_runtime_state();
                    self.clear_cards_and_thumbnails();
                    self.last_pointer_dip = None;
                    let _ = self.sync_work_area_while_hidden();
                    self.dock.set_overview_active(false);

                    let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
                    self.renderer.shrink_for_idle();
                    tracing::debug!(
                        "Overview settled in Hidden state; locked t=0.0 -> SW_HIDE, thumbnails unregistered, 0% CPU/GPU"
                    );
                }
                TickOutcome::SettledOverviewToAltTab => {
                    self.finish_vsync_segment("overview_handoff_to_strip", &mut last_frame_time);
                    let pending = self.pending_alt_tab_from_overview.take().unwrap_or(
                        PendingAltTabFromOverview {
                            reverse: false,
                            extra_steps: 0,
                            commit_on_open: false,
                        },
                    );
                    self.handoff_overview_to_alt_tab_strip(pending, &mut last_frame_time)?;
                }
                TickOutcome::AnimatingOverviewTransition(t) => {
                    let _ = self.render_active_overview_transition_step(t, true)?;
                    self.record_vsync_frame();
                }
                TickOutcome::CompletedOverviewTransition { .. } => {
                    self.finish_vsync_segment("completed_overview_transition", &mut last_frame_time);
                    if let Some(pending) = self.pending_alt_tab_from_overview.take() {
                        // Finish activating the chosen Overview window, then seamlessly keep
                        // overlay visible and open the Alt+Tab left strip (no `SW_HIDE` flash).
                        self.finish_overview_transition_for_alt_tab_handoff()?;
                        self.handoff_overview_to_alt_tab_strip(pending, &mut last_frame_time)?;
                    } else {
                        self.finish_overview_transition_and_hide()?;
                        self.dock.set_overview_active(false);
                    }
                }
                TickOutcome::Idle => {
                    self.finish_vsync_segment("idle", &mut last_frame_time);
                }
            }
        }

        let _ = restore_all_staged_windows();
        dock::emergency_restore_windows_taskbar();
        self.tray.remove();
        self.clear_overview_runtime_state();
        self.dual_swap = None;
        self.pop_in = None;
        self.wake_mask = None;
        self.clear_cards_and_thumbnails();
        Ok(())
    }

    fn begin_vsync_segment(
        &mut self,
        phase: &'static str,
        last_frame_time: &mut Option<Instant>,
    ) {
        let now = Instant::now();
        *last_frame_time = Some(now);
        self.perf_tracker = Some(AnimPerfTracker::start(phase, now));
    }

    #[inline]
    fn record_vsync_frame(&mut self) {
        if let Some(tracker) = &mut self.perf_tracker {
            tracker.record_frame();
        }
    }

    fn finish_vsync_segment(
        &mut self,
        outcome: &'static str,
        last_frame_time: &mut Option<Instant>,
    ) {
        *last_frame_time = None;
        if let Some(tracker) = self.perf_tracker.take() {
            tracker.emit_and_finish(outcome);
        }
    }

    fn process_pump_event(
        &mut self,
        event: PumpEvent,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<bool, String> {
        match event {
            PumpEvent::Quit => {
                self.appbar_guard.unregister();
                tracing::info!("Received WM_QUIT; shutting down");
                return Ok(false);
            }
            PumpEvent::Hotkey(HotkeyAction::EmergencyQuit) => {
                self.appbar_guard.unregister();
                tracing::info!("Emergency quit hotkey (Ctrl+Shift+Alt+Q) triggered");
                return Ok(false);
            }
            PumpEvent::Hotkey(HotkeyAction::ToggleOverlay) => {
                self.on_toggle_hotkey(last_frame_time)?;
            }
            PumpEvent::Hotkey(HotkeyAction::ToggleOverview) => {
                self.on_overview_toggle_hotkey(last_frame_time)?;
            }
            PumpEvent::Hotkey(HotkeyAction::ToggleStageManager) => {
                self.toggle_stage_manager();
            }
            PumpEvent::Hotkey(HotkeyAction::CycleDockTheme) => {
                let _ = self.dock.cycle_theme();
            }
            PumpEvent::Hotkey(HotkeyAction::ToggleWindowsTaskbar) => {
                let _ = self.dock.toggle_dock_enabled();
                if self.controller.state() == OverlayState::Hidden {
                    let _ = self.sync_work_area_while_hidden();
                }
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewNavLeft) => {
                self.on_overview_nav(GridDirection::Left, last_frame_time);
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewNavRight) => {
                self.on_overview_nav(GridDirection::Right, last_frame_time);
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewNavUp) => {
                self.on_overview_nav(GridDirection::Up, last_frame_time);
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewNavDown) => {
                self.on_overview_nav(GridDirection::Down, last_frame_time);
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewConfirm) => {
                self.on_overview_confirm(last_frame_time)?;
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewCancel) => {
                self.on_overview_escape(last_frame_time);
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewSearchChar(ch)) => {
                self.on_overview_search_char(ch, last_frame_time);
            }
            PumpEvent::Hotkey(HotkeyAction::OverviewSearchBackspace) => {
                self.on_overview_search_backspace(last_frame_time);
            }
            PumpEvent::Switcher(SwitcherEvent::AltTabStep { reverse }) => {
                self.on_alt_tab_step(reverse, last_frame_time)?;
            }
            PumpEvent::Switcher(SwitcherEvent::AltTabCommit) => {
                self.on_alt_tab_commit(last_frame_time)?;
            }
            PumpEvent::Switcher(SwitcherEvent::AltTabCancel) => {
                self.on_alt_tab_cancel(last_frame_time);
            }
            PumpEvent::Switcher(SwitcherEvent::OverviewSuperClose) => {
                self.begin_close_overview(last_frame_time);
            }
            PumpEvent::Switcher(SwitcherEvent::OverviewToggle) => {
                self.on_overview_toggle_hotkey(last_frame_time)?;
            }
            PumpEvent::Mouse(mouse_event) => {
                self.on_mouse_event(mouse_event, last_frame_time)?;
            }
            PumpEvent::Dock(dock_event) => {
                self.dock
                    .set_stage_manager_active(self.stage_manager_enabled);
                let defer_heavy = self.controller.has_active_animation();
                let dock_action = self
                    .dock
                    .handle_event(dock_event, self.window.hwnd(), defer_heavy);
                self.renderer
                    .set_switcher_scrim_enabled(self.dock.switcher_scrim_enabled());
                match dock_action {
                    DockAction::OpenStartMenu => {
                        self.dock.notify_start_menu_triggered();
                        dock::open_windows_start_menu_from(self.dock.active_hwnd());
                    }
                    DockAction::ClickApp(target_hwnd) => {
                        self.on_dock_app_clicked(target_hwnd, last_frame_time)?;
                    }
                    DockAction::ActivatePreviewWindow(target_hwnd) => {
                        self.on_dock_preview_window_selected(target_hwnd, last_frame_time)?;
                    }
                    DockAction::OpenHiddenIcons => {
                        system_status::open_windows_hidden_icons_tray();
                    }
                    DockAction::OpenQuickSettings => {
                        system_status::open_windows_quick_settings();
                    }
                    DockAction::OpenNotificationCenter => {
                        system_status::open_windows_notification_center();
                    }
                    DockAction::ToggleStageManager => {
                        self.toggle_stage_manager();
                    }
                    DockAction::UnstuckWindows => {
                        self.unstuck_all_windows();
                    }
                    DockAction::ToggleHideWindowsTaskbar => {
                        let _ = self.dock.toggle_dock_enabled();
                        self.set_visibility_mode(self.visibility_mode);
                    }
                    DockAction::ConfigReloaded {
                        dock_enabled_changed,
                        dock_visibility_changed,
                        dock_size_changed,
                        stage_manager_changed,
                    } => {
                        if stage_manager_changed {
                            self.set_stage_manager_enabled(
                                self.dock.config_stage_manager_enabled(),
                                false,
                            );
                        }
                        if dock_enabled_changed || dock_visibility_changed {
                            self.set_visibility_mode(self.dock.config_dock_visibility());
                        } else if dock_size_changed {
                            if self.visibility_mode == VisibilityMode::AlwaysVisible
                                && self.dock.is_dock_enabled()
                            {
                                let mon_rect = self.dock.primary_monitor_rect();
                                let _ = self
                                    .appbar_guard
                                    .update_pos(mon_rect, self.dock.appbar_height_px());
                            }
                            if self.controller.state() == OverlayState::Hidden {
                                let _ = self.sync_work_area_while_hidden();
                            }
                            self.update_strip_safe_bottom_margin();
                            self.update_dock_visibility();
                        }
                    }
                    DockAction::DisplayChanged => {
                        if self.visibility_mode == VisibilityMode::AlwaysVisible
                            && self.dock.is_dock_enabled()
                        {
                            let mon_rect = self.dock.primary_monitor_rect();
                            let _ = self.appbar_guard.register(
                                self.window.hwnd(),
                                WM_APPBAR_CALLBACK,
                                mon_rect,
                                self.dock.appbar_height_px(),
                            );
                        }
                        if self.controller.state() == OverlayState::Hidden {
                            let _ = self.sync_work_area_while_hidden();
                        }
                        self.update_strip_safe_bottom_margin();
                        self.update_dock_visibility();
                    }
                    DockAction::ConfigRequestQuit => {
                        tracing::info!(
                            "Cooperative graceful shutdown triggered by config.toml (shell_enabled = false)"
                        );
                        let _ = restore_all_staged_windows();
                        dock::emergency_restore_windows_taskbar();
                        self.appbar_guard.unregister();
                        self.tray.remove();
                        return Ok(false);
                    }
                    DockAction::RestartShell => {
                        tracing::info!(
                            "Full process restart requested; beginning graceful shutdown"
                        );
                        request_restart();
                        let _ = restore_all_staged_windows();
                        dock::emergency_restore_windows_taskbar();
                        self.appbar_guard.unregister();
                        self.tray.remove();
                        return Ok(false);
                    }
                    DockAction::QuitShell => {
                        dock::emergency_restore_windows_taskbar();
                        self.appbar_guard.unregister();
                        self.tray.remove();
                        tracing::info!("Quit lyco-shell triggered from Bottom Dock context menu");
                        return Ok(false);
                    }
                    DockAction::None => {}
                }
            }
            PumpEvent::DockPreview(preview_event) => {
                if let DockAction::ActivatePreviewWindow(target_hwnd) =
                    self.dock.handle_preview_event(preview_event)
                {
                    self.on_dock_preview_window_selected(target_hwnd, last_frame_time)?;
                }
            }
            PumpEvent::AppBar(appbar_event) => match appbar_event {
                AppBarEvent::PosChanged => {
                    if self.visibility_mode == VisibilityMode::AlwaysVisible {
                        let mon_rect = self.dock.primary_monitor_rect();
                        let _ = self
                            .appbar_guard
                            .update_pos(mon_rect, self.dock.appbar_height_px());
                    }
                    if self.controller.state() == OverlayState::Hidden {
                        let _ = self.sync_work_area_while_hidden();
                    }
                }
                AppBarEvent::FullscreenApp(is_fs) => {
                    let alt_tab_overlay_active = self.controller.state() != OverlayState::Hidden
                        && !self.controller.state().is_overview_mode();
                    if is_fs && alt_tab_overlay_active {
                        // Ignore false `ABN_FULLSCREENAPP(1)` fired by Windows Shell when
                        // `lyco-shell`'s own Alt+Tab overlay is shown so the Dock stays visible.
                    } else {
                        self.fullscreen_active =
                            is_fs && self.dock.is_primary_monitor_fullscreen();
                        self.update_dock_visibility();
                    }
                }
                AppBarEvent::WorkAreaChanged => {
                    if self.controller.state() == OverlayState::Hidden {
                        let _ = self.sync_work_area_while_hidden();
                    }
                }
                AppBarEvent::NotchPollTick | AppBarEvent::ForegroundOrLocationChanged => {
                    self.update_dock_visibility();
                }
            },
            PumpEvent::Tray(tray_event) => match tray_event {
                TrayEvent::ContextMenu => {
                    match self
                        .tray
                        .show_context_menu(self.dock.is_dock_enabled(), self.visibility_mode)
                    {
                        TrayAction::OpenSettings => {
                            tray::launch_settings_app();
                        }
                        TrayAction::ToggleDock => {
                            let _ = self.dock.toggle_dock_enabled();
                            if self.controller.state() == OverlayState::Hidden {
                                let _ = self.sync_work_area_while_hidden();
                            }
                        }
                        TrayAction::UnstuckWindows => {
                            self.unstuck_all_windows();
                        }
                        TrayAction::SetVisibilityMode(mode) => {
                            self.dock.persist_visibility_mode(mode);
                            self.set_visibility_mode(mode);
                        }
                        TrayAction::Quit => {
                            tracing::info!("Quit lyco-shell triggered from System Tray menu");
                            self.appbar_guard.unregister();
                            self.tray.remove();
                            return Ok(false);
                        }
                        TrayAction::None => {}
                    }
                }
            },
            PumpEvent::Dispatched => {}
        }
        self.dock
            .set_overview_active(self.controller.state().is_overview_mode());
        Ok(true)
    }

    /// Handles clicking a running application icon on the Intellihide Floating Bottom Dock:
    /// - Active foreground window -> minimize it.
    /// - Stage Manager ON + non-foreground target -> trigger `lyco-shell`'s real Dual-Swap animation.
    /// - Mode Normal -> unstage (if needed) and activate/restore directly via `lyco-shell`.
    fn on_dock_app_clicked(
        &mut self,
        target_hwnd: HWND,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        if target_hwnd.is_invalid() || !unsafe { IsWindow(Some(target_hwnd)) }.as_bool() {
            dock::notify_desktop_changed();
            return Ok(());
        }

        // 1. Clicking the currently active foreground window minimizes it.
        let is_active_fg = unsafe { GetForegroundWindow() } == target_hwnd
            && !unsafe { IsIconic(target_hwnd) }.as_bool();
        if is_active_fg {
            unsafe {
                let _ = ShowWindow(target_hwnd, SW_MINIMIZE);
            }
            dock::notify_desktop_changed();
            tracing::debug!(?target_hwnd, "Minimized foreground window from Bottom Dock click");
            return Ok(());
        }

        // 2. Stage Manager Mode ON: route directly into `lyco-shell`'s Stage-Manager Dual-Swap path
        //    (skip ONLY for fullscreen games / protected processes; normal Admin apps participate).
        if self.stage_manager_enabled
            && self.controller.state() == OverlayState::Hidden
            && !should_keep_hands_off(target_hwnd)
        {
            self.sync_work_area_while_hidden()?;
            let (base_sizes, card_ids, out_id) = self.capture_and_populate_strip();
            if let Some(incoming_idx) = card_ids
                .iter()
                .position(|&id| id == (target_hwnd.0 as usize))
            {
                self.controller
                    .reset_cards(base_sizes, card_ids, out_id, Some(incoming_idx));
                self.controller.begin_direct_dual_swap(incoming_idx);

                if self.start_dual_swap_session(incoming_idx)? {
                    self.begin_vsync_segment("dock_dual_swap", last_frame_time);
                    return Ok(());
                }

                // No outgoing desktop windows and target is already visible on screen:
                // cleanly tear down temp cards and fall through to direct activation.
                self.controller.reset_to_hidden_immediate();
            }
            self.clear_cards_and_thumbnails();
        }

        // 3. Mode Normal (or direct fallback): unstage if needed and activate/restore via `lyco-shell`.
        let _ = self.staged_windows.unstage(target_hwnd);
        let _ = activate_window(target_hwnd, self.window.hwnd());
        self.z_order_dirty_from_commit = true;
        dock::notify_desktop_changed();
        Ok(())
    }

    /// Handles clicking a window card in the Dock's Hover Window Preview popup:
    /// always restores (if minimized via `SW_RESTORE`) and raises `target_hwnd` to the foreground
    /// (without toggling minimize if `target_hwnd` was already active).
    fn on_dock_preview_window_selected(
        &mut self,
        target_hwnd: HWND,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        if target_hwnd.is_invalid() || !unsafe { IsWindow(Some(target_hwnd)) }.as_bool() {
            dock::notify_desktop_changed();
            return Ok(());
        }

        let is_already_active_fg = unsafe { GetForegroundWindow() } == target_hwnd
            && !unsafe { IsIconic(target_hwnd) }.as_bool();
        if is_already_active_fg {
            return Ok(());
        }

        if self.stage_manager_enabled
            && self.controller.state() == OverlayState::Hidden
            && !should_keep_hands_off(target_hwnd)
        {
            self.sync_work_area_while_hidden()?;
            let (base_sizes, card_ids, out_id) = self.capture_and_populate_strip();
            if let Some(incoming_idx) = card_ids
                .iter()
                .position(|&id| id == (target_hwnd.0 as usize))
            {
                self.controller
                    .reset_cards(base_sizes, card_ids, out_id, Some(incoming_idx));
                self.controller.begin_direct_dual_swap(incoming_idx);

                if self.start_dual_swap_session(incoming_idx)? {
                    self.begin_vsync_segment("dock_preview_dual_swap", last_frame_time);
                    return Ok(());
                }
                self.controller.reset_to_hidden_immediate();
            }
            self.clear_cards_and_thumbnails();
        }

        let _ = self.staged_windows.unstage(target_hwnd);
        let _ = activate_window(target_hwnd, self.window.hwnd());
        self.z_order_dirty_from_commit = true;
        dock::notify_desktop_changed();
        Ok(())
    }

    fn toggle_stage_manager(&mut self) {
        let next = !self.stage_manager_enabled;
        self.set_stage_manager_enabled(next, true);
    }

    fn set_stage_manager_enabled(&mut self, enabled: bool, persist: bool) {
        if self.stage_manager_enabled == enabled {
            if persist {
                self.dock.persist_stage_manager_enabled(enabled);
            } else {
                self.dock.set_stage_manager_active(enabled);
            }
            return;
        }
        self.stage_manager_enabled = enabled;
        if persist {
            self.dock.persist_stage_manager_enabled(enabled);
        } else {
            self.dock.set_stage_manager_active(enabled);
        }
        if !self.stage_manager_enabled {
            let restored = self.staged_windows.unstage_all();
            tracing::info!(
                stage_manager_enabled = false,
                mode = "Normal",
                restored_staged_windows = restored,
                "Set Alt+Tab Stage Manager mode OFF and restored all staged windows"
            );
        } else {
            tracing::info!(
                stage_manager_enabled = true,
                mode = "Stage Manager",
                "Set Alt+Tab Stage Manager mode ON"
            );
        }
    }

    /// "Unstuck Windows" recovery action triggered from the Dock right-click menu:
    /// 1. Restores all windows tracked in Stage Manager memory and `staged_state.json`.
    /// 2. Scans ONLY visible (`IsWindowVisible`), non-minimized (`!IsIconic`) top-level user
    ///    windows (excluding `lyco-shell`, desktop/shell classes, and fullscreen games /
    ///    `GenshinImpact.exe`) whose rect lies completely outside all active monitors' work areas,
    ///    moving them safely back to the center of the primary monitor work area.
    /// 3. Never blindly calls `SW_SHOW` on unknown hidden windows.
    /// 4. Resets Stage Manager runtime state cleanly for consistency.
    fn unstuck_all_windows(&mut self) {
        let restored_staged = restore_all_staged_windows();
        let primary_work = self.window.placement().monitor_work_rect;
        let rescued_offscreen = rescue_visible_offscreen_user_windows(primary_work);
        dock::sync_windows_taskbar(self.dock.is_dock_enabled());
        self.dock.sync_taskbar_watchdog_timer();

        self.z_order_dirty_from_commit = true;
        dock::notify_desktop_changed();

        tracing::info!(
            restored_staged,
            rescued_offscreen,
            "Completed Unstuck Windows recovery"
        );
    }

    fn on_mouse_event(
        &mut self,
        event: MouseEvent,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        if self.controller.state().is_overview_interactive() {
            return self.on_overview_mouse_event(event, last_frame_time);
        }

        if !matches!(
            self.controller.state(),
            OverlayState::Opening | OverlayState::Open
        ) {
            return Ok(());
        }

        let was_animating = self.controller.has_active_animation();
        let dpi_scale = self.renderer.dpi_scale();

        match event {
            MouseEvent::Move { x_px, y_px } => {
                let x_dip = (x_px as f32) / dpi_scale;
                let y_dip = (y_px as f32) / dpi_scale;
                self.last_pointer_dip = Some((x_dip, y_dip));

                // When idle (`!was_animating`), hit-test immediately so hover changes wake the
                // VSync loop; when already animating, `refresh_hover_under_stationary_pointer()`
                // coalesces all queued 1000Hz move events into one layout + hit-test per frame.
                if !was_animating {
                    self.controller.build_current_layouts(&mut self.layouts_buf);
                    let slide_x = compute_slide_offset_x_dip(self.controller.slide_progress());
                    let hit = hit_test_floating_cards(x_dip, y_dip, slide_x, &self.layouts_buf);
                    self.controller.set_hovered_index(hit);
                }
            }
            MouseEvent::Leave => {
                self.last_pointer_dip = None;
                self.controller.set_hovered_index(None);
            }
            MouseEvent::LeftDown { x_px, y_px } => {
                let x_dip = (x_px as f32) / dpi_scale;
                let y_dip = (y_px as f32) / dpi_scale;
                self.controller.build_current_layouts(&mut self.layouts_buf);
                let slide_x = compute_slide_offset_x_dip(self.controller.slide_progress());

                if let Some(clicked_idx) =
                    hit_test_floating_cards(x_dip, y_dip, slide_x, &self.layouts_buf)
                {
                    keyboard_hook::notify_overlay_closing();
                    self.last_pointer_dip = None;
                    let decision = self
                        .controller
                        .click_card(clicked_idx, self.stage_manager_enabled);
                    self.execute_commit_outcome(decision, last_frame_time)?;
                    return Ok(());
                }

                // Clicking empty transparent area outside all floating cards cancels and smoothly
                // slides the switcher closed (`Closing -> Hidden`).
                self.on_alt_tab_cancel(last_frame_time);
                return Ok(());
            }
            MouseEvent::Wheel { delta } => {
                let delta_dip = -((delta as f32) / 120.0) * WHEEL_SCROLL_STEP_DIP;
                self.controller.scroll_by_dip(delta_dip);
            }
        }

        if !was_animating && self.controller.has_active_animation() {
            self.begin_vsync_segment("dock_interaction", last_frame_time);
        }
        Ok(())
    }

    fn refresh_hover_under_stationary_pointer(&mut self) {
        if self.controller.state().is_overview_interactive() {
            if let Some((x_dip, y_dip)) = self.last_pointer_dip {
                self.rebuild_overview_app_dock();
                self.update_overview_dock_magnification(Some((x_dip, y_dip)));
                let desktop_hit =
                    hit_test_desktop_strip(&self.overview_desktop_pills, x_dip, y_dip);
                let dock_hit = self.overview_app_dock.hit_test_item(x_dip, y_dip);
                self.overview_hovered_desktop = desktop_hit;
                self.overview_hovered_dock_card = dock_hit;
                if desktop_hit.is_some() || self.overview_app_dock.contains_point(x_dip, y_dip) {
                    self.controller.set_overview_hovered_index(None);
                } else {
                    let hit =
                        hit_test_overview_grid(self.controller.overview_slots(), x_dip, y_dip);
                    self.controller.set_overview_hovered_index(hit);
                }
            }
            return;
        }

        if matches!(
            self.controller.state(),
            OverlayState::Opening | OverlayState::Open
        ) {
            if let Some((x_dip, y_dip)) = self.last_pointer_dip {
                self.controller.build_current_layouts(&mut self.layouts_buf);
                let slide_x = compute_slide_offset_x_dip(self.controller.slide_progress());
                let hit = hit_test_floating_cards(x_dip, y_dip, slide_x, &self.layouts_buf);
                self.controller.set_hovered_index(hit);
            }
        }
    }

    fn on_toggle_hotkey(&mut self, last_frame_time: &mut Option<Instant>) -> Result<(), String> {
        let prev_state = self.controller.state();
        let transition = self.controller.toggle();
        let next_state = self.controller.state();

        tracing::debug!(
            ?prev_state,
            ?next_state,
            "Toggled floating dock state via manual hotkey"
        );

        match transition {
            ToggleTransition::ShowAndAnimate => {
                self.sync_work_area_while_hidden()?;
                let (base_sizes, card_ids, out_id) = self.capture_and_populate_strip();
                let default_sel = default_selected_index(base_sizes.len());
                self.controller
                    .reset_cards(base_sizes, card_ids, out_id, default_sel);
                keyboard_hook::notify_overlay_opened_manual();

                self.present_initial_strip_frame_and_show()?;
                // Reset `last_frame_time` right AFTER thumbnail registration & initial buffer prime.
                self.begin_vsync_segment("strip_open", last_frame_time);
            }
            ToggleTransition::StartClosing => {
                self.last_pointer_dip = None;
                keyboard_hook::notify_overlay_closing();
                self.begin_vsync_segment("strip_close", last_frame_time);
            }
            ToggleTransition::ReversedMidFlight => {
                if next_state == OverlayState::Opening {
                    keyboard_hook::notify_overlay_opened_manual();
                } else {
                    self.last_pointer_dip = None;
                    keyboard_hook::notify_overlay_closing();
                }
            }
            ToggleTransition::CanceledDualSwapToHidden => {
                self.finish_vsync_segment("canceled_dual_swap", last_frame_time);
                keyboard_hook::notify_overlay_closing();
                self.window.hide();
                self.clear_overview_runtime_state();
                self.dual_swap = None;
                self.pop_in = None;
                self.wake_mask = None;
                self.clear_cards_and_thumbnails();
                self.renderer.shrink_for_idle();
            }
        }

        Ok(())
    }

    fn on_alt_tab_step(
        &mut self,
        reverse: bool,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        // Switching from Overview into Alt+Tab Floating Dock (left strip):
        // Smoothly close Overview (`ClosingOverview`, overlay stays visible — ZERO `SW_HIDE` or
        // hard cut to desktop), then seamlessly slide in the left strip with initial selection
        // pointing in `reverse`'s direction.
        if self.controller.state().is_overview_mode() {
            let was_animating = self.controller.has_active_animation();
            if let Some(pending) = &mut self.pending_alt_tab_from_overview {
                pending.extra_steps += if reverse { -1 } else { 1 };
                pending.commit_on_open = false;
            } else {
                self.pending_alt_tab_from_overview = Some(PendingAltTabFromOverview {
                    reverse,
                    extra_steps: 0,
                    commit_on_open: false,
                });
            }

            // Release Overview's transient arrow-key hotkeys immediately so subsequent arrow/swipe
            // events route through `WH_KEYBOARD_LL` as `AltTabStep`.
            self.overview_nav_hotkeys = None;
            self.last_pointer_dip = None;

            if self.controller.state() != OverlayState::TransitioningOverview {
                if self.controller.close_overview_for_alt_tab() {
                    tracing::info!(
                        reverse,
                        "Alt+Tab received during Overview; smoothly closing Overview into left strip"
                    );
                    if !was_animating {
                        self.begin_vsync_segment("overview_close_to_strip", last_frame_time);
                    }
                }
            }
            return Ok(());
        }

        // Interruption mid-Dual-Swap, mid-Pop-In, or mid-MinimizedWakeMask: cleanly drop active
        // transition/mask state (restoring DWM transitions on Drop), re-enumerate strip thumbnails
        // inside the permanent `rcWork` overlay (zero ResizeBuffers), and immediately return to Floating Dock.
        if matches!(
            self.controller.state(),
            OverlayState::Transitioning
                | OverlayState::PoppingIn
                | OverlayState::MinimizedWakeMask
        ) {
            let phase = match self.controller.state() {
                OverlayState::PoppingIn => "interrupted_pop_in",
                OverlayState::MinimizedWakeMask => "interrupted_wake_mask",
                _ => "interrupted_dual_swap",
            };
            tracing::info!(
                phase,
                "Alt+Tab pressed mid-transition; interrupting cleanly back to left strip"
            );
            if self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                self.finish_vsync_segment(phase, last_frame_time);
            }
            self.dual_swap = None;
            self.pop_in = None;
            self.wake_mask = None;
            let (base_sizes, card_ids, out_id) = self.capture_and_populate_strip();
            self.controller
                .interrupt_transition_into_alt_tab(base_sizes, card_ids, out_id, reverse);
            self.present_initial_strip_frame_and_show()?;
            self.begin_vsync_segment("strip_open", last_frame_time);
            return Ok(());
        }

        if self.controller.state() == OverlayState::Hidden {
            self.sync_work_area_while_hidden()?;
            let (base_sizes, card_ids, out_id) = self.capture_and_populate_strip();
            self.controller
                .begin_alt_tab_from_hidden(base_sizes, card_ids, out_id, reverse);

            tracing::debug!(
                reverse,
                cards = self.cards.len(),
                selected = ?self.controller.selected_index(),
                "Started Alt+Tab floating dock from Hidden"
            );

            self.present_initial_strip_frame_and_show()?;
            // Reset `last_frame_time` right AFTER thumbnail registration & initial buffer prime.
            self.begin_vsync_segment("strip_open", last_frame_time);
            return Ok(());
        }

        let was_animating = self.controller.has_active_animation();
        self.last_pointer_dip = None;

        let mut did_heavy_repopulate = false;
        if self.controller.state() == OverlayState::Closing && self.z_order_dirty_from_commit {
            if self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                self.finish_vsync_segment("reopened_mid_close", last_frame_time);
            }
            let (base_sizes, card_ids, out_id) = self.capture_and_populate_strip();
            self.controller
                .reset_cards(base_sizes, card_ids, out_id, None);
            did_heavy_repopulate = true;
        }

        let outcome = self.controller.step_non_hidden_alt_tab(reverse);
        tracing::debug!(
            reverse,
            ?outcome,
            selected = ?self.controller.selected_index(),
            "Stepped Alt+Tab floating dock selection"
        );

        if did_heavy_repopulate {
            self.begin_vsync_segment("strip_reopen", last_frame_time);
        } else if !was_animating {
            if self.controller.has_active_animation() {
                self.begin_vsync_segment("dock_step", last_frame_time);
            } else {
                self.controller.build_current_layouts(&mut self.layouts_buf);
                let _ = self.renderer.render_frame(
                    1.0,
                    &self.cards,
                    &self.layouts_buf,
                    self.controller.selected_index(),
                    self.controller.focus_index(),
                    true,
                )?;
            }
        }

        Ok(())
    }

    fn on_alt_tab_commit(&mut self, last_frame_time: &mut Option<Instant>) -> Result<(), String> {
        if self.controller.state().is_overview_mode() {
            if let Some(pending) = &mut self.pending_alt_tab_from_overview {
                pending.commit_on_open = true;
            }
            return Ok(());
        }
        keyboard_hook::notify_overlay_closing();
        self.last_pointer_dip = None;

        let decision = self.controller.commit(self.stage_manager_enabled);
        self.execute_commit_outcome(decision, last_frame_time)
    }

    fn execute_commit_outcome(
        &mut self,
        decision: CommitOutcome,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        match decision {
            CommitOutcome::DirectActivateAndClose {
                target_index,
                was_idle,
            } => {
                let outgoing_hwnd = self.captured_outgoing.map(|(h, _)| h);
                let incoming_hwnd =
                    target_index.and_then(|idx| self.cards.get(idx).map(|c| c.entry.hwnd));
                let skip_reason = match (outgoing_hwnd, incoming_hwnd) {
                    (_, None) => "no_target_card_selected",
                    (None, Some(_)) => "missing_or_ineligible_outgoing_foreground_window",
                    (Some(out_h), Some(in_h)) if out_h == in_h => "incoming_equals_outgoing",
                    (Some(_), Some(_)) => "invalid_window_handle",
                };
                tracing::debug!(
                    reason = skip_reason,
                    stage_manager_enabled = self.stage_manager_enabled,
                    ?outgoing_hwnd,
                    ?incoming_hwnd,
                    target_index = ?target_index,
                    "Activating directly and closing strip"
                );

                if !was_idle && self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                    self.finish_vsync_segment("committed_mid_strip", last_frame_time);
                }
                self.activate_card_at(target_index);
                // Reset `last_frame_time` right AFTER synchronous foreground/restore activation.
                self.begin_vsync_segment("strip_close", last_frame_time);
            }
            CommitOutcome::BeginPopIn {
                incoming_index,
                was_idle,
            } => {
                let protected_target = self
                    .cards
                    .get(incoming_index)
                    .is_some_and(|c| is_fullscreen_game_or_elevated(c.entry.hwnd));
                if protected_target {
                    tracing::debug!(
                        incoming_index,
                        "Skipping Pop-In for protected fullscreen game / elevated window; focusing directly"
                    );
                    if !was_idle && self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                        self.finish_vsync_segment("protected_direct_activate", last_frame_time);
                    }
                    self.controller.abort_transition_to_closing();
                    self.activate_card_at(Some(incoming_index));
                    self.begin_vsync_segment("strip_close", last_frame_time);
                } else {
                    if !was_idle && self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                        self.finish_vsync_segment("handed_off_to_pop_in", last_frame_time);
                    }
                    self.start_pop_in_session(incoming_index)?;
                    self.begin_vsync_segment("pop_in", last_frame_time);
                }
            }
            CommitOutcome::BeginDualSwap {
                incoming_index,
                was_idle,
            } => {
                if !was_idle && self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                    self.finish_vsync_segment("handed_off_to_dual_swap", last_frame_time);
                }
                if self.start_dual_swap_session(incoming_index)? {
                    // Reset `last_frame_time` right AFTER `DwmRegisterThumbnail` and `t = 0.0`
                    // buffer prime complete so frame 1 `dt` does not jump.
                    self.begin_vsync_segment("dual_swap", last_frame_time);
                } else {
                    // Both `outgoing_windows.is_empty()` and `!animate_incoming`: activate
                    // directly and slide the strip closed.
                    self.controller.abort_transition_to_closing();
                    self.activate_card_at(Some(incoming_index));
                    self.begin_vsync_segment("strip_close", last_frame_time);
                }
            }
            CommitOutcome::Ignored => {}
        }
        Ok(())
    }

    /// Starts Normal Mode's subtle Pop-In transition (`stage_manager_enabled == false`):
    /// animates ONLY `incoming_hwnd` (`0.97 -> 1.0` centered on target rect, opacity `60 -> 255`)
    /// while rapidly fading out the remaining Floating Dock strip cards.
    fn start_pop_in_session(&mut self, incoming_index: usize) -> Result<(), String> {
        self.controller.build_current_layouts(&mut self.layouts_buf);
        let strip_layouts = self.layouts_buf.clone();
        let strip_slide_x_dip = compute_slide_offset_x_dip(self.controller.slide_progress());
        let strip_start_alpha = self.controller.slide_progress().clamp(0.0, 1.0);
        let strip_selected_index = self.controller.selected_index();
        let strip_focus_index = self.controller.focus_index();

        let (incoming_hwnd, incoming_was_minimized) = self
            .cards
            .get(incoming_index)
            .map(|c| (c.entry.hwnd, c.entry.is_minimized))
            .ok_or_else(|| "invalid incoming_index for Normal Mode Pop-In".to_owned())?;

        self.layouts_buf.clear();

        let dest_hwnd = self.window.hwnd();
        let pl = self.window.placement();
        let work = pl.monitor_work_rect;

        // Re-assert `HWND_TOPMOST` without resizing (`SWP_NOMOVE | SWP_NOSIZE`).
        self.window.show_no_activate();

        // Ensure `incoming` composites on the topmost DWM thumbnail layer above fading strip cards.
        if incoming_index + 1 < self.cards.len() {
            self.cards[incoming_index].thumbnail = None;
            self.cards[incoming_index].thumbnail =
                DwmThumbnail::register(dest_hwnd, incoming_hwnd);
        }

        let incoming_target_screen = self.resolve_target_rect(incoming_hwnd, work);
        let target_rect_px =
            screen_rect_to_overlay_client(incoming_target_screen, work.left, work.top);

        tracing::info!(
            ?incoming_hwnd,
            incoming_was_minimized,
            ?target_rect_px,
            "Started Normal Mode subtle Pop-In transition"
        );

        self.dual_swap = None;
        self.pop_in = Some(ActivePopIn {
            incoming_hwnd,
            incoming_card_index: incoming_index,
            target_rect_px,
            strip_layouts,
            strip_slide_x_dip,
            strip_start_alpha,
            strip_selected_index,
            strip_focus_index,
        });

        let _ = self.render_active_pop_in_step(0.0, false)?;
        Ok(())
    }

    fn render_active_pop_in_step(
        &self,
        t: f32,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let Some(pop) = &self.pop_in else {
            return Ok(PresentOutcome::Presented);
        };

        let tc = t.clamp(0.0, 1.0);
        let incoming_rect_px = pop.target_rect_px;
        let incoming_opacity = compute_pop_in_opacity(tc);
        let strip_alpha = compute_pop_in_strip_alpha(pop.strip_start_alpha, tc);

        self.renderer.render_pop_in_frame(
            strip_alpha,
            pop.strip_slide_x_dip,
            &self.cards,
            &pop.strip_layouts,
            pop.strip_selected_index,
            pop.strip_focus_index,
            pop.incoming_card_index,
            incoming_rect_px,
            incoming_opacity,
            wait_for_vblank,
        )
    }

    fn finish_pop_in_and_hide(
        &mut self,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        let incoming = self.pop_in.as_ref().map(|p| (p.incoming_hwnd, p.target_rect_px));
        let incoming_hwnd = incoming.map(|(h, _)| h);
        let was_minimized = incoming_hwnd.is_some_and(|h| unsafe { IsIconic(h) }.as_bool());

        // 1. Render 1 precise final frame at `t = 1.0` (`incoming` at 100% target rect, opacity 255,
        //    strip completely faded out).
        let _ = self.render_active_pop_in_step(1.0, false)?;

        // Minimized window path: cover `target_rect` with a soft dark wake mask while the restored
        // app wakes its GPU surface behind the overlay, then fade out cleanly (`~270 ms` total).
        if was_minimized {
            if let Some((target_hwnd, target_rect_px)) = incoming {
                self.enter_minimized_wake_mask(target_hwnd, target_rect_px, last_frame_time)?;
                return Ok(());
            }
        }

        // Non-minimized instant 0 ms handoff (unchanged).
        if let Some(target_hwnd) = incoming_hwnd {
            let _ = self.staged_windows.unstage(target_hwnd);
            let _ = activate_window(target_hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }

        self.wait_handoff_vblanks_revalidating(self.pop_in.as_ref().map(|p| p.incoming_card_index));
        self.window.hide();
        self.pop_in = None;
        self.clear_cards_and_thumbnails();
        self.captured_outgoing = None;
        self.last_pointer_dip = None;

        let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
        self.renderer.shrink_for_idle();

        tracing::debug!(
            ?incoming_hwnd,
            "Normal Mode Pop-In completed (t=1.0 -> activate -> 2 DwmFlush -> SW_HIDE -> unregister); 0% CPU/GPU"
        );
        Ok(())
    }

    /// Transitions from strip mode into Stage-Manager Dual-Swap inside the permanent `rcWork`
    /// overlay (ZERO `SetWindowPos` resize, ZERO `ResizeBuffers`, and ZERO thumbnail blink):
    /// 1. Reuses live `outgoing` and `incoming` `HTHUMBNAIL`s in-place whenever `outgoing` was
    ///    registered before `incoming` (`out_idx < in_idx`).
    /// 2. Hides all other strip thumbnails (`fVisible = false`), keeping their handles alive
    ///    until `Transitioning` finishes into `Hidden`.
    /// 3. Converts all target `RECT`s into `rcWork` overlay client coordinates by subtracting
    ///    `(rcWork.left, rcWork.top)`.
    /// Starts a Stage-Manager Dual-Swap animation session.
    /// Returns `Ok(true)` when the animation session is running (`!outgoing_windows.is_empty() ||
    /// animate_incoming`), or `Ok(false)` when neither outgoing windows nor an incoming fly-in
    /// needs animation so the caller should activate directly and close the strip.
    fn start_dual_swap_session(&mut self, incoming_index: usize) -> Result<bool, String> {
        self.pop_in = None;

        self.controller.build_current_layouts(&mut self.layouts_buf);
        let slide_x = compute_slide_offset_x_dip(self.controller.slide_progress());
        let scale = self.renderer.dpi_scale();

        let (incoming_hwnd, incoming_was_minimized) = self
            .cards
            .get(incoming_index)
            .map(|c| (c.entry.hwnd, c.entry.is_minimized))
            .ok_or_else(|| "invalid incoming_index for Dual-Swap".to_owned())?;
        // Hands-off protection: when switching to a fullscreen game or protected game process,
        // skip Stage Manager Dual-Swap and switch focus directly without touching styles/bounds.
        // Normal non-fullscreen Admin apps (PowerShell Admin, Task Manager) participate normally.
        if should_keep_hands_off(incoming_hwnd) {
            tracing::debug!(
                ?incoming_hwnd,
                "Skipping Stage-Manager Dual-Swap for fullscreen game / protected process"
            );
            return Ok(false);
        }
        // Animate `incoming_hwnd` ONLY when it is currently staged off-screen or minimized.
        // If it is already visible on the desktop, leave the real window untouched and animate
        // only outgoing windows flying to the left strip.
        let incoming_is_staged = self.staged_windows.get_rect(incoming_hwnd).is_some();
        let was_minimized = unsafe { IsIconic(incoming_hwnd) }.as_bool();
        let incoming_is_minimized = incoming_was_minimized || was_minimized;
        let animate_incoming = incoming_is_staged || incoming_is_minimized;

        let dest_hwnd = self.window.hwnd();

        // Collect ALL visible, non-minimized, non-staged desktop windows besides `incoming_hwnd`
        // (excluding fullscreen games / protected processes) in front-to-back Z-order.
        let mut outgoing_hwnds: Vec<HWND> = enumerate_switcher_windows(dest_hwnd)
            .into_iter()
            .filter(|entry| {
                entry.hwnd != incoming_hwnd
                    && !entry.is_minimized
                    && !unsafe { IsIconic(entry.hwnd) }.as_bool()
                    && self.staged_windows.get_rect(entry.hwnd).is_none()
                    && !should_keep_hands_off(entry.hwnd)
            })
            .map(|entry| entry.hwnd)
            .collect();

        if outgoing_hwnds.is_empty() {
            if let Some((fg_hwnd, _)) = self.captured_outgoing {
                if fg_hwnd != incoming_hwnd
                    && !unsafe { IsIconic(fg_hwnd) }.as_bool()
                    && self.staged_windows.get_rect(fg_hwnd).is_none()
                    && !should_keep_hands_off(fg_hwnd)
                {
                    outgoing_hwnds.push(fg_hwnd);
                }
            }
        }

        // Only skip Dual-Swap when there are NO outgoing desktop windows AND `incoming_hwnd`
        // is already visible on the desktop (`!animate_incoming`).
        if outgoing_hwnds.is_empty() && !animate_incoming {
            tracing::debug!(
                ?incoming_hwnd,
                "Skipping Stage-Manager Dual-Swap (outgoing_windows empty and !animate_incoming)"
            );
            return Ok(false);
        }

        let incoming_layout = self
            .layouts_buf
            .get(incoming_index)
            .copied()
            .ok_or_else(|| "missing layout for incoming Dual-Swap card".to_owned())?;
        let b_strip_slot_px =
            preview_slot_to_physical_rect(incoming_layout.thumb_rect(), slide_x, scale);
        let fallback_strip_slot_px = self
            .layouts_buf
            .first()
            .map(|l| preview_slot_to_physical_rect(l.thumb_rect(), slide_x, scale))
            .unwrap_or(b_strip_slot_px);

        // Snapshot strip slot physical rects per HWND before clearing `layouts_buf`.
        let card_strip_slots: Vec<(HWND, RECT)> = self
            .cards
            .iter()
            .zip(self.layouts_buf.iter())
            .map(|(card, layout)| {
                (
                    card.entry.hwnd,
                    preview_slot_to_physical_rect(layout.thumb_rect(), slide_x, scale),
                )
            })
            .collect();
        self.layouts_buf.clear();

        let pl = self.window.placement();
        let work = pl.monitor_work_rect;
        let viewport_h_px = pl.height_px as i32;

        // Re-assert `HWND_TOPMOST` without resizing (`SWP_NOMOVE | SWP_NOSIZE`).
        self.window.show_no_activate();

        // Hide all existing strip thumbnails; Dual-Swap registers outgoing thumbnails in reverse
        // Z-order and (when `animate_incoming == true`) re-registers `incoming` on top.
        for card in &self.cards {
            if let Some(thumb) = &card.thumbnail {
                thumb.update_dest_rect(RECT::default(), viewport_h_px, 0);
            }
        }

        // Register outgoing DWM thumbnails in REVERSE Z-order (backmost -> frontmost) so the
        // frontmost window stays visually above windows behind it during the simultaneous fly-out.
        let mut outgoing_windows = Vec::with_capacity(outgoing_hwnds.len());
        for hwnd in outgoing_hwnds.into_iter().rev() {
            let start_screen_rect = get_window_target_rect(hwnd, work);
            let start_rect_px =
                screen_rect_to_overlay_client(start_screen_rect, work.left, work.top);
            let thumb = DwmThumbnail::register(dest_hwnd, hwnd);
            let source_size = thumb.as_ref().and_then(DwmThumbnail::source_size);
            let slot_px = card_strip_slots
                .iter()
                .find(|(h, _)| *h == hwnd)
                .map(|(_, rc)| *rc)
                .unwrap_or(fallback_strip_slot_px);
            let target_strip_rect_px = fit_aspect_ratio_rect(slot_px, source_size);

            outgoing_windows.push(OutgoingSwapWindow {
                hwnd,
                thumb,
                start_rect_px,
                target_strip_rect_px,
            });
        }

        // When animating `incoming`, re-register its thumbnail LAST so DWM composites it strictly
        // above all flying outgoing windows.
        let incoming_source_size = if animate_incoming {
            self.cards[incoming_index].thumbnail = None;
            self.cards[incoming_index].thumbnail =
                DwmThumbnail::register(dest_hwnd, incoming_hwnd);
            self.cards
                .get(incoming_index)
                .and_then(|c| c.thumbnail.as_ref())
                .and_then(DwmThumbnail::source_size)
        } else {
            None
        };

        let incoming_start_px = fit_aspect_ratio_rect(b_strip_slot_px, incoming_source_size);
        let incoming_target_screen = self.resolve_target_rect(incoming_hwnd, work);
        let incoming_end_px =
            screen_rect_to_overlay_client(incoming_target_screen, work.left, work.top);

        let outgoing_count = outgoing_windows.len();
        tracing::info!(
            outgoing_count,
            ?incoming_hwnd,
            animate_incoming,
            ?incoming_end_px,
            "Started multi-window Stage-Manager Dual-Swap inside permanent rcWork overlay"
        );

        self.dual_swap = Some(ActiveDualSwap {
            incoming_hwnd,
            animate_incoming,
            outgoing_windows,
            incoming_card_index: incoming_index,
            incoming_start_px,
            incoming_end_px,
        });

        // Present `t = 0.0` immediately so all outgoing (and optional incoming) DWM thumbnails
        // are rendered BEFORE parking the real outgoing windows off-screen.
        let _ = self.render_active_dual_swap_step(0.0, false)?;

        // Stage every outgoing window off-screen now that their DWM thumbnails are live on screen.
        if let Some(swap) = &self.dual_swap {
            for out in &swap.outgoing_windows {
                self.staged_windows.stage(out.hwnd, work);
                if let Some(thumb) = out.thumb.as_ref() {
                    thumb.revalidate_source();
                }
            }
        }
        Ok(true)
    }

    fn render_active_dual_swap_step(
        &self,
        t: f32,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let Some(swap) = &self.dual_swap else {
            return Ok(PresentOutcome::Presented);
        };

        let outgoing_opacity = compute_outgoing_opacity(t);
        let mut outgoing_items = Vec::with_capacity(swap.outgoing_windows.len());
        for out in &swap.outgoing_windows {
            if let Some(thumb) = out.thumb.as_ref() {
                outgoing_items.push(DualSwapOutgoingRenderItem {
                    thumb,
                    rect_px: lerp_rect(out.start_rect_px, out.target_strip_rect_px, t),
                    opacity: outgoing_opacity,
                });
            }
        }

        let incoming_thumb = if swap.animate_incoming {
            self.cards
                .get(swap.incoming_card_index)
                .and_then(|c| c.thumbnail.as_ref())
        } else {
            None
        };

        let incoming_rect_px = lerp_rect(swap.incoming_start_px, swap.incoming_end_px, t);
        let incoming_opacity = u8::MAX;

        self.renderer.render_dual_swap_frame(
            t,
            &outgoing_items,
            swap.animate_incoming,
            incoming_thumb,
            incoming_rect_px,
            incoming_opacity,
            wait_for_vblank,
        )
    }

    /// Waits the 2 handoff vblanks (same total as the previous `wait_dwm_vblanks(2)`), but
    /// re-validates the incoming thumbnail's `rcSource` before each one. Restoring the native
    /// window on-screen can change its DWM source surface (e.g. maximized Chrome re-layouts from
    /// the full window rect to the monitor-sized client area); without this the last frames would
    /// keep a stale crop and the native window would appear to jump when the overlay hides.
    fn wait_handoff_vblanks_revalidating(&self, incoming_card_index: Option<usize>) {
        let thumb = incoming_card_index
            .and_then(|i| self.cards.get(i))
            .and_then(|c| c.thumbnail.as_ref());
        for _ in 0..2 {
            self.renderer.wait_dwm_vblanks(1);
            if let Some(t) = thumb {
                t.revalidate_source();
            }
        }
    }

    fn finish_dual_swap_and_hide(
        &mut self,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        let incoming = self
            .dual_swap
            .as_ref()
            .map(|s| (s.incoming_hwnd, s.incoming_end_px));
        let incoming_hwnd = incoming.map(|(h, _)| h);
        let was_minimized = incoming_hwnd.is_some_and(|h| unsafe { IsIconic(h) }.as_bool());

        // 1. Lock `incoming` at 100% target rect (opacity 255), hide `outgoing`
        //    (`opacity = 0` -> `fVisible = false`), and commit with 1x `DwmFlush()` so the exact
        //    `t = 1.0` landing frame is visibly presented before unstaging & hiding the overlay.
        let _ = self.render_active_dual_swap_step(1.0, true)?;

        // Minimized window path: cover `target_rect` with a soft dark wake mask while the restored
        // app wakes its GPU surface behind the overlay, then fade out cleanly (`~270 ms` total).
        if was_minimized {
            if let Some((target_hwnd, target_rect_px)) = incoming {
                self.enter_minimized_wake_mask(target_hwnd, target_rect_px, last_frame_time)?;
                return Ok(());
            }
        }

        // Chromium/Chrome off-screen maximized path: freeze the exact landed `t = 1.0` frame on
        // the overlay, release the live DWM thumbnail behind it, unstage & activate Chrome, and
        // allow Viz to commit its on-monitor D3D surface offset before hiding the overlay.
        let needs_freeze_frame = self
            .dual_swap
            .as_ref()
            .filter(|s| s.animate_incoming)
            .and_then(|s| self.cards.get(s.incoming_card_index))
            .and_then(|c| c.thumbnail.as_ref())
            .is_some_and(DwmThumbnail::needs_freeze_frame_handoff);
        if needs_freeze_frame {
            if let Some((target_hwnd, target_rect_px)) = incoming {
                let work = self.window.placement().monitor_work_rect;
                let screen_capture_rect = RECT {
                    left: target_rect_px.left + work.left,
                    top: target_rect_px.top + work.top,
                    right: target_rect_px.right + work.left,
                    bottom: target_rect_px.bottom + work.top,
                };
                let render_res = crate::win32::renderer::with_captured_screen_rect_bgra(
                    screen_capture_rect,
                    |w, h, bgra| {
                        self.renderer
                            .render_freeze_frame(target_rect_px, w, h, bgra, true)
                    },
                );
                if let Some(res) = render_res {
                    let _ = res?;
                    self.clear_cards_and_thumbnails();
                    let _ = self.staged_windows.unstage(target_hwnd);
                    let _ = activate_window(target_hwnd, self.window.hwnd());
                    self.z_order_dirty_from_commit = true;
                    std::thread::sleep(Duration::from_millis(35));
                    self.renderer.wait_dwm_vblanks(1);
                    self.window.hide();
                    self.dual_swap = None;
                    self.captured_outgoing = None;
                    self.last_pointer_dip = None;

                    let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
                    self.renderer.shrink_for_idle();

                    tracing::debug!(
                        ?incoming_hwnd,
                        staged_count = self.staged_windows.len(),
                        "Stage Manager Dual-Swap completed via freeze-frame handoff; 0% CPU/GPU"
                    );
                    return Ok(());
                }
            }
        }

        // Non-minimized instant 0 ms handoff (unchanged).
        if let Some(target_hwnd) = incoming_hwnd {
            let _ = self.staged_windows.unstage(target_hwnd);
            let _ = activate_window(target_hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }

        self.wait_handoff_vblanks_revalidating(
            self.dual_swap
                .as_ref()
                .filter(|s| s.animate_incoming)
                .map(|s| s.incoming_card_index),
        );
        self.window.hide();
        self.dual_swap = None;
        self.clear_cards_and_thumbnails();
        self.captured_outgoing = None;
        self.last_pointer_dip = None;

        let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
        self.renderer.shrink_for_idle();

        tracing::debug!(
            ?incoming_hwnd,
            staged_count = self.staged_windows.len(),
            "Stage Manager Dual-Swap completed (t=1.0 -> unstage & activate -> 2 DwmFlush -> SW_HIDE -> unregister); 0% CPU/GPU"
        );
        Ok(())
    }

    /// Enters `OverlayState::MinimizedWakeMask` for a minimized (`IsIconic`) window at `t = 1.0`:
    /// 1. Renders the opaque `#18181B` mask over `target_rect_px` and waits 1x `DwmFlush()`.
    /// 2. Unregisters all active DWM thumbnails safely behind the opaque dark mask.
    /// 3. Disables DWM restore animations, unstages (if staged), and activates `incoming_hwnd`
    ///    so the real app wakes and repaints behind our `HWND_TOPMOST` overlay.
    /// 4. Arms the `0..180 ms` hold + `180..270 ms` cubic ease-out fade-out state.
    fn enter_minimized_wake_mask(
        &mut self,
        incoming_hwnd: HWND,
        target_rect_px: RECT,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let is_maximized = unsafe { GetWindowPlacement(incoming_hwnd, &mut wp) }.is_ok()
            && (wp.flags.0 & WPF_RESTORETOMAXIMIZED.0) != 0;

        // 1. Present opaque `#18181B` dark mask over `target_rect_px` and wait 1x `DwmFlush()`.
        let _ = self
            .renderer
            .render_wake_mask_frame(target_rect_px, is_maximized, 1.0, true)?;

        // 2. Unregister all active DWM thumbnails safely now that `target_rect_px` is masked.
        self.pop_in = None;
        self.dual_swap = None;
        self.clear_cards_and_thumbnails();
        self.captured_outgoing = None;
        self.last_pointer_dip = None;

        // 3. Disable DWM zoom-restore animation, activate (`SW_RESTORE`) the minimized window
        //    behind overlay, and THEN call `unstage` so any window that was staged off-screen
        //    before being minimized is moved back to its original `window_rect` after `SW_RESTORE`.
        set_dwm_transitions_disabled(incoming_hwnd, true);
        let _ = activate_window(incoming_hwnd, self.window.hwnd());
        let _ = self.staged_windows.unstage(incoming_hwnd);
        self.z_order_dirty_from_commit = true;

        // 4. Enter `OverlayState::MinimizedWakeMask` (keep overlay visible until `>= 270 ms`).
        self.wake_mask = Some(ActiveWakeMask {
            hwnd: incoming_hwnd,
            target_rect: target_rect_px,
            is_maximized,
            start_time: Instant::now(),
        });
        self.controller.begin_minimized_wake_mask();
        self.begin_vsync_segment("minimized_wake_mask", last_frame_time);

        tracing::debug!(
            ?incoming_hwnd,
            is_maximized,
            ?target_rect_px,
            "Entered MinimizedWakeMask (180ms hold + 90ms ease-out fade)"
        );
        Ok(())
    }

    fn finish_wake_mask_and_hide(
        &mut self,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        self.finish_vsync_segment("completed_wake_mask", last_frame_time);
        self.window.hide();
        // Dropping `ActiveWakeMask` restores `set_dwm_transitions_disabled(hwnd, false)`.
        self.wake_mask = None;
        self.controller.reset_to_hidden_immediate();
        let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
        self.renderer.shrink_for_idle();
        tracing::debug!("MinimizedWakeMask completed; SW_HIDE and restored DWM transitions");
        Ok(())
    }

    fn on_alt_tab_cancel(&mut self, last_frame_time: &mut Option<Instant>) {
        if self.controller.state() == OverlayState::ClosingOverview
            && self.pending_alt_tab_from_overview.take().is_some()
        {
            self.controller.cancel_overview_handoff_to_alt_tab();
            tracing::debug!("Canceled pending Overview -> Alt+Tab handoff via Escape");
            return;
        }
        if self.controller.state().is_overview_interactive() {
            self.on_overview_escape(last_frame_time);
            return;
        }
        keyboard_hook::notify_overlay_closing();
        self.last_pointer_dip = None;

        if let CancelOutcome::StartClosing { was_idle } = self.controller.cancel() {
            tracing::debug!("Canceled floating dock switcher via Escape");
            if was_idle {
                self.begin_vsync_segment("strip_close", last_frame_time);
            }
        }
    }

    fn on_overview_toggle_hotkey(
        &mut self,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        match self.controller.state() {
            OverlayState::Hidden => {
                self.open_overview_session(true, last_frame_time)?;
            }
            OverlayState::OpeningOverview | OverlayState::Overview => {
                self.begin_close_overview(last_frame_time);
            }
            OverlayState::ClosingOverview => {
                self.pending_alt_tab_from_overview = None;
                if self.controller.reopen_overview_from_closing() {
                    self.overview_nav_hotkeys = Some(OverviewNavHotkeysGuard::register());
                    keyboard_hook::notify_overview_active(true);
                    tracing::debug!("Reversed ClosingOverview back into OpeningOverview");
                }
            }
            OverlayState::Opening
            | OverlayState::Open
            | OverlayState::Closing
            | OverlayState::MinimizedWakeMask => {
                // Cleanly switch from Floating Dock or MinimizedWakeMask straight into Overview.
                if self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                    self.finish_vsync_segment("switched_to_overview", last_frame_time);
                }
                self.wake_mask = None;
                self.open_overview_session(false, last_frame_time)?;
            }
            OverlayState::PoppingIn
            | OverlayState::Transitioning
            | OverlayState::TransitioningOverview => {
                // Avoid interrupting a mid-flight activation handoff.
            }
        }
        Ok(())
    }

    fn open_overview_session(
        &mut self,
        _sync_work_area: bool,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        // Overview always spans the full monitor (`rcMonitor`) so it is never clipped at the
        // bottom when the bottom-edge dock AppBar (`AlwaysVisible`) shrinks `rcWork`.
        self.sync_full_monitor_for_overview()?;
        self.dock.set_overview_active(true);
        crate::notch::window::notify_shell_overlay_mode(true, false);

        self.dual_swap = None;
        self.pop_in = None;
        self.wake_mask = None;
        self.clear_overview_runtime_state();
        self.renderer.refresh_wallpaper_cache();
        self.clear_cards_and_thumbnails();
        self.layouts_buf.clear();
        self.last_pointer_dip = None;

        let dest_hwnd = self.window.hwnd();
        let pl = self.window.placement();
        let work = pl.monitor_work_rect;
        let dpi_scale = self.renderer.dpi_scale();

        let entries = enumerate_switcher_windows(dest_hwnd);
        self.cards = entries
            .into_iter()
            .take(MAX_SWITCHER_CARDS)
            .map(|entry| SwitcherCard {
                entry,
                thumbnail: None,
            })
            .collect();

        // Register DWM thumbnails in REVERSE Z-order (backmost -> frontmost / index 0 last)
        // because DWM composites the most recently registered thumbnail on top.
        // `self.cards` keeps its original front-to-back order so the grid layout stays unchanged.
        for idx in (0..self.cards.len()).rev() {
            let hwnd = self.cards[idx].entry.hwnd;
            self.cards[idx].thumbnail = DwmThumbnail::register(dest_hwnd, hwnd);
        }

        let source_sizes: Vec<Option<(i32, i32)>> = self
            .cards
            .iter()
            .map(|card| {
                card.thumbnail
                    .as_ref()
                    .and_then(DwmThumbnail::source_size)
                    .or_else(|| {
                        if card.entry.is_minimized {
                            None
                        } else {
                            let rc = self.resolve_target_rect(card.entry.hwnd, work);
                            let w = rc.right - rc.left;
                            let h = rc.bottom - rc.top;
                            (w > 0 && h > 0).then_some((w, h))
                        }
                    })
            })
            .collect();

        self.controller.set_viewport_size_dip(
            self.renderer.viewport_width_dip(),
            self.renderer.viewport_height_dip(),
        );
        self.controller.begin_overview(&source_sizes);

        // Warm cached `HICON -> ID2D1Bitmap1` application icons once on Overview open.
        let card_hwnds: Vec<HWND> = self.cards.iter().map(|c| c.entry.hwnd).collect();
        self.renderer.warm_window_icons(&card_hwnds);

        let overlay_w = self.renderer.viewport_width_dip();
        let overlay_h = self.renderer.viewport_height_dip();
        let ws_rect = self.controller.overview_workspace_rect();
        let search_rect = self.overview_top_search_bar_rect();

        self.overview_desktops = desktops::query_virtual_desktops();
        self.overview_desktop_pills = compute_desktop_strip_pills(
            overlay_w,
            search_rect.bottom,
            ws_rect.top,
            self.overview_desktops.desktops.len(),
        );
        self.overview_hovered_desktop = None;

        self.overview_app_dock = compute_app_dock_layout(
            overlay_w,
            overlay_h,
            ws_rect.bottom,
            self.controller.dock_current_scales(),
        );
        self.overview_hovered_dock_card = None;

        self.overview_starts.clear();
        self.overview_starts.reserve(self.cards.len());
        for (idx, card) in self.cards.iter().enumerate() {
            let slot_thumb_px = self
                .controller
                .overview_slots()
                .get(idx)
                .map(|s| rect_f_to_physical_rect(s.thumb_rect, dpi_scale))
                .unwrap_or_default();
            let is_staged = self.staged_windows.get_rect(card.entry.hwnd).is_some();
            let is_minimized =
                card.entry.is_minimized || unsafe { IsIconic(card.entry.hwnd) }.as_bool();
            let is_offscreen_or_minimized = is_staged || is_minimized;
            let start_rect_px = if is_offscreen_or_minimized {
                scale_physical_rect_around_center(slot_thumb_px, OVERVIEW_OFFSCREEN_START_SCALE)
            } else {
                let screen_rc = self.resolve_target_rect(card.entry.hwnd, work);
                screen_rect_to_overlay_client(screen_rc, work.left, work.top)
            };
            self.overview_starts.push(OverviewCardStart {
                start_rect_px,
                relayout_from_px: slot_thumb_px,
                was_visible_before_filter: true,
                is_offscreen_or_minimized,
                search_title_lower: card.entry.title.to_lowercase(),
                search_class_lower: query_window_class_name_lower(card.entry.hwnd),
            });
        }

        self.overview_nav_hotkeys = Some(OverviewNavHotkeysGuard::register());
        keyboard_hook::notify_overview_active(true);

        let _ = self.render_overview_step(0.0, false)?;
        self.window.show_no_activate();

        tracing::info!(
            cards = self.cards.len(),
            "Opened GNOME-Style Overview"
        );
        self.begin_vsync_segment("overview_open", last_frame_time);
        Ok(())
    }

    fn on_overview_escape(&mut self, last_frame_time: &mut Option<Instant>) {
        if !self.controller.state().is_overview_interactive() {
            return;
        }
        if !self.overview_search_query.is_empty() {
            self.overview_search_query.clear();
            self.apply_overview_search_filter(last_frame_time);
        } else {
            self.begin_close_overview(last_frame_time);
        }
    }

    fn on_overview_search_char(&mut self, ch: char, last_frame_time: &mut Option<Instant>) {
        if !self.controller.state().is_overview_interactive() {
            return;
        }
        if self.overview_search_query.chars().count() >= MAX_OVERVIEW_SEARCH_LEN {
            return;
        }
        if ch == ' '
            && (self.overview_search_query.is_empty() || self.overview_search_query.ends_with(' '))
        {
            return;
        }
        self.overview_search_query.push(ch);
        self.apply_overview_search_filter(last_frame_time);
    }

    fn on_overview_search_backspace(&mut self, last_frame_time: &mut Option<Instant>) {
        if !self.controller.state().is_overview_interactive() {
            return;
        }
        if self.overview_search_query.pop().is_some() {
            self.apply_overview_search_filter(last_frame_time);
        }
    }

    fn apply_overview_search_filter(&mut self, last_frame_time: &mut Option<Instant>) {
        let was_animating = self.controller.has_active_animation();
        let progress = self.controller.overview_progress();
        let dpi_scale = self.renderer.dpi_scale();

        // Snapshot each card's instantaneous on-screen rect & visibility BEFORE changing filter.
        self.build_overview_render_items(progress);
        for (card_idx, item) in self.overview_items_buf.iter().enumerate() {
            if let Some(start) = self.overview_starts.get_mut(card_idx) {
                start.relayout_from_px = item.thumb_rect_px;
                start.was_visible_before_filter = item.visible;
            }
        }

        let query = self.overview_search_query.as_str();
        let matching_indices: Vec<usize> = self
            .overview_starts
            .iter()
            .enumerate()
            .filter(|(_, meta)| {
                matches_overview_search(&meta.search_title_lower, &meta.search_class_lower, query)
            })
            .map(|(idx, _)| idx)
            .collect();

        self.overview_search_utf16.clear();
        self.overview_search_utf16
            .extend(self.overview_search_query.encode_utf16());

        self.last_pointer_dip = None;
        self.controller.apply_overview_filter(matching_indices);

        // For cards re-appearing from hidden (e.g. after Backspace), start them slightly scaled
        // down around their new centered slot so they glide cleanly into place.
        let filtered = self.controller.overview_filtered_indices();
        let slots = self.controller.overview_slots();
        for (vis_idx, &card_idx) in filtered.iter().enumerate() {
            if let (Some(start), Some(slot)) = (
                self.overview_starts.get_mut(card_idx),
                slots.get(vis_idx),
            ) {
                if !start.was_visible_before_filter {
                    let reappear_dip =
                        scale_rect_around_center(slot.thumb_rect, OVERVIEW_REAPPEAR_START_SCALE);
                    start.relayout_from_px = rect_f_to_physical_rect(reappear_dip, dpi_scale);
                }
            }
        }

        tracing::debug!(
            query = %self.overview_search_query,
            matches = self.controller.overview_filtered_indices().len(),
            total = self.cards.len(),
            "Updated GNOME Overview live search filter"
        );

        if !was_animating && self.controller.has_active_animation() {
            self.begin_vsync_segment("overview_filter", last_frame_time);
        }
    }

    fn begin_close_overview(&mut self, last_frame_time: &mut Option<Instant>) {
        if !self.controller.state().is_overview_interactive() {
            return;
        }
        let was_idle = !self.controller.has_active_animation();
        self.overview_nav_hotkeys = None;
        // Keep `OVERVIEW_ACTIVE = true` throughout `ClosingOverview` so Start Menu stays blocked
        // until `SettledOverviewHidden` hides the overlay.
        self.last_pointer_dip = None;

        if self.controller.close_overview() {
            tracing::debug!("Closing GNOME Overview smoothly");
            if was_idle {
                self.begin_vsync_segment("overview_close", last_frame_time);
            }
        }
    }

    fn on_overview_nav(
        &mut self,
        direction: GridDirection,
        last_frame_time: &mut Option<Instant>,
    ) {
        if !self.controller.state().is_overview_interactive() {
            return;
        }
        let was_animating = self.controller.has_active_animation();
        self.last_pointer_dip = None;
        if self.controller.navigate_overview(direction) && !was_animating {
            self.begin_vsync_segment("overview_nav", last_frame_time);
        }
    }

    fn on_overview_confirm(
        &mut self,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        if !self.controller.state().is_overview_interactive() {
            return Ok(());
        }
        let target_card = self
            .controller
            .overview_focused_card_index()
            .or_else(|| self.controller.overview_card_index_for_slot(0));
        if let Some(incoming_index) = target_card {
            self.start_overview_transition(incoming_index, last_frame_time)?;
        } else if self.cards.is_empty() {
            self.begin_close_overview(last_frame_time);
        }
        Ok(())
    }

    fn on_overview_mouse_event(
        &mut self,
        event: MouseEvent,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        let was_animating = self.controller.has_active_animation();
        let dpi_scale = self.renderer.dpi_scale();

        match event {
            MouseEvent::Move { x_px, y_px } => {
                let x_dip = (x_px as f32) / dpi_scale;
                let y_dip = (y_px as f32) / dpi_scale;
                self.last_pointer_dip = Some((x_dip, y_dip));

                self.rebuild_overview_app_dock();
                self.update_overview_dock_magnification(Some((x_dip, y_dip)));

                let desktop_hit =
                    hit_test_desktop_strip(&self.overview_desktop_pills, x_dip, y_dip);
                let dock_hit = self.overview_app_dock.hit_test_item(x_dip, y_dip);
                let chrome_hover_changed = self.overview_hovered_desktop != desktop_hit
                    || self.overview_hovered_dock_card != dock_hit;
                self.overview_hovered_desktop = desktop_hit;
                self.overview_hovered_dock_card = dock_hit;

                if desktop_hit.is_some() || self.overview_app_dock.contains_point(x_dip, y_dip) {
                    self.controller.set_overview_hovered_index(None);
                } else if !was_animating {
                    let hit =
                        hit_test_overview_grid(self.controller.overview_slots(), x_dip, y_dip);
                    self.controller.set_overview_hovered_index(hit);
                }

                if !was_animating && !self.controller.has_active_animation() && chrome_hover_changed
                {
                    let _ = self.render_overview_step(self.controller.overview_progress(), false)?;
                }
            }
            MouseEvent::Leave => {
                self.last_pointer_dip = None;
                let desktop_changed = self.overview_hovered_desktop.take().is_some();
                let dock_changed = self.overview_hovered_dock_card.take().is_some();
                self.update_overview_dock_magnification(None);
                self.controller.set_overview_hovered_index(None);
                if !was_animating
                    && !self.controller.has_active_animation()
                    && (desktop_changed || dock_changed)
                {
                    let _ = self.render_overview_step(self.controller.overview_progress(), false)?;
                }
            }
            MouseEvent::LeftDown { x_px, y_px } => {
                let x_dip = (x_px as f32) / dpi_scale;
                let y_dip = (y_px as f32) / dpi_scale;
                if self.overview_top_search_bar_rect().contains(x_dip, y_dip) {
                    return Ok(());
                }
                if let Some(target) =
                    hit_test_desktop_strip(&self.overview_desktop_pills, x_dip, y_dip)
                {
                    match target {
                        DesktopStripTarget::Desktop(target_idx) => {
                            let current_idx = self.overview_desktops.active_index;
                            if target_idx != current_idx {
                                self.close_overview_immediately_for_desktop_switch(last_frame_time)?;
                                desktops::switch_desktop(current_idx, target_idx);
                            }
                        }
                        DesktopStripTarget::AddDesktop => {
                            desktops::create_desktop();
                            thread::sleep(Duration::from_millis(120));
                            self.open_overview_session(false, last_frame_time)?;
                        }
                    }
                    return Ok(());
                }
                self.rebuild_overview_app_dock();
                if self.overview_app_dock.contains_point(x_dip, y_dip) {
                    if let Some(card_idx) = self.overview_app_dock.hit_test_item(x_dip, y_dip) {
                        self.start_overview_transition(card_idx, last_frame_time)?;
                    }
                    return Ok(());
                }
                if let Some(clicked_slot) =
                    hit_test_overview_grid(self.controller.overview_slots(), x_dip, y_dip)
                {
                    if let Some(card_idx) = self.controller.overview_card_index_for_slot(clicked_slot)
                    {
                        self.start_overview_transition(card_idx, last_frame_time)?;
                    }
                } else {
                    self.begin_close_overview(last_frame_time);
                }
                return Ok(());
            }
            MouseEvent::Wheel { .. } => {}
        }

        if !was_animating && self.controller.has_active_animation() {
            self.begin_vsync_segment("overview_hover", last_frame_time);
        }
        Ok(())
    }

    fn start_overview_transition(
        &mut self,
        incoming_index: usize,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        let Some((incoming_hwnd, incoming_was_minimized)) = self
            .cards
            .get(incoming_index)
            .map(|c| (c.entry.hwnd, c.entry.is_minimized))
        else {
            return Ok(());
        };

        let progress = self.controller.overview_progress();
        let workspace_rect_dip = rect_f_to_d2d_rect(self.controller.overview_workspace_rect());
        self.build_overview_render_items(progress);
        let count = self
            .overview_items_buf
            .len()
            .min(self.overview_starts.len());
        if incoming_index >= count {
            return Ok(());
        }

        let pl = self.window.placement();
        let work = pl.monitor_work_rect;
        let incoming_target_screen = self.resolve_target_rect(incoming_hwnd, work);
        let incoming_end_px =
            screen_rect_to_overlay_client(incoming_target_screen, work.left, work.top);

        let mut start_rects_px = Vec::with_capacity(count);
        let mut end_rects_px = Vec::with_capacity(count);
        let mut start_opacities = Vec::with_capacity(count);
        let mut fade_out_sibling = Vec::with_capacity(count);
        let mut was_visible = Vec::with_capacity(count);
        let mut stage_old_siblings_hwnds = Vec::new();

        for idx in 0..count {
            let item = &self.overview_items_buf[idx];
            let start_meta = &self.overview_starts[idx];
            let is_protected = self
                .cards
                .get(idx)
                .is_some_and(|c| should_keep_hands_off(c.entry.hwnd));
            let should_stage_old = self.stage_manager_enabled
                && idx != incoming_index
                && !start_meta.is_offscreen_or_minimized
                && !is_protected;
            if should_stage_old {
                if let Some(card) = self.cards.get(idx) {
                    stage_old_siblings_hwnds.push(card.entry.hwnd);
                }
            }
            let fade_out = idx != incoming_index
                && (start_meta.is_offscreen_or_minimized || should_stage_old);
            let end_rect = if idx == incoming_index {
                incoming_end_px
            } else {
                // Normal on-desktop siblings return cleanly to their exact desktop bounds.
                start_meta.start_rect_px
            };
            let start_rect = if item.visible {
                item.thumb_rect_px
            } else {
                // Filtered-out card (e.g. hidden by live search) starts from its desktop bounds.
                end_rect
            };
            start_rects_px.push(start_rect);
            end_rects_px.push(end_rect);
            start_opacities.push(if item.visible { item.opacity } else { 0 });
            fade_out_sibling.push(fade_out);
            was_visible.push(item.visible);
        }

        let start_canvas_alpha = progress.clamp(0.0, 1.0);

        if self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
            self.finish_vsync_segment("handed_off_to_overview_select", last_frame_time);
        }

        self.overview_nav_hotkeys = None;
        self.last_pointer_dip = None;

        let dest_hwnd = self.window.hwnd();
        let viewport_h_px = pl.height_px as i32;

        // Because Overview thumbnails are registered in reverse order (index 0 is topmost in DWM),
        // all non-minimized siblings already preserve their exact native desktop Z-order.
        // Promote ONLY `incoming_index` to the topmost DWM layer if it is not already index 0.
        if incoming_index != 0 {
            if let Some(new_thumb) = DwmThumbnail::register(dest_hwnd, incoming_hwnd) {
                new_thumb.update_dest_rect(start_rects_px[incoming_index], viewport_h_px, u8::MAX);
                self.cards[incoming_index].thumbnail = Some(new_thumb);
            }
        }

        let _ = self.controller.begin_overview_transition(incoming_index);
        self.overview_transition = Some(ActiveOverviewTransition {
            incoming_index,
            incoming_hwnd,
            incoming_was_minimized,
            stage_old_siblings_hwnds,
            start_rects_px,
            end_rects_px,
            start_opacities,
            fade_out_sibling,
            was_visible,
            start_canvas_alpha,
            workspace_rect_dip,
        });

        tracing::info!(
            incoming_index,
            ?incoming_hwnd,
            incoming_was_minimized,
            ?incoming_end_px,
            "Started GNOME Overview window-selection transition"
        );

        let _ = self.render_active_overview_transition_step(0.0, false)?;
        self.begin_vsync_segment("overview_select", last_frame_time);
        Ok(())
    }

    fn build_overview_render_items(&mut self, progress: f32) {
        let scale = self.renderer.dpi_scale();
        let p = progress.clamp(0.0, 1.0);
        let relayout_t = self.controller.overview_relayout_progress();
        let focused_card_idx = self.controller.overview_focused_card_index();
        let slots = self.controller.overview_slots();
        let filtered = self.controller.overview_filtered_indices();
        let count = self
            .cards
            .len()
            .min(self.overview_starts.len())
            .min(MAX_SWITCHER_CARDS);

        let mut card_to_slot = [None; MAX_SWITCHER_CARDS];
        for (vis_idx, &card_idx) in filtered.iter().enumerate() {
            if card_idx < count && vis_idx < slots.len() {
                card_to_slot[card_idx] = Some(vis_idx);
            }
        }

        self.overview_items_buf.clear();
        self.overview_items_buf.reserve(count);

        for card_idx in 0..count {
            let Some(vis_idx) = card_to_slot[card_idx] else {
                self.overview_items_buf.push(OverviewRenderItem {
                    thumb_rect_px: RECT::default(),
                    thumb_rect_dip: D2D_RECT_F::default(),
                    pill_rect_dip: D2D_RECT_F::default(),
                    opacity: 0,
                    emphasis: 0.0,
                    is_selected: false,
                    visible: false,
                });
                continue;
            };

            let slot = slots[vis_idx];
            let start = &self.overview_starts[card_idx];
            let emphasis = self.controller.card_emphasis(card_idx).clamp(0.0, 1.0);
            let hover_scale = 1.0 + OVERVIEW_HOVER_SCALE_GAIN * emphasis * p;
            let scaled_thumb_dip = scale_rect_around_center(slot.thumb_rect, hover_scale);
            let target_thumb_px = rect_f_to_physical_rect(scaled_thumb_dip, scale);

            let grid_rect_px = if relayout_t < 0.9995 {
                lerp_rect(start.relayout_from_px, target_thumb_px, relayout_t)
            } else {
                target_thumb_px
            };
            let thumb_rect_px = if progress < 0.9995 {
                if start.is_offscreen_or_minimized {
                    // Staged & minimized windows fade + scale gently (0.92 <-> 1.0) in place at
                    // their grid slot instead of flying out of / back into the desktop center.
                    let in_place_scale =
                        OVERVIEW_OFFSCREEN_START_SCALE + (1.0 - OVERVIEW_OFFSCREEN_START_SCALE) * p;
                    scale_physical_rect_around_center(grid_rect_px, in_place_scale)
                } else {
                    lerp_rect(start.start_rect_px, grid_rect_px, progress)
                }
            } else {
                grid_rect_px
            };
            let thumb_rect_dip = physical_rect_to_d2d_rect(thumb_rect_px, scale);

            let pill_w = slot.pill_rect.width();
            let thumb_cx_dip = (thumb_rect_dip.left + thumb_rect_dip.right) * 0.5;
            let pill_top = thumb_rect_dip.bottom + OVERVIEW_TITLE_GAP_DIP;
            let pill_rect_dip = D2D_RECT_F {
                left: thumb_cx_dip - pill_w * 0.5,
                top: pill_top,
                right: thumb_cx_dip + pill_w * 0.5,
                bottom: pill_top + OVERVIEW_TITLE_HEIGHT_DIP,
            };

            let base_opacity = if start.is_offscreen_or_minimized {
                spring_progress_to_opacity(progress)
            } else {
                u8::MAX
            };
            let opacity = if !start.was_visible_before_filter && relayout_t < 0.9995 {
                let fade = relayout_t.clamp(0.0, 1.0);
                ((f32::from(base_opacity)) * fade).round() as u8
            } else {
                base_opacity
            };

            self.overview_items_buf.push(OverviewRenderItem {
                thumb_rect_px,
                thumb_rect_dip,
                pill_rect_dip,
                opacity,
                emphasis,
                is_selected: focused_card_idx == Some(card_idx),
                visible: true,
            });
        }
    }

    /// Cleanly hides the Overview overlay, unregisters all DWM thumbnails, and resets state
    /// to `Hidden` right before injecting a Virtual Desktop switch via `SendInput`.
    fn close_overview_immediately_for_desktop_switch(
        &mut self,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        self.finish_vsync_segment("desktop_switch_close", last_frame_time);
        self.window.hide();
        self.clear_overview_runtime_state();
        self.clear_cards_and_thumbnails();
        self.controller.reset_to_hidden_immediate();
        self.last_pointer_dip = None;
        let _ = self.sync_work_area_while_hidden();
        self.dock.set_overview_active(false);
        let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
        self.renderer.shrink_for_idle();
        Ok(())
    }

    /// Top-aligned Search Bar pill rect leaving clean room right below it for the Top Desktop Strip.
    fn overview_top_search_bar_rect(&self) -> RectF {
        let base = self.controller.overview_search_bar_rect();
        let h = base.height();
        let top = 14.0_f32.min(base.top);
        RectF::new(base.left, top, base.right, top + h)
    }

    fn rebuild_overview_app_dock(&mut self) {
        let overlay_w = self.renderer.viewport_width_dip();
        let overlay_h = self.renderer.viewport_height_dip();
        let ws_bottom = self.controller.overview_workspace_rect().bottom;
        self.overview_app_dock = compute_app_dock_layout(
            overlay_w,
            overlay_h,
            ws_bottom,
            self.controller.dock_current_scales(),
        );
    }

    fn update_overview_dock_magnification(&mut self, pointer_dip: Option<(f32, f32)>) {
        if let Some((x_dip, y_dip)) = pointer_dip {
            if self.overview_app_dock.is_in_magnification_zone(x_dip, y_dip) {
                let mut rest_centers = [0.0_f32; MAX_SWITCHER_CARDS];
                let count = self.overview_app_dock.items.len().min(MAX_SWITCHER_CARDS);
                for (i, item) in self.overview_app_dock.items.iter().take(count).enumerate() {
                    rest_centers[i] = item.rest_center_x;
                }
                self.controller
                    .set_dock_target_scales_from_cursor(Some(x_dip), &rest_centers[..count]);
                return;
            }
        }
        self.controller.set_dock_target_scales_from_cursor(None, &[]);
    }

    fn render_overview_step(
        &mut self,
        progress: f32,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let p = progress.clamp(0.0, 1.0);
        let ui_alpha = ((p - 0.30) / 0.70).clamp(0.0, 1.0);
        let workspace_rect_dip = rect_f_to_d2d_rect(self.controller.overview_workspace_rect());
        let search_bar_rect_dip = rect_f_to_d2d_rect(self.overview_top_search_bar_rect());
        let visible_match_count = self.controller.overview_filtered_indices().len();
        self.rebuild_overview_app_dock();
        self.build_overview_render_items(progress);
        self.renderer.render_overview_frame(
            p,
            ui_alpha,
            workspace_rect_dip,
            search_bar_rect_dip,
            &self.overview_search_utf16,
            visible_match_count,
            &self.overview_desktops,
            &self.overview_desktop_pills,
            self.overview_hovered_desktop,
            &self.overview_app_dock,
            self.overview_hovered_dock_card,
            &self.cards,
            &self.overview_items_buf,
            wait_for_vblank,
        )
    }

    /// Renders 1 exact final `t = 0.0` frame before `SW_HIDE` when `ClosingOverview` settles:
    /// fullscreen wallpaper (`corner_radius = 0.0`), search pill hidden, and every non-minimized
    /// window locked at its exact `DWMWA_EXTENDED_FRAME_BOUNDS` rect.
    fn render_overview_final_close_frame(&mut self) -> Result<PresentOutcome, String> {
        let scale = self.renderer.dpi_scale();
        let workspace_rect_dip = rect_f_to_d2d_rect(self.controller.overview_workspace_rect());
        let search_bar_rect_dip = rect_f_to_d2d_rect(self.controller.overview_search_bar_rect());
        let count = self
            .cards
            .len()
            .min(self.overview_starts.len())
            .min(MAX_SWITCHER_CARDS);

        self.overview_items_buf.clear();
        self.overview_items_buf.reserve(count);
        for card_idx in 0..count {
            let start = &self.overview_starts[card_idx];
            let visible = !start.is_offscreen_or_minimized;
            self.overview_items_buf.push(OverviewRenderItem {
                thumb_rect_px: if visible {
                    start.start_rect_px
                } else {
                    RECT::default()
                },
                thumb_rect_dip: if visible {
                    physical_rect_to_d2d_rect(start.start_rect_px, scale)
                } else {
                    D2D_RECT_F::default()
                },
                pill_rect_dip: D2D_RECT_F::default(),
                opacity: if visible { u8::MAX } else { 0 },
                emphasis: 0.0,
                is_selected: false,
                visible,
            });
        }

        self.renderer.render_overview_frame(
            0.0,
            0.0,
            workspace_rect_dip,
            search_bar_rect_dip,
            &[],
            count,
            &self.overview_desktops,
            &self.overview_desktop_pills,
            None,
            &self.overview_app_dock,
            None,
            &self.cards,
            &self.overview_items_buf,
            true,
        )
    }

    fn render_active_overview_transition_step(
        &mut self,
        t: f32,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let Some(tr) = &self.overview_transition else {
            return Ok(PresentOutcome::Presented);
        };

        let count = self
            .cards
            .len()
            .min(tr.start_rects_px.len())
            .min(tr.end_rects_px.len())
            .min(tr.start_opacities.len())
            .min(tr.fade_out_sibling.len())
            .min(tr.was_visible.len());
        self.overview_transition_rects_buf.clear();
        self.overview_transition_opacities_buf.clear();
        self.overview_transition_rects_buf.reserve(count);
        self.overview_transition_opacities_buf.reserve(count);

        for idx in 0..count {
            if idx == tr.incoming_index {
                self.overview_transition_rects_buf.push(lerp_rect(
                    tr.start_rects_px[idx],
                    tr.end_rects_px[idx],
                    t,
                ));
                self.overview_transition_opacities_buf.push(u8::MAX);
            } else if tr.fade_out_sibling[idx] {
                // Staged/minimized siblings (and old desktop siblings being staged in Stage Mode)
                // fade out smoothly in place to opacity 0.
                self.overview_transition_rects_buf
                    .push(tr.start_rects_px[idx]);
                self.overview_transition_opacities_buf
                    .push(compute_overview_sibling_opacity(tr.start_opacities[idx], t));
            } else if tr.was_visible[idx] {
                // Normal on-desktop sibling windows stay at full opacity (255) and glide back
                // to their exact desktop `DWMWA_EXTENDED_FRAME_BOUNDS` in lockstep with wallpaper zoom.
                self.overview_transition_rects_buf.push(lerp_rect(
                    tr.start_rects_px[idx],
                    tr.end_rects_px[idx],
                    t,
                ));
                self.overview_transition_opacities_buf.push(u8::MAX);
            } else {
                // Non-minimized sibling that was hidden by a live search filter fades smoothly
                // back in at its exact desktop position so it never pops in at `SW_HIDE`.
                self.overview_transition_rects_buf
                    .push(tr.end_rects_px[idx]);
                self.overview_transition_opacities_buf
                    .push(spring_progress_to_opacity(t));
            }
        }

        // Zoom the Workspace Card smoothly back to fullscreen `rcWork` (`0.0` at `t = 1.0`)
        // in lockstep with the critically damped selection spring.
        let zoom_progress = (tr.start_canvas_alpha * (1.0 - t.clamp(0.0, 1.0))).clamp(0.0, 1.0);
        self.renderer.render_overview_transition_frame(
            zoom_progress,
            tr.workspace_rect_dip,
            &self.cards,
            &self.overview_transition_rects_buf,
            &self.overview_transition_opacities_buf,
            tr.incoming_index,
            wait_for_vblank,
        )
    }

    fn finish_overview_transition_and_hide(&mut self) -> Result<(), String> {
        let incoming_hwnd = self.overview_transition.as_ref().map(|t| t.incoming_hwnd);
        let incoming_was_minimized = self
            .overview_transition
            .as_ref()
            .is_some_and(|t| t.incoming_was_minimized);

        // 1. Lock selected window & all non-minimized siblings at 100% target desktop bounds
        //    (t = 1.0), hide minimized siblings, and lock wallpaper at fullscreen `rcWork`.
        let _ = self.render_active_overview_transition_step(1.0, false)?;

        // 2. If Stage Mode is active, stage old on-desktop siblings off-screen; then unstage
        //    the selected window (if parked) and activate/restore it underneath our `rcWork` overlay.
        let work = self.window.placement().monitor_work_rect;
        if let Some(tr) = &self.overview_transition {
            for &old_hwnd in &tr.stage_old_siblings_hwnds {
                self.staged_windows.stage(old_hwnd, work);
            }
        }
        if let Some(target_hwnd) = incoming_hwnd {
            let _ = self.staged_windows.unstage(target_hwnd);
            let _ = activate_window(target_hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }

        // 3. Zero-flicker handoff: wait for `GetForegroundWindow() == incoming_hwnd`,
        //    allowing up to 10 `DwmFlush()` cycles if the target window was minimized (`SW_RESTORE`).
        let max_flushes = if incoming_was_minimized {
            MAX_MINIMIZED_HANDOFF_VBLANKS
        } else {
            MAX_FOREGROUND_HANDOFF_VBLANKS
        };
        let mut total_flushes = 0u32;
        let mut confirmed_flushes = 0u32;
        let overview_incoming_idx = self.overview_transition.as_ref().map(|t| t.incoming_index);
        while total_flushes < max_flushes {
            if let Some(thumb) = overview_incoming_idx
                .and_then(|i| self.cards.get(i))
                .and_then(|c| c.thumbnail.as_ref())
            {
                thumb.revalidate_source();
            }
            self.renderer.wait_dwm_vblanks(1);
            total_flushes += 1;

            if let Some(target_hwnd) = incoming_hwnd {
                if is_foreground_window(target_hwnd) {
                    confirmed_flushes += 1;
                    if confirmed_flushes >= MIN_CONFIRMED_FOREGROUND_VBLANKS {
                        break;
                    }
                }
            } else {
                break;
            }
        }

        // 4. `SW_HIDE`, unregister all thumbnails, and return to `Hidden` (0% CPU/GPU).
        self.window.hide();
        self.clear_overview_runtime_state();
        self.clear_cards_and_thumbnails();
        self.captured_outgoing = None;
        self.last_pointer_dip = None;
        let _ = self.sync_work_area_while_hidden();
        self.dock.set_overview_active(false);

        let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
        self.renderer.shrink_for_idle();

        tracing::debug!(
            ?incoming_hwnd,
            total_flushes,
            foreground_confirmed = (confirmed_flushes > 0),
            "GNOME Overview selection completed (t=1.0 -> foreground confirmed -> SW_HIDE -> unregistered all thumbnails); 0% CPU/GPU"
        );
        Ok(())
    }

    /// Completes a smooth `ClosingOverview -> Opening` (Alt+Tab Floating Dock left strip) handoff
    /// while keeping the overlay `HWND` continuously visible (ZERO `SW_HIDE` / desktop flash).
    fn handoff_overview_to_alt_tab_strip(
        &mut self,
        pending: PendingAltTabFromOverview,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        self.clear_overview_runtime_state();
        self.dock.set_overview_active(false);

        let (base_sizes, card_ids, out_id) = self.capture_and_populate_strip();
        self.controller
            .begin_alt_tab_from_hidden(base_sizes, card_ids, out_id, pending.reverse);

        let extra_count = pending.extra_steps.unsigned_abs();
        let extra_reverse = pending.extra_steps < 0;
        for _ in 0..extra_count {
            let _ = self.controller.step_non_hidden_alt_tab(extra_reverse);
        }

        // Prime initial strip frame on the already-visible overlay (no `SW_HIDE`).
        self.present_initial_strip_frame_and_show()?;

        if pending.commit_on_open {
            // User already released `Alt` / lifted 3 fingers while Overview was finishing its
            // smooth close: commit immediately into Dual-Swap / Pop-In for the selected target.
            keyboard_hook::notify_overlay_closing();
            let decision = self.controller.commit(self.stage_manager_enabled);
            self.execute_commit_outcome(decision, last_frame_time)?;
        } else {
            self.begin_vsync_segment("strip_open", last_frame_time);
        }

        tracing::debug!(
            reverse = pending.reverse,
            extra_steps = pending.extra_steps,
            commit_on_open = pending.commit_on_open,
            selected = ?self.controller.selected_index(),
            "Completed seamless Overview -> Alt+Tab left strip handoff"
        );
        Ok(())
    }

    /// Finishes activating the selected Overview window without calling `SW_HIDE` when an
    /// `Alt+Tab` handoff was queued during `TransitioningOverview`.
    fn finish_overview_transition_for_alt_tab_handoff(&mut self) -> Result<(), String> {
        let incoming_hwnd = self.overview_transition.as_ref().map(|t| t.incoming_hwnd);
        let _ = self.render_active_overview_transition_step(1.0, false)?;

        let work = self.window.placement().monitor_work_rect;
        if let Some(tr) = &self.overview_transition {
            for &old_hwnd in &tr.stage_old_siblings_hwnds {
                self.staged_windows.stage(old_hwnd, work);
            }
        }
        if let Some(target_hwnd) = incoming_hwnd {
            let _ = self.staged_windows.unstage(target_hwnd);
            let _ = activate_window(target_hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }
        self.wait_handoff_vblanks_revalidating(
            self.overview_transition.as_ref().map(|t| t.incoming_index),
        );
        Ok(())
    }

    fn clear_overview_runtime_state(&mut self) {
        keyboard_hook::notify_overview_active(false);
        self.renderer.release_wallpaper_cache();
        self.overview_nav_hotkeys = None;
        self.pending_alt_tab_from_overview = None;
        self.overview_transition = None;
        self.overview_starts.clear();
        self.overview_items_buf.clear();
        self.overview_desktop_pills.clear();
        self.overview_hovered_desktop = None;
        self.overview_app_dock = AppDockLayout::default();
        self.overview_hovered_dock_card = None;
        self.overview_search_query.clear();
        self.overview_search_utf16.clear();
        self.overview_transition_rects_buf.clear();
        self.overview_transition_opacities_buf.clear();
    }

    /// Resolves the on-screen target `RECT` of `hwnd`, preferring the saved original position in
    /// `staged_windows` when `hwnd` is currently parked off-screen.
    fn resolve_target_rect(&self, hwnd: HWND, work: RECT) -> RECT {
        if let Some(orig) = self.staged_windows.get_rect(hwnd) {
            return orig;
        }
        get_window_target_rect(hwnd, work)
    }

    fn activate_card_at(&mut self, index: Option<usize>) {
        if let Some(card) = index.and_then(|idx| self.cards.get(idx)) {
            let hwnd = card.entry.hwnd;
            tracing::debug!(
                selected_index = ?index,
                title = %card.entry.title,
                hwnd = ?hwnd,
                "Activating chosen window directly"
            );
            let _ = self.staged_windows.unstage(hwnd);
            let _ = activate_window(hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }
    }

    fn sync_full_monitor_for_overview(&mut self) -> Result<(), String> {
        if let Ok(full_mon) = OverlayPlacement::for_primary_monitor() {
            if self.window.sync_work_area_while_hidden(full_mon)? {
                let pl = self.window.placement();
                self.renderer
                    .resize_with_dpi(pl.width_px, pl.height_px, pl.dpi)?;
            }
        }
        self.controller.set_viewport_size_dip(
            self.renderer.viewport_width_dip(),
            self.renderer.viewport_height_dip(),
        );
        self.update_strip_safe_bottom_margin();
        Ok(())
    }

    fn sync_work_area_while_hidden(&mut self) -> Result<(), String> {
        if let Ok(full_mon) = OverlayPlacement::for_primary_monitor() {
            if self.window.sync_work_area_while_hidden(full_mon)? {
                let pl = self.window.placement();
                self.renderer
                    .resize_with_dpi(pl.width_px, pl.height_px, pl.dpi)?;
            }
        }
        self.controller.set_viewport_size_dip(
            self.renderer.viewport_width_dip(),
            self.renderer.viewport_height_dip(),
        );
        self.update_strip_safe_bottom_margin();
        Ok(())
    }

    fn present_initial_strip_frame_and_show(&mut self) -> Result<(), String> {
        self.controller.build_current_layouts(&mut self.layouts_buf);
        let _ = self.renderer.render_frame(
            self.controller.slide_progress(),
            &self.cards,
            &self.layouts_buf,
            self.controller.selected_index(),
            self.controller.focus_index(),
            false,
        )?;
        crate::notch::window::notify_shell_overlay_mode(false, true);
        self.window.show_no_activate();
        Ok(())
    }

    /// Captures the pre-Alt+Tab active foreground window (`outgoing_hwnd` + screen rect),
    /// enumerates eligible switcher windows, registers strip DWM thumbnails, and returns
    /// `(base_thumb_sizes, card_window_ids, outgoing_window_id)`.
    fn capture_and_populate_strip(&mut self) -> (Vec<(f32, f32)>, Vec<usize>, Option<usize>) {
        self.dual_swap = None;
        self.pop_in = None;
        self.clear_cards_and_thumbnails();
        self.z_order_dirty_from_commit = false;

        let dest_hwnd = self.window.hwnd();
        let monitor_work = self.window.placement().monitor_work_rect;
        // Never treat an off-screen staged window as the visible foreground outgoing window:
        // after minimizing the active app, Windows may briefly leave foreground on a staged
        // window, which would otherwise make `incoming == outgoing` and skip its fly-in animation.
        self.captured_outgoing = capture_foreground_outgoing_window(dest_hwnd, monitor_work)
            .filter(|(hwnd, _)| self.staged_windows.get_rect(*hwnd).is_none());
        let outgoing_id = self.captured_outgoing.map(|(hwnd, _)| hwnd.0 as usize);

        let entries = enumerate_switcher_windows(dest_hwnd);
        self.cards = entries
            .into_iter()
            .take(MAX_SWITCHER_CARDS)
            .map(|entry| {
                let thumbnail = DwmThumbnail::register(dest_hwnd, entry.hwnd);
                SwitcherCard { entry, thumbnail }
            })
            .collect();

        let base_sizes: Vec<(f32, f32)> = self
            .cards
            .iter()
            .map(|card| {
                let src_size = card.thumbnail.as_ref().and_then(DwmThumbnail::source_size);
                base_thumb_size_dip(src_size)
            })
            .collect();
        let card_ids: Vec<usize> = self
            .cards
            .iter()
            .map(|card| card.entry.hwnd.0 as usize)
            .collect();

        let registered_thumbs = self.cards.iter().filter(|c| c.thumbnail.is_some()).count();
        tracing::info!(
            total_cards = self.cards.len(),
            registered_thumbs,
            outgoing_captured = self.captured_outgoing.is_some(),
            "Populated floating dock previews and captured outgoing foreground window"
        );
        (base_sizes, card_ids, outgoing_id)
    }

    fn clear_cards_and_thumbnails(&mut self) {
        if !self.cards.is_empty() {
            let count = self.cards.len();
            self.cards.clear();
            tracing::debug!(count, "Dropped floating dock items and unregistered DWM thumbnails");
        }
        self.z_order_dirty_from_commit = false;
    }
}

impl Drop for ShellApp {
    fn drop(&mut self) {
        let _ = self.staged_windows.unstage_all();
        dock::emergency_restore_windows_taskbar();
        self.tray.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard_16_9_sizes(count: usize) -> Vec<(f32, f32)> {
        vec![base_thumb_size_dip(Some((1920, 1080))); count]
    }

    fn distinct_ids(count: usize) -> Vec<usize> {
        (1..=count).map(|i| i * 100).collect()
    }

    #[test]
    fn dual_swap_transitions_open_to_transitioning_to_hidden_within_fast_budget() {
        let mut ctrl = OverlayController::new();
        let ids = distinct_ids(4); // [100, 200, 300, 400]
        // Outgoing active window is ID 100 (index 0); Alt+Tab selects index 1 (ID 200 != 100)
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(4), ids, Some(100), false);
        assert_eq!(ctrl.selected_index(), Some(1));

        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                break;
            }
        }
        assert_eq!(ctrl.state(), OverlayState::Open);

        // Committing window 200 (!= outgoing 100) in Stage Manager mode enters `OverlayState::Transitioning`
        assert_eq!(
            ctrl.commit(true),
            CommitOutcome::BeginDualSwap {
                incoming_index: 1,
                was_idle: true,
            }
        );
        assert_eq!(ctrl.state(), OverlayState::Transitioning);
        assert!(ctrl.has_active_animation());

        // Step at 60Hz and verify critically damped silky ~400-450ms visual curve (`t >= 0.995` around 28-36 frames) with zero overshoot
        let mut completed_at_frame = None;
        for frame in 1..=50 {
            match ctrl.tick(1.0 / 60.0) {
                TickOutcome::AnimatingDualSwap(t) => {
                    assert!(
                        t > 0.0 && t < DUAL_SWAP_COMPLETE_PROGRESS && t <= 1.0,
                        "unexpected Dual-Swap progress t={t}"
                    );
                }
                TickOutcome::CompletedDualSwap { incoming_index } => {
                    assert_eq!(incoming_index, Some(1));
                    completed_at_frame = Some(frame);
                    break;
                }
                other => panic!("unexpected tick outcome during Dual-Swap: {other:?}"),
            }
        }

        let frames = completed_at_frame.expect("Dual-Swap failed to finish within 50 frames");
        assert!(
            (26..=38).contains(&frames),
            "expected silky ~400-450ms Dual-Swap settle at 60Hz (26-38 frames to t>=0.995), finished in {frames} frames"
        );
        assert_eq!(ctrl.state(), OverlayState::Hidden);
        assert!(!ctrl.has_active_animation());
    }

    #[test]
    fn skips_dual_swap_when_incoming_equals_outgoing_or_outgoing_missing() {
        let mut ctrl = OverlayController::new();
        let ids = distinct_ids(3); // [100, 200, 300]
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(3), ids.clone(), Some(100), false);

        // Navigate back to index 0 (ID 100 == outgoing 100)
        let _ = ctrl.step_non_hidden_alt_tab(true);
        assert_eq!(ctrl.selected_index(), Some(0));
        let _ = ctrl.tick(1.0 / 60.0);

        // Must skip `Transitioning` and go directly to `Closing`
        assert_eq!(
            ctrl.commit(true),
            CommitOutcome::DirectActivateAndClose {
                target_index: Some(0),
                was_idle: false,
            }
        );
        assert_eq!(ctrl.state(), OverlayState::Closing);

        // When `outgoing_window_id` is `None` (e.g. empty desktop after minimize) in Stage Manager
        // mode, still enter `BeginDualSwap` so staged/minimized windows fly in from the left strip.
        let mut no_out_ctrl = OverlayController::new();
        no_out_ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(3), ids, None, false);
        let _ = no_out_ctrl.tick(1.0 / 60.0);
        assert_eq!(
            no_out_ctrl.commit(true),
            CommitOutcome::BeginDualSwap {
                incoming_index: 1,
                was_idle: false,
            }
        );
        assert_eq!(no_out_ctrl.state(), OverlayState::Transitioning);
    }

    #[test]
    fn normal_mode_pop_in_runs_fast_ease_out_and_is_interruptible() {
        let mut ctrl = OverlayController::new();
        let ids = distinct_ids(3);
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(3), ids.clone(), Some(100), false);
        let _ = ctrl.tick(1.0 / 60.0);

        // Normal mode (`stage_manager_enabled == false`) enters `PoppingIn`, not `Transitioning`
        assert_eq!(
            ctrl.commit(false),
            CommitOutcome::BeginPopIn {
                incoming_index: 1,
                was_idle: false,
            }
        );
        assert_eq!(ctrl.state(), OverlayState::PoppingIn);

        // Interrupt mid-Pop-In returns cleanly to Floating Dock (`Opening`)
        assert!(matches!(ctrl.tick(1.0 / 60.0), TickOutcome::AnimatingPopIn(_)));
        assert!(ctrl.pop_in_progress() > 0.0 && ctrl.pop_in_progress() < 1.0);
        ctrl.interrupt_transition_into_alt_tab(standard_16_9_sizes(3), ids.clone(), Some(100), false);
        assert_eq!(ctrl.state(), OverlayState::Opening);

        // Re-commit in Normal mode and verify completion in ~140ms (~9 frames at 60Hz)
        let _ = ctrl.tick(1.0 / 60.0);
        assert!(matches!(ctrl.commit(false), CommitOutcome::BeginPopIn { .. }));
        let mut completed_at = None;
        for frame in 1..=20 {
            match ctrl.tick(1.0 / 60.0) {
                TickOutcome::AnimatingPopIn(t) => {
                    assert!(t > 0.0 && t < DUAL_SWAP_COMPLETE_PROGRESS);
                }
                TickOutcome::CompletedPopIn { incoming_index } => {
                    assert_eq!(incoming_index, Some(1));
                    completed_at = Some(frame);
                    break;
                }
                other => panic!("unexpected tick outcome during Pop-In: {other:?}"),
            }
        }
        let frames = completed_at.expect("Pop-In did not finish within 20 frames at 60Hz");
        assert!((8..=10).contains(&frames), "expected ~140ms Pop-In (8-10 frames at 60Hz), got {frames}");
        assert_eq!(ctrl.state(), OverlayState::Hidden);

        // Verify scale & opacity helpers
        let target = RECT { left: 100, top: 100, right: 1100, bottom: 700 };
        let start_rect = scale_physical_rect_around_center(target, POP_IN_START_SCALE);
        assert_eq!(start_rect.right - start_rect.left, 970);
        assert_eq!(start_rect.bottom - start_rect.top, 582);
        assert_eq!(compute_pop_in_opacity(0.0), 60);
        assert_eq!(compute_pop_in_opacity(1.0), 255);
        assert_eq!(compute_pop_in_strip_alpha(1.0, 1.0), 0.0);
    }

    #[test]
    fn interrupts_dual_swap_cleanly_when_alt_tab_pressed_mid_transition() {
        let mut ctrl = OverlayController::new();
        let ids = distinct_ids(4);
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(4), ids.clone(), Some(100), false);
        let _ = ctrl.tick(1.0 / 60.0);

        assert!(matches!(ctrl.commit(true), CommitOutcome::BeginDualSwap { .. }));
        assert_eq!(ctrl.state(), OverlayState::Transitioning);

        // Advance midway through Dual-Swap (~133ms at 60Hz)
        for _ in 0..8 {
            assert!(matches!(
                ctrl.tick(1.0 / 60.0),
                TickOutcome::AnimatingDualSwap(_)
            ));
        }
        assert!(ctrl.transition_progress() > 0.3 && ctrl.transition_progress() < 0.95);

        // Pressing Alt+Tab mid-transition cancels Dual-Swap and reopens left-strip cleanly
        ctrl.interrupt_transition_into_alt_tab(standard_16_9_sizes(4), ids, Some(100), true);
        assert_eq!(ctrl.state(), OverlayState::Opening);
        assert_eq!(ctrl.selected_index(), Some(3)); // reverse -> len - 1
        assert_eq!(ctrl.slide_progress(), 0.0);
        assert!(ctrl.has_active_animation());
    }

    #[test]
    fn interpolates_dual_swap_rects_and_outgoing_opacity_smoothly() {
        let strip_slot = RECT {
            left: 18,
            top: 240,
            right: 258,
            bottom: 375,
        };
        let target_stage = RECT {
            left: 120,
            top: 60,
            right: 1800,
            bottom: 980,
        };

        assert_eq!(lerp_rect(strip_slot, target_stage, 0.0), strip_slot);
        assert_eq!(lerp_rect(strip_slot, target_stage, 1.0), target_stage);

        let mid = lerp_rect(strip_slot, target_stage, 0.5);
        assert_eq!(mid.left, 69);
        assert_eq!(mid.top, 150);
        assert_eq!(mid.right, 1029);
        assert_eq!(mid.bottom, 678);

        assert_eq!(compute_outgoing_opacity(0.0), 255);
        assert_eq!(compute_outgoing_opacity(1.0), 0);
        let mid_alpha = compute_outgoing_opacity(0.5);
        assert!(mid_alpha > 90 && mid_alpha < 140);
    }

    #[test]
    fn computes_dock_emphasis_targets_for_focus_and_immediate_neighbors() {
        assert_eq!(target_card_emphasis(0, Some(2)), 0.0);
        assert_eq!(target_card_emphasis(1, Some(2)), NEIGHBOR_CARD_EMPHASIS);
        assert_eq!(target_card_emphasis(2, Some(2)), FOCUS_CARD_EMPHASIS);
        assert_eq!(target_card_emphasis(3, Some(2)), NEIGHBOR_CARD_EMPHASIS);
        assert_eq!(target_card_emphasis(4, Some(2)), 0.0);

        for idx in 0..5 {
            assert_eq!(target_card_emphasis(idx, None), 0.0);
        }
    }

    #[test]
    fn dynamic_y_layout_shifts_neighbors_without_overlap_and_hit_tests_thumb_plus_pill() {
        let viewport_h = 1080.0;
        let sizes = vec![
            base_thumb_size_dip(Some((1920, 1080))),
            base_thumb_size_dip(Some((2560, 1080))),
            base_thumb_size_dip(Some((1920, 1080))),
            base_thumb_size_dip(Some((700, 1000))),
            base_thumb_size_dip(None),
        ];

        let mut rest_layouts = Vec::new();
        compute_dock_layouts(&[0.0; 5], &sizes, viewport_h, 0.0, &mut rest_layouts);

        let mut mag_layouts = Vec::new();
        compute_dock_layouts(
            &[0.0, NEIGHBOR_CARD_EMPHASIS, FOCUS_CARD_EMPHASIS, NEIGHBOR_CARD_EMPHASIS, 0.0],
            &sizes,
            viewport_h,
            0.0,
            &mut mag_layouts,
        );

        assert!((mag_layouts[2].scale - 1.10).abs() < 1e-5);
        assert!((mag_layouts[2].thumb_left - (BASE_MARGIN_LEFT_DIP + 12.0)).abs() < 1e-5);

        for pair in mag_layouts.windows(2) {
            let gap = pair[1].thumb_top - pair[0].pill_bottom;
            assert!((gap - BASE_CARD_GAP_DIP).abs() < 1e-4);
        }

        assert!(mag_layouts[0].thumb_top < rest_layouts[0].thumb_top);
        assert!(mag_layouts[4].pill_bottom > rest_layouts[4].pill_bottom);

        let mid_x = (mag_layouts[2].thumb_left + mag_layouts[2].thumb_right) * 0.5;
        let in_thumb_y = (mag_layouts[2].thumb_top + mag_layouts[2].thumb_bottom) * 0.5;
        let in_pill_y = (mag_layouts[2].pill_top + mag_layouts[2].pill_bottom) * 0.5;
        assert_eq!(hit_test_floating_cards(mid_x, in_thumb_y, 0.0, &mag_layouts), Some(2));
        assert_eq!(hit_test_floating_cards(mid_x, in_pill_y, 0.0, &mag_layouts), Some(2));
    }

    #[test]
    fn computes_and_clamps_scroll_offset_targets_for_wheel_and_keyboard_reveal() {
        let short_sizes = standard_16_9_sizes(3);
        assert_eq!(compute_max_scroll_offset_dip(&short_sizes, Some(1), 900.0), 0.0);

        let tall_sizes = standard_16_9_sizes(10);
        let max_scroll = compute_max_scroll_offset_dip(&tall_sizes, Some(9), 720.0);
        assert!(max_scroll > 500.0);

        assert_eq!(clamp_scroll_target_dip(-150.0, max_scroll), 0.0);
        assert_eq!(clamp_scroll_target_dip(max_scroll + 300.0, max_scroll), max_scroll);

        let scroll_to_last = compute_scroll_target_to_reveal_card(0.0, &tall_sizes, 9, 720.0);
        assert!((scroll_to_last - max_scroll).abs() < 1.0);
        assert_eq!(
            compute_scroll_target_to_reveal_card(scroll_to_last, &tall_sizes, 0, 720.0),
            0.0
        );
    }

    #[test]
    fn hover_overrides_selected_focus_and_mouseleave_restores_selected_focus() {
        let mut ctrl = OverlayController::new();
        ctrl.set_viewport_height_dip(900.0);
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(4), distinct_ids(4), Some(100), false);
        assert_eq!(ctrl.focus_index(), Some(1));

        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                break;
            }
        }
        assert!(!ctrl.has_active_animation());

        assert!(ctrl.set_hovered_index(Some(3)));
        assert_eq!(ctrl.focus_index(), Some(3));
        assert!(ctrl.has_active_animation());

        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                break;
            }
        }

        assert!(ctrl.set_hovered_index(None));
        assert_eq!(ctrl.focus_index(), Some(1));
    }

    #[test]
    fn state_machine_lifecycle_and_midflight_reversals() {
        let mut ctrl = OverlayController::new();
        assert_eq!(ctrl.state(), OverlayState::Hidden);
        assert!(!ctrl.has_active_animation());

        assert_eq!(ctrl.toggle(), ToggleTransition::ShowAndAnimate);
        assert_eq!(ctrl.state(), OverlayState::Opening);

        for _ in 0..4 {
            assert!(matches!(
                ctrl.tick(1.0 / 60.0),
                TickOutcome::AnimatingStrip(_)
            ));
        }
        let mid_open_pos = ctrl.slide_progress();
        assert!(mid_open_pos > 0.1 && mid_open_pos < 0.9);

        assert_eq!(ctrl.toggle(), ToggleTransition::ReversedMidFlight);
        assert_eq!(ctrl.state(), OverlayState::Closing);
        assert_eq!(ctrl.slide_progress(), mid_open_pos);

        let _ = ctrl.tick(1.0 / 60.0);
        assert_eq!(ctrl.toggle(), ToggleTransition::ReversedMidFlight);
        assert_eq!(ctrl.state(), OverlayState::Opening);

        let mut settled_open = false;
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                settled_open = true;
                break;
            }
        }
        assert!(settled_open);
        assert_eq!(ctrl.state(), OverlayState::Open);

        assert_eq!(ctrl.toggle(), ToggleTransition::StartClosing);
        let mut settled_hidden = false;
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledHidden {
                settled_hidden = true;
                break;
            }
        }
        assert!(settled_hidden);
        assert_eq!(ctrl.state(), OverlayState::Hidden);
    }

    #[test]
    fn alt_tab_navigation_wraps_around_and_cancels() {
        let mut ctrl = OverlayController::new();
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(4), distinct_ids(4), None, false);
        assert_eq!(ctrl.selected_index(), Some(1));

        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(2));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(3));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(0));

        let _ = ctrl.step_non_hidden_alt_tab(true);
        assert_eq!(ctrl.selected_index(), Some(3));

        for _ in 0..4 {
            let _ = ctrl.tick(1.0 / 60.0);
        }
        assert_eq!(ctrl.cancel(), CancelOutcome::StartClosing { was_idle: false });
        assert_eq!(ctrl.state(), OverlayState::Closing);
    }

    #[test]
    fn clamps_frame_dt_and_runs_dual_swap_smoothly_at_144hz_cadence() {
        assert_eq!(clamp_frame_dt(-0.5), 0.0);
        assert_eq!(clamp_frame_dt(f32::NAN), 0.0);
        assert_eq!(clamp_frame_dt(f32::INFINITY), 0.0);
        assert!((clamp_frame_dt(1.0 / 144.0) - (1.0 / 144.0)).abs() < 1e-7);
        assert_eq!(clamp_frame_dt(0.250), MAX_FRAME_DT_SECS);

        let mut ctrl = OverlayController::new();
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(3), distinct_ids(3), Some(100), false);
        let _ = ctrl.tick(1.0 / 144.0);
        assert!(matches!(ctrl.commit(true), CommitOutcome::BeginDualSwap { .. }));

        let dt_144 = 1.0 / 144.0;
        let mut prev_t = 0.0;
        let mut completed_frames = None;
        for frame in 1..=120 {
            match ctrl.tick(dt_144) {
                TickOutcome::AnimatingDualSwap(t) => {
                    assert!(
                        t > prev_t && t < DUAL_SWAP_COMPLETE_PROGRESS && t <= 1.0,
                        "expected strictly monotonic non-overshooting Dual-Swap, prev={prev_t}, t={t}"
                    );
                    prev_t = t;
                }
                TickOutcome::CompletedDualSwap { incoming_index } => {
                    assert_eq!(incoming_index, Some(1));
                    completed_frames = Some(frame);
                    break;
                }
                other => panic!("unexpected outcome at 144Hz Dual-Swap step: {other:?}"),
            }
        }

        let frames = completed_frames.expect("Dual-Swap must complete within 120 frames at 144Hz");
        // Silky `k = 195` critically damped curve reaches `t >= 0.995` around ~76-78 frames at 144Hz.
        assert!(
            (64..=92).contains(&frames),
            "expected ~64-92 frames at 144Hz to t>=0.995, got {frames} frames"
        );
    }

    #[test]
    fn plans_zero_blink_thumbnail_handoff_and_handles_empty_area_cancel_plus_rcwork_offset() {
        let cards = [100usize, 200, 300, 400];

        // Standard Alt+Tab: outgoing (index 0) registered before incoming (index 1..3) -> zero re-registration
        assert_eq!(
            plan_dual_swap_thumbnail_handoff(&cards, 100, 2),
            DualSwapThumbPlan::ReuseBothInPlace {
                outgoing_card_index: 0,
                incoming_card_index: 2,
            }
        );

        // Outgoing registered after incoming -> keep outgoing alive, re-register only incoming
        assert_eq!(
            plan_dual_swap_thumbnail_handoff(&cards, 300, 1),
            DualSwapThumbPlan::KeepOutgoingReregisterIncoming {
                outgoing_card_index: 2,
                incoming_card_index: 1,
            }
        );

        // Outgoing absent from card list -> register external outgoing
        assert_eq!(
            plan_dual_swap_thumbnail_handoff(&cards, 999, 1),
            DualSwapThumbPlan::RegisterExternalOutgoing {
                incoming_card_index: 1,
            }
        );

        // Screen-to-rcWork client rect subtraction when Taskbar sits on left/top (`rcWork = (72, 40)`)
        let screen_win = RECT {
            left: 172,
            top: 90,
            right: 1372,
            bottom: 890,
        };
        let client_rc = screen_rect_to_overlay_client(screen_win, 72, 40);
        assert_eq!(
            client_rc,
            RECT {
                left: 100,
                top: 50,
                right: 1300,
                bottom: 850,
            }
        );

        // Clicking empty area in `rcWork` outside all cards returns `None` from hit-test and cancels `Open -> Closing`
        let mut ctrl = OverlayController::new();
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(3), distinct_ids(3), Some(100), false);
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                break;
            }
        }
        assert_eq!(ctrl.state(), OverlayState::Open);
        let mut layouts = Vec::new();
        ctrl.build_current_layouts(&mut layouts);
        assert_eq!(hit_test_floating_cards(960.0, 540.0, 0.0, &layouts), None);
        assert_eq!(ctrl.cancel(), CancelOutcome::StartClosing { was_idle: true });
        assert_eq!(ctrl.state(), OverlayState::Closing);
    }

    #[test]
    fn overview_lifecycle_navigates_cancels_and_selects_with_zero_overshoot() {
        let mut ctrl = OverlayController::new();
        ctrl.set_viewport_size_dip(1920.0, 1040.0);

        let sizes = vec![Some((1920, 1080)); 5];
        ctrl.begin_overview(&sizes);
        assert_eq!(ctrl.state(), OverlayState::OpeningOverview);
        assert_eq!(ctrl.overview_slots().len(), 5);
        assert_eq!(ctrl.selected_index(), Some(0));

        // Open settles cleanly into `Overview` with critically damped k=200.0.
        let mut settled = false;
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOverview {
                settled = true;
                break;
            }
        }
        assert!(settled);
        assert_eq!(ctrl.state(), OverlayState::Overview);
        assert!(!ctrl.has_active_animation());

        // Keyboard navigation across centered 2D grid (Row 0: [0,1,2], Row 1: [3,4]).
        assert!(ctrl.navigate_overview(GridDirection::Right));
        assert_eq!(ctrl.selected_index(), Some(1));
        assert!(ctrl.navigate_overview(GridDirection::Down));
        assert!(matches!(ctrl.selected_index(), Some(3) | Some(4)));

        // Live search filtering re-layouts smoothly and preserves card identity mapping.
        assert!(matches_overview_search("google chrome", "chrome_widgetwin_1", "chr"));
        assert!(matches_overview_search("lyco-shell - visual studio code", "chrome_widgetwin_1", "lyco code"));
        assert!(!matches_overview_search("notepad", "notepad", "chrome"));

        ctrl.apply_overview_filter(vec![1, 4]);
        assert_eq!(ctrl.overview_slots().len(), 2);
        assert_eq!(ctrl.overview_filtered_indices(), &[1, 4]);
        assert!(ctrl.has_active_animation());
        let mut relayout_settled = false;
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOverview {
                relayout_settled = true;
                break;
            }
        }
        assert!(relayout_settled);
        assert!((ctrl.overview_relayout_progress() - 1.0).abs() < 1e-3);

        // Close and mid-flight reopen reversal.
        assert!(ctrl.close_overview());
        assert_eq!(ctrl.state(), OverlayState::ClosingOverview);
        let _ = ctrl.tick(1.0 / 60.0);
        assert!(ctrl.reopen_overview_from_closing());
        assert_eq!(ctrl.state(), OverlayState::OpeningOverview);

        // Select window 2 -> `TransitioningOverview` settles at t >= 0.999 into `Hidden`.
        assert_eq!(ctrl.begin_overview_transition(2), Some(2));
        assert_eq!(ctrl.state(), OverlayState::TransitioningOverview);

        let mut completed = None;
        for frame in 1..=60 {
            match ctrl.tick(1.0 / 60.0) {
                TickOutcome::AnimatingOverviewTransition(t) => {
                    assert!(t > 0.0 && t < DUAL_SWAP_COMPLETE_PROGRESS && t <= 1.0);
                }
                TickOutcome::CompletedOverviewTransition { incoming_index } => {
                    assert_eq!(incoming_index, Some(2));
                    completed = Some(frame);
                    break;
                }
                other => panic!("unexpected tick during Overview transition: {other:?}"),
            }
        }
        assert!(completed.is_some(), "Overview selection transition did not finish");
        assert_eq!(ctrl.state(), OverlayState::Hidden);
        assert!(!ctrl.has_active_animation());
    }

    #[test]
    fn overview_alt_tab_handoff_animates_close_smoothly_then_emits_settled_overview_to_alt_tab() {
        let mut ctrl = OverlayController::new();
        ctrl.set_viewport_size_dip(1920.0, 1040.0);

        ctrl.begin_overview(&vec![Some((1920, 1080)); 4]);
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOverview {
                break;
            }
        }
        assert_eq!(ctrl.state(), OverlayState::Overview);

        // Request smooth Overview -> Alt+Tab handoff (must animate ClosingOverview, not cut).
        assert!(ctrl.close_overview_for_alt_tab());
        assert_eq!(ctrl.state(), OverlayState::ClosingOverview);
        assert!(ctrl.has_active_animation());

        let mut saw_animating = false;
        let mut handed_off = false;
        for _ in 0..60 {
            match ctrl.tick(1.0 / 60.0) {
                TickOutcome::AnimatingOverview(p) => {
                    assert!(p > OVERVIEW_HANDOFF_CLOSE_EPS && p <= 1.0);
                    saw_animating = true;
                }
                TickOutcome::SettledOverviewToAltTab => {
                    handed_off = true;
                    break;
                }
                other => panic!("unexpected tick during Overview -> Alt+Tab handoff: {other:?}"),
            }
        }

        assert!(saw_animating, "Overview -> Alt+Tab must animate close smoothly");
        assert!(handed_off, "Overview -> Alt+Tab must emit SettledOverviewToAltTab");
    }

    #[test]
    fn staged_state_json_roundtrips_entries_cleanly() {
        let entries = vec![
            PersistedStagedEntry {
                hwnd: 0x123456,
                pid: 4242,
                left: 120,
                top: 80,
                right: 1280,
                bottom: 820,
                was_maximized: false,
            },
            PersistedStagedEntry {
                hwnd: 0x789ABC,
                pid: 9001,
                left: -8,
                top: -8,
                right: 1928,
                bottom: 1040,
                was_maximized: true,
            },
        ];
        let json = serialize_staged_entries_json(&entries);
        let parsed = parse_staged_entries_json(&json);
        assert_eq!(parsed, entries);
    }
}
