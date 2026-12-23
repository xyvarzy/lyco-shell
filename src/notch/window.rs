use std::cell::RefCell;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Instant;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateRectRgn, CreateRoundRectRgn, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, HDC,
    HGDIOBJ, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow, ScreenToClient, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_VOLUME_DOWN, VK_VOLUME_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND,
    GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HTCLIENT, HTTRANSPARENT,
    HWND_TOPMOST, IDC_ARROW, IsWindow, IsWindowVisible, KillTimer, LoadCursorW, MA_ACTIVATE,
    MA_NOACTIVATE, MONITORINFOF_PRIMARY, MSGFLT_ALLOW, OBJID_WINDOW, PBT_APMPOWERSTATUSCHANGE,
    PostMessageW, RegisterClassExW, RegisterWindowMessageW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WA_INACTIVE, WHEEL_DELTA, WINEVENT_OUTOFCONTEXT, WM_ACTIVATE, WM_APP, WM_DESTROY,
    WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_NCHITTEST, WM_POWERBROADCAST, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::notch::config::NotchConfig;
use crate::notch::focus::FocusManager;
use crate::notch::fullscreen::{
    FULLSCREEN_DEBOUNCE_TIMER_ID, FullscreenMonitor, WindowOcclusion, detect_window_occlusion,
    is_window_dragging,
};
use crate::notch::lyrics::{
    LyricsRequest, LyricsRequester, LyricsStatus, LyricsUpdate, WM_APP_NOTCH_LYRICS_EVENT,
    lyrics_track_key,
};
use crate::notch::providers::{
    MediaCommand, NotchEvent, WM_APP_NOTCH_EVENT, read_battery_snapshot,
};
use crate::notch::renderer::NotchRenderer;
use crate::notch::state::{
    HiddenBehavior, MediaButton, NotchMode, NotchState, PEEK_HEIGHT_DIP, PEEK_HIT_HEIGHT_DIP,
    PEEK_OPACITY, PEEK_WIDTH_DIP, PillRect, canvas_logical_size, format_local_clock_hhmm,
    resolve_occlusion_hidden_behavior,
};
use crate::win32::gpu_context::SharedGpuContext;

const NOTCH_WINDOW_CLASS: PCWSTR = w!("LycoNotchWindow");
const NOTCH_WINDOW_TITLE: PCWSTR = w!("LycoNotch");
const RELOAD_CONFIG_MSG_NAME: PCWSTR = w!("LycoShell_ReloadConfig");
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_APP_NOTCH_OVERVIEW_SYNC: u32 = WM_APP + 102;
const ANIM_TIMER_ID: usize = 1;
const PEEK_REVEAL_TIMER_ID: usize = 3;
const CLOCK_TIMER_ID: usize = 4;
const LYRICS_SYNC_TIMER_ID: usize = 5;
const SHRINK_GRACE_TIMER_ID: usize = 6;
const BATTERY_TIMER_ID: usize = 7;
const AUTO_COLLAPSE_TIMER_ID: usize = 8;
/// ~144 Hz animation tick interval while springs are actively moving.
const ANIM_SPRING_INTERVAL_MS: u32 = 7;
/// ~30 fps lightweight tick interval for compact equalizer spectrum when springs are settled.
const ANIM_SPECTRUM_INTERVAL_MS: u32 = 33;
/// Hover delay (ms) over the peek handle / invisible top zone before revealing the notch.
const PEEK_REVEAL_DELAY_MS: u32 = 250;
/// 1-second lightweight check for minute rollover (`HH:MM`); renders only when the minute changes.
const CLOCK_TIMER_INTERVAL_MS: u32 = 1000;
/// ~150 ms lightweight lyric line synchronization interval while playing in `LyricsSplit`/`LyricsSingle`.
const LYRICS_SYNC_INTERVAL_MS: u32 = 150;
/// Post-shrink grace check (ms) after collapsing `LyricsSplit -> MediaExpanded`.
const SHRINK_GRACE_CHECK_MS: u32 = 310;
/// Low-frequency 30-second fallback timer for battery percentage updates (`WM_POWERBROADCAST`
/// handles instant AC/charging/saver transitions).
const BATTERY_POLL_INTERVAL_MS: u32 = 30_000;
/// Region padding around `current_pill_rect` (DIPs) so concave top ears (up to 16 DIP) and
/// bottom border are unclipped while keeping outside areas click-through.
const RGN_PAD_X_DIP: f32 = 16.0;
const RGN_PAD_BOTTOM_DIP: f32 = 2.0;

static CLASS_REGISTRATION: OnceLock<Result<(), String>> = OnceLock::new();
static RELOAD_CONFIG_MSG: OnceLock<u32> = OnceLock::new();
static OVERVIEW_HOOK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static OVERVIEW_ACTIVE_OVERLAY_HWND: AtomicIsize = AtomicIsize::new(0);

/// Returns the system-wide registered Win32 message ID for `"LycoShell_ReloadConfig"`.
fn reload_config_window_message() -> u32 {
    *RELOAD_CONFIG_MSG.get_or_init(|| unsafe { RegisterWindowMessageW(RELOAD_CONFIG_MSG_NAME) })
}

/// Loads the latest `[notch]` section from the active `config.toml` (`<exe_dir>` or `%APPDATA%`).
fn reload_notch_config_from_disk() -> Option<NotchConfig> {
    let exe_candidate = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("config.toml")));
    let appdata_candidate = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| std::path::PathBuf::from(v).join("lyco-shell").join("config.toml"));

    for candidate in [exe_candidate, appdata_candidate].into_iter().flatten() {
        if candidate.is_file() {
            if let Ok(app_cfg) = crate::config::AppConfig::try_load_from_path(&candidate) {
                return Some(app_cfg.notch);
            }
        }
    }
    None
}

/// Own-process WinEvent observer that detects when `lyco-shell`'s fullscreen Overview (`Win+Tab`)
/// overlay window is shown or hidden, triggering smooth notch close/open transitions.
struct OverviewOverlayHook {
    target_hwnd_raw: isize,
    hooks: [Option<HWINEVENTHOOK>; 4],
}

impl OverviewOverlayHook {
    fn new(notch_hwnd: HWND) -> Self {
        let raw = notch_hwnd.0 as isize;
        OVERVIEW_HOOK_TARGET_HWND.store(raw, Ordering::Relaxed);
        OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);

        let pid = unsafe { GetCurrentProcessId() };
        let events = [
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_HIDE,
            EVENT_OBJECT_DESTROY,
            EVENT_SYSTEM_FOREGROUND,
        ];

        let mut hooks = [None; 4];
        for (idx, ev) in events.into_iter().enumerate() {
            let h = unsafe {
                SetWinEventHook(
                    ev,
                    ev,
                    None,
                    Some(overview_win_event_proc),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if !h.is_invalid() {
                hooks[idx] = Some(h);
            }
        }

        Self {
            target_hwnd_raw: raw,
            hooks,
        }
    }

    fn unhook(&mut self) {
        let _ = OVERVIEW_HOOK_TARGET_HWND.compare_exchange(
            self.target_hwnd_raw,
            0,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);

        for slot in &mut self.hooks {
            if let Some(h) = slot.take() {
                let _ = unsafe { UnhookWinEvent(h) };
            }
        }
    }
}

impl Drop for OverviewOverlayHook {
    fn drop(&mut self) {
        self.unhook();
    }
}

unsafe extern "system" fn overview_win_event_proc(
    _h_win_event_hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let target_raw = OVERVIEW_HOOK_TARGET_HWND.load(Ordering::Relaxed);
        if target_raw == 0 || hwnd.is_invalid() {
            return;
        }
        let notch_hwnd = HWND(target_raw as *mut c_void);
        if hwnd == notch_hwnd {
            return;
        }

        if event != EVENT_SYSTEM_FOREGROUND && (id_object != OBJID_WINDOW.0 || id_child != 0) {
            return;
        }

        match event {
            EVENT_OBJECT_SHOW | EVENT_SYSTEM_FOREGROUND => {
                if is_own_fullscreen_overlay(hwnd) {
                    let _ = unsafe {
                        PostMessageW(
                            Some(notch_hwnd),
                            WM_APP_NOTCH_OVERVIEW_SYNC,
                            WPARAM(1),
                            LPARAM(hwnd.0 as isize),
                        )
                    };
                }
            }
            EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => {
                let active_raw = OVERVIEW_ACTIVE_OVERLAY_HWND.load(Ordering::Relaxed);
                if active_raw != 0 && hwnd.0 as isize == active_raw {
                    let _ = unsafe {
                        PostMessageW(
                            Some(notch_hwnd),
                            WM_APP_NOTCH_OVERVIEW_SYNC,
                            WPARAM(0),
                            LPARAM(hwnd.0 as isize),
                        )
                    };
                }
            }
            _ => {}
        }
    }));
}

fn is_own_fullscreen_overlay(hwnd: HWND) -> bool {
    if hwnd.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        return false;
    }

    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err() {
        return false;
    }

    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let Some(mon_rect) = query_monitor_rect(hmon) else {
        return false;
    };

    let mon_w = mon_rect.right - mon_rect.left;
    let mon_h = mon_rect.bottom - mon_rect.top;
    mon_w > 0
        && mon_h > 0
        && win_rect.left <= mon_rect.left
        && win_rect.top <= mon_rect.top
        && win_rect.right >= mon_rect.right
        && win_rect.bottom >= mon_rect.bottom
}

