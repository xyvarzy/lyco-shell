use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
    UnregisterHotKey, VK_BACK, VK_D, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_O, VK_OEM_MINUS,
    VK_OEM_PERIOD, VK_Q, VK_RETURN, VK_RIGHT, VK_S, VK_SPACE, VK_T, VK_UP,
};

pub const HOTKEY_ID_QUIT: i32 = 1;
pub const HOTKEY_ID_TOGGLE: i32 = 2;
pub const HOTKEY_ID_OVERVIEW: i32 = 3;
pub const HOTKEY_ID_STAGE_MANAGER: i32 = 4;
pub const HOTKEY_ID_DOCK_THEME: i32 = 5;
pub const HOTKEY_ID_TOGGLE_TASKBAR: i32 = 6;

pub const HOTKEY_ID_OVERVIEW_LEFT: i32 = 10;
pub const HOTKEY_ID_OVERVIEW_RIGHT: i32 = 11;
pub const HOTKEY_ID_OVERVIEW_UP: i32 = 12;
pub const HOTKEY_ID_OVERVIEW_DOWN: i32 = 13;
pub const HOTKEY_ID_OVERVIEW_CONFIRM: i32 = 14;
pub const HOTKEY_ID_OVERVIEW_CANCEL: i32 = 15;

/// Transient Overview live-search hotkey ID ranges (registered ONLY while Overview is active).
const HOTKEY_ID_SEARCH_LOWER_START: i32 = 100; // 100..=125 -> 'a'..='z'
const HOTKEY_ID_SEARCH_LOWER_END: i32 = 125;
const HOTKEY_ID_SEARCH_UPPER_START: i32 = 130; // 130..=155 -> 'A'..='Z'
const HOTKEY_ID_SEARCH_UPPER_END: i32 = 155;
const HOTKEY_ID_SEARCH_DIGIT_START: i32 = 160; // 160..=169 -> '0'..='9'
const HOTKEY_ID_SEARCH_DIGIT_END: i32 = 169;
const HOTKEY_ID_SEARCH_SPACE: i32 = 170;
const HOTKEY_ID_SEARCH_MINUS: i32 = 171;
const HOTKEY_ID_SEARCH_DOT: i32 = 172;
const HOTKEY_ID_SEARCH_BACKSPACE: i32 = 173;

/// High-level action triggered by a registered global hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    EmergencyQuit,
    ToggleOverlay,
    ToggleOverview,
    ToggleStageManager,
    CycleDockTheme,
    ToggleWindowsTaskbar,
    OverviewNavLeft,
    OverviewNavRight,
    OverviewNavUp,
    OverviewNavDown,
    OverviewConfirm,
    OverviewCancel,
    OverviewSearchChar(char),
    OverviewSearchBackspace,
}

impl HotkeyAction {
    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            HOTKEY_ID_QUIT => Some(Self::EmergencyQuit),
            HOTKEY_ID_TOGGLE => Some(Self::ToggleOverlay),
            HOTKEY_ID_OVERVIEW => Some(Self::ToggleOverview),
            HOTKEY_ID_STAGE_MANAGER => Some(Self::ToggleStageManager),
            HOTKEY_ID_DOCK_THEME => Some(Self::CycleDockTheme),
            HOTKEY_ID_TOGGLE_TASKBAR => Some(Self::ToggleWindowsTaskbar),
            HOTKEY_ID_OVERVIEW_LEFT => Some(Self::OverviewNavLeft),
            HOTKEY_ID_OVERVIEW_RIGHT => Some(Self::OverviewNavRight),
            HOTKEY_ID_OVERVIEW_UP => Some(Self::OverviewNavUp),
            HOTKEY_ID_OVERVIEW_DOWN => Some(Self::OverviewNavDown),
            HOTKEY_ID_OVERVIEW_CONFIRM => Some(Self::OverviewConfirm),
            HOTKEY_ID_OVERVIEW_CANCEL => Some(Self::OverviewCancel),
            HOTKEY_ID_SEARCH_LOWER_START..=HOTKEY_ID_SEARCH_LOWER_END => {
                Some(Self::OverviewSearchChar(
                    (b'a' + (id - HOTKEY_ID_SEARCH_LOWER_START) as u8) as char,
                ))
            }
            HOTKEY_ID_SEARCH_UPPER_START..=HOTKEY_ID_SEARCH_UPPER_END => {
                Some(Self::OverviewSearchChar(
                    (b'A' + (id - HOTKEY_ID_SEARCH_UPPER_START) as u8) as char,
                ))
            }
            HOTKEY_ID_SEARCH_DIGIT_START..=HOTKEY_ID_SEARCH_DIGIT_END => {
                Some(Self::OverviewSearchChar(
                    (b'0' + (id - HOTKEY_ID_SEARCH_DIGIT_START) as u8) as char,
                ))
            }
            HOTKEY_ID_SEARCH_SPACE => Some(Self::OverviewSearchChar(' ')),
            HOTKEY_ID_SEARCH_MINUS => Some(Self::OverviewSearchChar('-')),
            HOTKEY_ID_SEARCH_DOT => Some(Self::OverviewSearchChar('.')),
            HOTKEY_ID_SEARCH_BACKSPACE => Some(Self::OverviewSearchBackspace),
            _ => None,
        }
    }
}

/// RAII guard for a single thread-level Win32 `RegisterHotKey` registration.
struct RegisteredHotkey {
    id: i32,
    label: &'static str,
    log_lifecycle: bool,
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
        Ok(Self {
            id,
            label,
            log_lifecycle: true,
        })
    }

    fn register_quiet(id: i32, modifiers: HOT_KEY_MODIFIERS, vk: u32) -> Option<Self> {
        // SAFETY: Registers a transient thread-level hotkey while Overview is open.
        unsafe { RegisterHotKey(None, id, modifiers, vk) }.ok()?;
        Some(Self {
            id,
            label: "Overview transient hotkey",
            log_lifecycle: false,
        })
    }
}

