use std::ffi::c_void;
use std::mem::size_of;
use std::net::UdpSocket;
use std::ptr::{addr_of, null_mut};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, PROPERTYKEY, SYSTEMTIME};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WlanCloseHandle,
    WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
    wlan_interface_state_connected, wlan_intf_opcode_current_connection,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STGM_READ};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_A, VK_B, VK_LWIN, VK_N, VK_RETURN,
};
use windows::core::GUID;

use crate::win32::keyboard_hook::LYCO_INJECTED_TAG;

/// `PKEY_Device_FriendlyName` (`{A45C254E-DF1C-4EFD-8020-67D146A850E0}`, pid 14).
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c_254e_df1c_4efd_8020_67d1_46a8_50e0),
    pid: 14,
};

/// Battery flag bitmasks defined by Win32 `SYSTEM_POWER_STATUS::BatteryFlag`.
const BATTERY_FLAG_CHARGING: u8 = 0x08;
const BATTERY_FLAG_NO_BATTERY: u8 = 0x80;
const BATTERY_FLAG_UNKNOWN: u8 = 0xFF;

/// Compact Network status (Wi-Fi via `wlanapi.dll`, wired Ethernet fallback, or Offline).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiStatus {
    Connected { ssid: String, signal_quality: u8 },
    Ethernet,
    Disconnected,
    Unavailable,
}

impl WifiStatus {
    pub const fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. } | Self::Ethernet)
    }

    /// Maps the current network state to its native Windows 11 `Segoe Fluent Icons` glyph.
    pub const fn fluent_glyph(&self) -> char {
        match self {
            Self::Connected { signal_quality, .. } => {
                if *signal_quality >= 75 {
                    '\u{E701}' // Wi-Fi full
                } else if *signal_quality >= 50 {
                    '\u{E874}' // Wi-Fi strong
                } else if *signal_quality >= 25 {
                    '\u{E873}' // Wi-Fi medium
                } else {
                    '\u{E872}' // Wi-Fi weak
                }
            }
            Self::Ethernet => '\u{E839}', // Ethernet
            Self::Disconnected | Self::Unavailable => '\u{E774}', // Globe / Offline
        }
    }
}

/// Master audio output volume & mute state queried via Core Audio (`IAudioEndpointVolume`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioStatus {
    Active { percent: u8, muted: bool },
    Unavailable,
}

impl AudioStatus {
    pub const fn is_muted(&self) -> bool {
        matches!(self, Self::Active { muted: true, .. })
    }

    pub const fn volume_percent(&self) -> u8 {
        match self {
            Self::Active { percent, .. } => *percent,
            Self::Unavailable => 0,
        }
    }

    /// Maps mute / volume percentage (0..=100) to its native Windows 11 `Segoe Fluent Icons` glyph.
    pub const fn fluent_glyph(&self) -> char {
        if self.is_muted() {
            return '\u{E74F}';
        }
        match self.volume_percent() {
            0 => '\u{E74F}',
            1..=33 => '\u{E993}',
            34..=66 => '\u{E994}',
            _ => '\u{E995}',
        }
    }
}

/// System battery percentage & charging flag queried via `GetSystemPowerStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryStatus {
    Present { percent: u8, charging: bool },
    NoBattery,
}

impl BatteryStatus {
    /// Maps battery percentage (0..=100) and charging state to its native Windows 11
    /// `Segoe Fluent Icons` glyph (`0xEBA0..=0xEBAA` normal, `0xEBAB..=0xEBB5` charging).
    pub fn fluent_glyph(&self) -> Option<char> {
        match *self {
            Self::NoBattery => None,
            Self::Present { percent, charging } => {
                let idx = u32::from(percent.min(100) / 10);
                let base = if charging { 0xEBAB } else { 0xEBA0 };
                char::from_u32(base + idx)
            }
        }
    }
}

/// Snapshot of tray system status polled every ~1.5 seconds while the Dock drawer is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemStatusSnapshot {
    pub wifi: WifiStatus,
    pub audio: AudioStatus,
    pub battery: BatteryStatus,
    pub network_tooltip: String,
    pub volume_tooltip: String,
    pub battery_tooltip: String,
}

