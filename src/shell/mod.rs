use std::time::Instant;

use windows::Win32::Foundation::{HWND, RECT};

use crate::anim::{Spring, SpringConfig};
use crate::win32::enum_windows::{
    activate_window, capture_foreground_outgoing_window, default_selected_index,
    enumerate_switcher_windows, get_window_target_rect,
};
use crate::win32::hotkey::{HotkeyAction, HotkeyGuard};
use crate::win32::keyboard_hook::{self, KeyboardHookGuard, SwitcherEvent};
use crate::win32::renderer::{
    BASE_CARD_GAP_DIP, BASE_MARGIN_LEFT_DIP, CardLayoutDip, EMPHASIS_SCALE_GAIN,
    EMPHASIS_SHIFT_X_DIP, FALLBACK_THUMB_HEIGHT_DIP, FALLBACK_THUMB_WIDTH_DIP, GpuRenderer,
    LIST_PADDING_Y_DIP, MAX_THUMB_HEIGHT_DIP, MAX_THUMB_WIDTH_DIP, PresentOutcome, SwitcherCard,
    TITLE_PILL_GAP_DIP, TITLE_PILL_HEIGHT_DIP, compute_slide_offset_x_dip,
    preview_slot_to_physical_rect,
};
use crate::win32::thumbnail::{
    DwmThumbnail, fit_aspect_ratio_rect, fit_aspect_ratio_size_dip,
};
use crate::win32::window::{
    MouseEvent, OverlayPlacement, OverlayWindow, is_foreground_window,
    screen_rect_to_overlay_client,
};
use crate::win32::{self, ComGuard, PumpEvent};

/// Sub-pixel settling thresholds for normalized `[0.0, 1.0]` slide & emphasis springs.
const SETTLE_POS_EPS: f32 = 0.0005;
const SETTLE_VEL_EPS: f32 = 0.005;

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

/// Progress threshold (`t >= 0.999`) at which Dual-Swap locks `incoming` at 100% target rect
/// and hands off cleanly to the real foreground window B.
const DUAL_SWAP_COMPLETE_PROGRESS: f32 = 0.999;
/// Tight settling position epsilon for Dual-Swap spring completion.
const DUAL_SWAP_SETTLE_POS_EPS: f32 = 0.001;

/// Maximum `DwmFlush()` cycles (~41 ms at 144Hz) while confirming `GetForegroundWindow() == incoming_hwnd`
/// after `activate_window` before hiding the overlay.
const MAX_FOREGROUND_HANDOFF_VBLANKS: u32 = 6;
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

/// Scroll distance in DIPs per standard `120` (`WHEEL_DELTA`) mouse wheel notch.
const WHEEL_SCROLL_STEP_DIP: f32 = 104.0;

/// Safe upper bound on simultaneous DWM live thumbnail registrations in strip mode.
const MAX_SWITCHER_CARDS: usize = 32;

/// Emphasis targets for macOS-like Dock Magnification.
pub const FOCUS_CARD_EMPHASIS: f32 = 1.0;
pub const NEIGHBOR_CARD_EMPHASIS: f32 = 0.32;

/// Lifecycle states of the overlay (left-strip Floating Dock + fullscreen Stage-Manager Dual-Swap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayState {
    Hidden,
    Opening,
    Open,
    Closing,
    Transitioning,
}

