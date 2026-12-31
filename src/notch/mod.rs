pub mod activity;
pub mod chat;
pub mod config;
pub mod focus;
pub mod fullscreen;
pub mod ics;
pub mod lyrics;
pub mod notif;
pub mod providers;
pub mod quick_control;
pub mod renderer;
pub mod state;
pub mod sysmon;
pub mod tasks;
pub mod translate;
pub mod window;

use std::rc::Rc;
use std::sync::mpsc;

use crate::config::SpotlightConfig;
use crate::win32::gpu_context::SharedGpuContext;

pub use activity::{
    ActivityRange, ActivitySnapshot, AppUsageSummary, WM_APP_NOTCH_ACTIVITY_EVENT,
};
pub use chat::{
    ChatHit, ChatMessage, ChatOutcome, ChatRequest, ChatRequester, ChatRole, ChatState,
    ChatStatus, ChatTurnPayload, ChatUpdate, WM_APP_NOTCH_CHAT_EVENT,
};
pub use config::NotchConfig;
pub use focus::FocusManager;
pub use fullscreen::{FullscreenMonitor, is_monitor_fullscreen};
pub use ics::{IcsRequester, IcsUpdate, WM_APP_NOTCH_ICS_EVENT};
pub use lyrics::{
    LyricsLine, LyricsRequest, LyricsStatus, LyricsUpdate, WM_APP_NOTCH_LYRICS_EVENT,
};
pub use notif::{WM_APP_NOTCH_NOTIF_EVENT, WhatsAppNotification};
pub use providers::{DecodedBitmap, MediaCommand, MediaSnapshot, NotchEvent, WM_APP_NOTCH_EVENT};
pub use quick_control::{
    QuickControlReceiver, QuickControlRequester, QuickControlSnapshot, WM_APP_NOTCH_QC_EVENT,
};
pub use state::{
    AskGeminiLayout, ExpandedMediaLayout, LyricsSplitLayout, MediaButton, NotchMode, NotchState,
    PillRect, Spring1D, TranslatePaneLayout,
};
pub use sysmon::{SysMonRequester, SysMonSnapshot, WM_APP_NOTCH_SYSMON_EVENT};
pub use translate::{
    TranslateHit, TranslateOutcome, TranslateRequest, TranslateRequester, TranslateState,
    TranslateStatus, TranslateUpdate, WM_APP_NOTCH_TRANSLATE_EVENT,
};
pub use window::NotchWindow;