impl Default for SystemStatusSnapshot {
    fn default() -> Self {
        Self {
            wifi: WifiStatus::Unavailable,
            audio: AudioStatus::Unavailable,
            battery: BatteryStatus::NoBattery,
            network_tooltip: "Not connected".to_owned(),
            volume_tooltip: "Volume".to_owned(),
            battery_tooltip: String::new(),
        }
    }
}

/// Lightweight COM-backed system status monitor (runs on the STA UI thread).
pub struct SystemStatusMonitor {
    audio_enumerator: Option<IMMDeviceEnumerator>,
}

impl SystemStatusMonitor {
    pub fn new() -> Self {
        Self {
            audio_enumerator: create_audio_enumerator(),
        }
    }

    /// Polls Wi-Fi/Ethernet, Core Audio volume/mute/device name, and Battery status + remaining time.
    pub fn poll(&mut self) -> SystemStatusSnapshot {
        let wifi = query_wifi_status();
        let network_tooltip = format_network_tooltip(&wifi);
        let (audio, volume_tooltip) = self.query_audio_status_with_tooltip();
        let (battery, battery_tooltip) = query_battery_status_with_tooltip();
        SystemStatusSnapshot {
            wifi,
            audio,
            battery,
            network_tooltip,
            volume_tooltip,
            battery_tooltip,
        }
    }

    fn query_audio_status_with_tooltip(&mut self) -> (AudioStatus, String) {
        if self.audio_enumerator.is_none() {
            self.audio_enumerator = create_audio_enumerator();
        }
        let Some(enumerator) = self.audio_enumerator.as_ref() else {
            return (AudioStatus::Unavailable, "Volume: Unavailable".to_owned());
        };

        // Re-query the active default console output device each poll so headphone / Bluetooth
        // switches are tracked automatically.
        // SAFETY: COM STA is initialized on the UI thread (`ComGuard::init_apartment_threaded`).
        let Ok(device) = (unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }) else {
            return (AudioStatus::Unavailable, "Volume: Unavailable".to_owned());
        };

        let device_name = query_audio_device_friendly_name(&device)
            .unwrap_or_else(|| "Volume".to_owned());

        // SAFETY: Activates `IAudioEndpointVolume` on the valid default audio device.
        let Ok(endpoint) =
            (unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_INPROC_SERVER, None) })
        else {
            return (AudioStatus::Unavailable, format!("{device_name}: Unavailable"));
        };

        // SAFETY: Read-only Core Audio volume/mute property queries.
        let Ok(scalar) = (unsafe { endpoint.GetMasterVolumeLevelScalar() }) else {
            return (AudioStatus::Unavailable, format!("{device_name}: Unavailable"));
        };
        let muted = unsafe { endpoint.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);

        let percent = if scalar.is_finite() {
            (scalar.clamp(0.0, 1.0) * 100.0).round() as u8
        } else {
            0
        };

        let tooltip = if muted {
            format!("{device_name}: Muted")
        } else {
            format!("{device_name}: {percent}%")
        };
        (AudioStatus::Active { percent, muted }, tooltip)
    }
}

struct PropVariantGuard(PROPVARIANT);

impl Drop for PropVariantGuard {
    fn drop(&mut self) {
        // SAFETY: Releases any heap buffer held by the COM `PROPVARIANT`.
        let _ = unsafe { PropVariantClear(&mut self.0) };
    }
}

fn query_audio_device_friendly_name(device: &IMMDevice) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let pv = PropVariantGuard(unsafe { store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) }.ok()?);
    // SAFETY: Checks discriminant `VT_LPWSTR` before reading `pwszVal`.
    unsafe {
        if pv.0.Anonymous.Anonymous.vt != VT_LPWSTR {
            return None;
        }
        let pwstr = pv.0.Anonymous.Anonymous.Anonymous.pwszVal;
        if pwstr.is_null() {
            return None;
        }
        let name = pwstr.to_string().ok()?.trim().to_owned();
        if name.is_empty() { None } else { Some(name) }
    }
}

