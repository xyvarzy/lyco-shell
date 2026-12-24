pub mod config;
pub mod focus;
pub mod fullscreen;
pub mod lyrics;
pub mod providers;
pub mod renderer;
pub mod state;
pub mod tasks;
pub mod window;

use std::rc::Rc;
use std::sync::mpsc;

use crate::config::SpotlightConfig;
use crate::win32::gpu_context::SharedGpuContext;

pub use config::NotchConfig;
pub use focus::FocusManager;
pub use fullscreen::{FullscreenMonitor, is_monitor_fullscreen};
pub use lyrics::{
    LyricsLine, LyricsRequest, LyricsStatus, LyricsUpdate, WM_APP_NOTCH_LYRICS_EVENT,
};
pub use providers::{DecodedBitmap, MediaCommand, MediaSnapshot, NotchEvent, WM_APP_NOTCH_EVENT};
pub use state::{
    ExpandedMediaLayout, LyricsSplitLayout, MediaButton, NotchMode, NotchState, PillRect, Spring1D,
};
pub use window::NotchWindow;

use lyrics::LyricsWorkerHandle;
use providers::smtc::SmtcWorkerHandle;

const EVENT_CHANNEL_CAPACITY: usize = 64;

/// Initialization context passed into [`NotchController::new`].
pub struct NotchInitContext {
    pub gpu: Option<Rc<SharedGpuContext>>,
    pub config: NotchConfig,
    pub spotlight: SpotlightConfig,
}

/// Top-level lifecycle controller for the `lyco-notch` module.
pub struct NotchController {
    gpu: Option<Rc<SharedGpuContext>>,
    config: NotchConfig,
    spotlight_config: SpotlightConfig,
    state: NotchState,
    smtc_worker: Option<SmtcWorkerHandle>,
    lyrics_worker: Option<LyricsWorkerHandle>,
    window: Option<NotchWindow>,
    active: bool,
}

impl NotchController {
    pub fn new(ctx: NotchInitContext) -> Result<Self, String> {
        let state = NotchState::new(&ctx.config);

        if !ctx.config.enabled || ctx.gpu.is_none() {
            return Ok(Self {
                gpu: ctx.gpu,
                config: ctx.config,
                spotlight_config: ctx.spotlight,
                state,
                smtc_worker: None,
                lyrics_worker: None,
                window: None,
                active: false,
            });
        }

        let Some(gpu) = ctx.gpu else {
            return Ok(Self {
                gpu: None,
                config: ctx.config,
                spotlight_config: ctx.spotlight,
                state,
                smtc_worker: None,
                lyrics_worker: None,
                window: None,
                active: false,
            });
        };

        let mut win = NotchWindow::new(
            Rc::clone(&gpu),
            ctx.config.clone(),
            ctx.spotlight.clone(),
        )?;
        let smtc_worker = attach_smtc_provider(&mut win);
        let lyrics_worker = attach_lyrics_provider(&mut win);

        Ok(Self {
            gpu: Some(gpu),
            config: ctx.config,
            spotlight_config: ctx.spotlight,
            state,
            smtc_worker,
            lyrics_worker,
            window: Some(win),
            active: true,
        })
    }

    /// Suppresses the notch smoothly to `(0, 0, 0)` while `lyco-shell`'s Overview (`Win+Tab`)
    /// is open, and restores it smoothly according to current window occlusion when closed.
    pub fn set_overview_active(&mut self, active: bool) {
        if !self.config.enabled {
            return;
        }
        self.state
            .set_overview_active(active, &self.config, fullscreen::WindowOcclusion::None);

        if let Some(ref mut win) = self.window {
            win.set_overview_active(active);
        }
    }

    /// Toggles active `Spotlight` mode (Phase 2 dry-run entrypoint), managing Win32 focus
    /// acquisition and restoration via [`FocusManager`].
    pub fn set_spotlight_mode(&mut self, active: bool) {
        if !self.config.enabled {
            return;
        }
        let target_mode = if active {
            NotchMode::Spotlight
        } else {
            NotchMode::Compact
        };
        self.state.set_mode(target_mode, &self.config);

        if let Some(ref mut win) = self.window {
            win.set_spotlight_mode(active);
        }
    }