fn overlay_covers_monitor(hwnd: HWND, target_monitor: HMONITOR) -> bool {
    if hwnd.is_invalid()
        || target_monitor.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        return false;
    }

    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err() {
        return false;
    }
    let Some(mon_rect) = query_monitor_rect(target_monitor) else {
        return false;
    };
    win_rect.left <= mon_rect.left
        && win_rect.top <= mon_rect.top
        && win_rect.right >= mon_rect.right
        && win_rect.bottom >= mon_rect.bottom
}

struct MonitorGeometry {
    hmonitor: HMONITOR,
    rect: RECT,
    dpi_scale: f32,
}

struct NotchWindowInner {
    config: NotchConfig,
    state: NotchState,
    renderer: NotchRenderer,
    focus_manager: FocusManager,
    fullscreen_monitor: Option<FullscreenMonitor>,
    overview_hook: Option<OverviewOverlayHook>,
    auto_overview_hwnd: Option<HWND>,
    target_monitor: HMONITOR,
    current_occlusion: WindowOcclusion,
    peek_reveal_pending: bool,
    auto_collapse_pending: bool,
    event_rx: Option<Receiver<NotchEvent>>,
    cmd_tx: Option<SyncSender<MediaCommand>>,
    lyrics_rx: Option<Receiver<LyricsUpdate>>,
    lyrics_req: Option<LyricsRequester>,
    lyrics_timer_active: bool,
    dpi_scale: f32,
    width_px: u32,
    height_px: u32,
    last_rgn_rect: Option<(i32, i32, i32, i32)>,
    timer_interval_ms: Option<u32>,
    tracking_mouse: bool,
    last_tick: Instant,
}

/// Fixed-size, DirectComposition popup window for `lyco-notch`.
pub struct NotchWindow {
    hwnd: HWND,
    inner: Rc<RefCell<NotchWindowInner>>,
    destroyed: bool,
}

