use std::ffi::c_void;
use std::mem::size_of;
use std::net::UdpSocket;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::{addr_of, null, null_mut};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, FreeLibrary, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, HMODULE,
    HWND, LocalFree, POINT,
};
use windows::Win32::Foundation::{PROPERTYKEY, SYSTEMTIME};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionEnumerator,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    eConsole, eRender,
};
use windows::Win32::NetworkManagement::WiFi::{
    DOT11_AUTH_ALGO_WPA3, DOT11_AUTH_ALGO_WPA3_ENT_192, DOT11_AUTH_ALGO_WPA3_SAE,
    WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED,
    WLAN_AVAILABLE_NETWORK_HAS_PROFILE, WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_ATTRIBUTES,
    WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST,
    WLAN_PHY_RADIO_STATE, WLAN_RADIO_STATE, WlanCloseHandle, WlanConnect, WlanDeleteProfile,
    WlanDisconnect, WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList,
    WlanOpenHandle, WlanQueryInterface, WlanScan, WlanSetInterface, WlanSetProfile,
    dot11_BSS_type_any, dot11_radio_state_off, dot11_radio_state_on,
    wlan_connection_mode_profile, wlan_interface_state_connected,
    wlan_intf_opcode_current_connection, wlan_intf_opcode_radio_state,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerSetActiveScheme, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_A, VK_B, VK_LWIN, VK_N, VK_RETURN,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, Interface, PCSTR, PCWSTR, PWSTR, w};

use crate::win32::keyboard_hook::LYCO_INJECTED_TAG;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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

    /// True ONLY when an actual Wi-Fi adapter is associated to an SSID (never true for Ethernet).
    pub const fn is_wifi_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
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

// ============================================================================
// Reusable Quick Control Win32 Helpers (Audio, Brightness, Wi-Fi, Bluetooth, DND, Power)
// ============================================================================

struct DllGuard(HMODULE);

impl Drop for DllGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Balances `LoadLibraryW`.
            let _ = unsafe { FreeLibrary(self.0) };
        }
    }
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: Balances `CreateFileW` / Win32 handle creation.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

fn with_default_audio_endpoint<T>(f: impl FnOnce(&IAudioEndpointVolume) -> Option<T>) -> Option<T> {
    let enumerator = create_audio_enumerator()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
    let endpoint =
        unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_INPROC_SERVER, None) }.ok()?;
    f(&endpoint)
}

/// Queries the current default audio output volume & mute state via Core Audio.
pub fn query_audio_status() -> AudioStatus {
    with_default_audio_endpoint(|endpoint| {
        let scalar = unsafe { endpoint.GetMasterVolumeLevelScalar() }.ok()?;
        let muted = unsafe { endpoint.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let percent = if scalar.is_finite() {
            (scalar.clamp(0.0, 1.0) * 100.0).round() as u8
        } else {
            0
        };
        Some(AudioStatus::Active { percent, muted })
    })
    .unwrap_or(AudioStatus::Unavailable)
}

/// Sets the default audio render endpoint volume (`0..=100`).
pub fn set_master_volume_percent(percent: u8) -> bool {
    let scalar = (percent.min(100) as f32) / 100.0;
    with_default_audio_endpoint(|endpoint| {
        unsafe { endpoint.SetMasterVolumeLevelScalar(scalar, null()) }.ok()?;
        if percent > 0 {
            let _ = unsafe { endpoint.SetMute(false, null()) };
        }
        Some(())
    })
    .is_some()
}

/// Sets mute state on the default audio render endpoint.
pub fn set_master_mute(muted: bool) -> bool {
    with_default_audio_endpoint(|endpoint| {
        unsafe { endpoint.SetMute(muted, null()) }.ok()?;
        Some(())
    })
    .is_some()
}

/// Active Windows audio playback (render) endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

fn read_device_id(device: &IMMDevice) -> Option<String> {
    take_audio_string(unsafe { device.GetId() }.ok()?)
}

fn take_audio_string(pwstr: PWSTR) -> Option<String> {
    if pwstr.is_null() {
        return None;
    }
    let result = unsafe { pwstr.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(pwstr.0.cast::<c_void>())) };
    result.filter(|s| !s.is_empty())
}

/// Enumerates all active audio playback devices via Core Audio, pinning the current default first.
pub fn query_audio_output_devices() -> Vec<AudioOutputDevice> {
    let Some(enumerator) = create_audio_enumerator() else {
        return Vec::new();
    };
    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .ok()
        .and_then(|d| read_device_id(&d));
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) })
    else {
        return Vec::new();
    };
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    let mut devices = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let Ok(dev) = (unsafe { collection.Item(idx) }) else {
            continue;
        };
        let Some(id) = read_device_id(&dev) else {
            continue;
        };
        let name = query_audio_device_friendly_name(&dev).unwrap_or_else(|| "Audio Output".to_owned());
        let is_default = default_id.as_deref() == Some(id.as_str());
        devices.push(AudioOutputDevice {
            id,
            name,
            is_default,
        });
    }
    devices.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    devices
}

/// A session instance on a specific render endpoint. A process may own several sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSessionKey {
    pub device_id: String,
    pub instance_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioAppSession {
    pub key: AudioSessionKey,
    pub name: String,
    pub pid: u32,
    pub exe_path: Option<String>,
    pub percent: u8,
    pub muted: bool,
}

fn audio_device_sessions(
    enumerator: &IMMDeviceEnumerator,
    device_id: &str,
) -> Option<IAudioSessionEnumerator> {
    let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    let device = unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }.ok()?;
    let manager =
        unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_INPROC_SERVER, None) }.ok()?;
    unsafe { manager.GetSessionEnumerator() }.ok()
}

fn audio_process_path(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = vec![0u16; 32768];
    let mut len = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    result
        .ok()
        .map(|_| String::from_utf16_lossy(&buffer[..len as usize]))
}

/// Enumerates one render endpoint, including open sessions from paused apps.
pub fn query_audio_app_sessions(device_id: &str) -> Vec<AudioAppSession> {
    let Some(enumerator) = create_audio_enumerator() else {
        return Vec::new();
    };
    let Some(sessions) = audio_device_sessions(&enumerator, device_id) else {
        return Vec::new();
    };
    let mut apps = Vec::new();
    for idx in 0..unsafe { sessions.GetCount() }.unwrap_or(0) {
        let Ok(control) = (unsafe { sessions.GetSession(idx) }) else {
            continue;
        };
        if !unsafe { control.GetState() }.is_ok_and(|state| state != AudioSessionStateExpired) {
            continue;
        }
        let Ok(session) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
            continue;
        };
        let Some(instance_id) = unsafe { session.GetSessionInstanceIdentifier() }
            .ok()
            .and_then(take_audio_string)
        else {
            continue;
        };
        let (Ok(percent), Ok(muted)) = (unsafe { volume.GetMasterVolume() }, unsafe {
            volume.GetMute()
        }) else {
            continue;
        };
        let pid = unsafe { session.GetProcessId() }.unwrap_or(0);
        let exe_path = if pid != 0 {
            audio_process_path(pid)
        } else {
            None
        };
        let name = if unsafe { session.IsSystemSoundsSession() }.0 == 0 {
            "System Sounds".to_owned()
        } else {
            unsafe { session.GetDisplayName() }
                .ok()
                .and_then(take_audio_string)
                .filter(|name| !name.trim().is_empty() && !name.starts_with('@'))
                .or_else(|| {
                    let path = std::path::Path::new(exe_path.as_deref()?);
                    Some(path.file_stem()?.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| format!("Audio session ({pid})"))
        };
        apps.push(AudioAppSession {
            key: AudioSessionKey {
                device_id: device_id.to_owned(),
                instance_id,
            },
            name,
            pid,
            exe_path,
            percent: (percent.clamp(0.0, 1.0) * 100.0).round() as u8,
            muted: muted.as_bool(),
        });
    }
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.pid.cmp(&b.pid))
            .then_with(|| a.key.instance_id.cmp(&b.key.instance_id))
    });
    apps
}

