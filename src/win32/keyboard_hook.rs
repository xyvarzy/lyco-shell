use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LMENU, VK_LWIN, VK_MENU, VK_RIGHT, VK_RMENU,
    VK_RWIN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_INJECTED, PostMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// Signature tag stored in `KEYBDINPUT::dwExtraInfo` on every `SendInput` call initiated by
/// `lyco-shell` (Virtual Desktop chords and the `0xE8` Win-key mask). `WH_KEYBOARD_LL` bypasses
/// ONLY events carrying this tag so Precision Touchpad synthetic gestures are still intercepted.
pub const LYCO_INJECTED_TAG: usize = 0x4C59_434F; // "LYCO"

/// Custom `WM_APP` messages posted asynchronously from `LowLevelKeyboardProc` to the overlay `HWND`.
pub const WM_APP_ALTTAB_STEP: u32 = WM_APP + 1;
pub const WM_APP_ALTTAB_COMMIT: u32 = WM_APP + 2;
pub const WM_APP_ALTTAB_CANCEL: u32 = WM_APP + 3;

/// Lock-free state shared with `low_level_keyboard_proc` (which runs on the main UI thread).
static TARGET_OVERLAY_HWND: AtomicIsize = AtomicIsize::new(0);
static OVERLAY_ACTIVE: AtomicBool = AtomicBool::new(false);
static OVERVIEW_ACTIVE: AtomicBool = AtomicBool::new(false);
static COMMIT_ON_ALT_RELEASE: AtomicBool = AtomicBool::new(false);
static ALT_KEY_DOWN: AtomicBool = AtomicBool::new(false);
static LWIN_KEY_DOWN: AtomicBool = AtomicBool::new(false);
static RWIN_KEY_DOWN: AtomicBool = AtomicBool::new(false);
static WIN_TAB_SWALLOW_UP: AtomicBool = AtomicBool::new(false);

/// High-level switcher interaction events decoded from custom `WM_APP_ALTTAB_*` messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitcherEvent {
    /// Advance selection (`reverse == false` for Next/Down/Right, `reverse == true` for Prev/Up/Left).
    AltTabStep { reverse: bool },
    /// `Alt` was released while an Alt+Tab session was active: focus selected window & close.
    AltTabCommit,
    /// `Esc` was pressed while the switcher was active: close without changing focus.
    AltTabCancel,
    /// `VK_LWIN` (`Super`) was pressed while Overview was active: close Overview smoothly while
    /// swallowing the Windows key so Start Menu never opens.
    OverviewSuperClose,
    /// `Win + Tab` (physical keyboard or 3-finger Precision Touchpad swipe up): toggle Overview.
    OverviewToggle,
}

impl SwitcherEvent {
    pub const fn decode_message(message: u32, wparam: WPARAM) -> Option<Self> {
        match message {
            WM_APP_ALTTAB_STEP => Some(Self::AltTabStep {
                reverse: wparam.0 != 0,
            }),
            WM_APP_ALTTAB_COMMIT => Some(Self::AltTabCommit),
            WM_APP_ALTTAB_CANCEL => match wparam.0 {
                1 => Some(Self::OverviewSuperClose),
                2 => Some(Self::OverviewToggle),
                _ => Some(Self::AltTabCancel),
            },
            _ => None,
        }
    }
}

/// Marks the overlay active for `Up`/`Down`/`Esc` navigation when opened via the test hotkey
/// (`Ctrl+Shift+Alt+Space`) without arming commit-on-Alt-keyup.
pub fn notify_overlay_opened_manual() {
    OVERLAY_ACTIVE.store(true, Ordering::Release);
    COMMIT_ON_ALT_RELEASE.store(false, Ordering::Release);
}

/// Clears active interception flags whenever the floating dock begins closing or hides.
pub fn notify_overlay_closing() {
    OVERLAY_ACTIVE.store(false, Ordering::Release);
    COMMIT_ON_ALT_RELEASE.store(false, Ordering::Release);
}

