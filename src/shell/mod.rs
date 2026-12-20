use std::thread;
use std::time::{Duration, Instant};

use crate::anim::{Spring, SpringConfig};
use crate::win32::enum_windows::{
    activate_window, default_selected_index, enumerate_switcher_windows,
};
use crate::win32::hotkey::{HotkeyAction, HotkeyGuard};
use crate::win32::keyboard_hook::{
    self, KeyboardHookGuard, SwitcherEvent,
};
use crate::win32::renderer::{GpuRenderer, PresentOutcome, SwitcherCard};
use crate::win32::thumbnail::DwmThumbnail;
use crate::win32::window::{OverlayPlacement, OverlayWindow};
use crate::win32::{self, ComGuard, PumpEvent};

/// Sub-pixel settling threshold in normalized `[0.0, 1.0]` travel units (~0.19 DIP).
const SETTLE_POS_EPS: f32 = 0.0005;
/// Sub-pixel velocity settling threshold in normalized units/sec.
const SETTLE_VEL_EPS: f32 = 0.005;

/// Lifecycle states of the left-edge overlay panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayState {
    Hidden,
    Opening,
    Open,
    Closing,
}

impl OverlayState {
    pub const fn is_animating(self) -> bool {
        matches!(self, Self::Opening | Self::Closing)
    }
}

/// Immediate side-effect required when [`OverlayController::toggle`] transitions state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToggleTransition {
    /// Transitioned `Hidden -> Opening`: sync placement, enumerate windows, register thumbnails,
    /// show window, and enter VSync loop.
    ShowAndAnimate,
    /// Transitioned `Open -> Closing`: enter VSync loop.
    StartClosing,
    /// Reversed direction mid-flight (`Opening <-> Closing`), preserving spring velocity and cards.
    ReversedMidFlight,
}

/// Side-effect returned when handling `AltTabStep` on an already non-hidden controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AltTabStepOutcome {
    /// Reversed `Closing -> Opening` mid-flight and reset initial selection index.
    ReopenedFromClosing,
    /// Updated `selected_index` while `Opening` (active VSync loop will render it next frame).
    SteppedWhileAnimating,
    /// Updated `selected_index` while settled in `Open` (must trigger 1x immediate VSync redraw).
    SteppedWhileOpenNeedsRedraw,
}

/// Side-effect returned when handling `AltTabCommit` (`Alt` released).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitOutcome {
    ActivateAndClose {
        selected_index: Option<usize>,
        start_loop_clock: bool,
    },
    Ignored,
}

/// Side-effect returned when handling `AltTabCancel` (`Esc` pressed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CancelOutcome {
    StartClosing { start_loop_clock: bool },
    Ignored,
}

/// Outcome of advancing one animation frame on [`OverlayController`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum TickOutcome {
    Animating(f32),
    SettledOpen,
    SettledHidden,
    Idle,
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

/// Pure state machine coupling [`OverlayState`], circular card selection, and [`Spring`].
pub struct OverlayController {
    state: OverlayState,
    spring: Spring,
    card_count: usize,
    selected_index: Option<usize>,
}

impl OverlayController {
    pub fn new() -> Self {
        Self {
            state: OverlayState::Hidden,
            spring: Spring::new(SpringConfig::overlay_slide(), 0.0),
            card_count: 0,
            selected_index: None,
        }
    }

    pub const fn state(&self) -> OverlayState {
        self.state
    }

    pub const fn progress(&self) -> f32 {
        self.spring.position()
    }

    pub const fn selected_index(&self) -> Option<usize> {
        self.selected_index
    }

    fn set_populated_cards(&mut self, card_count: usize, selected_index: Option<usize>) {
        self.card_count = card_count;
        self.selected_index = if card_count == 0 {
            None
        } else {
            selected_index.map(|i| i.min(card_count - 1))
        };
    }