fn format_network_tooltip(wifi: &WifiStatus) -> String {
    match wifi {
        WifiStatus::Connected { ssid, .. } => {
            if ssid.is_empty() {
                "Wi-Fi\nInternet access".to_owned()
            } else {
                format!("{ssid}\nInternet access")
            }
        }
        WifiStatus::Ethernet => "Ethernet\nInternet access".to_owned(),
        WifiStatus::Disconnected | WifiStatus::Unavailable => "Not connected".to_owned(),
    }
}

impl Default for SystemStatusMonitor {
    fn default() -> Self {
        Self::new()
    }
}

fn create_audio_enumerator() -> Option<IMMDeviceEnumerator> {
    // SAFETY: Creates in-process `MMDeviceEnumerator` on the STA UI thread.
    match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) } {
        Ok(enumerator) => Some(enumerator),
        Err(err) => {
            tracing::debug!(error = %err, "Failed to create IMMDeviceEnumerator for Dock tray");
            None
        }
    }
}

/// RAII guard for a Native Wi-Fi handle returned by `WlanOpenHandle`.
struct WlanHandleGuard(HANDLE);

impl Drop for WlanHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Balances `WlanOpenHandle`.
            let _ = unsafe { WlanCloseHandle(self.0, None) };
        }
    }
}

/// RAII guard for heap buffers allocated by `wlanapi.dll`.
struct WlanMemoryGuard(*mut c_void);

impl Drop for WlanMemoryGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Frees memory allocated by `wlanapi.dll`.
            unsafe { WlanFreeMemory(self.0) };
        }
    }
}

/// Checks whether the OS IP routing table has an active outbound network route
/// (zero packets sent; used to detect wired Ethernet when Wi-Fi is not connected).
fn has_active_network_route() -> bool {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|sock| sock.connect("1.1.1.1:80"))
        .is_ok()
}

/// Queries Wi-Fi connection & signal quality via `WlanOpenHandle` + `WlanEnumInterfaces`
/// + `WlanQueryInterface`, falling back to wired Ethernet detection when a non-Wi-Fi route is up.
pub fn query_wifi_status() -> WifiStatus {
    let mut negotiated_version: u32 = 0;
    let mut client_handle = HANDLE::default();

    // SAFETY: Requests Native Wi-Fi API v2 handle into stack locals.
    let open_err = unsafe {
        WlanOpenHandle(2, None, &mut negotiated_version, &mut client_handle)
    };
    if open_err != ERROR_SUCCESS.0 || client_handle.is_invalid() {
        return if has_active_network_route() {
            WifiStatus::Ethernet
        } else {
            WifiStatus::Unavailable
        };
    }
    let _handle_guard = WlanHandleGuard(client_handle);

    let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
    // SAFETY: Enumerates WLAN interfaces into a `wlanapi.dll`-allocated buffer.
    let enum_err = unsafe { WlanEnumInterfaces(client_handle, None, &mut list_ptr) };
    if enum_err != ERROR_SUCCESS.0 || list_ptr.is_null() {
        return if has_active_network_route() {
            WifiStatus::Ethernet
        } else {
            WifiStatus::Unavailable
        };
    }
    let _list_guard = WlanMemoryGuard(list_ptr.cast::<c_void>());

    // SAFETY: `InterfaceInfo` is a Win32 flexible array member (`[WLAN_INTERFACE_INFO; 1]`),
    // so construct a slice from its base pointer and `dwNumberOfItems`.
    let count = unsafe { (*list_ptr).dwNumberOfItems as usize };
    if count == 0 {
        return if has_active_network_route() {
            WifiStatus::Ethernet
        } else {
            WifiStatus::Unavailable
        };
    }
    let first_ptr = unsafe { addr_of!((*list_ptr).InterfaceInfo) }.cast::<WLAN_INTERFACE_INFO>();
    let interfaces = unsafe { std::slice::from_raw_parts(first_ptr, count) };

    for iface in interfaces {
        if iface.isState != wlan_interface_state_connected {
            continue;
        }

        let mut data_size: u32 = 0;
        let mut data_ptr: *mut c_void = null_mut();
        // SAFETY: Queries current connection attributes for the connected WLAN interface.
        let query_err = unsafe {
            WlanQueryInterface(
                client_handle,
                &iface.InterfaceGuid,
                wlan_intf_opcode_current_connection,
                None,
                &mut data_size,
                &mut data_ptr,
                None,
            )
        };
        if query_err != ERROR_SUCCESS.0 || data_ptr.is_null() {
            return WifiStatus::Connected {
                ssid: String::new(),
                signal_quality: 100,
            };
        }
        let _data_guard = WlanMemoryGuard(data_ptr);

        if (data_size as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            return WifiStatus::Connected {
                ssid: String::new(),
                signal_quality: 100,
            };
        }

        // SAFETY: Verified non-null and `data_size >= size_of::<WLAN_CONNECTION_ATTRIBUTES>()`.
        let attrs = unsafe { &*(data_ptr as *const WLAN_CONNECTION_ATTRIBUTES) };
        let assoc = attrs.wlanAssociationAttributes;
        let ssid_len = (assoc.dot11Ssid.uSSIDLength as usize).min(assoc.dot11Ssid.ucSSID.len());
        let ssid = String::from_utf8_lossy(&assoc.dot11Ssid.ucSSID[..ssid_len])
            .chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>()
            .trim()
            .to_owned();
        let signal_quality = assoc.wlanSignalQuality.min(100) as u8;

        return WifiStatus::Connected {
            ssid,
            signal_quality,
        };
    }

    if has_active_network_route() {
        WifiStatus::Ethernet
    } else {
        WifiStatus::Disconnected
    }
}