impl OverlayState {
    pub const fn is_strip_slide_animating(self) -> bool {
        matches!(self, Self::Opening | Self::Closing)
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
    /// Selected window differs from valid `outgoing_id`: run fullscreen Stage-Manager Dual-Swap.
    BeginDualSwap {
        incoming_index: usize,
        was_idle: bool,
    },
    /// Selected window equals `outgoing_id` (or `outgoing_id` is absent): skip `Transitioning`,
    /// activate directly, and slide strip out (`Closing -> Hidden`).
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
    /// Fullscreen Stage-Manager Dual-Swap is animating at progress `t`.
    AnimatingDualSwap(f32),
    /// Dual-Swap finished (`t >= 0.98` or settled): activate `incoming_index`, drop thumbnails,
    /// `SW_HIDE`, restore strip dimensions, and enter `Hidden` at 0% CPU/GPU.
    CompletedDualSwap { incoming_index: Option<usize> },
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

/// Computes the unmagnified `(width_dip, height_dip)` of a card's `thumb_rect` from its
/// DWM source window dimensions (`DwmQueryThumbnailSourceSize`).
pub fn base_thumb_size_dip(source_size: Option<(i32, i32)>) -> (f32, f32) {
    fit_aspect_ratio_size_dip(
        MAX_THUMB_WIDTH_DIP,
        MAX_THUMB_HEIGHT_DIP,
        FALLBACK_THUMB_WIDTH_DIP,
        FALLBACK_THUMB_HEIGHT_DIP,
        source_size,
    )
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
    out.clear();
    let count = emphases.len().min(base_thumb_sizes.len());
    if count == 0 {
        return;
    }
    out.reserve(count);

    let mut sum_heights = 0.0_f32;
    for idx in 0..count {
        sum_heights += scaled_item_total_height(base_thumb_sizes[idx].1, emphases[idx]);
    }
    let total_gaps = ((count.saturating_sub(1)) as f32) * BASE_CARD_GAP_DIP;
    let total_content_h = 2.0 * LIST_PADDING_Y_DIP + sum_heights + total_gaps;

    let unscrolled_start_y = if viewport_h_dip > total_content_h {
        ((viewport_h_dip - total_content_h) * 0.5).max(LIST_PADDING_Y_DIP)
    } else {
        LIST_PADDING_Y_DIP
    };

    let mut y = unscrolled_start_y - scroll_offset_dip;
    for idx in 0..count {
        let raw_e = emphases[idx];
        let e = raw_e.max(0.0);
        let scale = 1.0 + EMPHASIS_SCALE_GAIN * e;
        let (base_w, base_h) = base_thumb_sizes[idx];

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
    let count = base_thumb_sizes.len();
    if count == 0 {
        return 0.0;
    }
    let mut sum_heights = 0.0_f32;
    for (idx, &(_, base_h)) in base_thumb_sizes.iter().enumerate() {
        let e = target_card_emphasis(idx, focus_index);
        sum_heights += scaled_item_total_height(base_h, e);
    }
    let total_gaps = ((count.saturating_sub(1)) as f32) * BASE_CARD_GAP_DIP;
    2.0 * LIST_PADDING_Y_DIP + sum_heights + total_gaps
}

/// Computes the maximum valid `scroll_offset_dip` (`>= 0.0`) for `viewport_h_dip`.
pub fn compute_max_scroll_offset_dip(
    base_thumb_sizes: &[(f32, f32)],
    focus_index: Option<usize>,
    viewport_h_dip: f32,
) -> f32 {
    if base_thumb_sizes.is_empty() || viewport_h_dip <= 0.0 {
        return 0.0;
    }
    let content_h = compute_target_content_height_dip(base_thumb_sizes, focus_index);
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

/// Computes a minimally adjusted scroll target so `target_card_index` (both `thumb_rect` and its
/// floating title pill at target emphasis) is fully visible inside `viewport_h_dip`.
pub fn compute_scroll_target_to_reveal_card(
    current_scroll_target_dip: f32,
    base_thumb_sizes: &[(f32, f32)],
    target_card_index: usize,
    viewport_h_dip: f32,
) -> f32 {
    if target_card_index >= base_thumb_sizes.len() || viewport_h_dip <= 0.0 {
        return 0.0;
    }

    let focus = Some(target_card_index);
    let max_scroll = compute_max_scroll_offset_dip(base_thumb_sizes, focus, viewport_h_dip);
    if max_scroll <= 0.0 {
        return 0.0;
    }

    let mut item_top_unscrolled = LIST_PADDING_Y_DIP;
    for (idx, &(_, base_h)) in base_thumb_sizes.iter().take(target_card_index).enumerate() {
        let e = target_card_emphasis(idx, focus);
        item_top_unscrolled += scaled_item_total_height(base_h, e) + BASE_CARD_GAP_DIP;
    }
    let item_h =
        scaled_item_total_height(base_thumb_sizes[target_card_index].1, FOCUS_CARD_EMPHASIS);
    let item_bottom_unscrolled = item_top_unscrolled + item_h;

    let mut desired = current_scroll_target_dip;
    let min_visible_top = desired + LIST_PADDING_Y_DIP;
    let max_visible_bottom = desired + (viewport_h_dip - LIST_PADDING_Y_DIP).max(item_h);

    if item_top_unscrolled < min_visible_top {
        desired = item_top_unscrolled - LIST_PADDING_Y_DIP;
    } else if item_bottom_unscrolled > max_visible_bottom {
        desired = item_bottom_unscrolled + LIST_PADDING_Y_DIP - viewport_h_dip;
    }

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
/// Dock Magnification [`Spring`]s, Stage-Manager Dual-Swap [`Spring`], and window identity IDs.
pub struct OverlayController {
    state: OverlayState,
    slide_spring: Spring,
    scroll_spring: Spring,
    transition_spring: Spring,
    card_springs: Vec<Spring>,
    base_thumb_sizes: Vec<(f32, f32)>,
    card_window_ids: Vec<usize>,
    outgoing_window_id: Option<usize>,
    transition_target_index: Option<usize>,
    emphases_scratch: Vec<f32>,
    selected_index: Option<usize>,
    hovered_index: Option<usize>,
    viewport_h_dip: f32,
}

impl OverlayController {
    pub fn new() -> Self {
        Self {
            state: OverlayState::Hidden,
            slide_spring: Spring::new(strip_slide_spring_config(), 0.0),
            scroll_spring: Spring::new(smooth_scroll_spring_config(), 0.0),
            transition_spring: Spring::new(dual_swap_spring_config(), 0.0),
            card_springs: Vec::new(),
            base_thumb_sizes: Vec::new(),
            card_window_ids: Vec::new(),
            outgoing_window_id: None,
            transition_target_index: None,
            emphases_scratch: Vec::new(),
            selected_index: None,
            hovered_index: None,
            viewport_h_dip: 900.0,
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

    pub const fn scroll_offset_dip(&self) -> f32 {
        self.scroll_spring.position()
    }

    pub const fn selected_index(&self) -> Option<usize> {
        self.selected_index
    }

    pub const fn hovered_index(&self) -> Option<usize> {
        self.hovered_index
    }

    /// Active visual focus driving Dock Magnification: `hovered_index.or(selected_index)`.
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

    /// Returns `true` whenever ANY spring (slide-in/out, Dual-Swap transition, scroll, or any
    /// card's `emphasis`) has not yet settled.
    pub fn has_active_animation(&self) -> bool {
        match self.state {
            OverlayState::Hidden => false,
            OverlayState::Opening | OverlayState::Closing | OverlayState::Transitioning => true,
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
            let initial_scroll = compute_scroll_target_to_reveal_card(
                0.0,
                &self.base_thumb_sizes,
                sel,
                self.viewport_h_dip,
            );
            self.scroll_spring = Spring::new(scroll_cfg, initial_scroll);
        }
    }

    /// Fills `out` with the current frame's dynamic non-overlapping floating `thumb_rect` + `pill_rect` layouts.
    pub fn build_current_layouts(&mut self, out: &mut Vec<CardLayoutDip>) {
        self.emphases_scratch.clear();
        self.emphases_scratch
            .extend(self.card_springs.iter().map(Spring::position));
        compute_dock_layouts(
            &self.emphases_scratch,
            &self.base_thumb_sizes,
            self.viewport_h_dip,
            self.scroll_spring.position(),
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
        let max_scroll = compute_max_scroll_offset_dip(
            &self.base_thumb_sizes,
            self.focus_index(),
            self.viewport_h_dip,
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
        let max_scroll = compute_max_scroll_offset_dip(
            &self.base_thumb_sizes,
            self.focus_index(),
            self.viewport_h_dip,
        );
        let clamped = clamp_scroll_target_dip(self.scroll_spring.target(), max_scroll);
        self.scroll_spring.set_target(clamped);
    }

    fn reveal_selected_card_in_scroll(&mut self) {
        if let Some(sel) = self.selected_index {
            let next_scroll = compute_scroll_target_to_reveal_card(
                self.scroll_spring.target(),
                &self.base_thumb_sizes,
                sel,
                self.viewport_h_dip,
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
            OverlayState::Transitioning => {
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

    /// Cancels an in-flight `OverlayState::Transitioning` Dual-Swap cleanly and immediately
    /// opens a fresh left-strip `Opening` session.
    fn interrupt_transition_into_alt_tab(
        &mut self,
        base_thumb_sizes: Vec<(f32, f32)>,
        card_window_ids: Vec<usize>,
        outgoing_window_id: Option<usize>,
        reverse: bool,
    ) {
        self.transition_spring = Spring::new(dual_swap_spring_config(), 0.0);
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
            OverlayState::Hidden | OverlayState::Transitioning => {
                let sizes = std::mem::take(&mut self.base_thumb_sizes);
                let ids = std::mem::take(&mut self.card_window_ids);
                let out_id = self.outgoing_window_id;
                self.begin_alt_tab_from_hidden(sizes, ids, out_id, reverse);
                AltTabStepOutcome::ReopenedFromClosing
            }
        }
    }

    fn commit(&mut self) -> CommitOutcome {
        let target_index = self.focus_index();
        self.commit_target_index(target_index)
    }

    fn click_card(&mut self, clicked_index: usize) -> CommitOutcome {
        if clicked_index >= self.card_springs.len() {
            return CommitOutcome::Ignored;
        }
        self.commit_target_index(Some(clicked_index))
    }

    fn commit_target_index(&mut self, target_index: Option<usize>) -> CommitOutcome {
        if !matches!(self.state, OverlayState::Opening | OverlayState::Open) {
            return CommitOutcome::Ignored;
        }

        let was_idle = !self.has_active_animation();
        self.selected_index = target_index;
        self.hovered_index = None;

        // Check whether we have a distinct, valid outgoing window A != incoming window B.
        if let (Some(out_id), Some(in_idx)) = (self.outgoing_window_id, target_index) {
            let in_id = self.card_window_ids.get(in_idx).copied().unwrap_or(0);
            if out_id != 0 && in_id != 0 && in_id != out_id {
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

        // Same window (`incoming == outgoing`) or no valid outgoing window: skip Dual-Swap,
        // activate directly, and close left strip smoothly (`Closing -> Hidden`).
        self.state = OverlayState::Closing;
        self.slide_spring.set_target(0.0);
        CommitOutcome::DirectActivateAndClose {
            target_index,
            was_idle,
        }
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
            OverlayState::Hidden | OverlayState::Closing | OverlayState::Transitioning => {
                CancelOutcome::Ignored
            }
        }
    }

    fn reset_to_hidden_clean(&mut self) {
        self.state = OverlayState::Hidden;
        self.slide_spring = Spring::new(strip_slide_spring_config(), 0.0);
        self.scroll_spring = Spring::new(smooth_scroll_spring_config(), 0.0);
        self.transition_spring = Spring::new(dual_swap_spring_config(), 0.0);
        self.card_springs.clear();
        self.base_thumb_sizes.clear();
        self.card_window_ids.clear();
        self.outgoing_window_id = None;
        self.transition_target_index = None;
        self.emphases_scratch.clear();
        self.selected_index = None;
        self.hovered_index = None;
    }

    fn tick(&mut self, dt: f32) -> TickOutcome {
        if !self.has_active_animation() {
            return TickOutcome::Idle;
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
            OverlayState::Hidden | OverlayState::Transitioning => TickOutcome::Idle,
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
        tracing::debug!(
            phase = self.phase,
            outcome,
            frame_count = self.frame_count,
            elapsed_ms = format_args!("{elapsed_ms:.2}"),
            fps = format_args!("{fps:.1}"),
            "VSync animation settled"
        );
    }
}

/// Where `ActiveDualSwap` borrows the live `outgoing` DWM thumbnail handle:
/// either in-place from `ShellApp::cards[idx]` (zero re-registration blink) or an external handle
/// registered when `outgoing_hwnd` was absent from the switcher card list.
enum OutgoingThumbBinding {
    CardSlot(usize),
    External(Option<DwmThumbnail>),
}

/// Active Stage-Manager Dual-Swap session running inside the permanent `rcWork` overlay.
/// Reuses existing strip `HTHUMBNAIL` handles whenever `outgoing` was registered before `incoming`
/// (`out_idx < in_idx`), setting `fVisible = false` on all other cards until `Hidden`.
struct ActiveDualSwap {
    incoming_hwnd: HWND,
    outgoing_binding: OutgoingThumbBinding,
    incoming_card_index: usize,
    outgoing_start_px: RECT,
    outgoing_end_px: RECT,
    incoming_start_px: RECT,
    incoming_end_px: RECT,
}

/// Top-level Milestone 1.5 shell runtime owning floating preview thumbnails, Stage-Manager
/// Dual-Swap state, `WH_KEYBOARD_LL` hook, global hotkeys, GPU pipeline, and permanent `rcWork` HWND.
///
/// Field declaration order guarantees safe RAII teardown:
/// DWM thumbnails unregister -> keyboard hook unhooks -> hotkeys unregister ->
/// GPU/DirectComposition detaches -> HWND destroys -> COM uninitializes.
pub struct ShellApp {
    controller: OverlayController,
    cards: Vec<SwitcherCard>,
    dual_swap: Option<ActiveDualSwap>,
    captured_outgoing: Option<(HWND, RECT)>,
    layouts_buf: Vec<CardLayoutDip>,
    last_pointer_dip: Option<(f32, f32)>,
    z_order_dirty_from_commit: bool,
    perf_tracker: Option<AnimPerfTracker>,
    _keyboard_hook: KeyboardHookGuard,
    _hotkeys: HotkeyGuard,
    renderer: GpuRenderer,
    window: OverlayWindow,
    _com: ComGuard,
}

impl ShellApp {
    pub fn init() -> Result<Self, String> {
        let com = ComGuard::init_apartment_threaded()?;
        let placement = OverlayPlacement::for_primary_work_area()?;
        let window = OverlayWindow::create(placement)?;
        let actual_placement = window.placement();

        let renderer = GpuRenderer::new(
            window.hwnd(),
            actual_placement.width_px,
            actual_placement.height_px,
            actual_placement.dpi,
        )?;

        let _ = renderer.render_frame(0.0, &[], &[], None, None, false)?;

        let hotkeys = HotkeyGuard::register_all()?;
        let keyboard_hook = KeyboardHookGuard::install(window.hwnd())?;

        let mut controller = OverlayController::new();
        controller.set_viewport_height_dip(renderer.viewport_height_dip());

        Ok(Self {
            controller,
            cards: Vec::new(),
            dual_swap: None,
            captured_outgoing: None,
            layouts_buf: Vec::new(),
            last_pointer_dip: None,
            z_order_dirty_from_commit: false,
            perf_tracker: None,
            _keyboard_hook: keyboard_hook,
            _hotkeys: hotkeys,
            renderer,
            window,
            _com: com,
        })
    }

    pub fn run(&mut self) -> Result<(), String> {
        tracing::info!(
            "lyco-shell ready (Floating Dock + Stage-Manager Dual-Swap). Alt+Tab / hover / scroll / click to switch, Ctrl+Shift+Alt+Space to test toggle, Ctrl+Shift+Alt+Q to quit."
        );

        let mut running = true;
        let mut last_frame_time: Option<Instant> = None;

        while running {
            // Zero-idle path: block in `GetMessageW` when `Hidden` or `Open` with all springs settled.
            if !self.controller.has_active_animation() {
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

            if !self.controller.has_active_animation() {
                continue;
            }

            let now = Instant::now();
            let raw_dt = match last_frame_time {
                Some(prev) => (now - prev).as_secs_f32(),
                None => 0.0,
            };
            let dt = clamp_frame_dt(raw_dt);
            last_frame_time = Some(now);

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
                    self.window.hide();
                    self.dual_swap = None;
                    self.clear_cards_and_thumbnails();
                    self.layouts_buf.clear();
                    self.last_pointer_dip = None;

                    let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;
                    tracing::debug!(
                        "Floating dock settled in Hidden state; SW_HIDE, thumbnails unregistered, 0% CPU/GPU"
                    );
                }
                TickOutcome::AnimatingDualSwap(t) => {
                    let _ = self.render_active_dual_swap_step(t, true)?;
                    self.record_vsync_frame();
                }
                TickOutcome::CompletedDualSwap { .. } => {
                    self.finish_vsync_segment("completed_dual_swap", &mut last_frame_time);
                    self.finish_dual_swap_and_hide()?;
                }
                TickOutcome::Idle => {
                    self.finish_vsync_segment("idle", &mut last_frame_time);
                }
            }
        }

        self.dual_swap = None;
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
                tracing::info!("Received WM_QUIT; shutting down");
                return Ok(false);
            }
            PumpEvent::Hotkey(HotkeyAction::EmergencyQuit) => {
                tracing::info!("Emergency quit hotkey (Ctrl+Shift+Alt+Q) triggered");
                return Ok(false);
            }
            PumpEvent::Hotkey(HotkeyAction::ToggleOverlay) => {
                self.on_toggle_hotkey(last_frame_time)?;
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
            PumpEvent::Mouse(mouse_event) => {
                self.on_mouse_event(mouse_event, last_frame_time)?;
            }
            PumpEvent::Dispatched => {}
        }
        Ok(true)
    }

    fn on_mouse_event(
        &mut self,
        event: MouseEvent,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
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
                    let decision = self.controller.click_card(clicked_idx);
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
                self.dual_swap = None;
                self.clear_cards_and_thumbnails();
            }
        }

        Ok(())
    }

    fn on_alt_tab_step(
        &mut self,
        reverse: bool,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        // Interruption mid-Dual-Swap: cleanly drop Dual-Swap state, re-enumerate strip thumbnails
        // inside the permanent `rcWork` overlay (zero ResizeBuffers), and enter `Opening`.
        if self.controller.state() == OverlayState::Transitioning {
            tracing::info!("Alt+Tab pressed mid-Dual-Swap; interrupting cleanly back to left strip");
            if self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                self.finish_vsync_segment("interrupted_dual_swap", last_frame_time);
            }
            self.dual_swap = None;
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
        keyboard_hook::notify_overlay_closing();
        self.last_pointer_dip = None;

        let decision = self.controller.commit();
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
                    ?outgoing_hwnd,
                    ?incoming_hwnd,
                    target_index = ?target_index,
                    "Skipped Dual-Swap Transitioning; activating directly and closing strip"
                );

                if !was_idle && self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                    self.finish_vsync_segment("committed_mid_strip", last_frame_time);
                }
                self.activate_card_at(target_index);
                // Reset `last_frame_time` right AFTER synchronous foreground/restore activation.
                self.begin_vsync_segment("strip_close", last_frame_time);
            }
            CommitOutcome::BeginDualSwap {
                incoming_index,
                was_idle,
            } => {
                if !was_idle && self.perf_tracker.as_ref().is_some_and(|t| t.frame_count > 0) {
                    self.finish_vsync_segment("handed_off_to_dual_swap", last_frame_time);
                }
                self.start_dual_swap_session(incoming_index)?;
                // Reset `last_frame_time` right AFTER `ResizeBuffers`, `DwmRegisterThumbnail`,
                // and `t = 0.0` buffer prime complete so frame 1 `dt` does not jump.
                self.begin_vsync_segment("dual_swap", last_frame_time);
            }
            CommitOutcome::Ignored => {}
        }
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
    fn start_dual_swap_session(&mut self, incoming_index: usize) -> Result<(), String> {
        self.controller.build_current_layouts(&mut self.layouts_buf);
        let slide_x = compute_slide_offset_x_dip(self.controller.slide_progress());
        let scale = self.renderer.dpi_scale();

        let incoming_hwnd = self
            .cards
            .get(incoming_index)
            .map(|c| c.entry.hwnd)
            .ok_or_else(|| "invalid incoming_index for Dual-Swap".to_owned())?;
        let incoming_layout = self
            .layouts_buf
            .get(incoming_index)
            .copied()
            .ok_or_else(|| "missing layout for incoming Dual-Swap card".to_owned())?;
        let b_strip_slot_px =
            preview_slot_to_physical_rect(incoming_layout.thumb_rect(), slide_x, scale);

        let (outgoing_hwnd, outgoing_screen_rect) = self
            .captured_outgoing
            .ok_or_else(|| "missing captured outgoing window for Dual-Swap".to_owned())?;

        self.layouts_buf.clear();

        let card_ids: Vec<usize> = self
            .cards
            .iter()
            .map(|c| c.entry.hwnd.0 as usize)
            .collect();
        let handoff_plan = plan_dual_swap_thumbnail_handoff(
            &card_ids,
            outgoing_hwnd.0 as usize,
            incoming_index,
        );

        let dest_hwnd = self.window.hwnd();
        let pl = self.window.placement();
        let viewport_h_px = pl.height_px as i32;

        // Re-assert `HWND_TOPMOST` without resizing (`SWP_NOMOVE | SWP_NOSIZE`).
        self.window.show_no_activate();

        let outgoing_binding = match handoff_plan {
            DualSwapThumbPlan::ReuseBothInPlace {
                outgoing_card_index,
                incoming_card_index,
            } => {
                for (idx, card) in self.cards.iter().enumerate() {
                    if idx != outgoing_card_index && idx != incoming_card_index {
                        if let Some(thumb) = &card.thumbnail {
                            thumb.update_dest_rect(RECT::default(), viewport_h_px, 0);
                        }
                    }
                }
                OutgoingThumbBinding::CardSlot(outgoing_card_index)
            }
            DualSwapThumbPlan::KeepOutgoingReregisterIncoming {
                outgoing_card_index,
                incoming_card_index,
            } => {
                for (idx, card) in self.cards.iter().enumerate() {
                    if idx != outgoing_card_index && idx != incoming_card_index {
                        if let Some(thumb) = &card.thumbnail {
                            thumb.update_dest_rect(RECT::default(), viewport_h_px, 0);
                        }
                    }
                }
                // `outgoing` was registered after `incoming`: re-register only `incoming` so DWM
                // composites B strictly above A.
                self.cards[incoming_card_index].thumbnail = None;
                self.cards[incoming_card_index].thumbnail =
                    DwmThumbnail::register(dest_hwnd, incoming_hwnd);
                OutgoingThumbBinding::CardSlot(outgoing_card_index)
            }
            DualSwapThumbPlan::RegisterExternalOutgoing {
                incoming_card_index,
            } => {
                for (idx, card) in self.cards.iter().enumerate() {
                    if idx != incoming_card_index {
                        if let Some(thumb) = &card.thumbnail {
                            thumb.update_dest_rect(RECT::default(), viewport_h_px, 0);
                        }
                    }
                }
                let extra_out = DwmThumbnail::register(dest_hwnd, outgoing_hwnd);
                if extra_out.is_some() {
                    // Re-register `incoming` after `extra_out` so DWM composites B above A.
                    self.cards[incoming_card_index].thumbnail = None;
                    self.cards[incoming_card_index].thumbnail =
                        DwmThumbnail::register(dest_hwnd, incoming_hwnd);
                }
                OutgoingThumbBinding::External(extra_out)
            }
        };

        let outgoing_source_size = match &outgoing_binding {
            OutgoingThumbBinding::CardSlot(idx) => self
                .cards
                .get(*idx)
                .and_then(|c| c.thumbnail.as_ref())
                .and_then(DwmThumbnail::source_size),
            OutgoingThumbBinding::External(opt) => {
                opt.as_ref().and_then(DwmThumbnail::source_size)
            }
        };
        let incoming_source_size = self
            .cards
            .get(incoming_index)
            .and_then(|c| c.thumbnail.as_ref())
            .and_then(DwmThumbnail::source_size);

        if outgoing_source_size.is_none() {
            tracing::debug!(
                ?outgoing_hwnd,
                ?incoming_hwnd,
                "Outgoing DWM thumbnail unavailable; continuing Dual-Swap with incoming window B only"
            );
        }

        let work = pl.monitor_work_rect;
        let outgoing_start_px =
            screen_rect_to_overlay_client(outgoing_screen_rect, work.left, work.top);
        let outgoing_end_px = fit_aspect_ratio_rect(b_strip_slot_px, outgoing_source_size);
        let incoming_start_px = fit_aspect_ratio_rect(b_strip_slot_px, incoming_source_size);
        let incoming_target_screen = get_window_target_rect(incoming_hwnd, work);
        let incoming_end_px =
            screen_rect_to_overlay_client(incoming_target_screen, work.left, work.top);

        tracing::info!(
            ?outgoing_hwnd,
            ?incoming_hwnd,
            ?handoff_plan,
            ?outgoing_start_px,
            ?incoming_end_px,
            "Started zero-blink Stage-Manager Dual-Swap inside permanent rcWork overlay"
        );

        self.dual_swap = Some(ActiveDualSwap {
            incoming_hwnd,
            outgoing_binding,
            incoming_card_index: incoming_index,
            outgoing_start_px,
            outgoing_end_px,
            incoming_start_px,
            incoming_end_px,
        });

        // Present `t = 0.0` immediately without blocking so scrim + hidden non-participating
        // cards commit in a single atomic batch.
        let _ = self.render_active_dual_swap_step(0.0, false)?;
        Ok(())
    }

    fn render_active_dual_swap_step(
        &self,
        t: f32,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let Some(swap) = &self.dual_swap else {
            return Ok(PresentOutcome::Presented);
        };

        let outgoing_thumb = match &swap.outgoing_binding {
            OutgoingThumbBinding::CardSlot(idx) => {
                self.cards.get(*idx).and_then(|c| c.thumbnail.as_ref())
            }
            OutgoingThumbBinding::External(opt) => opt.as_ref(),
        };
        let incoming_thumb = self
            .cards
            .get(swap.incoming_card_index)
            .and_then(|c| c.thumbnail.as_ref());

        let outgoing_rect_px = lerp_rect(swap.outgoing_start_px, swap.outgoing_end_px, t);
        let incoming_rect_px = lerp_rect(swap.incoming_start_px, swap.incoming_end_px, t);
        let outgoing_opacity = compute_outgoing_opacity(t);
        let incoming_opacity = u8::MAX;

        self.renderer.render_dual_swap_frame(
            t,
            outgoing_thumb,
            outgoing_rect_px,
            outgoing_opacity,
            incoming_thumb,
            incoming_rect_px,
            incoming_opacity,
            wait_for_vblank,
        )
    }

    fn finish_dual_swap_and_hide(&mut self) -> Result<(), String> {
        let incoming_hwnd = self.dual_swap.as_ref().map(|s| s.incoming_hwnd);

        // 1. Lock `incoming` at 100% target rect (opacity 255) and hide `outgoing`
        //    (`opacity = 0` -> `fVisible = false`), clearing backdrop scrim (`t = 1.0`).
        let _ = self.render_active_dual_swap_step(1.0, false)?;

        // 2. Activate real incoming window B underneath our `rcWork` overlay.
        if let Some(target_hwnd) = incoming_hwnd {
            let _ = activate_window(target_hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }

        // 3. Wait until `GetForegroundWindow() == incoming_hwnd` is confirmed AND composited
        //    by DWM (bounded to at most `MAX_FOREGROUND_HANDOFF_VBLANKS` = 6 `DwmFlush()` cycles).
        let mut total_flushes = 0u32;
        let mut confirmed_flushes = 0u32;
        while total_flushes < MAX_FOREGROUND_HANDOFF_VBLANKS {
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

        // 4. Hide overlay (`SW_HIDE`), unregister ALL thumbnails, and enter `Hidden` (0% CPU/GPU).
        self.window.hide();
        self.dual_swap = None;
        self.clear_cards_and_thumbnails();
        self.captured_outgoing = None;
        self.last_pointer_dip = None;

        let _ = self.renderer.render_frame(0.0, &[], &[], None, None, false)?;

        tracing::debug!(
            ?incoming_hwnd,
            total_flushes,
            foreground_confirmed = (confirmed_flushes > 0),
            "Dual-Swap completed (locked t=1.0 -> foreground confirmed -> SW_HIDE -> unregistered all thumbnails); 0% CPU/GPU"
        );
        Ok(())
    }

    fn on_alt_tab_cancel(&mut self, last_frame_time: &mut Option<Instant>) {
        keyboard_hook::notify_overlay_closing();
        self.last_pointer_dip = None;

        if let CancelOutcome::StartClosing { was_idle } = self.controller.cancel() {
            tracing::debug!("Canceled floating dock switcher via Escape");
            if was_idle {
                self.begin_vsync_segment("strip_close", last_frame_time);
            }
        }
    }

    fn activate_card_at(&mut self, index: Option<usize>) {
        if let Some(card) = index.and_then(|idx| self.cards.get(idx)) {
            tracing::debug!(
                selected_index = ?index,
                title = %card.entry.title,
                hwnd = ?card.entry.hwnd,
                "Activating chosen window directly"
            );
            let _ = activate_window(card.entry.hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }
    }

    fn sync_work_area_while_hidden(&mut self) -> Result<(), String> {
        if let Ok(primary_work) = OverlayPlacement::for_primary_work_area() {
            if self.window.sync_work_area_while_hidden(primary_work)? {
                let pl = self.window.placement();
                self.renderer
                    .resize_with_dpi(pl.width_px, pl.height_px, pl.dpi)?;
            }
        }
        self.controller
            .set_viewport_height_dip(self.renderer.viewport_height_dip());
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
        self.window.show_no_activate();
        Ok(())
    }

    /// Captures the pre-Alt+Tab active foreground window (`outgoing_hwnd` + screen rect),
    /// enumerates eligible switcher windows, registers strip DWM thumbnails, and returns
    /// `(base_thumb_sizes, card_window_ids, outgoing_window_id)`.
    fn capture_and_populate_strip(&mut self) -> (Vec<(f32, f32)>, Vec<usize>, Option<usize>) {
        self.dual_swap = None;
        self.clear_cards_and_thumbnails();
        self.z_order_dirty_from_commit = false;

        let dest_hwnd = self.window.hwnd();
        let monitor_work = self.window.placement().monitor_work_rect;
        self.captured_outgoing = capture_foreground_outgoing_window(dest_hwnd, monitor_work);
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

        // Committing window 200 (!= outgoing 100) enters `OverlayState::Transitioning`
        assert_eq!(
            ctrl.commit(),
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
            ctrl.commit(),
            CommitOutcome::DirectActivateAndClose {
                target_index: Some(0),
                was_idle: false,
            }
        );
        assert_eq!(ctrl.state(), OverlayState::Closing);

        // Also verify skipping when `outgoing_window_id` is `None` (e.g. desktop had focus)
        let mut no_out_ctrl = OverlayController::new();
        no_out_ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(3), ids, None, false);
        let _ = no_out_ctrl.tick(1.0 / 60.0);
        assert_eq!(
            no_out_ctrl.commit(),
            CommitOutcome::DirectActivateAndClose {
                target_index: Some(1),
                was_idle: false,
            }
        );
        assert_eq!(no_out_ctrl.state(), OverlayState::Closing);
    }

    #[test]
    fn interrupts_dual_swap_cleanly_when_alt_tab_pressed_mid_transition() {
        let mut ctrl = OverlayController::new();
        let ids = distinct_ids(4);
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(4), ids.clone(), Some(100), false);
        let _ = ctrl.tick(1.0 / 60.0);

        assert!(matches!(ctrl.commit(), CommitOutcome::BeginDualSwap { .. }));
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
        assert!(matches!(ctrl.commit(), CommitOutcome::BeginDualSwap { .. }));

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
}