/// Arms or disarms Overview-mode Windows-key (`VK_LWIN` / `VK_RWIN`) interception so Start Menu
/// can never open over `OpeningOverview`, `Overview`, or `ClosingOverview`.
pub fn notify_overview_active(active: bool) {
    OVERVIEW_ACTIVE.store(active, Ordering::Release);
    if active {
        OVERLAY_ACTIVE.store(false, Ordering::Release);
        COMMIT_ON_ALT_RELEASE.store(false, Ordering::Release);
    }
}

/// RAII guard for `SetWindowsHookExW(WH_KEYBOARD_LL, ...)`.
/// Automatically calls `UnhookWindowsHookEx` and resets static hook state on `Drop`.
pub struct KeyboardHookGuard {
    hook: HHOOK,
}

impl KeyboardHookGuard {
    pub fn install(overlay_hwnd: HWND) -> Result<Self, String> {
        if overlay_hwnd.is_invalid() {
            return Err("cannot install WH_KEYBOARD_LL with null overlay HWND".to_owned());
        }

        // Reset shared atomic state before installing hook.
        ALT_KEY_DOWN.store(false, Ordering::Release);
        LWIN_KEY_DOWN.store(false, Ordering::Release);
        RWIN_KEY_DOWN.store(false, Ordering::Release);
        WIN_TAB_SWALLOW_UP.store(false, Ordering::Release);
        OVERLAY_ACTIVE.store(false, Ordering::Release);
        OVERVIEW_ACTIVE.store(false, Ordering::Release);
        COMMIT_ON_ALT_RELEASE.store(false, Ordering::Release);
        TARGET_OVERLAY_HWND.store(overlay_hwnd.0 as isize, Ordering::Release);

        // SAFETY: Retrieves module handle for the current executable.
        let hinstance = match unsafe { GetModuleHandleW(None) } {
            Ok(hmod) => Some(HINSTANCE::from(hmod)),
            Err(_) => None,
        };

        // SAFETY: Installs global low-level keyboard hook serviced by the current UI thread's
        // message pump (`GetMessageW` / `PeekMessageW`).
        let hook = unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), hinstance, 0)
        }
        .map_err(|err| {
            TARGET_OVERLAY_HWND.store(0, Ordering::Release);
            format!("SetWindowsHookExW(WH_KEYBOARD_LL) failed: {err}")
        })?;

        tracing::info!("Installed WH_KEYBOARD_LL low-level keyboard hook");
        Ok(Self { hook })
    }
}

impl Drop for KeyboardHookGuard {
    fn drop(&mut self) {
        TARGET_OVERLAY_HWND.store(0, Ordering::Release);
        OVERLAY_ACTIVE.store(false, Ordering::Release);
        OVERVIEW_ACTIVE.store(false, Ordering::Release);
        COMMIT_ON_ALT_RELEASE.store(false, Ordering::Release);
        ALT_KEY_DOWN.store(false, Ordering::Release);
        LWIN_KEY_DOWN.store(false, Ordering::Release);
        RWIN_KEY_DOWN.store(false, Ordering::Release);
        WIN_TAB_SWALLOW_UP.store(false, Ordering::Release);

        if !self.hook.is_invalid() {
            // SAFETY: `self.hook` was returned by `SetWindowsHookExW` and is uniquely owned here.
            if let Err(err) = unsafe { UnhookWindowsHookEx(self.hook) } {
                tracing::warn!(error = %err, "UnhookWindowsHookEx returned an error during cleanup");
            } else {
                tracing::debug!("Uninstalled WH_KEYBOARD_LL keyboard hook");
            }
        }
    }
}

