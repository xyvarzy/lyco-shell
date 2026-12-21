use std::mem::size_of;
use std::thread;
use std::time::Duration;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_BINARY, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
    RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_LCONTROL, VK_LEFT, VK_LWIN, VK_RIGHT,
};
use windows::core::{PCWSTR, PWSTR};

use crate::win32::keyboard_hook::LYCO_INJECTED_TAG;

const VD_ROOT_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";
const VD_DESKTOPS_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops\\Desktops";
const SESSION_INFO_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\SessionInfo";

/// Delay between multi-hop `Win+Ctrl+Left/Right` chords so Explorer processes every step cleanly.
const MULTI_HOP_SWITCH_DELAY_MS: u64 = 20;

/// Metadata for a single Windows Virtual Desktop read from Registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualDesktopInfo {
    pub guid: [u8; 16],
    pub name: String,
    pub name_utf16: Vec<u16>,
}

impl VirtualDesktopInfo {
    fn new(guid: [u8; 16], name: String) -> Self {
        let name_utf16 = name.encode_utf16().collect();
        Self {
            guid,
            name,
            name_utf16,
        }
    }
}

/// Snapshot of all Windows Virtual Desktops and the currently active desktop index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualDesktopState {
    pub desktops: Vec<VirtualDesktopInfo>,
    pub active_index: usize,
}

impl Default for VirtualDesktopState {
    fn default() -> Self {
        Self::fallback_single()
    }
}

impl VirtualDesktopState {
    pub fn fallback_single() -> Self {
        Self {
            desktops: vec![VirtualDesktopInfo::new([0u8; 16], "Desktop 1".to_owned())],
            active_index: 0,
        }
    }
}

/// RAII wrapper ensuring opened Registry `HKEY` handles are always closed via `RegCloseKey`.
struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Closes a handle opened by `RegOpenKeyExW`.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_hkcu_read(subkey: &str) -> Option<RegKeyGuard> {
    let wide = to_wide_null(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: `wide` is NUL-terminated; `hkey` receives the opened handle on success.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if status.is_ok() {
        Some(RegKeyGuard(hkey))
    } else {
        None
    }
}

fn read_reg_binary(key: &RegKeyGuard, value_name: &str) -> Option<Vec<u8>> {
    let wide_name = to_wide_null(value_name);
    let mut reg_type = REG_VALUE_TYPE::default();
    let mut byte_len: u32 = 0;

    // SAFETY: Queries required buffer size for `value_name`.
    let probe = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        )
    };
    if !probe.is_ok() || reg_type != REG_BINARY || byte_len == 0 {
        return None;
    }

    let mut data = vec![0u8; byte_len as usize];
    // SAFETY: `data` has exact capacity `byte_len`.
    let read = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(data.as_mut_ptr()),
            Some(&mut byte_len),
        )
    };
    if !read.is_ok() || reg_type != REG_BINARY {
        return None;
    }
    data.truncate(byte_len as usize);
    Some(data)
}