impl NotchWindow {
    pub fn new(gpu: Rc<SharedGpuContext>, config: NotchConfig) -> Result<Self, String> {
        ensure_window_class_registered()?;

        let mon = resolve_target_monitor(config.monitor_index);
        let (logical_w, logical_h) = canvas_logical_size(&config);
        let width_px = ((logical_w * mon.dpi_scale).ceil() as i32).max(64);
        let height_px = ((logical_h * mon.dpi_scale).ceil() as i32).max(32);

        let mon_width = (mon.rect.right - mon.rect.left).max(width_px);
        let pos_x = mon.rect.left + (mon_width - width_px) / 2;
        let pos_y = mon.rect.top;

        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
        let hinstance = HINSTANCE(hmodule.0);

        let ex_style =
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;

        // SAFETY: Creates a passive, non-activating fixed-size popup window for DirectComposition.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                NOTCH_WINDOW_CLASS,
                NOTCH_WINDOW_TITLE,
                WS_POPUP,
                pos_x,
                pos_y,
                width_px,
                height_px,
                None,
                None,
                Some(hinstance),
                None::<*const c_void>,
            )
        }
        .map_err(|err| format!("CreateWindowExW (LycoNotchWindow) failed: {err}"))?;

        let mut renderer = match NotchRenderer::new(gpu, hwnd, width_px as u32, height_px as u32) {
            Ok(r) => r,
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(err);
            }
        };

        let initial_occlusion = if config.enabled {
            detect_window_occlusion(
                mon.hmonitor,
                config.compact_width,
                config.compact_height,
                mon.dpi_scale,
                false,
            )
        } else {
            WindowOcclusion::None
        };
        let initial_hidden_behavior = resolve_occlusion_hidden_behavior(initial_occlusion, &config);

        let mut state = NotchState::new(&config);
        state.battery = read_battery_snapshot();
        state.is_maximized_topbar = initial_hidden_behavior == Some(HiddenBehavior::PeekBar);
        state.monitor_logical_width = ((mon.rect.right - mon.rect.left) as f32 / mon.dpi_scale).max(320.0);
        if let Some(behavior) = initial_hidden_behavior {
            state.set_hidden_with_behavior(behavior, &config);
            match behavior {
                HiddenBehavior::PeekBar => {
                    state.width.value = PEEK_WIDTH_DIP;
                    state.height.value = PEEK_HEIGHT_DIP;
                    state.corner_radius.value = PEEK_HEIGHT_DIP;
                    state.opacity.value = PEEK_OPACITY;
                }
                HiddenBehavior::InvisibleHoverable | HiddenBehavior::CompletelyHidden => {
                    state.width.value = 0.0;
                    state.height.value = 0.0;
                    state.corner_radius.value = 0.0;
                    state.opacity.value = 0.0;
                }
            }
        }

        if let Err(err) = renderer.render(&state, &config, mon.dpi_scale) {
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(err);
        }

        let fullscreen_monitor = Some(FullscreenMonitor::new(hwnd));
        let overview_hook = Some(OverviewOverlayHook::new(hwnd));

        let mut last_rgn_rect = None;
        sync_window_region(
            hwnd,
            &state,
            config.enabled,
            mon.dpi_scale,
            width_px as u32,
            height_px as u32,
            &mut last_rgn_rect,
        );

        let initially_completely_hidden =
            !config.enabled || initial_hidden_behavior == Some(HiddenBehavior::CompletelyHidden);

        let inner = Rc::new(RefCell::new(NotchWindowInner {
            config,
            state,
            renderer,
            focus_manager: FocusManager::new(hwnd),
            fullscreen_monitor,
            overview_hook,
            auto_overview_hwnd: None,
            target_monitor: mon.hmonitor,
            current_occlusion: initial_occlusion,
            peek_reveal_pending: false,
            auto_collapse_pending: false,
            event_rx: None,
            cmd_tx: None,
            lyrics_rx: None,
            lyrics_req: None,
            lyrics_timer_active: false,
            dpi_scale: mon.dpi_scale,
            width_px: width_px as u32,
            height_px: height_px as u32,
            last_rgn_rect,
            timer_interval_ms: None,
            tracking_mouse: false,
            last_tick: Instant::now(),
        }));

        // Store an owned Rc reference inside GWLP_USERDATA; released in WM_NCDESTROY.
        let user_data_ptr = Rc::into_raw(Rc::clone(&inner)) as isize;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, user_data_ptr) };

        // Allow medium-integrity `lyco-settings` to post `LycoShell_ReloadConfig` even when
        // `lyco-shell` runs elevated / with `uiAccess="true"`.
        let reload_msg = reload_config_window_message();
        if reload_msg != 0 {
            let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, reload_msg, MSGFLT_ALLOW, None) };
        }

        if inner
            .try_borrow()
            .map(|guard| guard.config.enabled)
            .unwrap_or(false)
        {
            let _ = unsafe { SetTimer(Some(hwnd), CLOCK_TIMER_ID, CLOCK_TIMER_INTERVAL_MS, None) };
            let _ =
                unsafe { SetTimer(Some(hwnd), BATTERY_TIMER_ID, BATTERY_POLL_INTERVAL_MS, None) };
            if !initially_completely_hidden {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            }
        }

        Ok(Self {
            hwnd,
            inner,
            destroyed: false,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Connects the non-blocking provider event receiver and media command sender to this window.
    pub fn attach_media_channels(
        &mut self,
        event_rx: Receiver<NotchEvent>,
        cmd_tx: SyncSender<MediaCommand>,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.event_rx = Some(event_rx);
            inner.cmd_tx = Some(cmd_tx);
        }
    }

    /// Connects the non-blocking lyrics worker update receiver and request sender to this window.
    pub fn attach_lyrics_channels(
        &mut self,
        lyrics_rx: Receiver<LyricsUpdate>,
        lyrics_req: LyricsRequester,
    ) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.lyrics_rx = Some(lyrics_rx);
            inner.lyrics_req = Some(lyrics_req);
        }
    }

    /// Smoothly hides the notch to center when `lyco-shell`'s Overview (`Win+Tab`) opens,
    /// lifting Z-order once so the retract animation plays cleanly over the overlay, and
    /// smoothly restores the notch according to current occlusion when Overview closes.
    pub fn set_overview_active(&mut self, active: bool) {
        if self.destroyed {
            return;
        }
        let mut action = OverviewTransitionAction::None;
        if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            if !active {
                inner.auto_overview_hwnd = None;
                OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);
            }
            action = apply_overview_active(self.hwnd, inner, active);
        }
        execute_overview_window_action(self.hwnd, action);
    }

    /// Enters or exits active `Spotlight` mode (Phase 2 dry-run hook), coordinating
    /// `FocusManager` foreground capture/restoration and spring expansion.
    ///
    /// Always wakes the notch even when currently retracted under `WindowOcclusion::Fullscreen`
    /// with `allow_hover_on_fullscreen == false`.
    pub fn set_spotlight_mode(&mut self, active: bool) {
        if self.destroyed {
            return;
        }

        if active {
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }
                stop_peek_reveal_timer(self.hwnd, inner);
                inner.state.set_mode(NotchMode::Spotlight, &inner.config);
                sync_inner_window_region(self.hwnd, inner);
                sync_anim_timer(self.hwnd, inner);
                inner.focus_manager.enter_active_mode();
            }
        } else if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            if inner.state.faulted {
                return;
            }
            let occlusion = detect_window_occlusion(
                inner.target_monitor,
                inner.config.compact_width,
                inner.config.compact_height,
                inner.dpi_scale,
                inner.current_occlusion == WindowOcclusion::Maximized,
            );
            inner.current_occlusion = occlusion;
            let hidden_behavior = resolve_occlusion_hidden_behavior(occlusion, &inner.config);
            inner.state.is_maximized_topbar = hidden_behavior == Some(HiddenBehavior::PeekBar);
            if let Some(behavior) = hidden_behavior {
                inner.state.set_hidden_with_behavior(behavior, &inner.config);
            } else {
                let next = inner.state.resting_mode();
                inner.state.set_mode(next, &inner.config);
            }
            sync_inner_window_region(self.hwnd, inner);
            sync_anim_timer(self.hwnd, inner);
            sync_lyrics_timer(self.hwnd, inner);
            inner.focus_manager.exit_active_mode(true);
        }
    }

    /// Applies updated configuration. Returns `true` if the fixed HWND needs recreation
    /// because the required maximum canvas pixel dimensions grew beyond the current swapchain.
    pub fn apply_config(&mut self, cfg: NotchConfig) -> bool {
        if self.destroyed {
            return false;
        }

        let mon = resolve_target_monitor(cfg.monitor_index);
        let (logical_w, logical_h) = canvas_logical_size(&cfg);
        let needed_w = ((logical_w * mon.dpi_scale).ceil() as u32).max(64);
        let needed_h = ((logical_h * mon.dpi_scale).ceil() as u32).max(32);

        let mut should_show = false;
        let mut should_hide = false;
        let mut needs_recreate = false;
        let mut reposition_to: Option<(i32, i32)> = None;

        if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            let (cur_w, cur_h) = inner.renderer.canvas_size_px();
            if cfg.enabled && (needed_w != cur_w || needed_h != cur_h) {
                needs_recreate = true;
            } else {
                let monitor_changed = inner.config.monitor_index != cfg.monitor_index
                    || inner.target_monitor != mon.hmonitor
                    || (inner.dpi_scale - mon.dpi_scale).abs() > 0.001;
                let floating_changed = inner.config.floating_pill != cfg.floating_pill;
                let was_enabled = inner.config.enabled;
                inner.config = cfg;
                inner.state.floating_pill = inner.config.floating_pill;
                if floating_changed {
                    inner.last_rgn_rect = None;
                }
                inner.dpi_scale = mon.dpi_scale;
                inner.target_monitor = mon.hmonitor;
                inner.state.monitor_logical_width =
                    ((mon.rect.right - mon.rect.left) as f32 / mon.dpi_scale).max(320.0);

                if monitor_changed {
                    let mon_width = (mon.rect.right - mon.rect.left).max(cur_w as i32);
                    let pos_x = mon.rect.left + (mon_width - cur_w as i32) / 2;
                    let pos_y = mon.rect.top;
                    reposition_to = Some((pos_x, pos_y));
                }

                if !inner.config.enabled {
                    if inner.focus_manager.is_active() {
                        inner.focus_manager.exit_active_mode(true);
                    }
                    inner.current_occlusion = WindowOcclusion::None;
                    stop_peek_reveal_timer(self.hwnd, inner);
                    inner
                        .state
                        .set_hidden_with_behavior(HiddenBehavior::CompletelyHidden, &inner.config);
                    sync_inner_window_region(self.hwnd, inner);
                    stop_anim_timer(self.hwnd, inner);
                    stop_lyrics_timer(self.hwnd, inner);
                    stop_auto_collapse_timer(self.hwnd, inner);
                    let _ = unsafe { KillTimer(Some(self.hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(self.hwnd), CLOCK_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(self.hwnd), BATTERY_TIMER_ID) };
                    should_hide = true;
                } else {
                    if !was_enabled {
                        inner.state.battery = read_battery_snapshot();
                        let _ = unsafe {
                            SetTimer(
                                Some(self.hwnd),
                                CLOCK_TIMER_ID,
                                CLOCK_TIMER_INTERVAL_MS,
                                None,
                            )
                        };
                        let _ = unsafe {
                            SetTimer(
                                Some(self.hwnd),
                                BATTERY_TIMER_ID,
                                BATTERY_POLL_INTERVAL_MS,
                                None,
                            )
                        };
                    }

                    let occlusion = detect_window_occlusion(
                inner.target_monitor,
                inner.config.compact_width,
                inner.config.compact_height,
                inner.dpi_scale,
                inner.current_occlusion == WindowOcclusion::Maximized,
            );
                    inner.current_occlusion = occlusion;
                    let hidden_behavior =
                        resolve_occlusion_hidden_behavior(occlusion, &inner.config);
                    inner.state.is_maximized_topbar =
                        hidden_behavior == Some(HiddenBehavior::PeekBar);

                    if let Some(behavior) = hidden_behavior {
                        if inner.focus_manager.is_active() {
                            inner.focus_manager.exit_active_mode(false);
                        }
                        if behavior == HiddenBehavior::CompletelyHidden {
                            stop_peek_reveal_timer(self.hwnd, inner);
                        } else {
                            should_show = true;
                        }
                        inner.state.set_hidden_with_behavior(behavior, &inner.config);
                    } else {
                        stop_peek_reveal_timer(self.hwnd, inner);
                        if !was_enabled || inner.state.mode == NotchMode::Hidden {
                            let next = inner.state.resting_mode();
                            inner.state.set_mode(next, &inner.config);
                            should_show = true;
                        } else {
                            let mode = inner.state.mode;
                            inner.state.set_mode(mode, &inner.config);
                        }
                    }

                    sync_inner_window_region(self.hwnd, inner);
                    sync_anim_timer(self.hwnd, inner);
                    sync_lyrics_timer(self.hwnd, inner);

                    // Immediately apply any updated `lyrics_offset_ms` from live-reloaded `config.toml`.
                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    inner.state.sync_lyrics_line(Instant::now(), offset_ms);

                    if inner.timer_interval_ms.is_none() {
                        let dpi = inner.dpi_scale;
                        let _ = inner.renderer.render(&inner.state, &inner.config, dpi);
                        if should_hide_hwnd_after_settle(inner) {
                            should_hide = true;
                            should_show = false;
                        }
                    } else if hidden_behavior == Some(HiddenBehavior::CompletelyHidden) {
                        // Keep visible during the smooth shrink-to-center animation;
                        // WM_TIMER will apply SW_HIDE + empty region once settled.
                        should_show = true;
                    }
                }
            }
        }

        if needs_recreate {
            return true;
        }

        if let Some((pos_x, pos_y)) = reposition_to {
            let _ = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    pos_x,
                    pos_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }

        if should_hide {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        } else if should_show {
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }

        false
    }

    pub fn is_faulted(&self) -> bool {
        self.inner
            .try_borrow()
            .map(|inner| inner.state.faulted)
            .unwrap_or(true)
    }

    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;

        if let Ok(mut inner_guard) = self.inner.try_borrow_mut() {
            let inner = &mut *inner_guard;
            if let Some(mut fs_mon) = inner.fullscreen_monitor.take() {
                fs_mon.unhook();
            }
            if let Some(mut ov_hook) = inner.overview_hook.take() {
                ov_hook.unhook();
            }
            inner.auto_overview_hwnd = None;
            if inner.focus_manager.is_active() {
                inner.focus_manager.exit_active_mode(true);
            }
            stop_anim_timer(self.hwnd, inner);
            stop_peek_reveal_timer(self.hwnd, inner);
            stop_lyrics_timer(self.hwnd, inner);
            stop_auto_collapse_timer(self.hwnd, inner);
            let _ = unsafe { KillTimer(Some(self.hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), CLOCK_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), SHRINK_GRACE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(self.hwnd), BATTERY_TIMER_ID) };
            inner.tracking_mouse = false;
            inner.event_rx = None;
            inner.cmd_tx = None;
            inner.lyrics_rx = None;
            inner.lyrics_req = None;
        }

        if !self.hwnd.is_invalid() {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

impl Drop for NotchWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn ensure_window_class_registered() -> Result<(), String> {
    CLASS_REGISTRATION
        .get_or_init(|| {
            let hmodule = unsafe { GetModuleHandleW(None) }
                .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
            let hinstance = HINSTANCE(hmodule.0);
            let hcursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(notch_wnd_proc),
                hInstance: hinstance,
                hCursor: hcursor,
                lpszClassName: NOTCH_WINDOW_CLASS,
                ..Default::default()
            };

            let atom = unsafe { RegisterClassExW(&wc) };
            if atom == 0 {
                return Err("RegisterClassExW(LycoNotchWindow) returned 0".to_owned());
            }
            Ok(())
        })
        .clone()
}

/// Starts, adjusts cadence (8 ms spring vs 33 ms spectrum), or stops `ANIM_TIMER_ID` so
/// idle CPU usage stays ~0% whenever no spring or playing compact spectrum is active.
fn sync_anim_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    let desired_ms = if inner.state.faulted || !inner.config.enabled {
        None
    } else if inner.state.is_animating() {
        Some(ANIM_SPRING_INTERVAL_MS)
    } else if inner.state.should_animate_spectrum() {
        Some(ANIM_SPECTRUM_INTERVAL_MS)
    } else {
        None
    };

    if inner.timer_interval_ms == desired_ms {
        return;
    }

    match desired_ms {
        Some(ms) => {
            let timer_id = unsafe { SetTimer(Some(hwnd), ANIM_TIMER_ID, ms, None) };
            if timer_id != 0 {
                // Reset `last_tick` whenever transitioning from idle (`None`) OR upgrading from
                // the 33ms spectrum cadence to the 7ms spring cadence so frame 1 has zero `dt` spike.
                if inner.timer_interval_ms.is_none() || ms == ANIM_SPRING_INTERVAL_MS {
                    inner.last_tick = Instant::now();
                }
                inner.timer_interval_ms = Some(ms);
            }
        }
        None => {
            let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
            inner.timer_interval_ms = None;
        }
    }
}

