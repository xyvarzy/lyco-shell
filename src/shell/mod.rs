use std::thread;
use std::time::{Duration, Instant};

use crate::anim::{Spring, SpringConfig};
use crate::win32::enum_windows::{
    activate_window, default_selected_index, enumerate_switcher_windows,
};
use crate::win32::hotkey::{HotkeyAction, HotkeyGuard};
use crate::win32::keyboard_hook::{self, KeyboardHookGuard, SwitcherEvent};
use crate::win32::renderer::{
    BASE_CARD_GAP_DIP, BASE_MARGIN_LEFT_DIP, CardLayoutDip, EMPHASIS_SCALE_GAIN,
    EMPHASIS_SHIFT_X_DIP, FALLBACK_THUMB_HEIGHT_DIP, FALLBACK_THUMB_WIDTH_DIP, GpuRenderer,
    LIST_PADDING_Y_DIP, MAX_THUMB_HEIGHT_DIP, MAX_THUMB_WIDTH_DIP, PresentOutcome, SwitcherCard,
    TITLE_PILL_GAP_DIP, TITLE_PILL_HEIGHT_DIP, compute_slide_offset_x_dip,
};
use crate::win32::thumbnail::{DwmThumbnail, fit_aspect_ratio_size_dip};
use crate::win32::window::{MouseEvent, OverlayPlacement, OverlayWindow};
use crate::win32::{self, ComGuard, PumpEvent};

/// Sub-pixel settling thresholds for normalized `[0.0, 1.0]` slide & emphasis springs.
const SETTLE_POS_EPS: f32 = 0.0005;
const SETTLE_VEL_EPS: f32 = 0.005;

/// Sub-pixel settling thresholds for `scroll_offset_dip` (measured in DIPs).
const SCROLL_SETTLE_POS_EPS: f32 = 0.15;
const SCROLL_SETTLE_VEL_EPS: f32 = 1.0;

/// Scroll distance in DIPs per standard `120` (`WHEEL_DELTA`) mouse wheel notch.
const WHEEL_SCROLL_STEP_DIP: f32 = 104.0;

/// Safe upper bound on simultaneous DWM live thumbnail registrations while still allowing
/// deep scrollable window stacks.
const MAX_SWITCHER_CARDS: usize = 32;

/// Emphasis targets for macOS-like Dock Magnification.
pub const FOCUS_CARD_EMPHASIS: f32 = 1.0;
pub const NEIGHBOR_CARD_EMPHASIS: f32 = 0.32;

/// Lifecycle states of the left-edge floating dock overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayState {
    Hidden,
    Opening,
    Open,
    Closing,
}

impl OverlayState {
    pub const fn is_slide_animating(self) -> bool {
        matches!(self, Self::Opening | Self::Closing)
    }
}

/// Immediate side-effect required when [`OverlayController::toggle`] transitions state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToggleTransition {
    ShowAndAnimate,
    StartClosing,
    ReversedMidFlight,
}

/// Side-effect returned when handling `AltTabStep` on an already non-hidden controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AltTabStepOutcome {
    ReopenedFromClosing,
    SteppedSelection,
}

