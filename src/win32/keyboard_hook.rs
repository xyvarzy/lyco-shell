use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_DOWN, VK_ESCAPE, VK_LMENU, VK_LWIN, VK_MENU, VK_RMENU, VK_RWIN, VK_SHIFT,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_INJECTED, PostMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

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

/// High-level switcher interaction events decoded from custom `WM_APP_ALTTAB_*` messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitcherEvent {
    /// Advance selection (`reverse == false` for Next/Down, `reverse == true` for Prev/Up).
    AltTabStep { reverse: bool },
    /// `Alt` was released while an Alt+Tab session was active: focus selected window & close.
    AltTabCommit,
    /// `Esc` was pressed while the switcher was active: close without changing focus.
    AltTabCancel,
    /// `VK_LWIN` (`Super`) was pressed while Overview was active: close Overview smoothly while
    /// swallowing the Windows key so Start Menu never opens.
    OverviewSuperClose,
}

impl SwitcherEvent {
    pub const fn decode_message(message: u32, wparam: WPARAM) -> Option<Self> {
        match message {
            WM_APP_ALTTAB_STEP => Some(Self::AltTabStep {
                reverse: wparam.0 != 0,
            }),
            WM_APP_ALTTAB_COMMIT => Some(Self::AltTabCommit),
            WM_APP_ALTTAB_CANCEL => {
                if wparam.0 != 0 {
                    Some(Self::OverviewSuperClose)
                } else {
                    Some(Self::AltTabCancel)
                }
            }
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
    shift_down: bool,
    ctrl_down_with_shift: bool,
}

/// Pure state snapshot mutated by [`evaluate_hook_key`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct HookSessionState {
    alt_down: bool,
    overlay_active: bool,
    overview_active: bool,
    commit_on_alt_release: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HookDecision {
    post_event: Option<SwitcherEvent>,
    swallow_key: bool,
}

/// Pure, allocation-free state transition function for `WH_KEYBOARD_LL`.
fn evaluate_hook_key(state: &mut HookSessionState, input: HookKeyInput) -> HookDecision {
    // Always ignore injected synthetic keystrokes.
    if (input.flags & LLKHF_INJECTED.0) != 0 {
        return HookDecision {
            post_event: None,
            swallow_key: false,
        };
    }

    let is_keydown = input.msg == WM_KEYDOWN || input.msg == WM_SYSKEYDOWN;
    let is_keyup = input.msg == WM_KEYUP || input.msg == WM_SYSKEYUP;

    // While Overview is active (`OpeningOverview`, `Overview`, or `ClosingOverview`), swallow
    // both `VK_LWIN` and `VK_RWIN` (keydown + keyup) so Windows Start Menu never pops up.
    // Pressing `VK_LWIN` also closes Overview smoothly like GNOME's Super key.
    if state.overview_active {
        let is_lwin = input.vk_code == u32::from(VK_LWIN.0);
        let is_rwin = input.vk_code == u32::from(VK_RWIN.0);
        if is_lwin || is_rwin {
            let post_event = if is_lwin && is_keydown {
                Some(SwitcherEvent::OverviewSuperClose)
            } else {
                None
            };
            return HookDecision {
                post_event,
                swallow_key: true,
            };
        }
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
                };
            }
        }
        return HookDecision {
            post_event: None,
            swallow_key: false,
        };
    }

    let alt_held = (input.flags & LLKHF_ALTDOWN.0) != 0 || state.alt_down;

    // Alt + Tab (or Alt + Shift + Tab) keydown -> step switcher and swallow native Alt+Tab.
    // Note: Do not intercept if Ctrl+Shift+Alt chord is held (preserves emergency/test hotkeys).
    if input.vk_code == u32::from(VK_TAB.0) {
        if is_keydown && alt_held && !input.ctrl_down_with_shift {
            state.overlay_active = true;
            state.commit_on_alt_release = true;
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabStep {
                    reverse: input.shift_down,
                }),
                swallow_key: true,
            };
        }
        if is_keyup && state.commit_on_alt_release {
            // Swallow paired Tab keyup of an intercepted Alt+Tab press.
            return HookDecision {
                post_event: None,
                swallow_key: true,
            };
        }
    }

    // Active switcher navigation keys: Up, Down, Escape.
    if state.overlay_active && is_keydown {
        if input.vk_code == u32::from(VK_UP.0) {
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabStep { reverse: true }),
                swallow_key: true,
            };
        }
        if input.vk_code == u32::from(VK_DOWN.0) {
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabStep { reverse: false }),
                swallow_key: true,
            };
        }
        if input.vk_code == u32::from(VK_ESCAPE.0) {
            state.overlay_active = false;
            state.commit_on_alt_release = false;
            return HookDecision {
                post_event: Some(SwitcherEvent::AltTabCancel),
                swallow_key: true,
            };
        }
    }

    HookDecision {
        post_event: None,
        swallow_key: false,
    }
}