fn stop_anim_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.timer_interval_ms.is_some() {
        let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
        inner.timer_interval_ms = None;
    }
}

fn sync_lyrics_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    let want = inner.config.enabled && inner.state.should_sync_lyrics_timer();
    if want == inner.lyrics_timer_active {
        return;
    }
    if want {
        let id = unsafe { SetTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID, LYRICS_SYNC_INTERVAL_MS, None) };
        if id != 0 {
            inner.lyrics_timer_active = true;
        }
    } else {
        stop_lyrics_timer(hwnd, inner);
    }
}

fn stop_lyrics_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.lyrics_timer_active {
        let _ = unsafe { KillTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID) };
        inner.lyrics_timer_active = false;
    }
}

fn maybe_trigger_lyrics_fetch(inner: &mut NotchWindowInner) {
    if !inner.state.lyrics_enabled {
        return;
    }
    if !inner.state.media.has_session || inner.state.media.title.trim().is_empty() {
        inner.state.lyrics_track_key = None;
        inner.state.lyrics_status = LyricsStatus::NotFound;
        inner.state.lyrics_active_line = None;
        return;
    }

    let key = lyrics_track_key(&inner.state.media.artist, &inner.state.media.title);
    if inner.state.lyrics_track_key.as_deref() == Some(key.as_str())
        && inner.state.lyrics_status != LyricsStatus::Idle
    {
        return;
    }

    inner.state.lyrics_track_key = Some(key.clone());
    inner.state.lyrics_status = LyricsStatus::Loading;
    inner.state.lyrics_active_line = None;

    if let Some(ref req_tx) = inner.lyrics_req {
        req_tx.request_lyrics(LyricsRequest {
            track_key: key,
            artist: inner.state.media.artist.clone(),
            title: inner.state.media.title.clone(),
            album: inner.state.media.album.clone(),
            duration_secs: inner.state.media.duration_ms / 1000,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverviewTransitionAction {
    None,
    ShowAndRaiseTopmost,
    ShowNoActivate,
    Hide,
}

fn apply_overview_active(
    hwnd: HWND,
    inner: &mut NotchWindowInner,
    active: bool,
) -> OverviewTransitionAction {
    if inner.state.faulted || !inner.config.enabled {
        return OverviewTransitionAction::None;
    }

    if active {
        if inner.focus_manager.is_active() {
            // Exit Spotlight cleanly without pulling focus away from Overview.
            inner.focus_manager.exit_active_mode(false);
        }
        stop_peek_reveal_timer(hwnd, inner);
        inner.tracking_mouse = false;
        inner.state.hovered_button = None;

        let was_visible = inner.state.width.value > 1.0 && inner.state.opacity.value > 0.01;
        inner
            .state
            .set_overview_active(true, &inner.config, inner.current_occlusion);
        sync_inner_window_region(hwnd, inner);
        sync_anim_timer(hwnd, inner);
        sync_lyrics_timer(hwnd, inner);

        if was_visible && inner.state.is_animating() {
            OverviewTransitionAction::ShowAndRaiseTopmost
        } else if should_hide_hwnd_after_settle(inner) {
            OverviewTransitionAction::Hide
        } else {
            OverviewTransitionAction::None
        }
    } else {
        let occlusion = detect_window_occlusion(
            inner.target_monitor,
            inner.config.compact_width,
            inner.config.compact_height,
            inner.dpi_scale,
            inner.current_occlusion == WindowOcclusion::Maximized,
        );
        inner.current_occlusion = occlusion;
        stop_peek_reveal_timer(hwnd, inner);

        inner
            .state
            .set_overview_active(false, &inner.config, occlusion);
        sync_inner_window_region(hwnd, inner);
        sync_anim_timer(hwnd, inner);
        sync_lyrics_timer(hwnd, inner);

        if should_hide_hwnd_after_settle(inner) {
            OverviewTransitionAction::Hide
        } else {
            OverviewTransitionAction::ShowNoActivate
        }
    }
}

fn execute_overview_window_action(hwnd: HWND, action: OverviewTransitionAction) {
    match action {
        OverviewTransitionAction::None => {}
        OverviewTransitionAction::ShowAndRaiseTopmost => {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
        OverviewTransitionAction::ShowNoActivate => {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
        OverviewTransitionAction::Hide => {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }
}

fn start_peek_reveal_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.state.faulted
        || inner.state.overview_active
        || inner.peek_reveal_pending
        || inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
    {
        return;
    }
    let timer_id = unsafe { SetTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID, PEEK_REVEAL_DELAY_MS, None) };
    if timer_id != 0 {
        inner.peek_reveal_pending = true;
    }
}

fn stop_peek_reveal_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.peek_reveal_pending {
        let _ = unsafe { KillTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID) };
        inner.peek_reveal_pending = false;
    }
}

fn start_auto_collapse_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.state.faulted || !inner.config.enabled || inner.state.overview_active {
        return;
    }
    let Some(delay_ms) = NotchState::collapse_delay_ms(&inner.config) else {
        stop_auto_collapse_timer(hwnd, inner);
        return;
    };
    let id = unsafe { SetTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID, delay_ms as u32, None) };
    if id != 0 {
        inner.auto_collapse_pending = true;
    }
}

fn stop_auto_collapse_timer(hwnd: HWND, inner: &mut NotchWindowInner) {
    if inner.auto_collapse_pending {
        let _ = unsafe { KillTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID) };
        inner.auto_collapse_pending = false;
    }
}

fn should_hide_hwnd_after_settle(inner: &NotchWindowInner) -> bool {
    if inner.state.faulted || !inner.config.enabled {
        return true;
    }
    if inner.state.overview_active && !inner.state.is_animating() {
        return true;
    }
    inner.state.mode == NotchMode::Hidden
        && inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
        && !inner.state.is_animating()
}

/// Returns the centered slim hover strip (`PEEK_WIDTH_DIP × PEEK_HIT_HEIGHT_DIP`) at `y = 0`.
fn centered_peek_strip_rect(canvas_w_px: f32, dpi_scale: f32) -> PillRect {
    let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let w = PEEK_WIDTH_DIP * scale;
    let h = PEEK_HIT_HEIGHT_DIP * scale;
    let left = (canvas_w_px.max(0.0) - w) * 0.5;
    PillRect {
        left,
        top: 0.0,
        right: left + w,
        bottom: h,
    }
}

fn hit_rect_for_state(state: &NotchState, canvas_w_px: f32, dpi_scale: f32) -> Option<PillRect> {
    if state.overview_active {
        return None;
    }
    if state.mode == NotchMode::Hidden {
        match state.hidden_behavior {
            HiddenBehavior::CompletelyHidden => return None,
            HiddenBehavior::PeekBar | HiddenBehavior::InvisibleHoverable => {
                let strip = centered_peek_strip_rect(canvas_w_px, dpi_scale);
                let pill = state.current_pill_rect(canvas_w_px, dpi_scale);
                return Some(PillRect {
                    left: pill.left.min(strip.left),
                    top: 0.0,
                    right: pill.right.max(strip.right),
                    bottom: pill.bottom.max(strip.bottom),
                });
            }
        }
    }

    Some(state.hover_hit_rect(canvas_w_px, dpi_scale))
}