/// Side-effect returned when handling `AltTabCommit` or left-clicking a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitOutcome {
    ActivateAndClose {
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
    /// At least one spring (slide, scroll, or card emphasis) is still moving.
    Animating(f32),
    /// All active springs settled while in `Open` (or `Opening -> Open`): render 1 final frame & sleep.
    SettledOpen,
    /// Slide-out spring settled at `0.0` (`Closing -> Hidden`): unregister thumbnails & `SW_HIDE`.
    SettledHidden,
    /// Already idle with nothing to advance.
    Idle,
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
    let item_h = scaled_item_total_height(base_thumb_sizes[target_card_index].1, FOCUS_CARD_EMPHASIS);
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

/// Pure state machine coupling slide-in [`Spring`], smooth scroll [`Spring`], per-card
/// Dock Magnification [`Spring`]s, per-card aspect-ratio base sizes, keyboard `selected_index`,
/// and pointer `hovered_index`.
pub struct OverlayController {
    state: OverlayState,
    slide_spring: Spring,
    scroll_spring: Spring,
    card_springs: Vec<Spring>,
    base_thumb_sizes: Vec<(f32, f32)>,
    emphases_scratch: Vec<f32>,
    selected_index: Option<usize>,
    hovered_index: Option<usize>,
    viewport_h_dip: f32,
}

impl OverlayController {
    pub fn new() -> Self {
        Self {
            state: OverlayState::Hidden,
            slide_spring: Spring::new(SpringConfig::overlay_slide(), 0.0),
            scroll_spring: Spring::new(SpringConfig::smooth_scroll(), 0.0),
            card_springs: Vec::new(),
            base_thumb_sizes: Vec::new(),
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

    /// Returns `true` whenever ANY spring (slide-in/out, scroll, or any card's `emphasis`)
    /// has not yet settled, keeping the VSync render loop awake until all motion finishes.
    pub fn has_active_animation(&self) -> bool {
        if self.state == OverlayState::Hidden {
            return false;
        }
        if self.state.is_slide_animating() {
            return true;
        }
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

    /// Populates per-card emphasis springs and aspect-ratio base thumbnail sizes.
    pub fn reset_cards(
        &mut self,
        base_thumb_sizes: Vec<(f32, f32)>,
        initial_selected: Option<usize>,
    ) {
        let card_count = base_thumb_sizes.len();
        self.base_thumb_sizes = base_thumb_sizes;
        self.selected_index = if card_count == 0 {
            None
        } else {
            initial_selected.map(|i| i.min(card_count - 1))
        };
        self.hovered_index = None;

        self.card_springs.clear();
        self.card_springs.reserve(card_count);
        let focus = self.focus_index();
        for idx in 0..card_count {
            let target = target_card_emphasis(idx, focus);
            let mut sp = Spring::new(SpringConfig::dock_emphasis(), 0.0);
            sp.set_target(target);
            self.card_springs.push(sp);
        }

        self.emphases_scratch.resize(card_count, 0.0);
        self.scroll_spring = Spring::new(SpringConfig::smooth_scroll(), 0.0);
        if let Some(sel) = self.selected_index {
            let initial_scroll = compute_scroll_target_to_reveal_card(
                0.0,
                &self.base_thumb_sizes,
                sel,
                self.viewport_h_dip,
            );
            self.scroll_spring = Spring::new(SpringConfig::smooth_scroll(), initial_scroll);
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

    /// Updates `hovered_index` and refreshes all per-card `emphasis` spring targets.
    /// Returns `true` if `hovered_index` changed.
    pub fn set_hovered_index(&mut self, new_hover: Option<usize>) -> bool {
        let clamped = new_hover.filter(|&i| i < self.card_springs.len());
        if self.hovered_index == clamped {
            return false;
        }
        self.hovered_index = clamped;
        self.sync_card_emphasis_targets();
        true
    }

    /// Adjusts `scroll_offset_dip` target by `delta_dip` (clamped to valid list bounds).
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
                self.state = OverlayState::Opening;
                self.slide_spring.set_target(1.0);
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
        }
    }

    fn begin_alt_tab_from_hidden(&mut self, base_thumb_sizes: Vec<(f32, f32)>, reverse: bool) {
        let initial_sel = initial_alt_tab_index(base_thumb_sizes.len(), reverse);
        self.reset_cards(base_thumb_sizes, initial_sel);
        self.state = OverlayState::Opening;
        self.slide_spring.set_target(1.0);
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
            OverlayState::Hidden => {
                let sizes = std::mem::take(&mut self.base_thumb_sizes);
                self.begin_alt_tab_from_hidden(sizes, reverse);
                AltTabStepOutcome::ReopenedFromClosing
            }
        }
    }

    fn commit(&mut self) -> CommitOutcome {
        match self.state {
            OverlayState::Opening | OverlayState::Open => {
                let was_idle = !self.has_active_animation();
                let target_index = self.focus_index();
                self.selected_index = target_index;
                self.hovered_index = None;
                self.state = OverlayState::Closing;
                self.slide_spring.set_target(0.0);
                CommitOutcome::ActivateAndClose {
                    target_index,
                    was_idle,
                }
            }
            OverlayState::Hidden | OverlayState::Closing => CommitOutcome::Ignored,
        }
    }

    fn click_card(&mut self, clicked_index: usize) -> CommitOutcome {
        if clicked_index >= self.card_springs.len() {
            return CommitOutcome::Ignored;
        }
        match self.state {
            OverlayState::Opening | OverlayState::Open => {
                let was_idle = !self.has_active_animation();
                self.selected_index = Some(clicked_index);
                self.hovered_index = None;
                self.sync_card_emphasis_targets();
                self.state = OverlayState::Closing;
                self.slide_spring.set_target(0.0);
                CommitOutcome::ActivateAndClose {
                    target_index: Some(clicked_index),
                    was_idle,
                }
            }
            OverlayState::Hidden | OverlayState::Closing => CommitOutcome::Ignored,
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
            OverlayState::Hidden | OverlayState::Closing => CancelOutcome::Ignored,
        }
    }

    fn tick(&mut self, dt: f32) -> TickOutcome {
        if !self.has_active_animation() {
            return TickOutcome::Idle;
        }

        if self.state.is_slide_animating() {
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
                    self.slide_spring.snap_to_target();
                    self.state = OverlayState::Hidden;
                    self.card_springs.clear();
                    self.base_thumb_sizes.clear();
                    self.emphases_scratch.clear();
                    self.selected_index = None;
                    self.hovered_index = None;
                    self.scroll_spring = Spring::new(SpringConfig::smooth_scroll(), 0.0);
                    TickOutcome::SettledHidden
                } else {
                    TickOutcome::Animating(self.slide_spring.position())
                }
            }
            OverlayState::Opening => {
                if self.slide_spring.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS) {
                    self.slide_spring.snap_to_target();
                    self.state = OverlayState::Open;
                    if self.has_active_animation() {
                        TickOutcome::Animating(1.0)
                    } else {
                        TickOutcome::SettledOpen
                    }
                } else {
                    TickOutcome::Animating(self.slide_spring.position())
                }
            }
            OverlayState::Open => {
                if self.has_active_animation() {
                    TickOutcome::Animating(1.0)
                } else {
                    TickOutcome::SettledOpen
                }
            }
            OverlayState::Hidden => TickOutcome::Idle,
        }
    }
}