fn audio_session_volume(key: &AudioSessionKey) -> Option<ISimpleAudioVolume> {
    let enumerator = create_audio_enumerator()?;
    let sessions = audio_device_sessions(&enumerator, &key.device_id)?;
    for idx in 0..unsafe { sessions.GetCount() }.ok()? {
        let Ok(control) = (unsafe { sessions.GetSession(idx) }) else {
            continue;
        };
        let Ok(session) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let instance = unsafe { session.GetSessionInstanceIdentifier() }
            .ok()
            .and_then(take_audio_string);
        if instance.as_deref() == Some(key.instance_id.as_str()) {
            return control.cast().ok();
        }
    }
    None
}

pub fn set_audio_app_volume(key: &AudioSessionKey, percent: u8) -> bool {
    audio_session_volume(key).is_some_and(|volume| {
        unsafe { volume.SetMasterVolume(f32::from(percent.min(100)) / 100.0, null()) }.is_ok()
    })
}

pub fn set_audio_app_mute(key: &AudioSessionKey, muted: bool) -> bool {
    audio_session_volume(key).is_some_and(|volume| unsafe { volume.SetMute(muted, null()) }.is_ok())
}

/// Switches the Windows default audio playback endpoint using COM `IPolicyConfig::SetDefaultEndpoint`.
pub fn set_default_audio_output_device(device_id: &str) -> Result<(), String> {
    const CLSID_POLICY_CONFIG_CLIENT: GUID =
        GUID::from_u128(0x870A_F99C_171D_4F9E_AF0D_E63D_F40C_2BC9);
    const IID_IPOLICY_CONFIG: GUID =
        GUID::from_u128(0xF867_9F50_850A_41CF_9C72_430F_2902_90C8);

    #[repr(C)]
    struct IPolicyConfigVtbl {
        _iunknown: [*const c_void; 2],
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        _methods: [*const c_void; 10],
        set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, u32) -> i32,
    }

    #[repr(C)]
    struct IPolicyConfigObj {
        vtbl: *const IPolicyConfigVtbl,
    }

    type CoCreateInstanceRawFn = unsafe extern "system" fn(
        *const GUID,
        *mut c_void,
        u32,
        *const GUID,
        *mut *mut c_void,
    ) -> i32;

    let dll = unsafe { LoadLibraryW(w!("ole32.dll")) }
        .map_err(|_| "ole32.dll load failed".to_owned())?;
    let _guard = DllGuard(dll);
    let proc = unsafe { GetProcAddress(dll, PCSTR(b"CoCreateInstance\0".as_ptr())) }
        .ok_or_else(|| "CoCreateInstance missing".to_owned())?;
    let co_create: CoCreateInstanceRawFn = unsafe { std::mem::transmute(proc) };

    let mut obj_ptr: *mut c_void = null_mut();
    let hr = unsafe {
        co_create(
            &CLSID_POLICY_CONFIG_CLIENT,
            null_mut(),
            CLSCTX_ALL.0,
            &IID_IPOLICY_CONFIG,
            &mut obj_ptr,
        )
    };
    if hr < 0 || obj_ptr.is_null() {
        return Err(format!("IPolicyConfig unavailable (0x{:08X})", hr as u32));
    }

    let id_wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    let vtbl = unsafe { &*(*(obj_ptr as *const IPolicyConfigObj)).vtbl };
    let mut last_hr = 0i32;
    // Set for all 3 Windows audio roles: eConsole (0), eMultimedia (1), eCommunications (2).
    for role in 0u32..3 {
        let rc = unsafe { (vtbl.set_default_endpoint)(obj_ptr, PCWSTR(id_wide.as_ptr()), role) };
        if rc < 0 {
            last_hr = rc;
        }
    }
    unsafe { (vtbl.release)(obj_ptr) };

    if last_hr < 0 {
        Err(format!("SetDefaultEndpoint failed (0x{:08X})", last_hr as u32))
    } else {
        Ok(())
    }
}

// --- Display Brightness (`\\.\LCD` IOCTL -> `dxva2.dll` DDC/CI -> WMI fallback) ---

const IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: u32 = 0x0023_0498;
const IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS: u32 = 0x0023_049C;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayBrightnessIoctl {
    display_policy: u8,
    ac_brightness: u8,
    dc_brightness: u8,
}

type DeviceIoControlFn = unsafe extern "system" fn(
    HANDLE,
    u32,
    *const c_void,
    u32,
    *mut c_void,
    u32,
    *mut u32,
    *mut c_void,
) -> i32;

fn load_device_io_control() -> Option<(DllGuard, DeviceIoControlFn)> {
    let dll = unsafe { LoadLibraryW(w!("kernel32.dll")) }.ok()?;
    let guard = DllGuard(dll);
    let proc = unsafe { GetProcAddress(dll, PCSTR(b"DeviceIoControl\0".as_ptr())) }?;
    // SAFETY: Matches Win32 `DeviceIoControl` signature.
    let func: DeviceIoControlFn = unsafe { std::mem::transmute(proc) };
    Some((guard, func))
}