#[inline]
fn safe_clamp_i32(value: i32, min: i32, max: i32) -> i32 {
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

fn compute_region_rect(
    pill: PillRect,
    mode: NotchMode,
    hidden_behavior: HiddenBehavior,
    enabled_and_healthy: bool,
    dpi_scale: f32,
    canvas_w_px: u32,
    canvas_h_px: u32,
) -> (i32, i32, i32, i32) {
    if !enabled_and_healthy {
        return (0, 0, 0, 0);
    }

    let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let max_w = canvas_w_px as i32;
    let max_h = canvas_h_px as i32;

    if mode == NotchMode::Hidden {
        match hidden_behavior {
            HiddenBehavior::CompletelyHidden => {
                // Once shrunk away (<= 1px), collapse to an empty region (0 obstructing pixels).
                if pill.width() <= 1.0 || pill.height() <= 1.0 {
                    return (0, 0, 0, 0);
                }
            }
            HiddenBehavior::InvisibleHoverable => {
                // Even when visual width/height animate to 0, keep a slim top-center hit strip (~6px).
                let strip = centered_peek_strip_rect(canvas_w_px as f32, scale);
                let pad_x = (2.0 * scale).ceil() as i32;
                let left = safe_clamp_i32(pill.left.min(strip.left).floor() as i32 - pad_x, 0, max_w);
                let right =
                    safe_clamp_i32(pill.right.max(strip.right).ceil() as i32 + pad_x, left, max_w);
                let bottom = safe_clamp_i32(pill.bottom.max(strip.bottom).ceil() as i32, 0, max_h);
                return (left, 0, right, bottom);
            }
            HiddenBehavior::PeekBar => {
                if pill.height() <= 8.0 * scale {
                    let pad_x = (2.0 * scale).ceil() as i32;
                    let min_peek_bottom = (PEEK_HIT_HEIGHT_DIP * scale).ceil() as i32;
                    let left = safe_clamp_i32(pill.left.floor() as i32 - pad_x, 0, max_w);
                    let right = safe_clamp_i32(pill.right.ceil() as i32 + pad_x, left, max_w);
                    let bottom =
                        safe_clamp_i32((pill.bottom.ceil() as i32).max(min_peek_bottom), 0, max_h);
                    return (left, 0, right, bottom);
                }
            }
        }
    }

    if pill.width() <= 0.5 || pill.height() <= 0.5 {
        return (0, 0, 0, 0);
    }

    let is_detached = pill.top > 0.5;
    let bridge_top_gap = is_detached
        && matches!(mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit);
    let pad_x = if is_detached {
        (2.0 * scale).ceil().max(2.0) as i32
    } else {
        (RGN_PAD_X_DIP * scale).ceil().max(6.0) as i32
    };
    let pad_top = if is_detached {
        (1.0 * scale).ceil() as i32
    } else {
        0
    };
    let pad_bottom = (RGN_PAD_BOTTOM_DIP * scale).ceil().max(2.0) as i32;

    let left = safe_clamp_i32(pill.left.floor() as i32 - pad_x, 0, max_w);
    let top = if bridge_top_gap {
        0
    } else {
        safe_clamp_i32(pill.top.floor() as i32 - pad_top, 0, max_h)
    };
    let right = safe_clamp_i32(pill.right.ceil() as i32 + pad_x, left, max_w);
    let bottom = safe_clamp_i32(pill.bottom.ceil() as i32 + pad_bottom, top, max_h);
    (left, top, right, bottom)
}

/// Applies a GDI window region to `hwnd` so transparent regions outside the active notch pill
/// (or peek hover zone) are truly click-through across processes.
///
/// Only calls `SetWindowRgn` when the integer bounding box changes; respects GDI ownership rules
/// (`DeleteObject` is called if and only if `SetWindowRgn` fails).
fn sync_window_region(
    hwnd: HWND,
    state: &NotchState,
    config_enabled: bool,
    dpi_scale: f32,
    canvas_w_px: u32,
    canvas_h_px: u32,
    last_rgn_rect: &mut Option<(i32, i32, i32, i32)>,
) {
    if hwnd.is_invalid() {
        return;
    }

    let enabled_and_healthy = config_enabled && !state.faulted;
    let pill = state.current_pill_rect(canvas_w_px as f32, dpi_scale);
    let target = compute_region_rect(
        pill,
        state.mode,
        state.hidden_behavior,
        enabled_and_healthy,
        dpi_scale,
        canvas_w_px,
        canvas_h_px,
    );
    if *last_rgn_rect == Some(target) {
        return;
    }

    let (left, top, right, bottom) = target;
    let hrgn = if state.floating_pill
        && !state.is_maximized_topbar
        && !matches!(
            state.mode,
            NotchMode::Hidden | NotchMode::MediaExpanded | NotchMode::LyricsSplit
        )
        && right > left
        && bottom > top
    {
        let r = (state.corner_radius.value.max(2.0) * dpi_scale)
            .min((bottom - top) as f32 * 0.5)
            .min((right - left) as f32 * 0.5);
        let diam = ((r * 2.0).round() as i32).max(2);
        unsafe { CreateRoundRectRgn(left, top, right + 1, bottom + 1, diam, diam) }
    } else {
        unsafe { CreateRectRgn(left, top, right, bottom) }
    };
    if hrgn.is_invalid() {
        return;
    }

    // SAFETY: On non-zero return, Windows owns `hrgn` (do NOT delete).
    // On zero return (failure), caller MUST delete `hrgn` to avoid leaking a GDI handle.
    let applied = unsafe { SetWindowRgn(hwnd, Some(hrgn), false) };
    if applied != 0 {
        *last_rgn_rect = Some(target);
    } else {
        let _ = unsafe { DeleteObject(HGDIOBJ(hrgn.0)) };
    }
}

fn sync_inner_window_region(hwnd: HWND, inner: &mut NotchWindowInner) {
    sync_window_region(
        hwnd,
        &inner.state,
        inner.config.enabled,
        inner.dpi_scale,
        inner.width_px,
        inner.height_px,
        &mut inner.last_rgn_rect,
    );
}

fn send_volume_key_tap(vk: VIRTUAL_KEY) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    // SAFETY: `inputs` is a valid stack array of 2 `INPUT` structs with exact element size.
    let _ = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

fn render_now_or_fault(hwnd: HWND, inner: &mut NotchWindowInner) -> bool {
    let dpi = inner.dpi_scale;
    if let Err(err) = inner.renderer.render(&inner.state, &inner.config, dpi) {
        tracing::error!(error = %err, "NotchRenderer::render failed; disabling notch");
        inner.state.faulted = true;
        sync_inner_window_region(hwnd, inner);
        stop_anim_timer(hwnd, inner);
        stop_peek_reveal_timer(hwnd, inner);
        stop_lyrics_timer(hwnd, inner);
        stop_auto_collapse_timer(hwnd, inner);
        let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
        let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
        return true;
    }
    false
}

/// Temporarily borrows the `Rc<RefCell<NotchWindowInner>>` stored in `GWLP_USERDATA`
/// without decrementing its reference count.
fn with_window_inner<F, R>(hwnd: HWND, f: F) -> Option<R>
where
    F: FnOnce(&Rc<RefCell<NotchWindowInner>>) -> R,
{
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if raw == 0 {
        return None;
    }

    // SAFETY: `raw` was created via `Rc::into_raw` on the UI thread and remains valid
    // until `WM_NCDESTROY` zeroes `GWLP_USERDATA` and drops it.
    let manual = std::mem::ManuallyDrop::new(unsafe {
        Rc::from_raw(raw as *const RefCell<NotchWindowInner>)
    });
    let cloned = Rc::clone(&manual);
    Some(f(&cloned))
}

unsafe extern "system" fn notch_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        handle_wnd_message(hwnd, msg, wparam, lparam)
    }));

    match outcome {
        Ok(res) => res,
        Err(_) => {
            handle_wnd_proc_fault(hwnd);
            LRESULT(0)
        }
    }
}

fn handle_wnd_proc_fault(hwnd: HWND) {
    let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
    let _ = unsafe { KillTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID) };
    let _ = with_window_inner(hwnd, |rc| {
        if let Ok(mut inner) = rc.try_borrow_mut() {
            if let Some(mut fs_mon) = inner.fullscreen_monitor.take() {
                fs_mon.unhook();
            }
            if let Some(mut ov_hook) = inner.overview_hook.take() {
                ov_hook.unhook();
            }
            inner.auto_overview_hwnd = None;
            if inner.focus_manager.is_active() {
                inner.focus_manager.exit_active_mode(false);
            }
            inner.state.faulted = true;
            inner.timer_interval_ms = None;
            inner.peek_reveal_pending = false;
            inner.auto_collapse_pending = false;
            inner.lyrics_timer_active = false;
            inner.tracking_mouse = false;
            sync_inner_window_region(hwnd, &mut inner);
        }
    });
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    let _ = catch_unwind(|| {
        tracing::error!("Caught panic inside notch_wnd_proc; notch marked faulted and hidden");
    });
}