fn read_reg_string(key: &RegKeyGuard, value_name: &str) -> Option<String> {
    let wide_name = to_wide_null(value_name);
    let mut reg_type = REG_VALUE_TYPE::default();
    let mut byte_len: u32 = 0;

    // SAFETY: Queries required buffer size for string value.
    let probe = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        )
    };
    if !probe.is_ok() || reg_type != REG_SZ || byte_len < 2 {
        return None;
    }

    let mut raw = vec![0u8; byte_len as usize];
    // SAFETY: `raw` has capacity `byte_len`.
    let read = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(raw.as_mut_ptr()),
            Some(&mut byte_len),
        )
    };
    if !read.is_ok() || reg_type != REG_SZ {
        return None;
    }
    raw.truncate(byte_len as usize);

    let mut units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    let trimmed = String::from_utf16_lossy(&units).trim().to_owned();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Formats a 16-byte Windows little-endian GUID into `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub fn format_guid_braced(bytes: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        d1,
        d2,
        d3,
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

/// Parses a `VirtualDesktopIDs` binary blob into 16-byte GUID slices.
pub fn parse_desktop_guids(blob: &[u8]) -> Vec<[u8; 16]> {
    blob.chunks_exact(16)
        .map(|chunk| {
            let mut guid = [0u8; 16];
            guid.copy_from_slice(chunk);
            guid
        })
        .collect()
}

/// Searches `HKCU\...\Explorer\SessionInfo\<SessionId>\VirtualDesktops\CurrentVirtualDesktop`
/// as a fallback when `CurrentVirtualDesktop` is not stored directly under `VirtualDesktops`.
fn read_current_desktop_from_session_info() -> Option<[u8; 16]> {
    let session_root = open_hkcu_read(SESSION_INFO_SUBKEY)?;
    let mut index: u32 = 0;

    loop {
        let mut name_buf = [0u16; 128];
        let mut name_len = name_buf.len() as u32;
        // SAFETY: Enumerates subkeys of `SessionInfo` into `name_buf`.
        let status = unsafe {
            RegEnumKeyExW(
                session_root.0,
                index,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
        };
        if !status.is_ok() {
            break;
        }
        index += 1;

        let session_id = String::from_utf16_lossy(&name_buf[..(name_len as usize)]);
        let subkey = format!("{SESSION_INFO_SUBKEY}\\{session_id}\\VirtualDesktops");
        if let Some(vd_key) = open_hkcu_read(&subkey) {
            if let Some(bytes) = read_reg_binary(&vd_key, "CurrentVirtualDesktop") {
                if bytes.len() == 16 {
                    let mut guid = [0u8; 16];
                    guid.copy_from_slice(&bytes);
                    return Some(guid);
                }
            }
        }
    }

    None
}

/// Reads the current list of Windows Virtual Desktops, custom names, and `active_index`
/// from `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops`.
pub fn query_virtual_desktops() -> VirtualDesktopState {
    let Some(root) = open_hkcu_read(VD_ROOT_SUBKEY) else {
        return VirtualDesktopState::fallback_single();
    };

    let guids = read_reg_binary(&root, "VirtualDesktopIDs")
        .map(|blob| parse_desktop_guids(&blob))
        .unwrap_or_default();

    if guids.is_empty() {
        return VirtualDesktopState::fallback_single();
    }

    let current_guid: Option<[u8; 16]> = read_reg_binary(&root, "CurrentVirtualDesktop")
        .and_then(|bytes| {
            if bytes.len() == 16 {
                let mut g = [0u8; 16];
                g.copy_from_slice(&bytes);
                Some(g)
            } else {
                None
            }
        })
        .or_else(read_current_desktop_from_session_info);

    let active_index = current_guid
        .and_then(|cur| guids.iter().position(|g| g == &cur))
        .unwrap_or(0);

    let desktops: Vec<VirtualDesktopInfo> = guids
        .into_iter()
        .enumerate()
        .map(|(idx, guid)| {
            let guid_str = format_guid_braced(&guid);
            let subkey = format!("{VD_DESKTOPS_SUBKEY}\\{guid_str}");
            let custom_name = open_hkcu_read(&subkey).and_then(|k| read_reg_string(&k, "Name"));
            let name = custom_name.unwrap_or_else(|| format!("Desktop {}", idx + 1));
            VirtualDesktopInfo::new(guid, name)
        })
        .collect();

    VirtualDesktopState {
        desktops,
        active_index,
    }
}

#[inline]
fn make_key_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: LYCO_INJECTED_TAG,
            },
        },
    }
}

fn send_win_ctrl_chord(key: VIRTUAL_KEY, key_extended: bool) {
    if crate::win32::enum_windows::is_foreground_fullscreen_game_or_elevated() {
        tracing::debug!(
            vk = key.0,
            "Suppressed Virtual Desktop SendInput while foreground is a fullscreen game or elevated process"
        );
        return;
    }

    let key_down_flags = if key_extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    let key_up_flags = key_down_flags | KEYEVENTF_KEYUP;

    let inputs = [
        make_key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY),
        make_key_input(VK_LCONTROL, KEYBD_EVENT_FLAGS(0)),
        make_key_input(key, key_down_flags),
        make_key_input(key, key_up_flags),
        make_key_input(VK_LCONTROL, KEYEVENTF_KEYUP),
        make_key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
    ];

    // SAFETY: `inputs` is a valid contiguous stack array of `INPUT` structs.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        tracing::warn!(
            sent,
            expected = inputs.len(),
            vk = key.0,
            "SendInput did not inject all Virtual Desktop chord events"
        );
    }
}

/// Switches Windows Virtual Desktop from `current_idx` to `target_idx` by injecting
/// `Win + Ctrl + Right` (if `target > current`) or `Win + Ctrl + Left` (if `target < current`)
/// `abs(target - current)` times.
pub fn switch_desktop(current_idx: usize, target_idx: usize) {
    if current_idx == target_idx {
        return;
    }
    let steps = current_idx.abs_diff(target_idx);
    let arrow = if target_idx > current_idx {
        VK_RIGHT
    } else {
        VK_LEFT
    };
    tracing::info!(
        current_idx,
        target_idx,
        steps,
        "Switching Windows Virtual Desktop via SendInput"
    );
    for step in 0..steps {
        send_win_ctrl_chord(arrow, true);
        if step + 1 < steps {
            thread::sleep(Duration::from_millis(MULTI_HOP_SWITCH_DELAY_MS));
        }
    }
}

/// Creates a new Windows Virtual Desktop by injecting `Win + Ctrl + D`.
pub fn create_desktop() {
    tracing::info!("Creating new Windows Virtual Desktop via SendInput (Win+Ctrl+D)");
    send_win_ctrl_chord(VIRTUAL_KEY(u16::from(b'D')), false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_little_endian_guid_with_braces() {
        let bytes: [u8; 16] = [
            0x78, 0x56, 0x34, 0x12, // data1 = 12345678
            0xBC, 0x9A, // data2 = 9ABC
            0xF0, 0xDE, // data3 = DEF0
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88,
        ];
        assert_eq!(
            format_guid_braced(&bytes),
            "{12345678-9ABC-DEF0-1122-334455667788}"
        );
    }

    #[test]
    fn parses_multiple_16_byte_desktop_guids() {
        let mut blob = vec![0u8; 32];
        blob[0] = 0xAA;
        blob[16] = 0xBB;
        let parsed = parse_desktop_guids(&blob);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0][0], 0xAA);
        assert_eq!(parsed[1][0], 0xBB);
    }
}