    pub fn apply_config(&mut self, cfg: NotchConfig) {
        let was_enabled = self.config.enabled;
        self.config = cfg;

        if !self.config.enabled {
            self.active = false;
            self.state.set_mode(NotchMode::Hidden, &self.config);
            if let Some(mut worker) = self.smtc_worker.take() {
                worker.shutdown();
            }
            if let Some(mut worker) = self.lyrics_worker.take() {
                worker.shutdown();
            }
            if let Some(mut win) = self.window.take() {
                win.destroy();
            }
            return;
        }

        if !was_enabled && self.state.mode == NotchMode::Hidden {
            self.state.set_mode(NotchMode::Compact, &self.config);
        } else {
            let current_mode = self.state.mode;
            self.state.set_mode(current_mode, &self.config);
        }

        let mut recreate = self.window.is_none();
        if let Some(ref mut win) = self.window {
            if win.is_faulted() || win.apply_config(self.config.clone()) {
                recreate = true;
            }
        }

        if recreate {
            if let Some(mut old_worker) = self.smtc_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_worker) = self.lyrics_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_win) = self.window.take() {
                old_win.destroy();
            }
            if let Some(ref gpu) = self.gpu {
                match NotchWindow::new(
                    Rc::clone(gpu),
                    self.config.clone(),
                    self.spotlight_config.clone(),
                ) {
                    Ok(mut win) => {
                        self.smtc_worker = attach_smtc_provider(&mut win);
                        self.lyrics_worker = attach_lyrics_provider(&mut win);
                        self.window = Some(win);
                        self.state.faulted = false;
                        self.active = true;
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "Failed to recreate NotchWindow on apply_config");
                        self.state.faulted = true;
                        self.active = false;
                    }
                }
            } else {
                self.active = false;
            }
        } else {
            self.active = self.window.is_some();
        }
    }

    pub fn shutdown(&mut self) {
        self.active = false;
        self.state.set_mode(NotchMode::Hidden, &self.config);
        if let Some(mut worker) = self.smtc_worker.take() {
            worker.shutdown();
        }
        if let Some(mut worker) = self.lyrics_worker.take() {
            worker.shutdown();
        }
        if let Some(mut win) = self.window.take() {
            win.destroy();
        }
        self.gpu = None;
    }

    pub fn config(&self) -> &NotchConfig {
        &self.config
    }

    pub fn state(&self) -> &NotchState {
        &self.state
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

fn attach_smtc_provider(win: &mut NotchWindow) -> Option<SmtcWorkerHandle> {
    let (event_tx, event_rx) = mpsc::sync_channel::<NotchEvent>(EVENT_CHANNEL_CAPACITY);
    match SmtcWorkerHandle::spawn(win.hwnd(), event_tx) {
        Ok((handle, cmd_tx)) => {
            win.attach_media_channels(event_rx, cmd_tx);
            Some(handle)
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to spawn SMTC worker; media controls unavailable");
            None
        }
    }
}

fn attach_lyrics_provider(win: &mut NotchWindow) -> Option<LyricsWorkerHandle> {
    match LyricsWorkerHandle::spawn(win.hwnd()) {
        Ok((handle, requester, lyrics_rx)) => {
            win.attach_lyrics_channels(lyrics_rx, requester);
            Some(handle)
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to spawn lyrics worker; synced lyrics unavailable");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NotchConfig, NotchController, NotchInitContext, NotchMode};

    #[test]
    fn disabled_or_headless_controller_creates_no_window() -> Result<(), String> {
        let mut disabled_cfg = NotchConfig::default();
        disabled_cfg.enabled = false;

        let ctrl_disabled = NotchController::new(NotchInitContext {
            gpu: None,
            config: disabled_cfg,
            spotlight: crate::config::SpotlightConfig::default(),
        })?;
        assert!(!ctrl_disabled.is_active());
        assert!(ctrl_disabled.window.is_none());
        assert!(ctrl_disabled.smtc_worker.is_none());

        let mut ctrl_no_gpu = NotchController::new(NotchInitContext {
            gpu: None,
            config: NotchConfig::default(),
            spotlight: crate::config::SpotlightConfig::default(),
        })?;
        assert!(!ctrl_no_gpu.is_active());
        assert!(ctrl_no_gpu.window.is_none());
        assert!(ctrl_no_gpu.smtc_worker.is_none());

        ctrl_no_gpu.set_spotlight_mode(true);
        assert_eq!(ctrl_no_gpu.state().mode, NotchMode::Spotlight);
        ctrl_no_gpu.set_spotlight_mode(false);
        assert_eq!(ctrl_no_gpu.state().mode, NotchMode::Compact);

        ctrl_no_gpu.set_overview_active(true);
        assert!(ctrl_no_gpu.state().overview_active);
        assert_eq!(ctrl_no_gpu.state().mode, NotchMode::Hidden);
        ctrl_no_gpu.set_overview_active(false);
        assert!(!ctrl_no_gpu.state().overview_active);
        assert_eq!(ctrl_no_gpu.state().mode, NotchMode::Compact);

        ctrl_no_gpu.shutdown();
        assert!(!ctrl_no_gpu.is_active());
        Ok(())
    }
}