fn handle_wnd_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let reload_msg = reload_config_window_message();
    if reload_msg != 0 && msg == reload_msg {
        if let Some(new_cfg) = reload_notch_config_from_disk() {
            let mut should_show = false;
            let mut should_hide = false;
            let mut reposition_to: Option<(i32, i32)> = None;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    return;
                }

                let mon = resolve_target_monitor(new_cfg.monitor_index);
                let (cur_w, _cur_h) = inner.renderer.canvas_size_px();
                let monitor_changed = inner.config.monitor_index != new_cfg.monitor_index
                    || inner.target_monitor != mon.hmonitor
                    || (inner.dpi_scale - mon.dpi_scale).abs() > 0.001;
                let floating_changed = inner.config.floating_pill != new_cfg.floating_pill;
                let was_enabled = inner.config.enabled;

                inner.config = new_cfg;
                inner.state.floating_pill = inner.config.floating_pill;
                if floating_changed {
                    inner.last_rgn_rect = None;
                }
                inner.dpi_scale = mon.dpi_scale;
                inner.target_monitor = mon.hmonitor;
                inner.state.monitor_logical_width =
                    ((mon.rect.right - mon.rect.left) as f32 / mon.dpi_scale).max(320.0);

                if monitor_changed {
                    let mon_width = (mon.rect.right - mon.rect.left).max(cur_w as i32);
                    let pos_x = mon.rect.left + (mon_width - cur_w as i32) / 2;
                    let pos_y = mon.rect.top;
                    reposition_to = Some((pos_x, pos_y));
                }

                stop_auto_collapse_timer(hwnd, inner);

                if !inner.config.enabled {
                    if inner.focus_manager.is_active() {
                        inner.focus_manager.exit_active_mode(true);
                    }
                    inner.current_occlusion = WindowOcclusion::None;
                    stop_peek_reveal_timer(hwnd, inner);
                    inner
                        .state
                        .set_hidden_with_behavior(HiddenBehavior::CompletelyHidden, &inner.config);
                    sync_inner_window_region(hwnd, inner);
                    stop_anim_timer(hwnd, inner);
                    stop_lyrics_timer(hwnd, inner);
                    let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
                    let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
                    should_hide = true;
                } else {
                    if !was_enabled {
                        inner.state.battery = read_battery_snapshot();
                        let _ = unsafe {
                            SetTimer(Some(hwnd), CLOCK_TIMER_ID, CLOCK_TIMER_INTERVAL_MS, None)
                        };
                        let _ = unsafe {
                            SetTimer(
                                Some(hwnd),
                                BATTERY_TIMER_ID,
                                BATTERY_POLL_INTERVAL_MS,
                                None,
                            )
                        };
                    }

                    let occlusion = detect_window_occlusion(
                        inner.target_monitor,
                        inner.config.compact_width,
                        inner.config.compact_height,
                        inner.dpi_scale,
                        inner.current_occlusion == WindowOcclusion::Maximized,
                    );
                    inner.current_occlusion = occlusion;
                    let hidden_behavior =
                        resolve_occlusion_hidden_behavior(occlusion, &inner.config);
                    inner.state.is_maximized_topbar =
                        hidden_behavior == Some(HiddenBehavior::PeekBar);

                    if let Some(behavior) = hidden_behavior {
                        if inner.focus_manager.is_active() {
                            inner.focus_manager.exit_active_mode(false);
                        }
                        if behavior == HiddenBehavior::CompletelyHidden {
                            stop_peek_reveal_timer(hwnd, inner);
                        } else {
                            should_show = true;
                        }
                        inner.state.set_hidden_with_behavior(behavior, &inner.config);
                    } else {
                        stop_peek_reveal_timer(hwnd, inner);
                        if !was_enabled || inner.state.mode == NotchMode::Hidden {
                            let next = inner.state.resting_mode();
                            inner.state.set_mode(next, &inner.config);
                            should_show = true;
                        } else {
                            let mode = inner.state.mode;
                            inner.state.set_mode(mode, &inner.config);
                            should_show = true;
                        }
                    }

                    inner.state.sync_compact_width(&inner.config);
                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    inner.state.sync_lyrics_line(Instant::now(), offset_ms);
                    sync_inner_window_region(hwnd, inner);
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);

                    if !render_now_or_fault(hwnd, inner) && should_hide_hwnd_after_settle(inner) {
                        should_hide = true;
                        should_show = false;
                    }
                }
            });

            if let Some((pos_x, pos_y)) = reposition_to {
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        pos_x,
                        pos_y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                };
            }
            if should_hide {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            } else if should_show {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            }
        }
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_APMPOWERSTATUSCHANGE {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        return;
                    }

                    let changed = inner.state.update_battery(read_battery_snapshot());
                    inner.state.sync_compact_width(&inner.config);
                    sync_anim_timer(hwnd, inner);
                    if changed
                        && inner.state.mode != NotchMode::Hidden
                        && inner.timer_interval_ms.is_none()
                    {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });
                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
            }
            LRESULT(1)
        }

        WM_MOUSEACTIVATE => {
            let active = with_window_inner(hwnd, |rc| {
                rc.try_borrow()
                    .map(|inner| inner.focus_manager.is_active())
                    .unwrap_or(false)
            })
            .unwrap_or(false);

            if active {
                LRESULT(MA_ACTIVATE as isize)
            } else {
                LRESULT(MA_NOACTIVATE as isize)
            }
        }

        WM_ACTIVATE => {
            let activation = (wparam.0 & 0xFFFF) as u32;
            if activation == WA_INACTIVE {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.focus_manager.is_active() {
                        // User clicked outside the notch; do NOT pull focus back (`restore_previous = false`).
                        inner.focus_manager.exit_active_mode(false);
                        if !inner.state.faulted && inner.config.enabled {
                            let occlusion = detect_window_occlusion(
                inner.target_monitor,
                inner.config.compact_width,
                inner.config.compact_height,
                inner.dpi_scale,
                inner.current_occlusion == WindowOcclusion::Maximized,
            );
                            inner.current_occlusion = occlusion;
                            let hidden_behavior =
                                resolve_occlusion_hidden_behavior(occlusion, &inner.config);
                            inner.state.is_maximized_topbar =
                                hidden_behavior == Some(HiddenBehavior::PeekBar);
                            if let Some(behavior) = hidden_behavior {
                                inner.state.set_hidden_with_behavior(behavior, &inner.config);
                            } else {
                                let next = inner.state.resting_mode();
                                inner.state.set_mode(next, &inner.config);
                            }
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                        }
                    }
                });
            }
            LRESULT(0)
        }

        WM_NCHITTEST => {
            let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut pt = POINT {
                x: screen_x,
                y: screen_y,
            };
            if !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
                return LRESULT(HTTRANSPARENT as isize);
            }

            let inside = with_window_inner(hwnd, |rc| {
                let Ok(inner) = rc.try_borrow() else {
                    return false;
                };
                if inner.state.faulted || !inner.config.enabled {
                    return false;
                }
                hit_rect_for_state(&inner.state, inner.width_px as f32, inner.dpi_scale)
                    .map(|rect| rect.contains_px(pt.x, pt.y))
                    .unwrap_or(false)
            })
            .unwrap_or(false);

            if inside {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }

        WM_MOUSEMOVE => {
            let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut hide_hwnd = false;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled || inner.state.overview_active {
                    return;
                }

                if inner.state.mode == NotchMode::Hidden
                    && inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
                {
                    return;
                }

                if !inner.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                        inner.tracking_mouse = true;
                    }
                }

                stop_auto_collapse_timer(hwnd, inner);

                if inner.state.mode == NotchMode::Hidden {
                    // In PeekBar or InvisibleHoverable mode, arm the 250ms hover-to-reveal delay.
                    start_peek_reveal_timer(hwnd, inner);
                } else if matches!(inner.state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                    if inner.config.expand_on_hover && !inner.state.suppress_hover_expand_until_leave {
                        inner.state.on_hover_enter(&inner.config);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    }
                } else if matches!(
                    inner.state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) {
                    let hovered = inner.state.hit_test_media_button(
                        inner.width_px as f32,
                        inner.dpi_scale,
                        client_x,
                        client_y,
                    );
                    if hovered != inner.state.hovered_button {
                        inner.state.hovered_button = hovered;
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                inner.tracking_mouse = false;
                inner.state.hovered_button = None;
                stop_peek_reveal_timer(hwnd, inner);

                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                // Always clear hover-expand suppression once the cursor genuinely leaves the notch.
                inner.state.suppress_hover_expand_until_leave = false;

                // During the 300ms shrink grace after `LyricsSplit -> MediaExpanded`, ignore
                // transient edge-graze `WM_MOUSELEAVE` events; `SHRINK_GRACE_TIMER_ID` will
                // re-verify cursor position once the grace window expires.
                if inner.state.mode == NotchMode::MediaExpanded
                    && inner
                        .state
                        .shrink_leave_grace_until
                        .is_some_and(|until| Instant::now() < until)
                {
                    let _ = unsafe {
                        SetTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID, SHRINK_GRACE_CHECK_MS, None)
                    };
                    return;
                }

                if matches!(
                    inner.state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) {
                    // `0` ms (`Instant`) collapses immediately; positive delays arm `AUTO_COLLAPSE_TIMER_ID`.
                    if NotchState::collapse_delay_ms(&inner.config).is_none() {
                        stop_auto_collapse_timer(hwnd, inner);
                        inner
                            .state
                            .on_mouse_leave(&inner.config, inner.current_occlusion);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    } else {
                        start_auto_collapse_timer(hwnd, inner);
                    }
                }
            });
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if delta == 0 {
                return LRESULT(0);
            }

            let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut pt = POINT {
                x: screen_x,
                y: screen_y,
            };
            if !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
                return LRESULT(0);
            }

            let should_adjust = with_window_inner(hwnd, |rc| {
                let Ok(inner) = rc.try_borrow() else {
                    return false;
                };
                if inner.state.faulted
                    || !inner.config.enabled
                    || inner.state.overview_active
                    || !matches!(
                        inner.state.mode,
                        NotchMode::Compact
                            | NotchMode::LyricsSingle
                            | NotchMode::MediaExpanded
                            | NotchMode::LyricsSplit
                    )
                {
                    return false;
                }
                let pill = inner
                    .state
                    .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                pill.contains_px(pt.x, pt.y)
            })
            .unwrap_or(false);

            if should_adjust {
                let steps = (delta.abs() / (WHEEL_DELTA as i32)).clamp(1, 4);
                let vk = if delta > 0 {
                    VK_VOLUME_UP
                } else {
                    VK_VOLUME_DOWN
                };
                for _ in 0..steps {
                    send_volume_key_tap(vk);
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut hide_hwnd = false;

            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                // When `expand_on_hover == false`, left-clicking the compact/single-line pill opens it.
                if !inner.config.expand_on_hover
                    && matches!(inner.state.mode, NotchMode::Compact | NotchMode::LyricsSingle)
                {
                    let pill = inner
                        .state
                        .current_pill_rect(inner.width_px as f32, inner.dpi_scale);
                    if pill.contains_px(client_x, client_y)
                        && inner.state.on_compact_click(&inner.config)
                    {
                        stop_auto_collapse_timer(hwnd, inner);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                        return;
                    }
                }

                if let Some(button) = inner.state.hit_test_media_button(
                    inner.width_px as f32,
                    inner.dpi_scale,
                    client_x,
                    client_y,
                ) {
                    match button {
                        MediaButton::Previous | MediaButton::PlayPause | MediaButton::Next => {
                            // Always forward transport commands to the SMTC worker even if a browser
                            // (e.g. Chrome/YouTube) reports stale `can_next`/`can_previous` flags.
                            let cmd = match button {
                                MediaButton::Previous => MediaCommand::Previous,
                                MediaButton::PlayPause => MediaCommand::PlayPause,
                                MediaButton::Next => MediaCommand::Next,
                                _ => return,
                            };
                            if let Some(ref tx) = inner.cmd_tx {
                                let _ = tx.try_send(cmd);
                            }
                        }
                        MediaButton::LyricsToggle => {
                            let was_enabled = inner.state.lyrics_enabled;
                            inner.state.toggle_lyrics(&inner.config);
                            if was_enabled {
                                let _ = unsafe {
                                    SetTimer(
                                        Some(hwnd),
                                        SHRINK_GRACE_TIMER_ID,
                                        SHRINK_GRACE_CHECK_MS,
                                        None,
                                    )
                                };
                            } else {
                                maybe_trigger_lyrics_fetch(inner);
                                let offset_ms = inner.config.effective_lyrics_offset_ms();
                                inner.state.sync_lyrics_line(Instant::now(), offset_ms);
                            }
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                        MediaButton::LyricsMinimizeSingle => {
                            stop_auto_collapse_timer(hwnd, inner);
                            inner.state.pin_lyrics_single(&inner.config);
                            let offset_ms = inner.config.effective_lyrics_offset_ms();
                            inner.state.sync_lyrics_line(Instant::now(), offset_ms);
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                            if inner.timer_interval_ms.is_none() {
                                hide_hwnd = render_now_or_fault(hwnd, inner);
                            }
                        }
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_OVERVIEW_SYNC => {
            let mut action = OverviewTransitionAction::None;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted || !inner.config.enabled {
                    return;
                }

                let overlay_hwnd = HWND(lparam.0 as *mut c_void);
                if wparam.0 != 0 {
                    if overlay_covers_monitor(overlay_hwnd, inner.target_monitor) {
                        OVERVIEW_ACTIVE_OVERLAY_HWND.store(lparam.0, Ordering::Relaxed);
                        inner.auto_overview_hwnd = Some(overlay_hwnd);
                        if !inner.state.overview_active {
                            action = apply_overview_active(hwnd, inner, true);
                        } else if inner.state.is_animating() {
                            action = OverviewTransitionAction::ShowAndRaiseTopmost;
                        }
                    }
                } else {
                    let _ = OVERVIEW_ACTIVE_OVERLAY_HWND.compare_exchange(
                        lparam.0,
                        0,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    );
                    if inner.auto_overview_hwnd == Some(overlay_hwnd) {
                        inner.auto_overview_hwnd = None;
                    }
                    if inner.state.overview_active {
                        action = apply_overview_active(hwnd, inner, false);
                    }
                }
            });
            execute_overview_window_action(hwnd, action);
            LRESULT(0)
        }

        WM_APP_NOTCH_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut drained: Vec<NotchEvent> = Vec::new();
                if let Some(ref rx) = inner.event_rx {
                    while let Ok(ev) = rx.try_recv() {
                        drained.push(ev);
                    }
                }

                if drained.is_empty() || inner.state.faulted {
                    return;
                }

                for ev in drained {
                    match ev {
                        NotchEvent::MediaUpdated(snapshot) => {
                            inner.state.apply_media_snapshot(snapshot);
                        }
                    }
                }

                if inner.state.lyrics_enabled {
                    maybe_trigger_lyrics_fetch(inner);
                }

                // If media stops while pinned in `LyricsSingle`, fall back to `Compact` (clock)
                // without clearing `lyrics_pinned_single`; restore `LyricsSingle` when media resumes.
                if !inner.state.media.has_session && inner.state.mode == NotchMode::LyricsSingle {
                    inner.state.set_mode(NotchMode::Compact, &inner.config);
                } else if inner.state.media.has_session
                    && inner.state.mode == NotchMode::Compact
                    && inner.state.lyrics_enabled
                    && inner.state.lyrics_pinned_single
                {
                    inner.state.set_mode(NotchMode::LyricsSingle, &inner.config);
                } else {
                    // Smoothly widen/narrow `Compact` between 164px (idle) and 228px (media + battery).
                    inner.state.sync_compact_width(&inner.config);
                }

                let offset_ms = inner.config.effective_lyrics_offset_ms();
                inner.state.sync_lyrics_line(Instant::now(), offset_ms);

                if inner.config.enabled {
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);
                    if !should_hide_hwnd_after_settle(inner) {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_APP_NOTCH_LYRICS_EVENT => {
            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;

                let mut drained: Vec<LyricsUpdate> = Vec::new();
                if let Some(ref rx) = inner.lyrics_rx {
                    while let Ok(upd) = rx.try_recv() {
                        drained.push(upd);
                    }
                }

                if drained.is_empty() || inner.state.faulted {
                    return;
                }

                let now = Instant::now();
                let offset_ms = inner.config.effective_lyrics_offset_ms();
                let mut changed = false;
                for upd in drained {
                    if inner.state.apply_lyrics_update(upd, now, offset_ms) {
                        changed = true;
                    }
                }

                if changed && inner.config.enabled {
                    sync_anim_timer(hwnd, inner);
                    sync_lyrics_timer(hwnd, inner);
                    if !should_hide_hwnd_after_settle(inner) && inner.timer_interval_ms.is_none() {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == FULLSCREEN_DEBOUNCE_TIMER_ID {
                // One-shot debounce: kill immediately so idle CPU stays 0%.
                let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };

                let mut show_hwnd = false;
                let mut overview_restore_action = OverviewTransitionAction::None;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        return;
                    }

                    if inner.state.overview_active {
                        // If an auto-detected Overview overlay is no longer visible, restore cleanly.
                        if let Some(ov_hwnd) = inner.auto_overview_hwnd {
                            if !overlay_covers_monitor(ov_hwnd, inner.target_monitor) {
                                inner.auto_overview_hwnd = None;
                                OVERVIEW_ACTIVE_OVERLAY_HWND.store(0, Ordering::Relaxed);
                                overview_restore_action = apply_overview_active(hwnd, inner, false);
                            }
                        }
                        return;
                    }

                    // In click-to-expand mode (`expand_on_hover == false`), clicking another
                    // foreground window collapses an open expanded tray immediately.
                    if !inner.config.expand_on_hover
                        && matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        let mut pt = POINT::default();
                        let cursor_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                            && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                            && inner
                                .state
                                .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                                .contains_px(pt.x, pt.y);
                        if !cursor_inside {
                            stop_auto_collapse_timer(hwnd, inner);
                            inner
                                .state
                                .on_mouse_leave(&inner.config, inner.current_occlusion);
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                        }
                    }

                    let prev_occlusion = inner.current_occlusion;
                    let occlusion = detect_window_occlusion(
                        inner.target_monitor,
                        inner.config.compact_width,
                        inner.config.compact_height,
                        inner.dpi_scale,
                        prev_occlusion == WindowOcclusion::Maximized,
                    );

                    // Drag guard: defer `None <-> Maximized` flicker while the user is actively
                    // dragging/resizing a window; allow true `Fullscreen` transitions immediately.
                    if is_window_dragging()
                        && occlusion != WindowOcclusion::Fullscreen
                        && prev_occlusion != WindowOcclusion::Fullscreen
                    {
                        return;
                    }

                    inner.current_occlusion = occlusion;

                    let next_hidden = resolve_occlusion_hidden_behavior(occlusion, &inner.config);
                    inner.state.is_maximized_topbar =
                        next_hidden == Some(HiddenBehavior::PeekBar);

                    match next_hidden {
                        Some(behavior) => {
                            let already_matching = inner.state.mode == NotchMode::Hidden
                                && inner.state.hidden_behavior == behavior;
                            if !already_matching || prev_occlusion != occlusion {
                                inner.tracking_mouse = false;
                                inner.state.hovered_button = None;
                                stop_peek_reveal_timer(hwnd, inner);
                                if inner.focus_manager.is_active() {
                                    inner.focus_manager.exit_active_mode(false);
                                }
                                inner.state.set_hidden_with_behavior(behavior, &inner.config);
                                if behavior != HiddenBehavior::CompletelyHidden
                                    || inner.state.is_animating()
                                {
                                    show_hwnd = true;
                                }
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                sync_lyrics_timer(hwnd, inner);
                            }
                        }
                        None => {
                            stop_peek_reveal_timer(hwnd, inner);
                            if inner.state.mode == NotchMode::Hidden {
                                show_hwnd = true;
                                let next = inner.state.resting_mode();
                                inner.state.set_mode(next, &inner.config);
                                sync_inner_window_region(hwnd, inner);
                                sync_anim_timer(hwnd, inner);
                                sync_lyrics_timer(hwnd, inner);
                            }
                        }
                    }
                });

                execute_overview_window_action(hwnd, overview_restore_action);
                if show_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == PEEK_REVEAL_TIMER_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    stop_peek_reveal_timer(hwnd, inner);

                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                        || inner.state.mode != NotchMode::Hidden
                        || inner.state.hidden_behavior == HiddenBehavior::CompletelyHidden
                    {
                        return;
                    }

                    // Verify the cursor is still resting inside the peek zone after 250ms.
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_err()
                        || !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                    {
                        return;
                    }

                    if let Some(peek_rect) =
                        hit_rect_for_state(&inner.state, inner.width_px as f32, inner.dpi_scale)
                    {
                        if peek_rect.contains_px(pt.x, pt.y) {
                            let next = inner.state.hover_expand_mode();
                            inner.state.set_mode(next, &inner.config);
                            sync_anim_timer(hwnd, inner);
                            sync_lyrics_timer(hwnd, inner);
                        }
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == CLOCK_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
                        return;
                    }

                    let changed = inner.state.update_clock_text(format_local_clock_hhmm());
                    if changed
                        && inner.state.mode != NotchMode::Hidden
                        && inner.timer_interval_ms.is_none()
                    {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });

                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == BATTERY_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if inner.state.faulted || !inner.config.enabled {
                        let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
                        return;
                    }

                    let changed = inner.state.update_battery(read_battery_snapshot());
                    inner.state.sync_compact_width(&inner.config);
                    sync_anim_timer(hwnd, inner);
                    if changed
                        && inner.state.mode != NotchMode::Hidden
                        && inner.timer_interval_ms.is_none()
                    {
                        hide_hwnd = render_now_or_fault(hwnd, inner);
                    }
                });

                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 == AUTO_COLLAPSE_TIMER_ID {
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    stop_auto_collapse_timer(hwnd, inner);
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.overview_active
                        || !matches!(
                            inner.state.mode,
                            NotchMode::MediaExpanded | NotchMode::LyricsSplit
                        )
                    {
                        return;
                    }

                    // Verify cursor is still outside the expanded pill (including top hover bridge) before collapsing.
                    let mut pt = POINT::default();
                    let still_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                        && inner
                            .state
                            .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                            .contains_px(pt.x, pt.y);

                    if !still_inside {
                        inner
                            .state
                            .on_mouse_leave(&inner.config, inner.current_occlusion);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == SHRINK_GRACE_TIMER_ID {
                let _ = unsafe { KillTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID) };
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    inner.state.shrink_leave_grace_until = None;
                    if inner.state.faulted
                        || !inner.config.enabled
                        || inner.state.mode != NotchMode::MediaExpanded
                    {
                        return;
                    }

                    // Check actual cursor position once the 300ms shrink grace expires:
                    // if outside the shrunk `MediaExpanded` pill, collapse cleanly; if inside, keep open.
                    let mut pt = POINT::default();
                    let still_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                        && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                        && inner
                            .state
                            .hover_hit_rect(inner.width_px as f32, inner.dpi_scale)
                            .contains_px(pt.x, pt.y);

                    if !still_inside {
                        inner
                            .state
                            .on_mouse_leave(&inner.config, inner.current_occlusion);
                        sync_anim_timer(hwnd, inner);
                        sync_lyrics_timer(hwnd, inner);
                    } else if !inner.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                            inner.tracking_mouse = true;
                        }
                    }
                });
                return LRESULT(0);
            }

            if wparam.0 == LYRICS_SYNC_TIMER_ID {
                let mut hide_hwnd = false;
                let _ = with_window_inner(hwnd, |rc| {
                    let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                        return;
                    };
                    let inner = &mut *inner_guard;
                    if !inner.config.enabled || !inner.state.should_sync_lyrics_timer() {
                        stop_lyrics_timer(hwnd, inner);
                        return;
                    }

                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    if inner.state.sync_lyrics_line(Instant::now(), offset_ms) {
                        sync_anim_timer(hwnd, inner);
                        if inner.timer_interval_ms.is_none() {
                            hide_hwnd = render_now_or_fault(hwnd, inner);
                        }
                    }
                });

                if hide_hwnd {
                    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }

            if wparam.0 != ANIM_TIMER_ID {
                return LRESULT(0);
            }

            let mut hide_hwnd = false;
            let _ = with_window_inner(hwnd, |rc| {
                let Ok(mut inner_guard) = rc.try_borrow_mut() else {
                    return;
                };
                let inner = &mut *inner_guard;
                if inner.state.faulted {
                    stop_anim_timer(hwnd, inner);
                    stop_peek_reveal_timer(hwnd, inner);
                    hide_hwnd = true;
                    return;
                }

                let now = Instant::now();
                let dt = now
                    .saturating_duration_since(inner.last_tick)
                    .as_secs_f32()
                    .min(crate::notch::state::MAX_STEP_DT);
                inner.last_tick = now;

                let _animating = inner.state.tick(dt);
                if inner.state.should_animate_spectrum() {
                    inner.state.advance_spectrum(dt);
                }
                if inner.state.should_sync_lyrics_timer() {
                    let offset_ms = inner.config.effective_lyrics_offset_ms();
                    inner.state.sync_lyrics_line(now, offset_ms);
                }

                if render_now_or_fault(hwnd, inner) {
                    hide_hwnd = true;
                    return;
                }
                sync_inner_window_region(hwnd, inner);

                if should_hide_hwnd_after_settle(inner) {
                    stop_anim_timer(hwnd, inner);
                    hide_hwnd = true;
                } else {
                    sync_anim_timer(hwnd, inner);
                }
            });

            if hide_hwnd {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }

        WM_DESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), ANIM_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), PEEK_REVEAL_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), CLOCK_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), LYRICS_SYNC_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), SHRINK_GRACE_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), BATTERY_TIMER_ID) };
            let _ = unsafe { KillTimer(Some(hwnd), AUTO_COLLAPSE_TIMER_ID) };
            let _ = with_window_inner(hwnd, |rc| {
                if let Ok(mut inner) = rc.try_borrow_mut() {
                    if let Some(mut fs_mon) = inner.fullscreen_monitor.take() {
                        fs_mon.unhook();
                    }
                    if let Some(mut ov_hook) = inner.overview_hook.take() {
                        ov_hook.unhook();
                    }
                    inner.auto_overview_hwnd = None;
                    inner.timer_interval_ms = None;
                    inner.peek_reveal_pending = false;
                    inner.auto_collapse_pending = false;
                    inner.lyrics_timer_active = false;
                    inner.tracking_mouse = false;
                    inner.event_rx = None;
                    inner.cmd_tx = None;
                    inner.lyrics_rx = None;
                    inner.lyrics_req = None;
                }
            });
            LRESULT(0)
        }

        WM_NCDESTROY => {
            let raw = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            if raw != 0 {
                // SAFETY: Reclaims and drops the `Rc` stored via `Rc::into_raw` during creation.
                let _ = unsafe { Rc::from_raw(raw as *const RefCell<NotchWindowInner>) };
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn resolve_target_monitor(monitor_index: usize) -> MonitorGeometry {
    let mut monitors: Vec<HMONITOR> = Vec::new();
    let lparam = LPARAM((&mut monitors as *mut Vec<HMONITOR>) as isize);
    // SAFETY: `monitors` lives on the current stack frame for the entire synchronous enumeration.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(enum_monitors_proc), lparam) };

    let chosen = monitors
        .get(monitor_index)
        .copied()
        .or_else(|| find_primary_in_list(&monitors))
        .unwrap_or_else(|| {
            unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
        });

    let rect = query_monitor_rect(chosen).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    });

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let dpi_scale = if unsafe {
        GetDpiForMonitor(chosen, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
    }
    .is_ok()
        && dpi_x > 0
    {
        (dpi_x as f32 / 96.0).clamp(0.5, 4.0)
    } else {
        1.0
    };

    MonitorGeometry {
        hmonitor: chosen,
        rect,
        dpi_scale,
    }
}

fn find_primary_in_list(monitors: &[HMONITOR]) -> Option<HMONITOR> {
    for &hmon in monitors {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool()
            && (info.dwFlags & MONITORINFOF_PRIMARY) != 0
        {
            return Some(hmon);
        }
    }
    monitors.first().copied()
}

fn query_monitor_rect(hmon: HMONITOR) -> Option<RECT> {
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
        Some(info.rcMonitor)
    } else {
        None
    }
}