    fn toggle(&mut self) -> ToggleTransition {
        match self.state {
            OverlayState::Hidden => {
                self.state = OverlayState::Opening;
                self.spring.set_target(1.0);
                ToggleTransition::ShowAndAnimate
            }
            OverlayState::Opening => {
                self.state = OverlayState::Closing;
                self.spring.set_target(0.0);
                ToggleTransition::ReversedMidFlight
            }
            OverlayState::Open => {
                self.state = OverlayState::Closing;
                self.spring.set_target(0.0);
                ToggleTransition::StartClosing
            }
            OverlayState::Closing => {
                self.state = OverlayState::Opening;
                self.spring.set_target(1.0);
                ToggleTransition::ReversedMidFlight
            }
        }
    }

    /// Starts an Alt+Tab session from `Hidden` after `card_count` windows have been enumerated.
    fn begin_alt_tab_from_hidden(&mut self, card_count: usize, reverse: bool) {
        self.card_count = card_count;
        self.selected_index = initial_alt_tab_index(card_count, reverse);
        self.state = OverlayState::Opening;
        self.spring.set_target(1.0);
    }

    /// Handles `AltTabStep { reverse }` when the overlay is `Closing`, `Opening`, or `Open`.
    fn step_non_hidden_alt_tab(&mut self, reverse: bool) -> AltTabStepOutcome {
        match self.state {
            OverlayState::Closing => {
                self.state = OverlayState::Opening;
                self.spring.set_target(1.0);
                self.selected_index = initial_alt_tab_index(self.card_count, reverse);
                AltTabStepOutcome::ReopenedFromClosing
            }
            OverlayState::Opening => {
                self.selected_index =
                    wrap_step_index(self.selected_index, self.card_count, reverse);
                AltTabStepOutcome::SteppedWhileAnimating
            }
            OverlayState::Open => {
                self.selected_index =
                    wrap_step_index(self.selected_index, self.card_count, reverse);
                AltTabStepOutcome::SteppedWhileOpenNeedsRedraw
            }
            OverlayState::Hidden => unreachable!("Hidden state handled via begin_alt_tab_from_hidden"),
        }
    }

    fn commit(&mut self) -> CommitOutcome {
        match self.state {
            OverlayState::Opening | OverlayState::Open => {
                let was_open = self.state == OverlayState::Open;
                let selected_index = self.selected_index;
                self.state = OverlayState::Closing;
                self.spring.set_target(0.0);
                CommitOutcome::ActivateAndClose {
                    selected_index,
                    start_loop_clock: was_open,
                }
            }
            OverlayState::Hidden | OverlayState::Closing => CommitOutcome::Ignored,
        }
    }

    fn cancel(&mut self) -> CancelOutcome {
        match self.state {
            OverlayState::Opening | OverlayState::Open => {
                let was_open = self.state == OverlayState::Open;
                self.state = OverlayState::Closing;
                self.spring.set_target(0.0);
                CancelOutcome::StartClosing {
                    start_loop_clock: was_open,
                }
            }
            OverlayState::Hidden | OverlayState::Closing => CancelOutcome::Ignored,
        }
    }

    fn tick(&mut self, dt: f32) -> TickOutcome {
        if !self.state.is_animating() {
            return TickOutcome::Idle;
        }

        self.spring.step(dt);

        if self.spring.is_settled(SETTLE_POS_EPS, SETTLE_VEL_EPS) {
            self.spring.snap_to_target();
            match self.state {
                OverlayState::Opening => {
                    self.state = OverlayState::Open;
                    TickOutcome::SettledOpen
                }
                OverlayState::Closing => {
                    self.state = OverlayState::Hidden;
                    self.card_count = 0;
                    self.selected_index = None;
                    TickOutcome::SettledHidden
                }
                OverlayState::Hidden | OverlayState::Open => TickOutcome::Idle,
            }
        } else {
            TickOutcome::Animating(self.spring.position())
        }
    }
}

impl Default for OverlayController {
    fn default() -> Self {
        Self::new()
    }
}