/// Pure input snapshot evaluated by [`evaluate_hook_key`] so interception logic is 100% unit-testable.
#[derive(Debug, Clone, Copy)]
struct HookKeyInput {
    msg: u32,
    vk_code: u32,
    flags: u32,
    extra_info: usize,
    shift_down: bool,
    async_lwin_down: bool,
    async_rwin_down: bool,
    async_alt_down: bool,
    ctrl_down_with_shift: bool,
}

/// Pure state snapshot mutated by [`evaluate_hook_key`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct HookSessionState {
    alt_down: bool,
    lwin_down: bool,
    rwin_down: bool,
    win_tab_swallow_up: bool,
    overlay_active: bool,
    overview_active: bool,
    commit_on_alt_release: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HookDecision {
    post_event: Option<SwitcherEvent>,
    swallow_key: bool,
    inject_win_mask: bool,
}

impl HookDecision {
    const PASS: Self = Self {
        post_event: None,
        swallow_key: false,
        inject_win_mask: false,
    };
}

/// Pure, allocation-free state transition function for `WH_KEYBOARD_LL`.
fn evaluate_hook_key(state: &mut HookSessionState, input: HookKeyInput) -> HookDecision {
    // Bypass ONLY `lyco-shell`'s own injected `SendInput` events (`LYCO_INJECTED_TAG`).
    // Other injected events (e.g. Precision Touchpad 3-finger gestures) flow through normally.
    if input.extra_info == LYCO_INJECTED_TAG {
        return HookDecision::PASS;
    }

    let is_keydown = input.msg == WM_KEYDOWN || input.msg == WM_SYSKEYDOWN;
    let is_keyup = input.msg == WM_KEYUP || input.msg == WM_SYSKEYUP;

    // Track `VK_LWIN` / `VK_RWIN` state:
    // - In `Hidden` / non-Overview: NEVER swallow Win keys so all native Win+* shortcuts work.
    // - In `Overview`: swallow fresh Win key presses so Start Menu never opens (and close Overview
    //   on `VK_LWIN` keydown like GNOME's Super key). If `lwin_down`/`rwin_down` was ALREADY down
    //   before Overview opened (e.g. releasing Win right after `Win+Tab`), let that paired keyup
    //   pass through so the OS never sees a stuck Win modifier (already masked by `0xE8`).
    let is_lwin = input.vk_code == u32::from(VK_LWIN.0);
    let is_rwin = input.vk_code == u32::from(VK_RWIN.0);
    if is_lwin || is_rwin {
        if state.overview_active {
            let was_os_down = if is_lwin {
                state.lwin_down
            } else {
                state.rwin_down
            };
            if is_keydown {
                if was_os_down {
                    // Auto-repeat of the Win key that opened `Win+Tab`: swallow silently.
                    return HookDecision {
                        post_event: None,
                        swallow_key: true,
                        inject_win_mask: false,
                    };
                }
                // Fresh Win key press while Overview is active: block Start Menu & close on LWin.
                return HookDecision {
                    post_event: if is_lwin {
                        Some(SwitcherEvent::OverviewSuperClose)
                    } else {
                        None
                    },
                    swallow_key: true,
                    inject_win_mask: false,
                };
            } else if is_keyup {
                if was_os_down {
                    if is_lwin {
                        state.lwin_down = false;
                    } else {
                        state.rwin_down = false;
                    }
                    // Let the OS release the pre-Overview Win keydown cleanly (masked by `0xE8`).
                    return HookDecision::PASS;
                }
                return HookDecision {
                    post_event: None,
                    swallow_key: true,
                    inject_win_mask: false,
                };
            }
            return HookDecision {
                post_event: None,
                swallow_key: true,
                inject_win_mask: false,
            };
        }

        // Not in Overview: track physical/touchpad Win state without swallowing.
        if is_keydown {
            if is_lwin {
                state.lwin_down = true;
            } else {
                state.rwin_down = true;
            }
        } else if is_keyup {
            if is_lwin {
                state.lwin_down = false;
            } else {
                state.rwin_down = false;
            }
        }
        return HookDecision::PASS;
    }

    let is_alt_vk = input.vk_code == u32::from(VK_LMENU.0)
        || input.vk_code == u32::from(VK_RMENU.0)
        || input.vk_code == u32::from(VK_MENU.0);

    if is_alt_vk {
        if is_keydown {
            state.alt_down = true;
        } else if is_keyup {
            state.alt_down = false;
            if state.commit_on_alt_release {
                state.commit_on_alt_release = false;
                state.overlay_active = false;
                // Commit on Alt release, and NEVER swallow Alt keyup so OS/app Alt state never sticks!
                return HookDecision {
                    post_event: Some(SwitcherEvent::AltTabCommit),
                    swallow_key: false,
                    inject_win_mask: false,
                };
            }
        }
        return HookDecision::PASS;
    }

    let alt_held = (input.flags & LLKHF_ALTDOWN.0) != 0 || state.alt_down || input.async_alt_down;
    let win_held =
        state.lwin_down || state.rwin_down || input.async_lwin_down || input.async_rwin_down;

    if input.vk_code == u32::from(VK_TAB.0) {
        // 1. Native `Win + Tab` (or 3-finger Precision Touchpad swipe up): toggle Overview,
        //    swallow Tab keydown + paired keyup, ignore auto-repeat, and inject `0xE8` mask key.
        if is_keydown && win_held && !alt_held {
            if input.async_lwin_down {
                state.lwin_down = true;
            }
            if input.async_rwin_down {
                state.rwin_down = true;
            }
            if !state.win_tab_swallow_up {
                state.win_tab_swallow_up = true;
                return HookDecision {
                    post_event: Some(SwitcherEvent::OverviewToggle),
                    swallow_key: true,
                    inject_win_mask: true,
                };
            }
            // Swallow auto-repeat while Tab is held.
            return HookDecision {
                post_event: None,
                swallow_key: true,
                inject_win_mask: false,
            };
        }
        if is_keyup && state.win_tab_swallow_up {
            state.win_tab_swallow_up = false;
            return HookDecision {
                post_event: None,
                swallow_key: true,
                inject_win_mask: false,
            };
        }

        // 2. `Alt + Tab` / `Alt + Shift + Tab` (or 3-finger horizontal swipe): step Floating Dock.
        if is_keydown && alt_held && !input.ctrl_down_with_shift {
            if input.async_alt_down {
                state.alt_down = true;
            }
            state.overlay_active = true;
            state.commit_on_alt_release = true;
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabStep {
                    reverse: input.shift_down,
                }),
                swallow_key: true,
                inject_win_mask: false,
            };
        }
        if is_keyup && state.commit_on_alt_release {
            // Swallow paired Tab keyup of an intercepted Alt+Tab press.
            return HookDecision {
                post_event: None,
                swallow_key: true,
                inject_win_mask: false,
            };
        }
    }

    // Active Floating Dock (`Alt+Tab` / 3-finger horizontal swipe) navigation keys:
    // Up/Left = previous card, Down/Right = next card, Escape = cancel.
    if state.overlay_active && is_keydown {
        if input.vk_code == u32::from(VK_UP.0) || input.vk_code == u32::from(VK_LEFT.0) {
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabStep { reverse: true }),
                swallow_key: true,
                inject_win_mask: false,
            };
        }
        if input.vk_code == u32::from(VK_DOWN.0) || input.vk_code == u32::from(VK_RIGHT.0) {
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabStep { reverse: false }),
                swallow_key: true,
                inject_win_mask: false,
            };
        }
        if input.vk_code == u32::from(VK_ESCAPE.0) {
            state.overlay_active = false;
            state.commit_on_alt_release = false;
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabCancel),
                swallow_key: true,
                inject_win_mask: false,
            };
        }
    }

    HookDecision::PASS
}