unsafe extern "system" fn enum_monitors_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 != 0 {
            // SAFETY: `lparam` points to `Vec<HMONITOR>` on `resolve_target_monitor`'s stack.
            let list = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
            list.push(hmonitor);
        }
        TRUE
    }));
    outcome.unwrap_or(BOOL(0))
}

#[cfg(test)]
mod tests {
    use super::compute_region_rect;
    use crate::notch::state::{HiddenBehavior, NotchMode, PillRect};

    #[test]
    fn disabled_notch_maps_to_empty_region() {
        let pill = PillRect {
            left: 245.0,
            top: 0.0,
            right: 455.0,
            bottom: 34.0,
        };
        assert_eq!(
            compute_region_rect(
                pill,
                NotchMode::Compact,
                HiddenBehavior::PeekBar,
                false,
                1.0,
                704,
                404
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn completely_hidden_fullscreen_maps_to_empty_region_once_retracted() {
        let collapsed = PillRect {
            left: 352.0,
            top: 0.0,
            right: 352.0,
            bottom: 0.0,
        };
        assert_eq!(
            compute_region_rect(
                collapsed,
                NotchMode::Hidden,
                HiddenBehavior::CompletelyHidden,
                true,
                1.0,
                704,
                404
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn invisible_hoverable_fullscreen_retains_slim_top_hit_strip() {
        let collapsed = PillRect {
            left: 352.0,
            top: 0.0,
            right: 352.0,
            bottom: 0.0,
        };
        assert_eq!(
            compute_region_rect(
                collapsed,
                NotchMode::Hidden,
                HiddenBehavior::InvisibleHoverable,
                true,
                1.0,
                704,
                404
            ),
            (314, 0, 390, 6)
        );
    }

    #[test]
    fn fullscreen_peek_handle_maps_to_slim_top_region() {
        let peek = PillRect {
            left: 316.0,
            top: 0.0,
            right: 388.0,
            bottom: 4.0,
        };
        assert_eq!(
            compute_region_rect(
                peek,
                NotchMode::Hidden,
                HiddenBehavior::PeekBar,
                true,
                1.0,
                704,
                404
            ),
            (314, 0, 390, 6)
        );
    }

    #[test]
    fn visible_pill_region_includes_ear_and_bottom_padding_clamped_to_canvas() {
        let pill = PillRect {
            left: 245.0,
            top: 0.0,
            right: 455.0,
            bottom: 34.0,
        };
        assert_eq!(
            compute_region_rect(
                pill,
                NotchMode::Compact,
                HiddenBehavior::PeekBar,
                true,
                1.0,
                704,
                404
            ),
            (229, 0, 471, 36)
        );
    }
}