/// Top-level Milestone 1.3 shell runtime owning switcher cards/thumbnails, `WH_KEYBOARD_LL` hook,
/// global hotkeys, GPU pipeline, and static overlay HWND.
///
/// Field declaration order guarantees safe RAII teardown:
/// DWM thumbnails unregister -> keyboard hook unhooks -> hotkeys unregister ->
/// GPU/DirectComposition detaches -> HWND destroys -> COM uninitializes.
pub struct ShellApp {
    controller: OverlayController,
    cards: Vec<SwitcherCard>,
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
        renderer.render_frame(0.0, &[], None, 0)?;
        renderer.commit_composition()?;

        let hotkeys = HotkeyGuard::register_all()?;
        let keyboard_hook = KeyboardHookGuard::install(window.hwnd())?;

        Ok(Self {
            controller: OverlayController::new(),
            cards: Vec::new(),
            z_order_dirty_from_commit: false,
            _keyboard_hook: keyboard_hook,
            _hotkeys: hotkeys,
            renderer,
            window,
            _com: com,
        })
    }

    /// Runs the dual-mode event loop:
    /// - **Idle (`Hidden` / `Open`)**: blocks inside `GetMessageW` at 0% CPU and 0% GPU.
    /// - **Animating (`Opening` / `Closing`)**: drains Win32 messages with `PeekMessageW`
    ///   and paces frames + DWM thumbnail updates via VSync (`IDXGISwapChain1::Present(1, 0)`).
    pub fn run(&mut self) -> Result<(), String> {
        tracing::info!(
            "lyco-shell ready (idle). Alt+Tab / Alt+Shift+Tab to switch windows, Ctrl+Shift+Alt+Space to test toggle, Ctrl+Shift+Alt+Q to quit."
        );

        let mut running = true;
        let mut last_frame_time: Option<Instant> = None;

        while running {
            if !self.controller.state().is_animating() {
                // Render loop stopped: sleep in OS kernel until a message/hotkey/hook post arrives.
                last_frame_time = None;
                let event = win32::wait_and_dispatch_one();
                if !self.process_pump_event(event, &mut last_frame_time)? {
                    running = false;
                }
                continue;
            }

            // Animating mode: drain all queued Win32 messages without blocking so Alt+Tab steps,
            // commits, cancels, and emergency quit remain instantaneously responsive mid-flight.
            while let Some(event) = win32::poll_and_dispatch_one() {
                if !self.process_pump_event(event, &mut last_frame_time)? {
                    running = false;
                    break;
                }
            }

            if !running || !self.controller.state().is_animating() {
                continue;
            }

            let now = Instant::now();
            let dt = match last_frame_time {
                Some(prev) => (now - prev).as_secs_f32(),
                None => 0.0,
            };
            last_frame_time = Some(now);

            match self.controller.tick(dt) {
                TickOutcome::Animating(progress) => {
                    let outcome = self.renderer.render_frame(
                        progress,
                        &self.cards,
                        self.controller.selected_index(),
                        1,
                    )?;
                    if outcome == PresentOutcome::Occluded {
                        // Avoid a non-blocking spin only if the display is locked/occluded.
                        thread::sleep(Duration::from_millis(16));
                    }
                }
                TickOutcome::SettledOpen => {
                    self.renderer.render_frame(
                        1.0,
                        &self.cards,
                        self.controller.selected_index(),
                        1,
                    )?;
                    last_frame_time = None;
                    tracing::debug!(
                        cards = self.cards.len(),
                        selected = ?self.controller.selected_index(),
                        "Overlay settled in Open state; render loop stopped (0% CPU/GPU)"
                    );
                }
                TickOutcome::SettledHidden => {
                    // Unregister all DWM thumbnails via RAII Drop for 0% DWM overhead while idle.
                    self.clear_cards_and_thumbnails();

                    // Clear backbuffer before hiding so future ShowWindow never flashes stale pixels.
                    self.renderer.render_frame(0.0, &[], None, 0)?;
                    self.window.hide();
                    last_frame_time = None;
                    tracing::debug!(
                        "Overlay settled in Hidden state; thumbnails unregistered, window hidden (SW_HIDE), render loop stopped"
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

    /// Processes a single [`PumpEvent`]. Returns `Ok(false)` when the event loop should exit.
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
            PumpEvent::Dispatched => {}
        }
        Ok(true)
    }

    fn on_toggle_hotkey(&mut self, last_frame_time: &mut Option<Instant>) -> Result<(), String> {
        let prev_state = self.controller.state();
        let transition = self.controller.toggle();
        let next_state = self.controller.state();

        tracing::debug!(
            ?prev_state,
            ?next_state,
            progress = self.controller.progress(),
            "Toggled overlay state via manual hotkey"
        );

        match transition {
            ToggleTransition::ShowAndAnimate => {
                self.sync_monitor_placement_while_hidden()?;
                self.populate_cards_and_thumbnails();
                let default_sel = default_selected_index(self.cards.len());
                self.controller
                    .set_populated_cards(self.cards.len(), default_sel);
                keyboard_hook::notify_overlay_opened_manual();

                self.present_initial_frame_and_show()?;
                *last_frame_time = Some(Instant::now());
            }
            ToggleTransition::StartClosing => {
                keyboard_hook::notify_overlay_closing();
                *last_frame_time = Some(Instant::now());
            }
            ToggleTransition::ReversedMidFlight => {
                if next_state == OverlayState::Opening {
                    keyboard_hook::notify_overlay_opened_manual();
                } else {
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
            self.populate_cards_and_thumbnails();
            self.controller
                .begin_alt_tab_from_hidden(self.cards.len(), reverse);

            tracing::debug!(
                reverse,
                cards = self.cards.len(),
                selected = ?self.controller.selected_index(),
                "Started Alt+Tab switcher from Hidden"
            );

            self.present_initial_frame_and_show()?;
            *last_frame_time = Some(Instant::now());
            return Ok(());
        }

        // If interrupting a `Closing` animation that just committed a focus change, refresh
        // Z-order so rapid double Alt+Tab reflects the newly activated foreground window.
        if self.controller.state() == OverlayState::Closing && self.z_order_dirty_from_commit {
            self.populate_cards_and_thumbnails();
            self.controller
                .set_populated_cards(self.cards.len(), None);
        }

        let outcome = self.controller.step_non_hidden_alt_tab(reverse);
        tracing::debug!(
            reverse,
            ?outcome,
            selected = ?self.controller.selected_index(),
            "Stepped Alt+Tab selection"
        );

        if outcome == AltTabStepOutcome::SteppedWhileOpenNeedsRedraw {
            // Render loop is sleeping in `GetMessageW`: render 1 VSync frame immediately so
            // the blue selection highlight updates instantaneously, then return to 0% CPU idle.
            self.renderer.render_frame(
                1.0,
                &self.cards,
                self.controller.selected_index(),
                1,
            )?;
        }

        Ok(())
    }

    fn on_alt_tab_commit(&mut self, last_frame_time: &mut Option<Instant>) {
        keyboard_hook::notify_overlay_closing();

        if let CommitOutcome::ActivateAndClose {
            selected_index,
            start_loop_clock,
        } = self.controller.commit()
        {
            if let Some(card) = selected_index.and_then(|idx| self.cards.get(idx)) {
                tracing::debug!(
                    selected_index = ?selected_index,
                    title = %card.entry.title,
                    hwnd = ?card.entry.hwnd,
                    "Committing Alt+Tab selection"
                );
                let _ = activate_window(card.entry.hwnd, self.window.hwnd());
                self.z_order_dirty_from_commit = true;
            }

            if start_loop_clock {
                *last_frame_time = Some(Instant::now());
            }
        }
    }

    fn on_alt_tab_cancel(&mut self, last_frame_time: &mut Option<Instant>) {
        keyboard_hook::notify_overlay_closing();

        if let CancelOutcome::StartClosing { start_loop_clock } = self.controller.cancel() {
            tracing::debug!("Canceled Alt+Tab switcher via Escape");
            if start_loop_clock {
                *last_frame_time = Some(Instant::now());
            }
        }
    }

    fn sync_monitor_placement_while_hidden(&mut self) -> Result<(), String> {
        if let Ok(active_placement) = OverlayPlacement::for_active_monitor() {
            if self.window.sync_placement_while_hidden(active_placement)? {
                let pl = self.window.placement();
                self.renderer.resize(pl.width_px, pl.height_px, pl.dpi)?;
            }
        }
        Ok(())
    }

    fn present_initial_frame_and_show(&self) -> Result<(), String> {
        self.renderer.render_frame(
            self.controller.progress(),
            &self.cards,
            self.controller.selected_index(),
            0,
        )?;
        self.renderer.commit_composition()?;
        self.window.show_no_activate();
        Ok(())
    }

    fn populate_cards_and_thumbnails(&mut self) {
        self.clear_cards_and_thumbnails();
        self.z_order_dirty_from_commit = false;

        let max_cards = self.renderer.max_visible_cards();
        let dest_hwnd = self.window.hwnd();
        let entries = enumerate_switcher_windows(dest_hwnd);

        self.cards = entries
            .into_iter()
            .take(max_cards)
            .map(|entry| {
                let thumbnail = DwmThumbnail::register(dest_hwnd, entry.hwnd);
                SwitcherCard { entry, thumbnail }
            })
            .collect();

        let registered_thumbs = self.cards.iter().filter(|c| c.thumbnail.is_some()).count();
        tracing::info!(
            visible_cards = self.cards.len(),
            registered_thumbs,
            "Populated switcher cards and registered DWM live previews"
        );
    }

    fn clear_cards_and_thumbnails(&mut self) {
        if !self.cards.is_empty() {
            let count = self.cards.len();
            self.cards.clear();
            tracing::debug!(count, "Dropped switcher cards and unregistered DWM thumbnails");
        }
        self.z_order_dirty_from_commit = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine_lifecycle_and_midflight_reversals() {
        let mut ctrl = OverlayController::new();
        assert_eq!(ctrl.state(), OverlayState::Hidden);
        assert!(!ctrl.state().is_animating());

        // Hidden -> Opening
        assert_eq!(ctrl.toggle(), ToggleTransition::ShowAndAnimate);
        assert_eq!(ctrl.state(), OverlayState::Opening);
        assert!(ctrl.state().is_animating());

        // Advance partway through Opening
        for _ in 0..4 {
            assert!(matches!(ctrl.tick(1.0 / 60.0), TickOutcome::Animating(_)));
        }
        let mid_open_pos = ctrl.progress();
        assert!(mid_open_pos > 0.1 && mid_open_pos < 0.9);

        // Interrupt Opening -> Closing
        assert_eq!(ctrl.toggle(), ToggleTransition::ReversedMidFlight);
        assert_eq!(ctrl.state(), OverlayState::Closing);
        assert_eq!(ctrl.progress(), mid_open_pos);

        // Interrupt Closing -> Opening again
        let _ = ctrl.tick(1.0 / 60.0);
        assert_eq!(ctrl.toggle(), ToggleTransition::ReversedMidFlight);
        assert_eq!(ctrl.state(), OverlayState::Opening);

        // Let it settle to Open
        let mut settled_open = false;
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                settled_open = true;
                break;
            }
        }
        assert!(settled_open);
        assert_eq!(ctrl.state(), OverlayState::Open);
        assert!(!ctrl.state().is_animating());
        assert_eq!(ctrl.progress(), 1.0);

        // Open -> Closing -> Hidden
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
        assert!(!ctrl.state().is_animating());
        assert_eq!(ctrl.progress(), 0.0);
    }

    #[test]
    fn alt_tab_navigation_wraps_around_forward_and_backward() {
        let mut ctrl = OverlayController::new();

        // Opening forward with 4 windows selects index 1 (previous active window)
        ctrl.begin_alt_tab_from_hidden(4, false);
        assert_eq!(ctrl.state(), OverlayState::Opening);
        assert_eq!(ctrl.selected_index(), Some(1));

        // Forward wrap-around while Opening: 1 -> 2 -> 3 -> 0 -> 1
        assert_eq!(
            ctrl.step_non_hidden_alt_tab(false),
            AltTabStepOutcome::SteppedWhileAnimating
        );
        assert_eq!(ctrl.selected_index(), Some(2));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(3));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(0));
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(1));

        // Backward wrap-around: 1 -> 0 -> 3 -> 2
        let _ = ctrl.step_non_hidden_alt_tab(true);
        assert_eq!(ctrl.selected_index(), Some(0));
        let _ = ctrl.step_non_hidden_alt_tab(true);
        assert_eq!(ctrl.selected_index(), Some(3));
        let _ = ctrl.step_non_hidden_alt_tab(true);
        assert_eq!(ctrl.selected_index(), Some(2));

        // Settle into Open, then verify stepping signals an immediate 1x redraw
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                break;
            }
        }
        assert_eq!(ctrl.state(), OverlayState::Open);
        assert_eq!(
            ctrl.step_non_hidden_alt_tab(false),
            AltTabStepOutcome::SteppedWhileOpenNeedsRedraw
        );
        assert_eq!(ctrl.selected_index(), Some(3));

        // Also verify reverse initial open from Hidden selects `len - 1`
        let mut rev_ctrl = OverlayController::new();
        rev_ctrl.begin_alt_tab_from_hidden(5, true);
        assert_eq!(rev_ctrl.selected_index(), Some(4));
    }

    #[test]
    fn alt_tab_commit_yields_selected_card_and_closes_smoothly() {
        let mut ctrl = OverlayController::new();
        ctrl.begin_alt_tab_from_hidden(3, false);
        assert_eq!(ctrl.selected_index(), Some(1));

        // Step once to index 2 and settle to Open
        let _ = ctrl.step_non_hidden_alt_tab(false);
        assert_eq!(ctrl.selected_index(), Some(2));
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledOpen {
                break;
            }
        }
        assert_eq!(ctrl.state(), OverlayState::Open);

        // Commit on Alt release -> returns index 2 and starts Closing
        assert_eq!(
            ctrl.commit(),
            CommitOutcome::ActivateAndClose {
                selected_index: Some(2),
                start_loop_clock: true,
            }
        );
        assert_eq!(ctrl.state(), OverlayState::Closing);

        // Duplicate commit while already Closing is safely ignored
        assert_eq!(ctrl.commit(), CommitOutcome::Ignored);

        // Re-pressing Alt+Tab while Closing reopens smoothly with fresh initial index
        let _ = ctrl.tick(1.0 / 60.0);
        assert_eq!(
            ctrl.step_non_hidden_alt_tab(true),
            AltTabStepOutcome::ReopenedFromClosing
        );
        assert_eq!(ctrl.state(), OverlayState::Opening);
        assert_eq!(ctrl.selected_index(), Some(2)); // len - 1 = 2
    }

    #[test]
    fn alt_tab_cancel_closes_without_activation_and_preserves_midflight_continuity() {
        let mut ctrl = OverlayController::new();
        ctrl.begin_alt_tab_from_hidden(4, false);

        // Advance partway into Opening
        for _ in 0..4 {
            let _ = ctrl.tick(1.0 / 60.0);
        }
        let pos_before_cancel = ctrl.progress();
        assert!(pos_before_cancel > 0.1 && pos_before_cancel < 0.9);

        // Escape cancels mid-flight without resetting position
        assert_eq!(
            ctrl.cancel(),
            CancelOutcome::StartClosing {
                start_loop_clock: false,
            }
        );
        assert_eq!(ctrl.state(), OverlayState::Closing);
        assert_eq!(ctrl.progress(), pos_before_cancel);

        // Settles back to Hidden and clears selection state
        let mut settled_hidden = false;
        for _ in 0..180 {
            if ctrl.tick(1.0 / 60.0) == TickOutcome::SettledHidden {
                settled_hidden = true;
                break;
            }
        }
        assert!(settled_hidden);
        assert_eq!(ctrl.state(), OverlayState::Hidden);
        assert_eq!(ctrl.selected_index(), None);
    }
}