/// Queries system battery status & formatted native tooltip via `GetSystemPowerStatus`.
pub fn query_battery_status_with_tooltip() -> (BatteryStatus, String) {
    let mut sps = SYSTEM_POWER_STATUS::default();
    // SAFETY: `sps` is valid stack storage.
    if unsafe { GetSystemPowerStatus(&mut sps) }.is_err() {
        return (BatteryStatus::NoBattery, String::new());
    }
    let status = parse_system_power_status(&sps);
    let tooltip = format_battery_tooltip(&sps, status);
    (status, tooltip)
}

fn format_battery_tooltip(sps: &SYSTEM_POWER_STATUS, status: BatteryStatus) -> String {
    match status {
        BatteryStatus::NoBattery => String::new(),
        BatteryStatus::Present { percent, charging } => {
            if charging {
                if percent >= 100 {
                    "Fully charged (100%)".to_owned()
                } else {
                    format!("{percent}% available (plugged in, charging)")
                }
            } else if sps.BatteryLifeTime != u32::MAX && sps.BatteryLifeTime > 0 {
                let total_min = sps.BatteryLifeTime / 60;
                let hrs = total_min / 60;
                let mins = total_min % 60;
                let rem = if hrs > 0 {
                    format!("{hrs} hr {mins} min remaining")
                } else {
                    format!("{mins} min remaining")
                };
                format!("Battery status: {percent}% remaining\n{rem}")
            } else {
                format!("Battery status: {percent}% remaining")
            }
        }
    }
}

/// Queries system battery status via `GetSystemPowerStatus`.
pub fn query_battery_status() -> BatteryStatus {
    query_battery_status_with_tooltip().0
}

/// Pure parser for `SYSTEM_POWER_STATUS` (unit-testable).
pub fn parse_system_power_status(sps: &SYSTEM_POWER_STATUS) -> BatteryStatus {
    if (sps.BatteryFlag & BATTERY_FLAG_NO_BATTERY) != 0
        || sps.BatteryFlag == BATTERY_FLAG_UNKNOWN
        || sps.BatteryLifePercent > 100
    {
        return BatteryStatus::NoBattery;
    }

    let charging = sps.ACLineStatus == 1 || (sps.BatteryFlag & BATTERY_FLAG_CHARGING) != 0;
    BatteryStatus::Present {
        percent: sps.BatteryLifePercent,
        charging,
    }
}

