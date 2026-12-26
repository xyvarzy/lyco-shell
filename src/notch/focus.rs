use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, HWND_TOPMOST, IsIconic, IsWindow,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    WS_EX_NOACTIVATE, WS_EX_TOPMOST,
};

/// Coordinates Win32 activation styles and foreground focus handoff for `lyco-notch`.
///
/// In passive modes (`Compact`, `MediaExpanded`), `WS_EX_NOACTIVATE` remains set so hover/clicks
/// never steal focus from the user's active window. When entering an active mode (`Spotlight`),
/// `WS_EX_NOACTIVATE` is temporarily cleared and restored cleanly on exit without focus bounce.
pub struct FocusManager {
    notch_hwnd: HWND,
    prev_foreground: Option<HWND>,
    active: bool,
}

impl FocusManager {
    pub fn new(notch_hwnd: HWND) -> Self {
        Self {
            notch_hwnd,
            prev_foreground: None,
            active: false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Captures the prior foreground window, removes `WS_EX_NOACTIVATE`, and focuses the notch.
    pub fn enter_active_mode(&mut self) {
        let current_fg = unsafe { GetForegroundWindow() };
        if !current_fg.is_invalid()
            && current_fg != self.notch_hwnd
            && unsafe { IsWindow(Some(current_fg)) }.as_bool()
        {
            self.prev_foreground = Some(current_fg);
        } else if !self.active {
            self.prev_foreground = None;
        }

        self.active = true;

        if !self.notch_hwnd.is_invalid() {
            let ex_style = unsafe { GetWindowLongPtrW(self.notch_hwnd, GWL_EXSTYLE) };
            let cleared = (ex_style & !(WS_EX_NOACTIVATE.0 as isize)) | (WS_EX_TOPMOST.0 as isize);
            unsafe { SetWindowLongPtrW(self.notch_hwnd, GWL_EXSTYLE, cleared) };
            let _ = unsafe {
                SetWindowPos(
                    self.notch_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
            let _ = unsafe { SetForegroundWindow(self.notch_hwnd) };
            let _ = unsafe { SetFocus(Some(self.notch_hwnd)) };
        }
    }

    /// Restores `WS_EX_NOACTIVATE` on the notch window.
    ///
    /// When `restore_previous == true` (e.g. `Esc` or programmatic close), returns foreground
    /// focus to `prev_foreground` if still valid and not minimized. When `restore_previous == false`
    /// (e.g. `WM_ACTIVATE` `WA_INACTIVE` after user clicked another window), leaves focus untouched.
    pub fn exit_active_mode(&mut self, restore_previous: bool) {
        let was_active = self.active;
        self.active = false;
        let prev = self.prev_foreground.take();

        if !self.notch_hwnd.is_invalid() {
            let ex_style = unsafe { GetWindowLongPtrW(self.notch_hwnd, GWL_EXSTYLE) };
            let passive = ex_style | (WS_EX_NOACTIVATE.0 as isize) | (WS_EX_TOPMOST.0 as isize);
            unsafe { SetWindowLongPtrW(self.notch_hwnd, GWL_EXSTYLE, passive) };
            let _ = unsafe {
                SetWindowPos(
                    self.notch_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }

        if was_active && restore_previous {
            if let Some(prev_hwnd) = prev {
                if !prev_hwnd.is_invalid()
                    && prev_hwnd != self.notch_hwnd
                    && unsafe { IsWindow(Some(prev_hwnd)) }.as_bool()
                    && !unsafe { IsIconic(prev_hwnd) }.as_bool()
                {
                    let _ = unsafe { SetForegroundWindow(prev_hwnd) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::HWND;

    use super::FocusManager;

    #[test]
    fn focus_manager_tracks_active_state_with_null_hwnd_safely() {
        let mut fm = FocusManager::new(HWND::default());
        assert!(!fm.is_active());

        fm.enter_active_mode();
        assert!(fm.is_active());

        fm.exit_active_mode(false);
        assert!(!fm.is_active());
    }
}