fn query_lcd_brightness() -> Option<u8> {
    let (_dll, device_io_control) = load_device_io_control()?;
    let handle = unsafe {
        CreateFileW(
            w!("\\\\.\\LCD"),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    let _guard = HandleGuard(handle);
    let mut info = DisplayBrightnessIoctl::default();
    let mut returned: u32 = 0;
    let ok = unsafe {
        device_io_control(
            handle,
            IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS,
            null(),
            0,
            (&mut info as *mut DisplayBrightnessIoctl).cast::<c_void>(),
            size_of::<DisplayBrightnessIoctl>() as u32,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let level = match info.display_policy {
        1 => info.ac_brightness,
        2 => info.dc_brightness,
        _ => info.ac_brightness.max(info.dc_brightness),
    };
    Some(level.min(100))
}

fn set_lcd_brightness(percent: u8) -> bool {
    let Some((_dll, device_io_control)) = load_device_io_control() else {
        return false;
    };
    let Ok(handle) = (unsafe {
        CreateFileW(
            w!("\\\\.\\LCD"),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }) else {
        return false;
    };
    let _guard = HandleGuard(handle);
    let clamped = percent.min(100);
    let info = DisplayBrightnessIoctl {
        display_policy: 3, // DISPLAYPOLICY_BOTH (AC & DC)
        ac_brightness: clamped,
        dc_brightness: clamped,
    };
    let mut returned: u32 = 0;
    let ok = unsafe {
        device_io_control(
            handle,
            IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS,
            (&info as *const DisplayBrightnessIoctl).cast::<c_void>(),
            size_of::<DisplayBrightnessIoctl>() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    ok != 0
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalMonitorRaw {
    h_physical_monitor: HANDLE,
    sz_physical_monitor_description: [u16; 128],
}

impl Default for PhysicalMonitorRaw {
    fn default() -> Self {
        Self {
            h_physical_monitor: HANDLE::default(),
            sz_physical_monitor_description: [0u16; 128],
        }
    }
}

type GetNumPhysicalMonitorsFn =
    unsafe extern "system" fn(windows::Win32::Graphics::Gdi::HMONITOR, *mut u32) -> i32;
type GetPhysicalMonitorsFn = unsafe extern "system" fn(
    windows::Win32::Graphics::Gdi::HMONITOR,
    u32,
    *mut PhysicalMonitorRaw,
) -> i32;
type GetMonitorBrightnessFn =
    unsafe extern "system" fn(HANDLE, *mut u32, *mut u32, *mut u32) -> i32;
type SetMonitorBrightnessFn = unsafe extern "system" fn(HANDLE, u32) -> i32;
type DestroyPhysicalMonitorsFn = unsafe extern "system" fn(u32, *const PhysicalMonitorRaw) -> i32;

fn query_ddcci_brightness() -> Option<u8> {
    let dll = unsafe { LoadLibraryW(w!("dxva2.dll")) }.ok()?;
    let _guard = DllGuard(dll);
    let get_num: GetNumPhysicalMonitorsFn = unsafe {
        std::mem::transmute(GetProcAddress(
            dll,
            PCSTR(b"GetNumberOfPhysicalMonitorsFromHMONITOR\0".as_ptr()),
        )?)
    };
    let get_mons: GetPhysicalMonitorsFn = unsafe {
        std::mem::transmute(GetProcAddress(
            dll,
            PCSTR(b"GetPhysicalMonitorsFromHMONITOR\0".as_ptr()),
        )?)
    };
    let get_br: GetMonitorBrightnessFn = unsafe {
        std::mem::transmute(GetProcAddress(
            dll,
            PCSTR(b"GetMonitorBrightness\0".as_ptr()),
        )?)
    };
    let destroy_mons: DestroyPhysicalMonitorsFn = unsafe {
        std::mem::transmute(GetProcAddress(
            dll,
            PCSTR(b"DestroyPhysicalMonitors\0".as_ptr()),
        )?)
    };

    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut count: u32 = 0;
    if unsafe { get_num(hmon, &mut count) } == 0 || count == 0 {
        return None;
    }
    let mut mons = vec![PhysicalMonitorRaw::default(); count as usize];
    if unsafe { get_mons(hmon, count, mons.as_mut_ptr()) } == 0 {
        return None;
    }
    let mut result = None;
    for m in &mons {
        let (mut min_v, mut cur_v, mut max_v) = (0u32, 0u32, 0u32);
        if unsafe { get_br(m.h_physical_monitor, &mut min_v, &mut cur_v, &mut max_v) } != 0
            && max_v > min_v
        {
            let pct = ((cur_v.saturating_sub(min_v) as f32) / ((max_v - min_v) as f32) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8;
            result = Some(pct);
            break;
        }
    }
    let _ = unsafe { destroy_mons(count, mons.as_ptr()) };
    result
}

fn set_ddcci_brightness(percent: u8) -> bool {
    let Ok(dll) = (unsafe { LoadLibraryW(w!("dxva2.dll")) }) else {
        return false;
    };
    let _guard = DllGuard(dll);
    let (Some(p_num), Some(p_mons), Some(p_get), Some(p_set), Some(p_destroy)) = (unsafe {
        (
            GetProcAddress(
                dll,
                PCSTR(b"GetNumberOfPhysicalMonitorsFromHMONITOR\0".as_ptr()),
            ),
            GetProcAddress(
                dll,
                PCSTR(b"GetPhysicalMonitorsFromHMONITOR\0".as_ptr()),
            ),
            GetProcAddress(dll, PCSTR(b"GetMonitorBrightness\0".as_ptr())),
            GetProcAddress(dll, PCSTR(b"SetMonitorBrightness\0".as_ptr())),
            GetProcAddress(dll, PCSTR(b"DestroyPhysicalMonitors\0".as_ptr())),
        )
    }) else {
        return false;
    };
    let get_num: GetNumPhysicalMonitorsFn = unsafe { std::mem::transmute(p_num) };
    let get_mons: GetPhysicalMonitorsFn = unsafe { std::mem::transmute(p_mons) };
    let get_br: GetMonitorBrightnessFn = unsafe { std::mem::transmute(p_get) };
    let set_br: SetMonitorBrightnessFn = unsafe { std::mem::transmute(p_set) };
    let destroy_mons: DestroyPhysicalMonitorsFn = unsafe { std::mem::transmute(p_destroy) };

    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut count: u32 = 0;
    if unsafe { get_num(hmon, &mut count) } == 0 || count == 0 {
        return false;
    }
    let mut mons = vec![PhysicalMonitorRaw::default(); count as usize];
    if unsafe { get_mons(hmon, count, mons.as_mut_ptr()) } == 0 {
        return false;
    }
    let mut any_ok = false;
    let pct = percent.min(100) as f32 / 100.0;
    for m in &mons {
        let (mut min_v, mut cur_v, mut max_v) = (0u32, 0u32, 0u32);
        let target = if unsafe { get_br(m.h_physical_monitor, &mut min_v, &mut cur_v, &mut max_v) }
            != 0
            && max_v > min_v
        {
            min_v + ((max_v - min_v) as f32 * pct).round() as u32
        } else {
            u32::from(percent.min(100))
        };
        if unsafe { set_br(m.h_physical_monitor, target) } != 0 {
            any_ok = true;
        }
    }
    let _ = unsafe { destroy_mons(count, mons.as_ptr()) };
    any_ok
}

fn query_wmi_brightness() -> Option<u8> {
    let out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1).CurrentBrightness",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    s.trim().parse::<u8>().ok().map(|v| v.min(100))
}

fn set_wmi_brightness(percent: u8) -> bool {
    let level = percent.min(100);
    let script = format!(
        "(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction SilentlyContinue | Select-Object -First 1) | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=0; Brightness={level}}} | Out-Null"
    );
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

/// Queries display brightness (`0..=100`): tries native `\\.\LCD`, then DDC/CI, then WMI.
pub fn query_display_brightness(allow_wmi_fallback: bool) -> Option<u8> {
    if let Some(v) = query_lcd_brightness() {
        return Some(v);
    }
    if let Some(v) = query_ddcci_brightness() {
        return Some(v);
    }
    if allow_wmi_fallback {
        return query_wmi_brightness();
    }
    None
}

/// Sets display brightness (`0..=100`): tries native `\\.\LCD`, then DDC/CI, then WMI.
pub fn set_display_brightness(percent: u8) -> bool {
    let clamped = percent.min(100);
    if set_lcd_brightness(clamped) {
        return true;
    }
    if set_ddcci_brightness(clamped) {
        return true;
    }
    set_wmi_brightness(clamped)
}

// --- Wi-Fi Radio Control, Scanning, Connect & Disconnect (`wlanapi.dll`) ---

/// Visible Wi-Fi network discovered via `WlanGetAvailableNetworkList`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetworkInfo {
    pub ssid: String,
    pub signal_quality: u8,
    pub secured: bool,
    pub connected: bool,
    pub has_profile: bool,
    pub profile_name: String,
    pub is_wpa3: bool,
}

fn open_first_wlan_interface() -> Option<(WlanHandleGuard, GUID, bool)> {
    let mut negotiated: u32 = 0;
    let mut handle = HANDLE::default();
    let err = unsafe { WlanOpenHandle(2, None, &mut negotiated, &mut handle) };
    if err != ERROR_SUCCESS.0 || handle.is_invalid() {
        return None;
    }
    let handle_guard = WlanHandleGuard(handle);

    let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
    if unsafe { WlanEnumInterfaces(handle, None, &mut list_ptr) } != ERROR_SUCCESS.0
        || list_ptr.is_null()
    {
        return None;
    }
    let _list_guard = WlanMemoryGuard(list_ptr.cast::<c_void>());
    let count = unsafe { (*list_ptr).dwNumberOfItems as usize };
    if count == 0 {
        return None;
    }
    let first_ptr = unsafe { addr_of!((*list_ptr).InterfaceInfo) }.cast::<WLAN_INTERFACE_INFO>();
    let interfaces = unsafe { std::slice::from_raw_parts(first_ptr, count) };
    let chosen = interfaces
        .iter()
        .find(|i| i.isState == wlan_interface_state_connected)
        .unwrap_or(&interfaces[0]);
    let is_connected = chosen.isState == wlan_interface_state_connected;
    Some((handle_guard, chosen.InterfaceGuid, is_connected))
}

fn query_wlan_radio_on(handle: HANDLE, iface_guid: &GUID) -> Option<bool> {
    let mut data_size: u32 = 0;
    let mut data_ptr: *mut c_void = null_mut();
    let err = unsafe {
        WlanQueryInterface(
            handle,
            iface_guid,
            wlan_intf_opcode_radio_state,
            None,
            &mut data_size,
            &mut data_ptr,
            None,
        )
    };
    if err != ERROR_SUCCESS.0 || data_ptr.is_null() || (data_size as usize) < size_of::<WLAN_RADIO_STATE>() {
        return None;
    }
    let _guard = WlanMemoryGuard(data_ptr);
    let radio = unsafe { &*(data_ptr as *const WLAN_RADIO_STATE) };
    let n = (radio.dwNumberOfPhys as usize).min(radio.PhyRadioState.len());
    if n == 0 {
        return None;
    }
    let any_on = radio.PhyRadioState[..n].iter().any(|phy| {
        phy.dot11SoftwareRadioState == dot11_radio_state_on
            && phy.dot11HardwareRadioState != dot11_radio_state_off
    });
    Some(any_on)
}

/// Queries whether the primary Wi-Fi adapter radio is currently powered on.
pub fn query_wifi_radio_enabled() -> Option<bool> {
    let (handle, guid, is_connected) = open_first_wlan_interface()?;
    query_wlan_radio_on(handle.0, &guid).or(Some(is_connected))
}

/// Toggles the primary Wi-Fi software radio state via `WlanSetInterface`.
pub fn set_wifi_radio_enabled(enabled: bool) -> bool {
    let Some((handle, guid, _)) = open_first_wlan_interface() else {
        return false;
    };
    let mut phy_count = 1usize;
    let mut data_size: u32 = 0;
    let mut data_ptr: *mut c_void = null_mut();
    if unsafe {
        WlanQueryInterface(
            handle.0,
            &guid,
            wlan_intf_opcode_radio_state,
            None,
            &mut data_size,
            &mut data_ptr,
            None,
        )
    } == ERROR_SUCCESS.0
        && !data_ptr.is_null()
        && (data_size as usize) >= size_of::<WLAN_RADIO_STATE>()
    {
        let _guard = WlanMemoryGuard(data_ptr);
        let radio = unsafe { &*(data_ptr as *const WLAN_RADIO_STATE) };
        phy_count = (radio.dwNumberOfPhys as usize).clamp(1, radio.PhyRadioState.len());
    }

    let target_state = if enabled {
        dot11_radio_state_on
    } else {
        dot11_radio_state_off
    };
    let mut any_ok = false;
    for idx in 0..phy_count {
        let phy = WLAN_PHY_RADIO_STATE {
            dwPhyIndex: idx as u32,
            dot11SoftwareRadioState: target_state,
            dot11HardwareRadioState: target_state,
        };
        let err = unsafe {
            WlanSetInterface(
                handle.0,
                &guid,
                wlan_intf_opcode_radio_state,
                size_of::<WLAN_PHY_RADIO_STATE>() as u32,
                (&phy as *const WLAN_PHY_RADIO_STATE).cast::<c_void>(),
                None,
            )
        };
        if err == ERROR_SUCCESS.0 {
            any_ok = true;
        }
    }
    if any_ok {
        return true;
    }

    // Fallback via WinRT Radio API in hidden PowerShell (works when driver requires WinRT Radio).
    let state_word = if enabled { "On" } else { "Off" };
    let script = format!(
        "Add-Type -AssemblyName System.Runtime.WindowsRuntime; \
        $asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }})[0]; \
        function Await($WinRtTask, $ResultType) {{ $asTask = $asTaskGeneric.MakeGenericMethod($ResultType); $netTask = $asTask.Invoke($null, @($WinRtTask)); $netTask.Wait(3000) | Out-Null; $netTask.Result }} \
        [Windows.Devices.Radios.Radio,Windows.System.Devices,ContentType=WindowsRuntime] | Out-Null; \
        [Windows.Devices.Radios.RadioState,Windows.System.Devices,ContentType=WindowsRuntime] | Out-Null; \
        $radios = Await ([Windows.Devices.Radios.Radio]::GetRadiosAsync()) ([System.Collections.Generic.IReadOnlyList[Windows.Devices.Radios.Radio]]); \
        $wifi = $radios | Where-Object {{ $_.Kind -eq 'WiFi' }} | Select-Object -First 1; \
        if ($wifi) {{ Await ($wifi.SetStateAsync([Windows.Devices.Radios.RadioState]::{state_word})) ([Windows.Devices.Radios.RadioAccessStatus]) | Out-Null }}"
    );
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

/// Scans & enumerates visible Wi-Fi networks, deduplicated by SSID and sorted with
/// the connected network pinned first, then strongest signal descending.
pub fn scan_wifi_networks(trigger_scan: bool) -> (Option<bool>, Vec<WifiNetworkInfo>) {
    let Some((handle, guid, is_connected)) = open_first_wlan_interface() else {
        return (None, Vec::new());
    };
    let radio_on = query_wlan_radio_on(handle.0, &guid).or(Some(is_connected));
    if radio_on == Some(false) {
        return (Some(false), Vec::new());
    }
    if trigger_scan {
        let _ = unsafe { WlanScan(handle.0, &guid, None, None, None) };
    }

    let mut list_ptr: *mut WLAN_AVAILABLE_NETWORK_LIST = null_mut();
    let err = unsafe { WlanGetAvailableNetworkList(handle.0, &guid, 0, None, &mut list_ptr) };
    if err != ERROR_SUCCESS.0 || list_ptr.is_null() {
        return (radio_on, Vec::new());
    }
    let _list_guard = WlanMemoryGuard(list_ptr.cast::<c_void>());
    let count = unsafe { (*list_ptr).dwNumberOfItems as usize };
    if count == 0 {
        return (radio_on, Vec::new());
    }
    let first_ptr = unsafe { addr_of!((*list_ptr).Network) }.cast::<WLAN_AVAILABLE_NETWORK>();
    let raw_networks = unsafe { std::slice::from_raw_parts(first_ptr, count) };

    let mut by_ssid: Vec<WifiNetworkInfo> = Vec::with_capacity(count);
    for net in raw_networks {
        let ssid_len = (net.dot11Ssid.uSSIDLength as usize).min(net.dot11Ssid.ucSSID.len());
        if ssid_len == 0 {
            continue;
        }
        let ssid = String::from_utf8_lossy(&net.dot11Ssid.ucSSID[..ssid_len])
            .chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>()
            .trim()
            .to_owned();
        if ssid.is_empty() {
            continue;
        }
        let signal_quality = net.wlanSignalQuality.min(100) as u8;
        let secured = net.bSecurityEnabled.as_bool();
        let connected = (net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0;
        let has_profile = (net.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) != 0;
        let prof_end = net
            .strProfileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(net.strProfileName.len());
        let profile_name = String::from_utf16_lossy(&net.strProfileName[..prof_end])
            .trim()
            .to_owned();
        let is_wpa3 = net.dot11DefaultAuthAlgorithm == DOT11_AUTH_ALGO_WPA3_SAE
            || net.dot11DefaultAuthAlgorithm == DOT11_AUTH_ALGO_WPA3
            || net.dot11DefaultAuthAlgorithm == DOT11_AUTH_ALGO_WPA3_ENT_192;

        if let Some(existing) = by_ssid.iter_mut().find(|n| n.ssid == ssid) {
            existing.signal_quality = existing.signal_quality.max(signal_quality);
            existing.connected |= connected;
            existing.secured |= secured;
            if existing.profile_name.is_empty() && !profile_name.is_empty() {
                existing.profile_name = profile_name;
                existing.has_profile = true;
            } else {
                existing.has_profile |= has_profile;
            }
            existing.is_wpa3 |= is_wpa3;
        } else {
            by_ssid.push(WifiNetworkInfo {
                ssid,
                signal_quality,
                secured,
                connected,
                has_profile,
                profile_name,
                is_wpa3,
            });
        }
    }

    by_ssid.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.signal_quality.cmp(&a.signal_quality))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    (radio_on, by_ssid)
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn build_wlan_profile_xml(ssid: &str, password: Option<&str>, is_wpa3: bool) -> String {
    let ssid_esc = xml_escape(ssid);
    let mut hex = String::with_capacity(ssid.len() * 2);
    for b in ssid.as_bytes() {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02X}");
    }
    let security = match password {
        Some(pass) => {
            let pass_esc = xml_escape(pass);
            let auth = if is_wpa3 { "WPA3SAE" } else { "WPA2PSK" };
            format!(
                "<authEncryption>\
                    <authentication>{auth}</authentication>\
                    <encryption>AES</encryption>\
                    <useOneX>false</useOneX>\
                 </authEncryption>\
                 <sharedKey>\
                    <keyType>passPhrase</keyType>\
                    <protected>false</protected>\
                    <keyMaterial>{pass_esc}</keyMaterial>\
                 </sharedKey>"
            )
        }
        None => "<authEncryption>\
                    <authentication>open</authentication>\
                    <encryption>none</encryption>\
                    <useOneX>false</useOneX>\
                 </authEncryption>"
            .to_owned(),
    };
    format!(
        "<?xml version=\"1.0\"?>\
         <WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">\
             <name>{ssid_esc}</name>\
             <SSIDConfig><SSID><hex>{hex}</hex><name>{ssid_esc}</name></SSID></SSIDConfig>\
             <connectionType>ESS</connectionType>\
             <connectionMode>auto</connectionMode>\
             <MSM><security>{security}</security></MSM>\
         </WLANProfile>"
    )
}

/// Connects to a Wi-Fi network using an existing saved profile or creating/updating a profile
/// with the provided passphrase (`password`).
pub fn connect_wifi_network(
    ssid: &str,
    profile_name: Option<&str>,
    password: Option<&str>,
    is_wpa3: bool,
) -> Result<(), String> {
    let Some((handle, guid, _)) = open_first_wlan_interface() else {
        return Err("No Wi-Fi adapter found".to_owned());
    };

    let effective_profile = if let Some(pass) = password {
        let xml = build_wlan_profile_xml(ssid, Some(pass), is_wpa3);
        let xml_wide: Vec<u16> = xml.encode_utf16().chain(std::iter::once(0)).collect();
        let mut reason: u32 = 0;
        let mut set_err = unsafe {
            WlanSetProfile(
                handle.0,
                &guid,
                0,
                PCWSTR(xml_wide.as_ptr()),
                PCWSTR::null(),
                true,
                None,
                &mut reason,
            )
        };
        // If WPA3SAE profile fails on a mixed/WPA2 AP, retry with WPA2PSK.
        if set_err != ERROR_SUCCESS.0 && is_wpa3 {
            let xml_wpa2 = build_wlan_profile_xml(ssid, Some(pass), false);
            let xml_wide2: Vec<u16> = xml_wpa2.encode_utf16().chain(std::iter::once(0)).collect();
            set_err = unsafe {
                WlanSetProfile(
                    handle.0,
                    &guid,
                    0,
                    PCWSTR(xml_wide2.as_ptr()),
                    PCWSTR::null(),
                    true,
                    None,
                    &mut reason,
                )
            };
        }
        if set_err != ERROR_SUCCESS.0 {
            return Err(format!("Failed to save Wi-Fi profile (err {set_err})"));
        }
        ssid.to_owned()
    } else if let Some(existing) = profile_name.filter(|s| !s.is_empty()) {
        existing.to_owned()
    } else {
        // Open network without a saved profile yet.
        let xml = build_wlan_profile_xml(ssid, None, false);
        let xml_wide: Vec<u16> = xml.encode_utf16().chain(std::iter::once(0)).collect();
        let mut reason: u32 = 0;
        let set_err = unsafe {
            WlanSetProfile(
                handle.0,
                &guid,
                0,
                PCWSTR(xml_wide.as_ptr()),
                PCWSTR::null(),
                true,
                None,
                &mut reason,
            )
        };
        if set_err != ERROR_SUCCESS.0 {
            return Err(format!("Failed to create open profile (err {set_err})"));
        }
        ssid.to_owned()
    };

    let profile_wide: Vec<u16> = effective_profile
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let params = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(profile_wide.as_ptr()),
        pDot11Ssid: null_mut(),
        pDesiredBssidList: null_mut(),
        dot11BssType: dot11_BSS_type_any,
        dwFlags: 0,
    };
    let conn_err = unsafe { WlanConnect(handle.0, &guid, &params, None) };
    if conn_err != ERROR_SUCCESS.0 {
        return Err(format!("Connect failed (err {conn_err})"));
    }
    Ok(())
}

/// Queries strictly the Wi-Fi adapter connection status via `wlanapi.dll` WITHOUT falling back
/// to wired `Ethernet`. Prevents a turned-off Wi-Fi radio from being reported as On when Ethernet is active.
pub fn query_wifi_adapter_status() -> WifiStatus {
    let Some((handle, guid, is_connected)) = open_first_wlan_interface() else {
        return WifiStatus::Unavailable;
    };
    if !is_connected {
        return WifiStatus::Disconnected;
    }
    let mut data_size: u32 = 0;
    let mut data_ptr: *mut c_void = null_mut();
    let query_err = unsafe {
        WlanQueryInterface(
            handle.0,
            &guid,
            wlan_intf_opcode_current_connection,
            None,
            &mut data_size,
            &mut data_ptr,
            None,
        )
    };
    if query_err != ERROR_SUCCESS.0
        || data_ptr.is_null()
        || (data_size as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>()
    {
        return WifiStatus::Connected {
            ssid: String::new(),
            signal_quality: 100,
        };
    }
    let _data_guard = WlanMemoryGuard(data_ptr);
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
    WifiStatus::Connected {
        ssid,
        signal_quality,
    }
}

/// Disconnects the primary Wi-Fi adapter from its current network.
pub fn disconnect_wifi_network() -> bool {
    let Some((handle, guid, _)) = open_first_wlan_interface() else {
        return false;
    };
    let rc = unsafe { WlanDisconnect(handle.0, &guid, None) };
    rc == ERROR_SUCCESS.0
}

/// Deletes (forgets) a saved Wi-Fi profile via `WlanDeleteProfile`, falling back to `netsh`.
pub fn forget_wifi_network(ssid: &str, profile_name: Option<&str>) -> Result<(), String> {
    let target_name = profile_name
        .filter(|s| !s.is_empty())
        .unwrap_or(ssid);
    if target_name.is_empty() {
        return Err("Empty profile name".to_owned());
    }

    if let Some((handle, guid, _)) = open_first_wlan_interface() {
        let wide: Vec<u16> = target_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let rc = unsafe { WlanDeleteProfile(handle.0, &guid, PCWSTR(wide.as_ptr()), None) };
        if rc == ERROR_SUCCESS.0 {
            return Ok(());
        }
        if target_name != ssid && !ssid.is_empty() {
            let ssid_wide: Vec<u16> = ssid.encode_utf16().chain(std::iter::once(0)).collect();
            let rc2 =
                unsafe { WlanDeleteProfile(handle.0, &guid, PCWSTR(ssid_wide.as_ptr()), None) };
            if rc2 == ERROR_SUCCESS.0 {
                return Ok(());
            }
        }
    }

    // Fallback via `netsh wlan delete profile` (hidden window, zero console flash).
    let arg = format!("name={target_name}");
    let ok = Command::new("netsh.exe")
        .args(["wlan", "delete", "profile", &arg])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err("No saved profile to forget".to_owned())
    }
}

// --- Bluetooth Paired Devices & Radio Control (`BluetoothAPIs.dll` + WinRT Radio) ---

/// Paired/connected Bluetooth device enumerated via `BluetoothAPIs.dll`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDeviceInfo {
    pub name: String,
    pub address: u64,
    pub connected: bool,
    pub paired: bool,
    pub class_of_device: u32,
}

#[repr(C)]
struct BluetoothFindRadioParams {
    dw_size: u32,
}

#[repr(C)]
struct BluetoothDeviceSearchParams {
    dw_size: u32,
    f_return_authenticated: i32,
    f_return_remembered: i32,
    f_return_unknown: i32,
    f_return_connected: i32,
    f_issue_inquiry: i32,
    c_timeout_multiplier: u8,
    h_radio: HANDLE,
}

#[repr(C)]
struct BluetoothDeviceInfoRaw {
    dw_size: u32,
    address: u64,
    ul_class_of_device: u32,
    f_connected: i32,
    f_remembered: i32,
    f_authenticated: i32,
    st_last_seen: SYSTEMTIME,
    st_last_used: SYSTEMTIME,
    sz_name: [u16; 248],
}

impl Default for BluetoothDeviceInfoRaw {
    fn default() -> Self {
        Self {
            dw_size: size_of::<Self>() as u32,
            address: 0,
            ul_class_of_device: 0,
            f_connected: 0,
            f_remembered: 0,
            f_authenticated: 0,
            st_last_seen: SYSTEMTIME::default(),
            st_last_used: SYSTEMTIME::default(),
            sz_name: [0u16; 248],
        }
    }
}

type BtFindFirstRadioFn =
    unsafe extern "system" fn(*const BluetoothFindRadioParams, *mut HANDLE) -> HANDLE;
type BtFindRadioCloseFn = unsafe extern "system" fn(HANDLE) -> i32;
type BtFindFirstDeviceFn =
    unsafe extern "system" fn(*const BluetoothDeviceSearchParams, *mut BluetoothDeviceInfoRaw) -> HANDLE;
type BtFindNextDeviceFn =
    unsafe extern "system" fn(HANDLE, *mut BluetoothDeviceInfoRaw) -> i32;
type BtFindDeviceCloseFn = unsafe extern "system" fn(HANDLE) -> i32;
type BtSetServiceStateFn =
    unsafe extern "system" fn(HANDLE, *const BluetoothDeviceInfoRaw, *const GUID, u32) -> u32;

/// Queries `(bt_available, bt_radio_on, paired_devices)` via `BluetoothAPIs.dll`.
/// Connected devices are sorted first, followed alphabetically by device name.
pub fn query_bluetooth_status_and_devices() -> (bool, bool, Vec<BluetoothDeviceInfo>) {
    let Ok(dll) = (unsafe { LoadLibraryW(w!("BluetoothAPIs.dll")) }) else {
        return (false, false, Vec::new());
    };
    let _guard = DllGuard(dll);
    let (Some(p_fr), Some(p_frc), Some(p_fd), Some(p_fnd), Some(p_fdc)) = (unsafe {
        (
            GetProcAddress(dll, PCSTR(b"BluetoothFindFirstRadio\0".as_ptr())),
            GetProcAddress(dll, PCSTR(b"BluetoothFindRadioClose\0".as_ptr())),
            GetProcAddress(dll, PCSTR(b"BluetoothFindFirstDevice\0".as_ptr())),
            GetProcAddress(dll, PCSTR(b"BluetoothFindNextDevice\0".as_ptr())),
            GetProcAddress(dll, PCSTR(b"BluetoothFindDeviceClose\0".as_ptr())),
        )
    }) else {
        return (false, false, Vec::new());
    };

    let find_first_radio: BtFindFirstRadioFn = unsafe { std::mem::transmute(p_fr) };
    let find_radio_close: BtFindRadioCloseFn = unsafe { std::mem::transmute(p_frc) };
    let find_first_device: BtFindFirstDeviceFn = unsafe { std::mem::transmute(p_fd) };
    let find_next_device: BtFindNextDeviceFn = unsafe { std::mem::transmute(p_fnd) };
    let find_device_close: BtFindDeviceCloseFn = unsafe { std::mem::transmute(p_fdc) };

    let params = BluetoothFindRadioParams {
        dw_size: size_of::<BluetoothFindRadioParams>() as u32,
    };
    let mut h_radio = HANDLE::default();
    let h_find = unsafe { find_first_radio(&params, &mut h_radio) };
    let radio_on = !h_find.is_invalid() && !h_find.0.is_null();
    if radio_on {
        let _ = unsafe { find_radio_close(h_find) };
    }
    let _radio_guard = HandleGuard(h_radio);

    let mut devices = Vec::new();
    let search = BluetoothDeviceSearchParams {
        dw_size: size_of::<BluetoothDeviceSearchParams>() as u32,
        f_return_authenticated: 1,
        f_return_remembered: 1,
        f_return_unknown: 0,
        f_return_connected: 1,
        f_issue_inquiry: 0,
        c_timeout_multiplier: 0,
        h_radio: if radio_on { h_radio } else { HANDLE::default() },
    };
    let mut info = BluetoothDeviceInfoRaw::default();
    let dev_find = unsafe { find_first_device(&search, &mut info) };
    if !dev_find.is_invalid() && !dev_find.0.is_null() {
        loop {
            let end = info
                .sz_name
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.sz_name.len());
            let name = String::from_utf16_lossy(&info.sz_name[..end])
                .trim()
                .to_owned();
            if !name.is_empty() && info.address != 0 {
                devices.push(BluetoothDeviceInfo {
                    name,
                    address: info.address,
                    connected: info.f_connected != 0,
                    paired: info.f_remembered != 0 || info.f_authenticated != 0,
                    class_of_device: info.ul_class_of_device,
                });
            }
            info = BluetoothDeviceInfoRaw::default();
            if unsafe { find_next_device(dev_find, &mut info) } == 0 {
                break;
            }
        }
        let _ = unsafe { find_device_close(dev_find) };
    }

    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    // If paired devices exist even while radio is off, Bluetooth hardware is still present.
    let available = radio_on || !devices.is_empty();
    (available, radio_on, devices)
}

/// Toggles the Windows Bluetooth radio On/Off via WinRT `Windows.Devices.Radios.Radio`.
pub fn set_bluetooth_radio_enabled(enabled: bool) -> bool {
    let state_word = if enabled { "On" } else { "Off" };
    let script = format!(
        "Add-Type -AssemblyName System.Runtime.WindowsRuntime; \
        $asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }})[0]; \
        function Await($WinRtTask, $ResultType) {{ $asTask = $asTaskGeneric.MakeGenericMethod($ResultType); $netTask = $asTask.Invoke($null, @($WinRtTask)); $netTask.Wait(3500) | Out-Null; $netTask.Result }} \
        [Windows.Devices.Radios.Radio,Windows.System.Devices,ContentType=WindowsRuntime] | Out-Null; \
        [Windows.Devices.Radios.RadioState,Windows.System.Devices,ContentType=WindowsRuntime] | Out-Null; \
        $radios = Await ([Windows.Devices.Radios.Radio]::GetRadiosAsync()) ([System.Collections.Generic.IReadOnlyList[Windows.Devices.Radios.Radio]]); \
        $bt = $radios | Where-Object {{ $_.Kind -eq 'Bluetooth' }} | Select-Object -First 1; \
        if ($bt) {{ Await ($bt.SetStateAsync([Windows.Devices.Radios.RadioState]::{state_word})) ([Windows.Devices.Radios.RadioAccessStatus]) | Out-Null; exit 0 }} else {{ exit 1 }}"
    );
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

const BT_AUDIO_SINK_GUID: GUID = GUID::from_u128(0x0000110B_0000_1000_8000_00805F9B34FB);
const BT_HANDSFREE_GUID: GUID = GUID::from_u128(0x0000111E_0000_1000_8000_00805F9B34FB);
const BT_HID_GUID: GUID = GUID::from_u128(0x00001124_0000_1000_8000_00805F9B34FB);

/// Toggles service state on a paired Bluetooth device (Audio Sink / Handsfree / HID).
pub fn toggle_bluetooth_device_connection(address: u64, connect: bool) -> Result<(), String> {
    let dll = unsafe { LoadLibraryW(w!("BluetoothAPIs.dll")) }
        .map_err(|_| "Bluetooth API unavailable".to_owned())?;
    let _guard = DllGuard(dll);
    let p_fr = unsafe { GetProcAddress(dll, PCSTR(b"BluetoothFindFirstRadio\0".as_ptr())) }
        .ok_or_else(|| "BluetoothFindFirstRadio missing".to_owned())?;
    let p_frc = unsafe { GetProcAddress(dll, PCSTR(b"BluetoothFindRadioClose\0".as_ptr())) }
        .ok_or_else(|| "BluetoothFindRadioClose missing".to_owned())?;
    let p_set = unsafe { GetProcAddress(dll, PCSTR(b"BluetoothSetServiceState\0".as_ptr())) }
        .ok_or_else(|| "BluetoothSetServiceState missing".to_owned())?;

    let find_first_radio: BtFindFirstRadioFn = unsafe { std::mem::transmute(p_fr) };
    let find_radio_close: BtFindRadioCloseFn = unsafe { std::mem::transmute(p_frc) };
    let set_service_state: BtSetServiceStateFn = unsafe { std::mem::transmute(p_set) };

    let params = BluetoothFindRadioParams {
        dw_size: size_of::<BluetoothFindRadioParams>() as u32,
    };
    let mut h_radio = HANDLE::default();
    let h_find = unsafe { find_first_radio(&params, &mut h_radio) };
    if h_find.is_invalid() || h_find.0.is_null() {
        return Err("Bluetooth radio is off".to_owned());
    }
    let _ = unsafe { find_radio_close(h_find) };
    let _radio_guard = HandleGuard(h_radio);

    let dev = BluetoothDeviceInfoRaw {
        address,
        ..Default::default()
    };
    let flag: u32 = if connect { 1 } else { 0 };
    let mut any_ok = false;
    for svc in [&BT_AUDIO_SINK_GUID, &BT_HANDSFREE_GUID, &BT_HID_GUID] {
        let rc = unsafe { set_service_state(h_radio, &dev, svc, flag) };
        if rc == ERROR_SUCCESS.0 {
            any_ok = true;
        }
    }
    if any_ok {
        Ok(())
    } else {
        Err("Open Bluetooth Settings to manage this device".to_owned())
    }
}

// --- Windows 11 Do Not Disturb / Focus Assist (WNF `WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED`) ---

const WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED: [u32; 2] = [0xA3BF_1C75, 0x0D83_063E];

type RtlQueryWnfStateDataFn = unsafe extern "system" fn(
    *const [u32; 2],
    *const c_void,
    *const c_void,
    *mut u32,
    *mut c_void,
    *mut u32,
) -> i32;

type RtlUpdateWnfStateDataFn = unsafe extern "system" fn(
    *const [u32; 2],
    *const c_void,
    u32,
    *const c_void,
    *const c_void,
    u32,
    u32,
) -> i32;

/// Queries Windows 11 Focus Assist / Do Not Disturb active state (`true` = Priority/Alarms Only).
pub fn query_dnd_enabled() -> Option<bool> {
    let dll = unsafe { LoadLibraryW(w!("ntdll.dll")) }.ok()?;
    let _guard = DllGuard(dll);
    let proc = unsafe { GetProcAddress(dll, PCSTR(b"RtlQueryWnfStateData\0".as_ptr())) }?;
    let query_fn: RtlQueryWnfStateDataFn = unsafe { std::mem::transmute(proc) };

    let mut change_stamp: u32 = 0;
    let mut profile: i32 = 0;
    let mut buf_size: u32 = size_of::<i32>() as u32;
    let status = unsafe {
        query_fn(
            &WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED,
            null(),
            null(),
            &mut change_stamp,
            (&mut profile as *mut i32).cast::<c_void>(),
            &mut buf_size,
        )
    };
    if status >= 0 && buf_size >= 4 {
        Some(profile != 0)
    } else {
        None
    }
}

/// Sets Windows 11 Focus Assist / Do Not Disturb (`true` = Priority Only, `false` = Off).
pub fn set_dnd_enabled(enabled: bool) -> bool {
    let Ok(dll) = (unsafe { LoadLibraryW(w!("ntdll.dll")) }) else {
        return false;
    };
    let _guard = DllGuard(dll);
    let Some(proc) = (unsafe { GetProcAddress(dll, PCSTR(b"RtlUpdateWnfStateData\0".as_ptr())) })
    else {
        return false;
    };
    let update_fn: RtlUpdateWnfStateDataFn = unsafe { std::mem::transmute(proc) };

    let profile: i32 = if enabled { 1 } else { 0 };
    let status = unsafe {
        update_fn(
            &WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED,
            (&profile as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
            null(),
            null(),
            0,
            0,
        )
    };
    status >= 0
}

// --- Windows Power / Performance Mode (`powrprof.dll`) ---

/// Windows power mode shown in Notch Home's Battery/Performance tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerPerformanceMode {
    PowerSaver,
    #[default]
    Balanced,
    BestPerformance,
}

impl PowerPerformanceMode {
    pub const fn next(self) -> Self {
        match self {
            Self::PowerSaver => Self::Balanced,
            Self::Balanced => Self::BestPerformance,
            Self::BestPerformance => Self::PowerSaver,
        }
    }

    pub const fn label(self, is_id: bool) -> &'static str {
        match (self, is_id) {
            (Self::PowerSaver, false) => "Power Saver",
            (Self::PowerSaver, true) => "Hemat Daya",
            (Self::Balanced, false) => "Balanced",
            (Self::Balanced, true) => "Seimbang",
            (Self::BestPerformance, false) => "Performance",
            (Self::BestPerformance, true) => "Performa",
        }
    }
}

const OVERLAY_POWER_SAVER: GUID = GUID::from_u128(0x961C_C777_2547_4F9D_8174_7D86_181B_8A7A);
const OVERLAY_BALANCED: GUID = GUID::from_u128(0);
const OVERLAY_BEST_PERFORMANCE: GUID = GUID::from_u128(0xDED5_74B5_45A0_4F42_8737_4634_5C09_C238);

const SCHEME_POWER_SAVER: GUID = GUID::from_u128(0xA184_1308_3541_4FAB_BC81_F715_56F2_0B4A);
const SCHEME_BALANCED: GUID = GUID::from_u128(0x381B_4222_F694_41F0_9685_FF5B_B260_DF2E);
const SCHEME_HIGH_PERFORMANCE: GUID = GUID::from_u128(0x8C5E_7FDA_E8BF_4A96_9A85_A6E2_3A8C_635C);

type PowerGetEffectiveOverlaySchemeFn = unsafe extern "system" fn(*mut GUID) -> u32;
type PowerSetActiveOverlaySchemeFn = unsafe extern "system" fn(*const GUID) -> u32;

/// Queries the active Windows power mode (Overlay Scheme -> Active Power Scheme fallback).
pub fn query_power_performance_mode() -> PowerPerformanceMode {
    if let Ok(dll) = unsafe { LoadLibraryW(w!("powrprof.dll")) } {
        let _guard = DllGuard(dll);
        if let Some(proc) =
            unsafe { GetProcAddress(dll, PCSTR(b"PowerGetEffectiveOverlayScheme\0".as_ptr())) }
        {
            let get_overlay: PowerGetEffectiveOverlaySchemeFn = unsafe { std::mem::transmute(proc) };
            let mut guid = GUID::zeroed();
            if unsafe { get_overlay(&mut guid) } == ERROR_SUCCESS.0 {
                if guid == OVERLAY_POWER_SAVER {
                    return PowerPerformanceMode::PowerSaver;
                }
                if guid == OVERLAY_BEST_PERFORMANCE {
                    return PowerPerformanceMode::BestPerformance;
                }
                if guid == OVERLAY_BALANCED {
                    // Balanced overlay: double-check active classic scheme in case user is on High Perf plan.
                }
            }
        }
    }

    let mut active_ptr: *mut GUID = null_mut();
    if unsafe { PowerGetActiveScheme(None, &mut active_ptr) } == ERROR_SUCCESS
        && !active_ptr.is_null()
    {
        let guid = unsafe { *active_ptr };
        let _ = unsafe { LocalFree(Some(HLOCAL(active_ptr.cast::<c_void>()))) };
        if guid == SCHEME_POWER_SAVER {
            return PowerPerformanceMode::PowerSaver;
        }
        if guid == SCHEME_HIGH_PERFORMANCE {
            return PowerPerformanceMode::BestPerformance;
        }
    }
    PowerPerformanceMode::Balanced
}

/// Switches the active Windows power mode (Overlay Scheme first, then classic Power Scheme fallback).
pub fn set_power_performance_mode(mode: PowerPerformanceMode) -> bool {
    let overlay_guid = match mode {
        PowerPerformanceMode::PowerSaver => OVERLAY_POWER_SAVER,
        PowerPerformanceMode::Balanced => OVERLAY_BALANCED,
        PowerPerformanceMode::BestPerformance => OVERLAY_BEST_PERFORMANCE,
    };
    if let Ok(dll) = unsafe { LoadLibraryW(w!("powrprof.dll")) } {
        let _guard = DllGuard(dll);
        if let Some(proc) =
            unsafe { GetProcAddress(dll, PCSTR(b"PowerSetActiveOverlayScheme\0".as_ptr())) }
        {
            let set_overlay: PowerSetActiveOverlaySchemeFn = unsafe { std::mem::transmute(proc) };
            if unsafe { set_overlay(&overlay_guid) } == ERROR_SUCCESS.0 {
                return true;
            }
        }
    }

    let scheme_guid = match mode {
        PowerPerformanceMode::PowerSaver => SCHEME_POWER_SAVER,
        PowerPerformanceMode::Balanced => SCHEME_BALANCED,
        PowerPerformanceMode::BestPerformance => SCHEME_HIGH_PERFORMANCE,
    };
    let rc = unsafe { PowerSetActiveScheme(None, Some(&scheme_guid)) };
    rc == ERROR_SUCCESS
}

/// Launches a Windows Settings URI (`ms-settings:network-wifi`, `ms-settings:bluetooth`, etc.).
pub fn open_windows_settings_uri(uri: &str) {
    let wide: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            Some(HWND::default()),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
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