/// Injects a single unassigned mask key (`0xFF`, `KEYEVENTF_KEYUP`) tagged with
/// [`LYCO_INJECTED_TAG`] exclusively when `Win+Tab` is swallowed, so Windows sees that `Win`
/// was used in a chord and does not flash Start Menu / Search when `LWin`/`RWin` is released
/// (including when the foreground window is a fullscreen game or elevated process).
fn inject_win_mask_key() {
    const VK_WIN_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xFF);
    let inputs = [INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_WIN_MASK,
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: LYCO_INJECTED_TAG,
            },
        },
    }];
    // SAFETY: `inputs` is a valid contiguous stack array of 1 `INPUT` struct.
    let _ = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

#[inline]
fn is_touchpad_diagnostic_vk(vk_code: u32) -> bool {
    vk_code == u32::from(VK_TAB.0)
        || vk_code == u32::from(VK_LWIN.0)
        || vk_code == u32::from(VK_RWIN.0)
        || vk_code == u32::from(VK_LMENU.0)
        || vk_code == u32::from(VK_RMENU.0)
        || vk_code == u32::from(VK_MENU.0)
        || vk_code == u32::from(VK_LEFT.0)
        || vk_code == u32::from(VK_RIGHT.0)
}

/// Ultra-lightweight `WH_KEYBOARD_LL` FFI callback wrapped in `catch_unwind`.
/// Performs zero I/O and zero allocations on normal physical keystrokes.
unsafe extern "system" fn low_level_keyboard_proc(
    ncode: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if ncode < 0 || (ncode as u32) != HC_ACTION || lparam.0 == 0 {
            // SAFETY: Forwards non-action hook codes directly down the Win32 hook chain.
            return unsafe { CallNextHookEx(None, ncode, wparam, lparam) };
        }

        let raw_hwnd = TARGET_OVERLAY_HWND.load(Ordering::Acquire);
        if raw_hwnd == 0 {
            return unsafe { CallNextHookEx(None, ncode, wparam, lparam) };
        }

        // SAFETY: For `WH_KEYBOARD_LL` with `HC_ACTION`, `lparam` points to a valid `KBDLLHOOKSTRUCT`.
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };

        // Bypass ONLY `lyco-shell`'s own `SendInput` events (`LYCO_INJECTED_TAG`).
        // Non-lyco injected events (e.g. Precision Touchpad 3-finger gestures) are processed below.
        if kb.dwExtraInfo == LYCO_INJECTED_TAG {
            return unsafe { CallNextHookEx(None, ncode, wparam, lparam) };
        }

        let msg = wparam.0 as u32;
        let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
        if is_injected && is_touchpad_diagnostic_vk(kb.vkCode) {
            let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            tracing::info!(
                vk_code = kb.vkCode,
                flags = kb.flags.0,
                injected = is_injected,
                is_down,
                dw_extra_info = kb.dwExtraInfo,
                "WH_KEYBOARD_LL non-lyco injected gesture/modifier key"
            );
        }

        let mut session = HookSessionState {
            alt_down: ALT_KEY_DOWN.load(Ordering::Relaxed),
            lwin_down: LWIN_KEY_DOWN.load(Ordering::Relaxed),
            rwin_down: RWIN_KEY_DOWN.load(Ordering::Relaxed),
            win_tab_swallow_up: WIN_TAB_SWALLOW_UP.load(Ordering::Relaxed),
            overlay_active: OVERLAY_ACTIVE.load(Ordering::Acquire),
            overview_active: OVERVIEW_ACTIVE.load(Ordering::Acquire),
            commit_on_alt_release: COMMIT_ON_ALT_RELEASE.load(Ordering::Acquire),
        };

        // Only query `GetAsyncKeyState` when `VK_TAB` is pressed to keep every other
        // keystroke on the system as close to zero cost as possible, while still catching
        // `Win+Tab` / `Alt+Tab` / 3-finger touchpad gestures even if a modifier keydown was
        // missed during a fullscreen game focus transition.
        let (shift_down, async_lwin_down, async_rwin_down, async_alt_down) =
            if kb.vkCode == u32::from(VK_TAB.0) {
                // SAFETY: Read-only Win32 key state bit queries.
                unsafe {
                    (
                        GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0,
                        GetAsyncKeyState(i32::from(VK_LWIN.0)) < 0,
                        GetAsyncKeyState(i32::from(VK_RWIN.0)) < 0,
                        GetAsyncKeyState(i32::from(VK_MENU.0)) < 0,
                    )
                }
            } else {
                (false, false, false, false)
            };

        let decision = evaluate_hook_key(
            &mut session,
            HookKeyInput {
                msg,
                vk_code: kb.vkCode,
                flags: kb.flags.0,
                extra_info: kb.dwExtraInfo,
                shift_down,
                async_lwin_down,
                async_rwin_down,
                async_alt_down,
                ctrl_down_with_shift: false,
            },
        );

        ALT_KEY_DOWN.store(session.alt_down, Ordering::Relaxed);
        LWIN_KEY_DOWN.store(session.lwin_down, Ordering::Relaxed);
        RWIN_KEY_DOWN.store(session.rwin_down, Ordering::Relaxed);
        WIN_TAB_SWALLOW_UP.store(session.win_tab_swallow_up, Ordering::Relaxed);
        OVERLAY_ACTIVE.store(session.overlay_active, Ordering::Release);
        COMMIT_ON_ALT_RELEASE.store(session.commit_on_alt_release, Ordering::Release);

        if decision.inject_win_mask {
            inject_win_mask_key();
        }

        if let Some(event) = decision.post_event {
            let target_hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
            let (msg_id, msg_wparam) = match event {
                SwitcherEvent::AltTabStep { reverse } => {
                    (WM_APP_ALTTAB_STEP, WPARAM(usize::from(reverse)))
                }
                SwitcherEvent::AltTabCommit => (WM_APP_ALTTAB_COMMIT, WPARAM(0)),
                SwitcherEvent::AltTabCancel => (WM_APP_ALTTAB_CANCEL, WPARAM(0)),
                SwitcherEvent::OverviewSuperClose => (WM_APP_ALTTAB_CANCEL, WPARAM(1)),
                SwitcherEvent::OverviewToggle => (WM_APP_ALTTAB_CANCEL, WPARAM(2)),
            };
            // SAFETY: Non-blocking asynchronous `PostMessageW` to the static overlay HWND.
            let _ = unsafe { PostMessageW(Some(target_hwnd), msg_id, msg_wparam, LPARAM(0)) };
        }

        if decision.swallow_key {
            LRESULT(1)
        } else {
            unsafe { CallNextHookEx(None, ncode, wparam, lparam) }
        }
    }));

    match outcome {
        Ok(res) => res,
        Err(_) => {
            // Never unwind across Win32 hook FFI; pass event through safely.
            unsafe { CallNextHookEx(None, ncode, wparam, lparam) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(msg: u32, vk: VIRTUAL_KEY, flags: u32) -> HookKeyInput {
        HookKeyInput {
            msg,
            vk_code: u32::from(vk.0),
            flags,
            extra_info: 0,
            shift_down: false,
            async_lwin_down: false,
            async_rwin_down: false,
            async_alt_down: false,
            ctrl_down_with_shift: false,
        }
    }

    #[test]
    fn bypasses_lyco_tagged_injected_events_but_intercepts_touchpad_injected_events() {
        let mut state = HookSessionState::default();

        // `lyco-shell`'s own `SendInput` carries `LYCO_INJECTED_TAG` -> bypassed untouched.
        let mut own_injected = key(WM_SYSKEYDOWN, VK_TAB, LLKHF_ALTDOWN.0 | LLKHF_INJECTED.0);
        own_injected.extra_info = LYCO_INJECTED_TAG;
        let d_own = evaluate_hook_key(&mut state, own_injected);
        assert_eq!(d_own, HookDecision::PASS);
        assert!(!state.overlay_active);

        // Windows Precision Touchpad 3-finger swipe (`LLKHF_INJECTED` with `dwExtraInfo = 0`) -> intercepted!
        let tp_alt_tab = key(WM_SYSKEYDOWN, VK_TAB, LLKHF_ALTDOWN.0 | LLKHF_INJECTED.0);
        let d_tp = evaluate_hook_key(&mut state, tp_alt_tab);
        assert_eq!(
            d_tp.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: false })
        );
        assert!(d_tp.swallow_key);
        assert!(state.overlay_active);
    }

    #[test]
    fn intercepts_alt_tab_left_right_and_commits_without_swallowing_alt_up() {
        let mut state = HookSessionState::default();

        // Alt down passes through
        let alt_down = evaluate_hook_key(&mut state, key(WM_SYSKEYDOWN, VK_LMENU, LLKHF_ALTDOWN.0));
        assert_eq!(alt_down, HookDecision::PASS);
        assert!(state.alt_down);

        // Tab down while Alt held -> forward step + swallowed
        let tab_fwd = evaluate_hook_key(&mut state, key(WM_SYSKEYDOWN, VK_TAB, LLKHF_ALTDOWN.0));
        assert_eq!(
            tab_fwd.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: false })
        );
        assert!(tab_fwd.swallow_key);
        assert!(state.overlay_active);
        assert!(state.commit_on_alt_release);

        // Left / Right arrows (including 3-finger horizontal swipe) step cards while Alt is held
        let right = evaluate_hook_key(
            &mut state,
            key(WM_SYSKEYDOWN, VK_RIGHT, LLKHF_ALTDOWN.0 | LLKHF_INJECTED.0),
        );
        assert_eq!(
            right.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: false })
        );
        assert!(right.swallow_key);

        let left = evaluate_hook_key(
            &mut state,
            key(WM_SYSKEYDOWN, VK_LEFT, LLKHF_ALTDOWN.0 | LLKHF_INJECTED.0),
        );
        assert_eq!(
            left.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: true })
        );
        assert!(left.swallow_key);

        // Shift + Tab down while Alt held -> reverse step + swallowed
        let mut shift_tab = key(WM_SYSKEYDOWN, VK_TAB, LLKHF_ALTDOWN.0);
        shift_tab.shift_down = true;
        let tab_rev = evaluate_hook_key(&mut state, shift_tab);
        assert_eq!(
            tab_rev.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: true })
        );
        assert!(tab_rev.swallow_key);

        // Releasing Alt -> posts AltTabCommit and MUST NOT swallow keyup
        let alt_up = evaluate_hook_key(&mut state, key(WM_KEYUP, VK_LMENU, 0));
        assert_eq!(alt_up.post_event, Some(SwitcherEvent::AltTabCommit));
        assert!(!alt_up.swallow_key);
        assert!(!state.overlay_active);
        assert!(!state.commit_on_alt_release);
    }

    #[test]
    fn intercepts_win_tab_suppresses_repeat_injects_mask_and_releases_win_cleanly() {
        let mut state = HookSessionState::default();

        // Win down in Hidden is NOT swallowed (preserves Win+E, Win+R, etc.)
        let win_down = evaluate_hook_key(&mut state, key(WM_KEYDOWN, VK_LWIN, 0));
        assert_eq!(win_down, HookDecision::PASS);
        assert!(state.lwin_down);

        // Initial Tab down while Win held -> toggles Overview, swallows Tab, injects 0xE8 mask
        let tab_down = evaluate_hook_key(&mut state, key(WM_KEYDOWN, VK_TAB, 0));
        assert_eq!(tab_down.post_event, Some(SwitcherEvent::OverviewToggle));
        assert!(tab_down.swallow_key);
        assert!(tab_down.inject_win_mask);
        assert!(state.win_tab_swallow_up);

        // Auto-repeat Tab down -> swallowed without re-toggling
        let tab_repeat = evaluate_hook_key(&mut state, key(WM_KEYDOWN, VK_TAB, 0));
        assert_eq!(tab_repeat.post_event, None);
        assert!(tab_repeat.swallow_key);
        assert!(!tab_repeat.inject_win_mask);

        // Paired Tab up -> swallowed
        let tab_up = evaluate_hook_key(&mut state, key(WM_KEYUP, VK_TAB, 0));
        assert_eq!(tab_up.post_event, None);
        assert!(tab_up.swallow_key);
        assert!(!state.win_tab_swallow_up);

        // Even if Overview already became active before LWin is released, LWin keyup passes
        // through cleanly so the Win modifier never sticks (Start Menu is already masked by 0xE8).
        state.overview_active = true;
        let win_up = evaluate_hook_key(&mut state, key(WM_KEYUP, VK_LWIN, 0));
        assert_eq!(win_up, HookDecision::PASS);
        assert!(!state.lwin_down);
    }

    #[test]
    fn handles_up_down_and_escape_cancel_without_committing_on_subsequent_alt_release() {
        let mut state = HookSessionState {
            alt_down: true,
            overlay_active: true,
            commit_on_alt_release: true,
            ..Default::default()
        };

        let up = evaluate_hook_key(&mut state, key(WM_SYSKEYDOWN, VK_UP, LLKHF_ALTDOWN.0));
        assert_eq!(
            up.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: true })
        );
        assert!(up.swallow_key);

        let down = evaluate_hook_key(&mut state, key(WM_SYSKEYDOWN, VK_DOWN, LLKHF_ALTDOWN.0));
        assert_eq!(
            down.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: false })
        );
        assert!(down.swallow_key);

        let esc = evaluate_hook_key(&mut state, key(WM_SYSKEYDOWN, VK_ESCAPE, LLKHF_ALTDOWN.0));
        assert_eq!(esc.post_event, Some(SwitcherEvent::AltTabCancel));
        assert!(esc.swallow_key);
        assert!(!state.overlay_active);
        assert!(!state.commit_on_alt_release);

        let alt_up = evaluate_hook_key(&mut state, key(WM_KEYUP, VK_LMENU, 0));
        assert_eq!(alt_up.post_event, None);
        assert!(!alt_up.swallow_key);
    }

    #[test]
    fn swallows_fresh_win_keys_and_closes_overview_on_lwin_when_overview_active() {
        let mut state = HookSessionState {
            overview_active: true,
            ..Default::default()
        };

        let lwin_down = evaluate_hook_key(&mut state, key(WM_KEYDOWN, VK_LWIN, 0));
        assert_eq!(lwin_down.post_event, Some(SwitcherEvent::OverviewSuperClose));
        assert!(lwin_down.swallow_key);

        let lwin_up = evaluate_hook_key(&mut state, key(WM_KEYUP, VK_LWIN, 0));
        assert_eq!(lwin_up.post_event, None);
        assert!(lwin_up.swallow_key);

        let rwin_down = evaluate_hook_key(&mut state, key(WM_KEYDOWN, VK_RWIN, 0));
        assert_eq!(rwin_down.post_event, None);
        assert!(rwin_down.swallow_key);
    }

    #[test]
    fn intercepts_win_tab_via_async_key_state_even_if_win_keydown_was_missed() {
        let mut state = HookSessionState::default();
        let mut tab_down = key(WM_KEYDOWN, VK_TAB, LLKHF_INJECTED.0);
        tab_down.async_lwin_down = true;

        let decision = evaluate_hook_key(&mut state, tab_down);
        assert_eq!(decision.post_event, Some(SwitcherEvent::OverviewToggle));
        assert!(decision.swallow_key);
        assert!(decision.inject_win_mask);
        assert!(state.lwin_down);
        assert!(state.win_tab_swallow_up);
    }
}
