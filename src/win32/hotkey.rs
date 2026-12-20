use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
    UnregisterHotKey, VK_Q, VK_SPACE,
};

pub const HOTKEY_ID_QUIT: i32 = 1;
pub const HOTKEY_ID_TOGGLE: i32 = 2;

/// High-level action triggered by a registered global hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    EmergencyQuit,
    ToggleOverlay,
}

impl HotkeyAction {
    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            HOTKEY_ID_QUIT => Some(Self::EmergencyQuit),
            HOTKEY_ID_TOGGLE => Some(Self::ToggleOverlay),
            _ => None,
        }
    }
}

/// RAII guard for a single thread-level Win32 `RegisterHotKey` registration.
struct RegisteredHotkey {
    id: i32,
    label: &'static str,
}

impl RegisteredHotkey {
    fn register(
        id: i32,
        modifiers: HOT_KEY_MODIFIERS,
        vk: u32,
        label: &'static str,
    ) -> Result<Self, String> {
        // SAFETY: `RegisterHotKey` with `None` binds the hotkey to the current thread's
        // Win32 message queue (`WM_HOTKEY`).
        unsafe { RegisterHotKey(None, id, modifiers, vk) }
            .map_err(|err| format!("failed to register hotkey `{label}` (id={id}): {err}"))?;

        tracing::info!(hotkey_id = id, hotkey = label, "Registered global hotkey");
        Ok(Self { id, label })
    }
}

impl Drop for RegisteredHotkey {
    fn drop(&mut self) {
        // SAFETY: Unregisters the thread hotkey registered on this same UI thread.
        if let Err(err) = unsafe { UnregisterHotKey(None, self.id) } {
            tracing::warn!(
                hotkey_id = self.id,
                hotkey = self.label,
                error = %err,
                "UnregisterHotKey returned an error during cleanup"
            );
        } else {
            tracing::debug!(
                hotkey_id = self.id,
                hotkey = self.label,
                "Unregistered global hotkey"
            );
        }
    }
}

/// Owns all global hotkeys for Milestone 1.1 via RAII guards.
/// If registering a later hotkey fails, any earlier hotkey is automatically unregistered.
pub struct HotkeyGuard {
    _quit: RegisteredHotkey,
    _toggle: RegisteredHotkey,
}

impl HotkeyGuard {
    pub fn register_all() -> Result<Self, String> {
        let chord = MOD_CONTROL | MOD_SHIFT | MOD_ALT | MOD_NOREPEAT;

        let quit = RegisteredHotkey::register(
            HOTKEY_ID_QUIT,
            chord,
            u32::from(VK_Q.0),
            "Ctrl+Shift+Alt+Q (Emergency Quit)",
        )?;
        let toggle = RegisteredHotkey::register(
            HOTKEY_ID_TOGGLE,
            chord,
            u32::from(VK_SPACE.0),
            "Ctrl+Shift+Alt+Space (Toggle Overlay)",
        )?;

        Ok(Self {
            _quit: quit,
            _toggle: toggle,
        })
    }
}