impl Drop for RegisteredHotkey {
    fn drop(&mut self) {
        // SAFETY: Unregisters the thread hotkey registered on this same UI thread.
        if let Err(err) = unsafe { UnregisterHotKey(None, self.id) } {
            if self.log_lifecycle {
                tracing::warn!(
                    hotkey_id = self.id,
                    hotkey = self.label,
                    error = %err,
                    "UnregisterHotKey returned an error during cleanup"
                );
            }
        } else if self.log_lifecycle {
            tracing::debug!(
                hotkey_id = self.id,
                hotkey = self.label,
                "Unregistered global hotkey"
            );
        }
    }
}

/// Owns all persistent global hotkeys via RAII guards.
/// If registering a later hotkey fails, any earlier hotkey is automatically unregistered.
pub struct HotkeyGuard {
    _quit: RegisteredHotkey,
    _toggle: RegisteredHotkey,
    _overview: RegisteredHotkey,
    _stage_manager: RegisteredHotkey,
    _dock_theme: RegisteredHotkey,
    _toggle_taskbar: RegisteredHotkey,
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
        let overview = RegisteredHotkey::register(
            HOTKEY_ID_OVERVIEW,
            chord,
            u32::from(VK_O.0),
            "Ctrl+Shift+Alt+O (Toggle Overview)",
        )?;
        let stage_manager = RegisteredHotkey::register(
            HOTKEY_ID_STAGE_MANAGER,
            chord,
            u32::from(VK_S.0),
            "Ctrl+Shift+Alt+S (Toggle Stage Manager Mode)",
        )?;
        let dock_theme = RegisteredHotkey::register(
            HOTKEY_ID_DOCK_THEME,
            chord,
            u32::from(VK_D.0),
            "Ctrl+Shift+Alt+D (Cycle Dock Theme)",
        )?;
        let toggle_taskbar = RegisteredHotkey::register(
            HOTKEY_ID_TOGGLE_TASKBAR,
            chord,
            u32::from(VK_T.0),
            "Ctrl+Shift+Alt+T (Toggle Native Windows Taskbar)",
        )?;

        Ok(Self {
            _quit: quit,
            _toggle: toggle,
            _overview: overview,
            _stage_manager: stage_manager,
            _dock_theme: dock_theme,
            _toggle_taskbar: toggle_taskbar,
        })
    }
}

/// Temporary RAII guard registering keyboard navigation (`Arrow*`, `Enter`, `Esc`) and live
/// search typing keys (`A-Z`, `Shift+A-Z`, `0-9`, `Space`, `-`, `.`, `Backspace`) ONLY while
/// Overview is open. Dropping this guard immediately restores all keys to normal apps.
pub struct OverviewNavHotkeysGuard {
    guards: Vec<RegisteredHotkey>,
}

impl OverviewNavHotkeysGuard {
    pub fn register() -> Self {
        let no_mods = HOT_KEY_MODIFIERS(0);
        let shift_mod = MOD_SHIFT;
        let no_repeat = MOD_NOREPEAT;
        let mut guards = Vec::with_capacity(76);

        let mut push = |id: i32, mods: HOT_KEY_MODIFIERS, vk: u32| {
            if let Some(g) = RegisteredHotkey::register_quiet(id, mods, vk) {
                guards.push(g);
            }
        };

        // 2D grid navigation + confirm/cancel
        push(HOTKEY_ID_OVERVIEW_LEFT, no_mods, u32::from(VK_LEFT.0));
        push(HOTKEY_ID_OVERVIEW_RIGHT, no_mods, u32::from(VK_RIGHT.0));
        push(HOTKEY_ID_OVERVIEW_UP, no_mods, u32::from(VK_UP.0));
        push(HOTKEY_ID_OVERVIEW_DOWN, no_mods, u32::from(VK_DOWN.0));
        push(HOTKEY_ID_OVERVIEW_CONFIRM, no_repeat, u32::from(VK_RETURN.0));
        push(HOTKEY_ID_OVERVIEW_CANCEL, no_repeat, u32::from(VK_ESCAPE.0));

        // Live search typing: A-Z (plain + Shift), 0-9, Space, '-', '.', Backspace
        for offset in 0..26i32 {
            let vk = u32::from(b'A') + (offset as u32);
            push(HOTKEY_ID_SEARCH_LOWER_START + offset, no_mods, vk);
            push(HOTKEY_ID_SEARCH_UPPER_START + offset, shift_mod, vk);
        }
        for offset in 0..10i32 {
            let vk = u32::from(b'0') + (offset as u32);
            push(HOTKEY_ID_SEARCH_DIGIT_START + offset, no_mods, vk);
        }
        push(HOTKEY_ID_SEARCH_SPACE, no_mods, u32::from(VK_SPACE.0));
        push(HOTKEY_ID_SEARCH_MINUS, no_mods, u32::from(VK_OEM_MINUS.0));
        push(HOTKEY_ID_SEARCH_DOT, no_mods, u32::from(VK_OEM_PERIOD.0));
        push(HOTKEY_ID_SEARCH_BACKSPACE, no_mods, u32::from(VK_BACK.0));

        tracing::debug!(
            registered = guards.len(),
            "Armed transient Overview navigation & live-search hotkeys"
        );
        Self { guards }
    }
}

impl Drop for OverviewNavHotkeysGuard {
    fn drop(&mut self) {
        let count = self.guards.len();
        self.guards.clear();
        tracing::debug!(
            unregistered = count,
            "Released transient Overview navigation & live-search hotkeys"
        );
    }
}