/// Ultra-lightweight `WH_KEYBOARD_LL` FFI callback wrapped in `catch_unwind`.
/// Performs zero I/O, zero allocations, and zero logging on normal execution paths.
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

        // Immediately forward injected input (e.g. `SendInput` Win+Ctrl+Left/Right/D for Virtual
        // Desktop switching) straight to `CallNextHookEx` so our Win-key guard never blocks it.
        if (kb.flags.0 & LLKHF_INJECTED.0) != 0 {
            return unsafe { CallNextHookEx(None, ncode, wparam, lparam) };
        }

        let mut session = HookSessionState {
            alt_down: ALT_KEY_DOWN.load(Ordering::Relaxed),
            overlay_active: OVERLAY_ACTIVE.load(Ordering::Acquire),
            overview_active: OVERVIEW_ACTIVE.load(Ordering::Acquire),
            commit_on_alt_release: COMMIT_ON_ALT_RELEASE.load(Ordering::Acquire),
        };

        // Only query `GetAsyncKeyState(VK_SHIFT)` when `VK_TAB` is pressed to keep every other
        // keystroke on the system as close to zero cost as possible.
        let shift_down = if kb.vkCode == u32::from(VK_TAB.0) {
            // SAFETY: Single Win32 key state bit read.
            unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0 }
        } else {
            false
        };

        let decision = evaluate_hook_key(
            &mut session,
            HookKeyInput {
                msg: wparam.0 as u32,
                vk_code: kb.vkCode,
                flags: kb.flags.0,
                shift_down,
                ctrl_down_with_shift: false,
            },
        );

        ALT_KEY_DOWN.store(session.alt_down, Ordering::Relaxed);
        OVERLAY_ACTIVE.store(session.overlay_active, Ordering::Release);
        COMMIT_ON_ALT_RELEASE.store(session.commit_on_alt_release, Ordering::Release);

        if let Some(event) = decision.post_event {
            let target_hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
            let (msg_id, msg_wparam) = match event {
                SwitcherEvent::AltTabStep { reverse } => {
                    (WM_APP_ALTTAB_STEP, WPARAM(usize::from(reverse)))
                }
                SwitcherEvent::AltTabCommit => (WM_APP_ALTTAB_COMMIT, WPARAM(0)),
                SwitcherEvent::AltTabCancel => (WM_APP_ALTTAB_CANCEL, WPARAM(0)),
                SwitcherEvent::OverviewSuperClose => (WM_APP_ALTTAB_CANCEL, WPARAM(1)),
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

    #[test]
    fn ignores_injected_events() {
        let mut state = HookSessionState::default();
        let decision = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_SYSKEYDOWN,
                vk_code: u32::from(VK_TAB.0),
                flags: LLKHF_ALTDOWN.0 | LLKHF_INJECTED.0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(decision.post_event, None);
        assert!(!decision.swallow_key);
        assert!(!state.overlay_active);
    }

    #[test]
    fn intercepts_alt_tab_and_alt_shift_tab_then_commits_without_swallowing_alt_up() {
        let mut state = HookSessionState::default();

        // Alt down passes through
        let alt_down = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_SYSKEYDOWN,
                vk_code: u32::from(VK_LMENU.0),
                flags: LLKHF_ALTDOWN.0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(alt_down.post_event, None);
        assert!(!alt_down.swallow_key);
        assert!(state.alt_down);

        // Tab down while Alt held -> forward step + swallowed
        let tab_fwd = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_SYSKEYDOWN,
                vk_code: u32::from(VK_TAB.0),
                flags: LLKHF_ALTDOWN.0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(
            tab_fwd.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: false })
        );
        assert!(tab_fwd.swallow_key);
        assert!(state.overlay_active);
        assert!(state.commit_on_alt_release);

        // Shift + Tab down while Alt held -> reverse step + swallowed
        let tab_rev = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_SYSKEYDOWN,
                vk_code: u32::from(VK_TAB.0),
                flags: LLKHF_ALTDOWN.0,
                shift_down: true,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(
            tab_rev.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: true })
        );
        assert!(tab_rev.swallow_key);

        // Releasing Alt -> posts AltTabCommit and MUST NOT swallow keyup
        let alt_up = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_KEYUP,
                vk_code: u32::from(VK_LMENU.0),
                flags: 0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(alt_up.post_event, Some(SwitcherEvent::AltTabCommit));
        assert!(!alt_up.swallow_key);
        assert!(!state.overlay_active);
        assert!(!state.commit_on_alt_release);
    }

    #[test]
    fn handles_up_down_and_escape_cancel_without_committing_on_subsequent_alt_release() {
        let mut state = HookSessionState {
            alt_down: true,
            overlay_active: true,
            overview_active: false,
            commit_on_alt_release: true,
        };

        let up = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_SYSKEYDOWN,
                vk_code: u32::from(VK_UP.0),
                flags: LLKHF_ALTDOWN.0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(
            up.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: true })
        );
        assert!(up.swallow_key);

        let down = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_SYSKEYDOWN,
                vk_code: u32::from(VK_DOWN.0),
                flags: LLKHF_ALTDOWN.0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(
            down.post_event,
            Some(SwitcherEvent::AltTabStep { reverse: false })
        );
        assert!(down.swallow_key);

        // Escape cancels and disarms commit_on_alt_release
        let esc = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_SYSKEYDOWN,
                vk_code: u32::from(VK_ESCAPE.0),
                flags: LLKHF_ALTDOWN.0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(esc.post_event, Some(SwitcherEvent::AltTabCancel));
        assert!(esc.swallow_key);
        assert!(!state.overlay_active);
        assert!(!state.commit_on_alt_release);

        // Releasing Alt after Esc must NOT fire AltTabCommit
        let alt_up = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_KEYUP,
                vk_code: u32::from(VK_LMENU.0),
                flags: 0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(alt_up.post_event, None);
        assert!(!alt_up.swallow_key);
    }

    #[test]
    fn swallows_win_keys_and_closes_overview_on_lwin_when_overview_active() {
        let mut state = HookSessionState {
            alt_down: false,
            overlay_active: false,
            overview_active: true,
            commit_on_alt_release: false,
        };

        let lwin_down = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_KEYDOWN,
                vk_code: u32::from(VK_LWIN.0),
                flags: 0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(lwin_down.post_event, Some(SwitcherEvent::OverviewSuperClose));
        assert!(lwin_down.swallow_key);

        let lwin_up = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_KEYUP,
                vk_code: u32::from(VK_LWIN.0),
                flags: 0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(lwin_up.post_event, None);
        assert!(lwin_up.swallow_key);

        let rwin_down = evaluate_hook_key(
            &mut state,
            HookKeyInput {
                msg: WM_KEYDOWN,
                vk_code: u32::from(VK_RWIN.0),
                flags: 0,
                shift_down: false,
                ctrl_down_with_shift: false,
            },
        );
        assert_eq!(rwin_down.post_event, None);
        assert!(rwin_down.swallow_key);
    }
}