impl Default for OverlayController {
    fn default() -> Self {
        Self::new()
    }
}

/// Top-level Milestone 1.4 shell runtime owning floating preview thumbnails, `WH_KEYBOARD_LL`
/// hook, global hotkeys, GPU pipeline, and static overlay HWND.
///
/// Field declaration order guarantees safe RAII teardown:
/// DWM thumbnails unregister -> keyboard hook unhooks -> hotkeys unregister ->
/// GPU/DirectComposition detaches -> HWND destroys -> COM uninitializes.
pub struct ShellApp {
    controller: OverlayController,
    cards: Vec<SwitcherCard>,
    layouts_buf: Vec<CardLayoutDip>,
    last_pointer_dip: Option<(f32, f32)>,
    z_order_dirty_from_commit: bool,
    _keyboard_hook: KeyboardHookGuard,
    _hotkeys: HotkeyGuard,
    renderer: GpuRenderer,
    window: OverlayWindow,
    _com: ComGuard,
}

impl ShellApp {
    pub fn init() -> Result<Self, String> {
        let com = ComGuard::init_apartment_threaded()?;
        let placement = OverlayPlacement::for_active_monitor()?;
        let window = OverlayWindow::create(placement)?;
        let actual_placement = window.placement();

        let renderer = GpuRenderer::new(
            window.hwnd(),
            actual_placement.width_px,
            actual_placement.height_px,
            actual_placement.dpi,
        )?;

        // Prime swapchain with a transparent frame before any `ShowWindow`.
        renderer.render_frame(0.0, &[], &[], None, None, 0)?;
        renderer.commit_composition()?;

        let hotkeys = HotkeyGuard::register_all()?;
        let keyboard_hook = KeyboardHookGuard::install(window.hwnd())?;

        let mut controller = OverlayController::new();
        controller.set_viewport_height_dip(renderer.viewport_height_dip());

        Ok(Self {
            controller,
            cards: Vec::new(),
            layouts_buf: Vec::new(),
            last_pointer_dip: None,
            z_order_dirty_from_commit: false,
            _keyboard_hook: keyboard_hook,
            _hotkeys: hotkeys,
            renderer,
            window,
            _com: com,
        })
    }