use activity::ActivityWorkerHandle;
use chat::ChatWorkerHandle;
use ics::IcsWorkerHandle;
use lyrics::LyricsWorkerHandle;
use notif::NotifWorkerHandle;
use providers::smtc::SmtcWorkerHandle;
use quick_control::QuickControlWorkerHandle;
use sysmon::SysMonWorkerHandle;
use translate::TranslateWorkerHandle;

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
    translate_worker: Option<TranslateWorkerHandle>,
    chat_worker: Option<ChatWorkerHandle>,
    ics_worker: Option<IcsWorkerHandle>,
    notif_worker: Option<NotifWorkerHandle>,
    activity_worker: Option<ActivityWorkerHandle>,
    sysmon_worker: Option<SysMonWorkerHandle>,
    qc_worker: Option<QuickControlWorkerHandle>,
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
                translate_worker: None,
                chat_worker: None,
                ics_worker: None,
                notif_worker: None,
                activity_worker: None,
                sysmon_worker: None,
                qc_worker: None,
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
                translate_worker: None,
                chat_worker: None,
                ics_worker: None,
                notif_worker: None,
                activity_worker: None,
                sysmon_worker: None,
                qc_worker: None,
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
        let translate_worker = attach_translate_provider(&mut win);
        let chat_worker = attach_chat_provider(&mut win);
        let ics_worker = attach_ics_provider(&mut win, &ctx.config);
        let notif_worker = attach_notif_provider(&mut win);
        let activity_worker = attach_activity_provider(&mut win);
        let sysmon_worker = attach_sysmon_provider(&mut win);
        let qc_worker = attach_quick_control_provider(&mut win);

        Ok(Self {
            gpu: Some(gpu),
            config: ctx.config,
            spotlight_config: ctx.spotlight,
            state,
            smtc_worker,
            lyrics_worker,
            translate_worker,
            chat_worker,
            ics_worker,
            notif_worker,
            activity_worker,
            sysmon_worker,
            qc_worker,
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
            if let Some(mut worker) = self.translate_worker.take() {
                worker.shutdown();
            }
            if let Some(mut worker) = self.chat_worker.take() {
                worker.shutdown();
            }
            if let Some(mut worker) = self.ics_worker.take() {
                worker.shutdown();
            }
            if let Some(mut worker) = self.notif_worker.take() {
                worker.shutdown();
            }
            if let Some(mut worker) = self.activity_worker.take() {
                worker.shutdown();
            }
            if let Some(mut worker) = self.sysmon_worker.take() {
                worker.shutdown();
            }
            if let Some(mut worker) = self.qc_worker.take() {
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
            if let Some(mut old_worker) = self.translate_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_worker) = self.chat_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_worker) = self.ics_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_worker) = self.notif_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_worker) = self.activity_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_worker) = self.sysmon_worker.take() {
                old_worker.shutdown();
            }
            if let Some(mut old_worker) = self.qc_worker.take() {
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
                        self.translate_worker = attach_translate_provider(&mut win);
                        self.chat_worker = attach_chat_provider(&mut win);
                        self.ics_worker = attach_ics_provider(&mut win, &self.config);
                        self.notif_worker = attach_notif_provider(&mut win);
                        self.activity_worker = attach_activity_provider(&mut win);
                        self.sysmon_worker = attach_sysmon_provider(&mut win);
                        self.qc_worker = attach_quick_control_provider(&mut win);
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
        if let Some(mut worker) = self.translate_worker.take() {
            worker.shutdown();
        }
        if let Some(mut worker) = self.chat_worker.take() {
            worker.shutdown();
        }
        if let Some(mut worker) = self.ics_worker.take() {
            worker.shutdown();
        }
        if let Some(mut worker) = self.notif_worker.take() {
            worker.shutdown();
        }
        if let Some(mut worker) = self.activity_worker.take() {
            worker.shutdown();
        }
        if let Some(mut worker) = self.sysmon_worker.take() {
            worker.shutdown();
        }
        if let Some(mut worker) = self.qc_worker.take() {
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

fn attach_translate_provider(win: &mut NotchWindow) -> Option<TranslateWorkerHandle> {
    match TranslateWorkerHandle::spawn(win.hwnd()) {
        Ok((handle, requester, translate_rx)) => {
            win.attach_translate_channels(translate_rx, requester);
            Some(handle)
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to spawn translate worker; Gemini translation unavailable");
            None
        }
    }
}

fn attach_chat_provider(win: &mut NotchWindow) -> Option<ChatWorkerHandle> {
    let (handle, requester, chat_rx) = ChatWorkerHandle::spawn(win.hwnd());
    win.attach_chat_channels(chat_rx, requester);
    Some(handle)
}

fn attach_activity_provider(win: &mut NotchWindow) -> Option<ActivityWorkerHandle> {
    let (handle, activity_rx) = ActivityWorkerHandle::spawn(win.hwnd());
    win.attach_activity_channel(activity_rx);
    Some(handle)
}

fn attach_sysmon_provider(win: &mut NotchWindow) -> Option<SysMonWorkerHandle> {
    let (handle, requester, sysmon_rx) = SysMonWorkerHandle::spawn(win.hwnd());
    win.attach_sysmon_channels(sysmon_rx, requester);
    Some(handle)
}

fn attach_quick_control_provider(win: &mut NotchWindow) -> Option<QuickControlWorkerHandle> {
    let (handle, requester, qc_rx) = QuickControlWorkerHandle::spawn(win.hwnd());
    win.attach_quick_control_channels(qc_rx, requester);
    Some(handle)
}

fn attach_notif_provider(win: &mut NotchWindow) -> Option<NotifWorkerHandle> {
    let (handle, notif_rx) = NotifWorkerHandle::spawn(win.hwnd());
    win.attach_notif_channel(notif_rx);
    Some(handle)
}

fn attach_ics_provider(win: &mut NotchWindow, cfg: &NotchConfig) -> Option<IcsWorkerHandle> {
    let url = cfg.effective_google_calendar_ics_url();
    let poll_mins = cfg.effective_ics_poll_mins();
    match IcsWorkerHandle::spawn(win.hwnd(), url, poll_mins) {
        Ok((handle, requester, ics_rx)) => {
            win.attach_ics_channels(ics_rx, requester);
            Some(handle)
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to spawn ICS worker; Google Calendar sync unavailable");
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