/// Queries local time via `GetLocalTime` formatted as two compact lines:
/// `(top_time, bottom_date)` e.g. `("11:11", "12/21/26")`.
pub fn query_dock_clock_lines() -> (String, String) {
    // SAFETY: Read-only Win32 local time query.
    let st = unsafe { GetLocalTime() };
    format_dock_clock_lines(&st)
}

/// Pure 2-line Dock clock & date formatter (`("11:11", "12/21/26")`).
pub fn format_dock_clock_lines(st: &SYSTEMTIME) -> (String, String) {
    let time = format!("{:02}:{:02}", st.wHour, st.wMinute);
    let date = format!("{:02}/{:02}/{:02}", st.wMonth, st.wDay, st.wYear % 100);
    (time, date)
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

fn send_win_chord(vk: VIRTUAL_KEY) -> bool {
    if crate::win32::enum_windows::is_foreground_fullscreen_game_or_elevated() {
        tracing::debug!(
            vk = vk.0,
            "Suppressed system status SendInput while foreground is a fullscreen game or elevated process"
        );
        return false;
    }

    let inputs = [
        make_key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY),
        make_key_input(vk, KEYBD_EVENT_FLAGS(0)),
        make_key_input(vk, KEYEVENTF_KEYUP),
        make_key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
    ];
    // SAFETY: `inputs` is a valid contiguous stack array of `INPUT`.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        tracing::warn!(
            sent,
            expected = inputs.len(),
            vk = vk.0,
            "SendInput did not inject all Win+key events"
        );
    }
    true
}

/// Opens Windows 11 Quick Settings (`Win + A`) via `SendInput`.
pub fn open_windows_quick_settings() {
    if send_win_chord(VK_A) {
        tracing::debug!("Triggered Windows Quick Settings via SendInput (Win+A)");
    }
}

/// Opens Windows 11 Notification Center (`Win + N`) via `SendInput`.
pub fn open_windows_notification_center() {
    if send_win_chord(VK_N) {
        tracing::debug!("Triggered Windows Notification Center via SendInput (Win+N)");
    }
}

/// Triggers the native Windows Hidden Icons tray overflow (`Win + B`, then `Enter`)
/// on a short detached helper thread so the UI message pump never blocks during the brief gap.
pub fn open_windows_hidden_icons_tray() {
    if !send_win_chord(VK_B) {
        return;
    }
    let _ = thread::Builder::new()
        .name("lyco-tray-overflow".to_owned())
        .spawn(|| {
            thread::sleep(Duration::from_millis(60));
            if crate::win32::enum_windows::is_foreground_fullscreen_game_or_elevated() {
                return;
            }
            let enter = [
                make_key_input(VK_RETURN, KEYBD_EVENT_FLAGS(0)),
                make_key_input(VK_RETURN, KEYEVENTF_KEYUP),
            ];
            // SAFETY: Valid stack `INPUT` array tagged with `LYCO_INJECTED_TAG`.
            let _ = unsafe { SendInput(&enter, size_of::<INPUT>() as i32) };
        });
    tracing::debug!("Triggered Windows Hidden Icons overflow via SendInput (Win+B -> Enter)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_two_line_dock_clock_and_date() {
        let st = SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDayOfWeek: 1,
            wDay: 21,
            wHour: 11,
            wMinute: 11,
            wSecond: 0,
            wMilliseconds: 0,
        };
        assert_eq!(
            format_dock_clock_lines(&st),
            ("11:11".to_owned(), "12/21/26".to_owned())
        );
    }

    #[test]
    fn parses_battery_present_and_desktop_no_battery() {
        let desktop = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: BATTERY_FLAG_NO_BATTERY,
            BatteryLifePercent: 255,
            ..Default::default()
        };
        assert_eq!(parse_system_power_status(&desktop), BatteryStatus::NoBattery);

        let laptop = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: BATTERY_FLAG_CHARGING,
            BatteryLifePercent: 84,
            ..Default::default()
        };
        assert_eq!(
            parse_system_power_status(&laptop),
            BatteryStatus::Present {
                percent: 84,
                charging: true
            }
        );
    }
}
