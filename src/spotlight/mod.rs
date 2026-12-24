pub mod actions;
pub mod indexer;
pub mod search;

// Separate Spotlight overlay window (`window.rs`) is disabled:
// Spotlight now morphs directly inside `lyco-notch` (`NotchMode::Spotlight`).

use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_SPACE,
};

/// Parses hotkey strings such as `"alt+space"`, `"ctrl+space"`, `"ctrl+alt+k"`, `"win+space"`.
pub fn parse_hotkey_spec(spec: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk: Option<u32> = None;

    for raw_part in spec.split('+') {
        let token = raw_part.trim().to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        match token.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" => mods |= MOD_WIN,
            "space" => vk = Some(VK_SPACE.0 as u32),
            single if single.len() == 1 => {
                let b = single.as_bytes()[0];
                if b.is_ascii_alphanumeric() {
                    vk = Some(b.to_ascii_uppercase() as u32);
                }
            }
            _ => {}
        }
    }

    let key = vk?;
    if mods == MOD_NOREPEAT {
        return None;
    }
    Some((mods, key))
}
