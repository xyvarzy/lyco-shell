use std::thread;
use std::time::{Duration, Instant};

use crate::anim::{Spring, SpringConfig};
use crate::win32::enum_windows::{default_selected_index, enumerate_switcher_windows};
use crate::win32::hotkey::{HotkeyAction, HotkeyGuard};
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

/// Outcome of advancing one animation frame on [`OverlayController`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum TickOutcome {
    Animating(f32),
    SettledOpen,
    SettledHidden,
    Idle,
}

/// Pure state machine coupling [`OverlayState`] with the interruptible [`Spring`].
pub struct OverlayController {
    state: OverlayState,
    spring: Spring,
}

impl OverlayController {
    pub fn new() -> Self {
        Self {
            state: OverlayState::Hidden,
            spring: Spring::new(SpringConfig::overlay_slide(), 0.0),
        }
    }

    pub const fn state(&self) -> OverlayState {
        self.state
    }

    pub const fn progress(&self) -> f32 {
        self.spring.position()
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

/// Top-level Milestone 1.2 shell runtime owning switcher cards/thumbnails, hotkeys, GPU pipeline,
/// and static overlay HWND.
///
/// Field declaration order guarantees safe RAII teardown:
/// DWM thumbnails unregister -> hotkeys unregister -> GPU/DirectComposition detaches ->
/// HWND destroys -> COM uninitializes.
pub struct ShellApp {
    controller: OverlayController,
    cards: Vec<SwitcherCard>,
    selected_index: Option<usize>,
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

        Ok(Self {
            controller: OverlayController::new(),
            cards: Vec::new(),
            selected_index: None,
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
            "lyco-shell ready (idle). Press Ctrl+Shift+Alt+Space to toggle overlay, Ctrl+Shift+Alt+Q to quit."
        );

        let mut running = true;
        let mut last_frame_time: Option<Instant> = None;

        while running {
            if !self.controller.state().is_animating() {
                // Render loop stopped: sleep in OS kernel until a message/hotkey arrives.
                last_frame_time = None;
                match win32::wait_and_dispatch_one() {
                    PumpEvent::Quit => {
                        tracing::info!("Received WM_QUIT while idle; shutting down");
                        running = false;
                    }
                    PumpEvent::Hotkey(HotkeyAction::EmergencyQuit) => {
                        tracing::info!("Emergency quit hotkey (Ctrl+Shift+Alt+Q) triggered");
                        running = false;
                    }
                    PumpEvent::Hotkey(HotkeyAction::ToggleOverlay) => {
                        self.on_toggle_hotkey(&mut last_frame_time)?;
                    }
                    PumpEvent::Dispatched => {}
                }
                continue;
            }

            // Animating mode: drain all queued Win32 messages without blocking so hotkeys
            // remain instantaneously responsive mid-flight.
            while let Some(event) = win32::poll_and_dispatch_one() {
                match event {
                    PumpEvent::Quit => {
                        tracing::info!("Received WM_QUIT during animation; shutting down");
                        running = false;
                        break;
                    }
                    PumpEvent::Hotkey(HotkeyAction::EmergencyQuit) => {
                        tracing::info!(
                            "Emergency quit hotkey (Ctrl+Shift+Alt+Q) triggered mid-animation"
                        );
                        running = false;
                        break;
                    }
                    PumpEvent::Hotkey(HotkeyAction::ToggleOverlay) => {
                        self.on_toggle_hotkey(&mut last_frame_time)?;
                    }
                    PumpEvent::Dispatched => {}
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
                    let outcome =
                        self.renderer
                            .render_frame(progress, &self.cards, self.selected_index, 1)?;
                    if outcome == PresentOutcome::Occluded {
                        // Avoid a non-blocking spin only if the display is locked/occluded.
                        thread::sleep(Duration::from_millis(16));
                    }
                }
                TickOutcome::SettledOpen => {
                    self.renderer
                        .render_frame(1.0, &self.cards, self.selected_index, 1)?;
                    last_frame_time = None;
                    tracing::debug!(
                        cards = self.cards.len(),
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

        // Ensure thumbnails unregister cleanly before exit.
        self.clear_cards_and_thumbnails();
        Ok(())
    }

    fn on_toggle_hotkey(&mut self, last_frame_time: &mut Option<Instant>) -> Result<(), String> {
        let prev_state = self.controller.state();
        let transition = self.controller.toggle();
        let next_state = self.controller.state();

        tracing::debug!(
            ?prev_state,
            ?next_state,
            progress = self.controller.progress(),
            "Toggled overlay state"
        );

        match transition {
            ToggleTransition::ShowAndAnimate => {
                // While still hidden, align static overlay HWND once if active monitor changed.
                if let Ok(active_placement) = OverlayPlacement::for_active_monitor() {
                    if self.window.sync_placement_while_hidden(active_placement)? {
                        let pl = self.window.placement();
                        self.renderer.resize(pl.width_px, pl.height_px, pl.dpi)?;
                    }
                }

                // Enumerate eligible desktop windows once and register DWM thumbnails for visible cards.
                self.populate_cards_and_thumbnails();

                // Present clean initial off-screen frame, commit DComp, then show without activating.
                self.renderer.render_frame(
                    self.controller.progress(),
                    &self.cards,
                    self.selected_index,
                    0,
                )?;
                self.renderer.commit_composition()?;
                self.window.show_no_activate();
                *last_frame_time = Some(Instant::now());
            }
            ToggleTransition::StartClosing => {
                *last_frame_time = Some(Instant::now());
            }
            ToggleTransition::ReversedMidFlight => {
                // Keep existing `last_frame_time`, spring velocity, and live thumbnails untouched.
            }
        }

        Ok(())
    }

    fn populate_cards_and_thumbnails(&mut self) {
        self.clear_cards_and_thumbnails();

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
        self.selected_index = default_selected_index(self.cards.len());

        let registered_thumbs = self.cards.iter().filter(|c| c.thumbnail.is_some()).count();
        tracing::info!(
            visible_cards = self.cards.len(),
            registered_thumbs,
            selected_index = ?self.selected_index,
            "Populated switcher cards and registered DWM live previews"
        );
    }

    fn clear_cards_and_thumbnails(&mut self) {
        if !self.cards.is_empty() {
            let count = self.cards.len();
            self.cards.clear();
            tracing::debug!(count, "Dropped switcher cards and unregistered DWM thumbnails");
        }
        self.selected_index = None;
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
}