    /// Runs the dual-mode event loop:
    /// - **All springs settled (`Hidden` or settled `Open`)**: blocks inside `GetMessageW` at 0% CPU/GPU.
    /// - **Any spring active (slide-in/out, scroll, or per-card emphasis)**: drains Win32 messages
    ///   via `PeekMessageW` and paces frames + DWM thumbnails via VSync (`Present(1, 0)`).
    pub fn run(&mut self) -> Result<(), String> {
        tracing::info!(
            "lyco-shell ready (Floating Dock mode). Alt+Tab / hover / scroll / click to switch, Ctrl+Shift+Alt+Space to test toggle, Ctrl+Shift+Alt+Q to quit."
        );

        let mut running = true;
        let mut last_frame_time: Option<Instant> = None;

        while running {
            if !self.controller.has_active_animation() {
                last_frame_time = None;
                let event = win32::wait_and_dispatch_one();
                if !self.process_pump_event(event, &mut last_frame_time)? {
                    running = false;
                }
                continue;
            }

            while let Some(event) = win32::poll_and_dispatch_one() {
                if !self.process_pump_event(event, &mut last_frame_time)? {
                    running = false;
                    break;
                }
            }

            if !running || !self.controller.has_active_animation() {
                continue;
            }

            let now = Instant::now();
            let dt = match last_frame_time {
                Some(prev) => (now - prev).as_secs_f32(),
                None => 0.0,
            };
            last_frame_time = Some(now);

            match self.controller.tick(dt) {
                TickOutcome::Animating(slide_progress) => {
                    self.refresh_hover_under_stationary_pointer();
                    self.controller.build_current_layouts(&mut self.layouts_buf);
                    let outcome = self.renderer.render_frame(
                        slide_progress,
                        &self.cards,
                        &self.layouts_buf,
                        self.controller.selected_index(),
                        self.controller.focus_index(),
                        1,
                    )?;
                    if outcome == PresentOutcome::Occluded {
                        thread::sleep(Duration::from_millis(16));
                    }
                }
                TickOutcome::SettledOpen => {
                    self.controller.build_current_layouts(&mut self.layouts_buf);
                    self.renderer.render_frame(
                        1.0,
                        &self.cards,
                        &self.layouts_buf,
                        self.controller.selected_index(),
                        self.controller.focus_index(),
                        1,
                    )?;
                    last_frame_time = None;
                    tracing::debug!(
                        cards = self.cards.len(),
                        focus = ?self.controller.focus_index(),
                        scroll_dip = self.controller.scroll_offset_dip(),
                        "All dock springs settled in Open state; render loop stopped (0% CPU/GPU)"
                    );
                }
                TickOutcome::SettledHidden => {
                    self.clear_cards_and_thumbnails();
                    self.layouts_buf.clear();
                    self.last_pointer_dip = None;

                    self.renderer.render_frame(0.0, &[], &[], None, None, 0)?;
                    self.window.hide();
                    last_frame_time = None;
                    tracing::debug!(
                        "Floating dock settled in Hidden state; thumbnails unregistered, SW_HIDE, 0% CPU/GPU"
                    );
                }
                TickOutcome::Idle => {
                    last_frame_time = None;
                }
            }
        }

        self.clear_cards_and_thumbnails();
        Ok(())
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
                self.on_alt_tab_commit(last_frame_time);
            }
            PumpEvent::Switcher(SwitcherEvent::AltTabCancel) => {
                self.on_alt_tab_cancel(last_frame_time);
            }
            PumpEvent::Mouse(mouse_event) => {
                self.on_mouse_event(mouse_event, last_frame_time);
            }
            PumpEvent::Dispatched => {}
        }
        Ok(true)
    }

    fn on_mouse_event(&mut self, event: MouseEvent, last_frame_time: &mut Option<Instant>) {
        if matches!(
            self.controller.state(),
            OverlayState::Hidden | OverlayState::Closing
        ) {
            return;
        }

        let was_animating = self.controller.has_active_animation();
        let dpi_scale = self.renderer.dpi_scale();

        match event {
            MouseEvent::Move { x_px, y_px } => {
                let x_dip = (x_px as f32) / dpi_scale;
                let y_dip = (y_px as f32) / dpi_scale;
                self.last_pointer_dip = Some((x_dip, y_dip));

                self.controller.build_current_layouts(&mut self.layouts_buf);
                let slide_x = compute_slide_offset_x_dip(self.controller.slide_progress());
                let hit = hit_test_floating_cards(x_dip, y_dip, slide_x, &self.layouts_buf);
                self.controller.set_hovered_index(hit);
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

                    if let CommitOutcome::ActivateAndClose {
                        target_index,
                        was_idle,
                    } = self.controller.click_card(clicked_idx)
                    {
                        self.activate_card_at(target_index);
                        if was_idle {
                            *last_frame_time = Some(Instant::now());
                        }
                    }
                }
            }
            MouseEvent::Wheel { delta } => {
                let delta_dip = -((delta as f32) / 120.0) * WHEEL_SCROLL_STEP_DIP;
                self.controller.scroll_by_dip(delta_dip);
            }
        }

        if !was_animating && self.controller.has_active_animation() {
            *last_frame_time = Some(Instant::now());
        }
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
            progress = self.controller.slide_progress(),
            "Toggled floating dock state via manual hotkey"
        );

        match transition {
            ToggleTransition::ShowAndAnimate => {
                self.sync_monitor_placement_while_hidden()?;
                let base_sizes = self.populate_cards_and_thumbnails();
                let default_sel = default_selected_index(base_sizes.len());
                self.controller.reset_cards(base_sizes, default_sel);
                keyboard_hook::notify_overlay_opened_manual();

                self.present_initial_frame_and_show()?;
                *last_frame_time = Some(Instant::now());
            }
            ToggleTransition::StartClosing => {
                self.last_pointer_dip = None;
                keyboard_hook::notify_overlay_closing();
                *last_frame_time = Some(Instant::now());
            }
            ToggleTransition::ReversedMidFlight => {
                if next_state == OverlayState::Opening {
                    keyboard_hook::notify_overlay_opened_manual();
                } else {
                    self.last_pointer_dip = None;
                    keyboard_hook::notify_overlay_closing();
                }
            }
        }

        Ok(())
    }

    fn on_alt_tab_step(
        &mut self,
        reverse: bool,
        last_frame_time: &mut Option<Instant>,
    ) -> Result<(), String> {
        if self.controller.state() == OverlayState::Hidden {
            self.sync_monitor_placement_while_hidden()?;
            let base_sizes = self.populate_cards_and_thumbnails();
            self.controller
                .begin_alt_tab_from_hidden(base_sizes, reverse);

            tracing::debug!(
                reverse,
                cards = self.cards.len(),
                selected = ?self.controller.selected_index(),
                "Started Alt+Tab floating dock from Hidden"
            );

            self.present_initial_frame_and_show()?;
            *last_frame_time = Some(Instant::now());
            return Ok(());
        }

        let was_animating = self.controller.has_active_animation();
        self.last_pointer_dip = None;

        if self.controller.state() == OverlayState::Closing && self.z_order_dirty_from_commit {
            let base_sizes = self.populate_cards_and_thumbnails();
            self.controller.reset_cards(base_sizes, None);
        }

        let outcome = self.controller.step_non_hidden_alt_tab(reverse);
        tracing::debug!(
            reverse,
            ?outcome,
            selected = ?self.controller.selected_index(),
            "Stepped Alt+Tab floating dock selection"
        );

        if !was_animating {
            if self.controller.has_active_animation() {
                *last_frame_time = Some(Instant::now());
            } else {
                self.controller.build_current_layouts(&mut self.layouts_buf);
                self.renderer.render_frame(
                    1.0,
                    &self.cards,
                    &self.layouts_buf,
                    self.controller.selected_index(),
                    self.controller.focus_index(),
                    1,
                )?;
            }
        }

        Ok(())
    }

    fn on_alt_tab_commit(&mut self, last_frame_time: &mut Option<Instant>) {
        keyboard_hook::notify_overlay_closing();
        self.last_pointer_dip = None;

        if let CommitOutcome::ActivateAndClose {
            target_index,
            was_idle,
        } = self.controller.commit()
        {
            self.activate_card_at(target_index);
            if was_idle {
                *last_frame_time = Some(Instant::now());
            }
        }
    }

    fn on_alt_tab_cancel(&mut self, last_frame_time: &mut Option<Instant>) {
        keyboard_hook::notify_overlay_closing();
        self.last_pointer_dip = None;

        if let CancelOutcome::StartClosing { was_idle } = self.controller.cancel() {
            tracing::debug!("Canceled floating dock switcher via Escape");
            if was_idle {
                *last_frame_time = Some(Instant::now());
            }
        }
    }

    fn activate_card_at(&mut self, index: Option<usize>) {
        if let Some(card) = index.and_then(|idx| self.cards.get(idx)) {
            tracing::debug!(
                selected_index = ?index,
                title = %card.entry.title,
                hwnd = ?card.entry.hwnd,
                "Activating chosen window"
            );
            let _ = activate_window(card.entry.hwnd, self.window.hwnd());
            self.z_order_dirty_from_commit = true;
        }
    }

    fn sync_monitor_placement_while_hidden(&mut self) -> Result<(), String> {
        if let Ok(active_placement) = OverlayPlacement::for_active_monitor() {
            if self.window.sync_placement_while_hidden(active_placement)? {
                let pl = self.window.placement();
                self.renderer.resize(pl.width_px, pl.height_px, pl.dpi)?;
            }
        }
        self.controller
            .set_viewport_height_dip(self.renderer.viewport_height_dip());
        Ok(())
    }

    fn present_initial_frame_and_show(&mut self) -> Result<(), String> {
        self.controller.build_current_layouts(&mut self.layouts_buf);
        self.renderer.render_frame(
            self.controller.slide_progress(),
            &self.cards,
            &self.layouts_buf,
            self.controller.selected_index(),
            self.controller.focus_index(),
            0,
        )?;
        self.renderer.commit_composition()?;
        self.window.show_no_activate();
        Ok(())
    }

    /// Enumerates eligible windows, registers live DWM thumbnails, and returns each card's
    /// aspect-ratio-fitted base `(width_dip, height_dip)` for layout.
    fn populate_cards_and_thumbnails(&mut self) -> Vec<(f32, f32)> {
        self.clear_cards_and_thumbnails();
        self.z_order_dirty_from_commit = false;

        let dest_hwnd = self.window.hwnd();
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

        let registered_thumbs = self.cards.iter().filter(|c| c.thumbnail.is_some()).count();
        tracing::info!(
            total_cards = self.cards.len(),
            registered_thumbs,
            "Populated floating dock previews and registered DWM live thumbnails"
        );
        base_sizes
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

    #[test]
    fn computes_dock_emphasis_targets_for_focus_and_immediate_neighbors() {
        assert_eq!(target_card_emphasis(0, Some(2)), 0.0);
        assert_eq!(target_card_emphasis(1, Some(2)), NEIGHBOR_CARD_EMPHASIS);
        assert_eq!(target_card_emphasis(2, Some(2)), FOCUS_CARD_EMPHASIS);
        assert_eq!(target_card_emphasis(3, Some(2)), NEIGHBOR_CARD_EMPHASIS);
        assert_eq!(target_card_emphasis(4, Some(2)), 0.0);

        assert_eq!(target_card_emphasis(0, Some(0)), 1.0);
        assert_eq!(target_card_emphasis(1, Some(0)), 0.32);
        assert_eq!(target_card_emphasis(2, Some(0)), 0.0);

        for idx in 0..5 {
            assert_eq!(target_card_emphasis(idx, None), 0.0);
        }
    }

    #[test]
    fn dynamic_y_layout_shifts_neighbors_without_overlap_and_hit_tests_thumb_plus_pill() {
        let viewport_h = 1080.0;
        let sizes = vec![
            base_thumb_size_dip(Some((1920, 1080))), // 16:9
            base_thumb_size_dip(Some((2560, 1080))), // 21:9 ultrawide
            base_thumb_size_dip(Some((1920, 1080))), // 16:9 focused
            base_thumb_size_dip(Some((700, 1000))),  // portrait
            base_thumb_size_dip(None),               // fallback
        ];

        let mut rest_layouts = Vec::new();
        compute_dock_layouts(&[0.0; 5], &sizes, viewport_h, 0.0, &mut rest_layouts);
        assert_eq!(rest_layouts.len(), 5);

        let mut mag_layouts = Vec::new();
        compute_dock_layouts(
            &[0.0, NEIGHBOR_CARD_EMPHASIS, FOCUS_CARD_EMPHASIS, NEIGHBOR_CARD_EMPHASIS, 0.0],
            &sizes,
            viewport_h,
            0.0,
            &mut mag_layouts,
        );

        // Focused item 2 scales to 1.10x and pops right by +12.0 DIP
        assert!((mag_layouts[2].scale - 1.10).abs() < 1e-5);
        assert!((mag_layouts[2].thumb_left - (BASE_MARGIN_LEFT_DIP + 12.0)).abs() < 1e-5);
        assert_eq!(mag_layouts[2].pill_left, mag_layouts[2].thumb_left);
        assert_eq!(mag_layouts[2].pill_right, mag_layouts[2].thumb_right);
        assert!((mag_layouts[2].pill_top - (mag_layouts[2].thumb_bottom + TITLE_PILL_GAP_DIP)).abs() < 1e-5);

        // Immediate neighbor 1 scales ~1.032x and pops right ~+3.84 DIP
        assert!((mag_layouts[1].scale - 1.032).abs() < 1e-5);
        assert!((mag_layouts[1].thumb_left - (BASE_MARGIN_LEFT_DIP + 3.84)).abs() < 1e-4);

        // Strictly zero overlap: gap from pill_bottom[i] to thumb_top[i+1] == BASE_CARD_GAP_DIP
        for pair in mag_layouts.windows(2) {
            let gap = pair[1].thumb_top - pair[0].pill_bottom;
            assert!(
                (gap - BASE_CARD_GAP_DIP).abs() < 1e-4,
                "items overlapped or broke gap invariant: gap={gap}"
            );
        }

        // Upper items shift UP and lower items shift DOWN smoothly when item 2 magnifies
        assert!(mag_layouts[0].thumb_top < rest_layouts[0].thumb_top);
        assert!(mag_layouts[1].thumb_top < rest_layouts[1].thumb_top);
        assert!(mag_layouts[3].pill_bottom > rest_layouts[3].pill_bottom);
        assert!(mag_layouts[4].pill_bottom > rest_layouts[4].pill_bottom);

        // Hit-testing covers BOTH `thumb_rect` AND the floating title pill below it
        let mid_x = (mag_layouts[2].thumb_left + mag_layouts[2].thumb_right) * 0.5;
        let in_thumb_y = (mag_layouts[2].thumb_top + mag_layouts[2].thumb_bottom) * 0.5;
        let in_pill_y = (mag_layouts[2].pill_top + mag_layouts[2].pill_bottom) * 0.5;
        assert_eq!(hit_test_floating_cards(mid_x, in_thumb_y, 0.0, &mag_layouts), Some(2));
        assert_eq!(hit_test_floating_cards(mid_x, in_pill_y, 0.0, &mag_layouts), Some(2));
        // Empty space to the right of a narrow portrait thumbnail misses cleanly
        assert_eq!(
            hit_test_floating_cards(
                mag_layouts[3].thumb_right + 15.0,
                (mag_layouts[3].thumb_top + mag_layouts[3].thumb_bottom) * 0.5,
                0.0,
                &mag_layouts
            ),
            None
        );
    }

    #[test]
    fn computes_and_clamps_scroll_offset_targets_for_wheel_and_keyboard_reveal() {
        let short_sizes = standard_16_9_sizes(3);
        assert_eq!(compute_max_scroll_offset_dip(&short_sizes, Some(1), 900.0), 0.0);

        let tall_sizes = standard_16_9_sizes(10);
        let max_scroll = compute_max_scroll_offset_dip(&tall_sizes, Some(9), 720.0);
        assert!(max_scroll > 500.0, "expected scrollable overflow, got {max_scroll}");

        assert_eq!(clamp_scroll_target_dip(-150.0, max_scroll), 0.0);
        assert_eq!(clamp_scroll_target_dip(max_scroll + 300.0, max_scroll), max_scroll);
        assert_eq!(clamp_scroll_target_dip(200.0, max_scroll), 200.0);

        let scroll_to_last = compute_scroll_target_to_reveal_card(0.0, &tall_sizes, 9, 720.0);
        assert!(
            (scroll_to_last - max_scroll).abs() < 1.0,
            "expected reveal of last card to reach max_scroll ({max_scroll}), got {scroll_to_last}"
        );
        let scroll_back_to_first =
            compute_scroll_target_to_reveal_card(scroll_to_last, &tall_sizes, 0, 720.0);
        assert_eq!(scroll_back_to_first, 0.0);
    }

    #[test]
    fn hover_overrides_selected_focus_and_mouseleave_restores_selected_focus() {
        let mut ctrl = OverlayController::new();
        ctrl.set_viewport_height_dip(900.0);
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(4), false);
        assert_eq!(ctrl.selected_index(), Some(1));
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
        assert!(!ctrl.has_active_animation());

        assert!(ctrl.set_hovered_index(None));
        assert_eq!(ctrl.focus_index(), Some(1));
        assert!(ctrl.has_active_animation());
    }

    #[test]
    fn state_machine_lifecycle_and_midflight_reversals() {
        let mut ctrl = OverlayController::new();
        assert_eq!(ctrl.state(), OverlayState::Hidden);
        assert!(!ctrl.has_active_animation());

        assert_eq!(ctrl.toggle(), ToggleTransition::ShowAndAnimate);
        assert_eq!(ctrl.state(), OverlayState::Opening);
        assert!(ctrl.has_active_animation());

        for _ in 0..4 {
            assert!(matches!(ctrl.tick(1.0 / 60.0), TickOutcome::Animating(_)));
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
        assert!(!ctrl.has_active_animation());
        assert_eq!(ctrl.slide_progress(), 1.0);

        assert_eq!(ctrl.toggle(), ToggleTransition::StartClosing);
        assert_eq!(ctrl.state(), OverlayState::Closing);

        let mut settled_hidden = false;
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledHidden {
                settled_hidden = true;
                break;
            }
        }
        assert!(settled_hidden);
        assert_eq!(ctrl.state(), OverlayState::Hidden);
        assert!(!ctrl.has_active_animation());
        assert_eq!(ctrl.slide_progress(), 0.0);
    }

    #[test]
    fn alt_tab_navigation_wraps_around_commit_and_cancel() {
        let mut ctrl = OverlayController::new();
        ctrl.begin_alt_tab_from_hidden(standard_16_9_sizes(4), false);
        assert_eq!(ctrl.selected_index(), Some(1));

        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(2));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(3));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(0));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(1));

        let _ = ctrl.step_non_hidden_alt_tab(true);
        assert_eq!(ctrl.selected_index(), Some(0));
        let _ = ctrl.step_non_hidden_alt_tab(true);
        assert_eq!(ctrl.selected_index(), Some(3));

        for _ in 0..4 {
            let _ = ctrl.tick(1.0 / 60.0);
        }

        assert_eq!(
            ctrl.commit(),
            CommitOutcome::ActivateAndClose {
                target_index: Some(3),
                was_idle: false,
            }
        );
        assert_eq!(ctrl.state(), OverlayState::Closing);

        let _ = ctrl.tick(1.0 / 60.0);
        assert_eq!(
            ctrl.step_non_hidden_alt_tab(true),
            AltTabStepOutcome::ReopenedFromClosing
        );
        assert_eq!(ctrl.state(), OverlayState::Opening);
        assert_eq!(ctrl.selected_index(), Some(3));

        assert_eq!(ctrl.cancel(), CancelOutcome::StartClosing { was_idle: false });
        assert_eq!(ctrl.state(), OverlayState::Closing);
    }
}
