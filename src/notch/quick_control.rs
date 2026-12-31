//! Non-blocking background worker for Notch Home Quick Control & Wi-Fi / Bluetooth sub-views.
//!
//! All Win32 / WLAN / Bluetooth / Audio / Brightness / Power / DND calls are delegated to
//! [`crate::win32::system_status`] on this dedicated worker thread so the 144 Hz Direct2D UI
//! thread never stalls during Wi-Fi scans, radio toggles, or WMI/DDC brightness updates.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::win32::system_status::{
    AudioAppSession, AudioOutputDevice, AudioSessionKey, AudioStatus, BluetoothDeviceInfo,
    PowerPerformanceMode, WifiNetworkInfo, WifiStatus, connect_wifi_network,
    disconnect_wifi_network, forget_wifi_network, query_audio_app_sessions,
    query_audio_output_devices, query_audio_status, query_bluetooth_status_and_devices,
    query_display_brightness, query_dnd_enabled, query_power_performance_mode,
    query_wifi_adapter_status, query_wifi_radio_enabled, scan_wifi_networks, set_audio_app_mute,
    set_audio_app_volume, set_bluetooth_radio_enabled, set_default_audio_output_device,
    set_display_brightness, set_dnd_enabled, set_master_mute, set_master_volume_percent,
    set_power_performance_mode, set_wifi_radio_enabled, toggle_bluetooth_device_connection,
};

/// Custom Win32 message posted to `NotchWindow` when a fresh [`QuickControlSnapshot`] is ready.
pub const WM_APP_NOTCH_QC_EVENT: u32 = WM_APP + 112;

/// Immutable UI snapshot delivered to `NotchState::qc` on the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickControlSnapshot {
    pub has_sample: bool,
    pub wifi_status: WifiStatus,
    pub wifi_radio_on: bool,
    pub wifi_networks: Vec<WifiNetworkInfo>,
    pub wifi_scanning: bool,
    pub wifi_connecting_ssid: Option<String>,
    pub wifi_error: Option<(String, String)>,
    pub bt_available: bool,
    pub bt_radio_on: bool,
    pub bt_devices: Vec<BluetoothDeviceInfo>,
    pub bt_busy_addr: Option<u64>,
    pub bt_status_msg: Option<String>,
    pub dnd_enabled: bool,
    pub power_mode: PowerPerformanceMode,
    pub brightness_percent: u8,
    pub brightness_supported: bool,
    pub volume_percent: u8,
    pub volume_muted: bool,
    pub audio_available: bool,
    pub audio_devices: Vec<AudioOutputDevice>,
    pub audio_sessions: Vec<AudioAppSession>,
    pub audio_switch_failed: bool,
    pub audio_busy_id: Option<String>,
}

impl Default for QuickControlSnapshot {
    fn default() -> Self {
        Self {
            has_sample: false,
            wifi_status: WifiStatus::Unavailable,
            wifi_radio_on: false,
            wifi_networks: Vec::new(),
            wifi_scanning: false,
            wifi_connecting_ssid: None,
            wifi_error: None,
            bt_available: false,
            bt_radio_on: false,
            bt_devices: Vec::new(),
            bt_busy_addr: None,
            bt_status_msg: None,
            dnd_enabled: false,
            power_mode: PowerPerformanceMode::Balanced,
            brightness_percent: 75,
            brightness_supported: true,
            volume_percent: 50,
            volume_muted: false,
            audio_available: true,
            audio_devices: Vec::new(),
            audio_sessions: Vec::new(),
            audio_switch_failed: false,
            audio_busy_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum QuickControlRowId {
    Audio(String),
    Wifi(String),
    Bluetooth(u64),
}

impl QuickControlSnapshot {
    pub fn set_bluetooth_devices(
        &mut self,
        mut devices: Vec<BluetoothDeviceInfo>,
        preferred: Option<u64>,
    ) {
        let previous = self
            .bt_devices
            .first()
            .filter(|d| d.connected)
            .map(|d| d.address);
        if let Some(idx) = [preferred, previous]
            .into_iter()
            .flatten()
            .find_map(|address| {
                devices
                    .iter()
                    .position(|device| device.connected && device.address == address)
            })
        {
            devices[..=idx].rotate_right(1);
        }
        self.bt_devices = devices;
    }

    /// Short subtitle shown inside the Root Home Wi-Fi tile (strictly reflects Wi-Fi radio state,
    /// never misreporting wired Ethernet as Wi-Fi On).
    pub fn wifi_subtitle(&self, is_id: bool) -> String {
        if !self.wifi_radio_on {
            return if is_id { "Mati" } else { "Off" }.to_owned();
        }
        match &self.wifi_status {
            WifiStatus::Connected { ssid, .. } if !ssid.is_empty() => ssid.clone(),
            WifiStatus::Connected { .. } => {
                if is_id { "Terhubung" } else { "Connected" }.to_owned()
            }
            WifiStatus::Disconnected | WifiStatus::Ethernet | WifiStatus::Unavailable => {
                if is_id { "Tidak terhubung" } else { "Not connected" }.to_owned()
            }
        }
    }

    /// Name of the currently active default audio output device, if known.
    pub fn active_audio_device_name(&self) -> Option<&str> {
        self.audio_devices
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.name.as_str())
    }

    /// Short subtitle shown inside the Root Home Bluetooth tile.
    pub fn bluetooth_subtitle(&self, is_id: bool) -> String {
        if !self.bt_radio_on {
            return if is_id { "Mati" } else { "Off" }.to_owned();
        }
        if let Some(dev) = self.bt_devices.iter().find(|d| d.connected) {
            return dev.name.clone();
        }
        if is_id { "Aktif" } else { "On" }.to_owned()
    }
}

enum QuickControlCmd {
    RefreshSummary,
    RefreshWifi {
        trigger_scan: bool,
    },
    SetWifiEnabled(bool),
    ConnectWifi {
        ssid: String,
        profile_name: Option<String>,
        password: Option<String>,
        is_wpa3: bool,
    },
    DisconnectWifi,
    ForgetWifi {
        ssid: String,
        profile_name: Option<String>,
    },
    RefreshBluetooth,
    SetBluetoothEnabled(bool),
    ToggleBluetoothDevice {
        address: u64,
        connect: bool,
    },
    RefreshAudioOutputs,
    SetAudioOutput(String),
    SetAppVolume(AudioSessionKey, u8),
    SetAppMute(AudioSessionKey, bool),
    SetDnd(bool),
    SetPowerMode(PowerPerformanceMode),
    SetBrightness(u8),
    SetVolume(u8),
    SetMute(bool),
    Shutdown,
}

/// Lightweight cloneable command sender held by `NotchWindow`.
#[derive(Clone)]
pub struct QuickControlRequester {
    tx: mpsc::Sender<QuickControlCmd>,
}

impl QuickControlRequester {
    pub fn refresh_summary(&self) {
        let _ = self.tx.send(QuickControlCmd::RefreshSummary);
    }

    pub fn refresh_wifi(&self, trigger_scan: bool) {
        let _ = self.tx.send(QuickControlCmd::RefreshWifi { trigger_scan });
    }

    pub fn set_wifi_enabled(&self, enabled: bool) {
        let _ = self.tx.send(QuickControlCmd::SetWifiEnabled(enabled));
    }

    pub fn connect_wifi(
        &self,
        ssid: String,
        profile_name: Option<String>,
        password: Option<String>,
        is_wpa3: bool,
    ) {
        let _ = self.tx.send(QuickControlCmd::ConnectWifi {
            ssid,
            profile_name,
            password,
            is_wpa3,
        });
    }

    pub fn disconnect_wifi(&self) {
        let _ = self.tx.send(QuickControlCmd::DisconnectWifi);
    }

    pub fn forget_wifi(&self, ssid: String, profile_name: Option<String>) {
        let _ = self
            .tx
            .send(QuickControlCmd::ForgetWifi { ssid, profile_name });
    }

    pub fn refresh_bluetooth(&self) {
        let _ = self.tx.send(QuickControlCmd::RefreshBluetooth);
    }

    pub fn set_bluetooth_enabled(&self, enabled: bool) {
        let _ = self.tx.send(QuickControlCmd::SetBluetoothEnabled(enabled));
    }

    pub fn toggle_bluetooth_device(&self, address: u64, connect: bool) {
        let _ = self
            .tx
            .send(QuickControlCmd::ToggleBluetoothDevice { address, connect });
    }

    pub fn refresh_audio_outputs(&self) {
        let _ = self.tx.send(QuickControlCmd::RefreshAudioOutputs);
    }

    pub fn set_app_volume(&self, key: AudioSessionKey, percent: u8) {
        let _ = self.tx.send(QuickControlCmd::SetAppVolume(key, percent));
    }

    pub fn set_app_mute(&self, key: AudioSessionKey, muted: bool) {
        let _ = self.tx.send(QuickControlCmd::SetAppMute(key, muted));
    }

    pub fn set_audio_output(&self, device_id: String) {
        let _ = self.tx.send(QuickControlCmd::SetAudioOutput(device_id));
    }

    pub fn set_dnd(&self, enabled: bool) {
        let _ = self.tx.send(QuickControlCmd::SetDnd(enabled));
    }

    pub fn set_power_mode(&self, mode: PowerPerformanceMode) {
        let _ = self.tx.send(QuickControlCmd::SetPowerMode(mode));
    }

    pub fn set_brightness(&self, percent: u8) {
        let _ = self.tx.send(QuickControlCmd::SetBrightness(percent.min(100)));
    }

    pub fn set_volume(&self, percent: u8) {
        let _ = self.tx.send(QuickControlCmd::SetVolume(percent.min(100)));
    }

    pub fn set_mute(&self, muted: bool) {
        let _ = self.tx.send(QuickControlCmd::SetMute(muted));
    }
}

/// Lock-free coalescing receiver for [`QuickControlSnapshot`] updates on the UI thread.
pub struct QuickControlReceiver {
    rx: Receiver<QuickControlSnapshot>,
    event_pending: Arc<AtomicBool>,
}

impl QuickControlReceiver {
    /// Clears the coalesced Win32 message flag and drains all queued snapshots without blocking,
    /// returning only the newest snapshot if any arrived.
    pub fn take_latest(&self) -> Option<QuickControlSnapshot> {
        self.event_pending.store(false, Ordering::Release);
        let mut latest = None;
        while let Ok(snap) = self.rx.try_recv() {
            latest = Some(snap);
        }
        latest
    }
}

/// Background worker owning the Quick Control polling/action thread.
pub struct QuickControlWorkerHandle {
    tx: mpsc::Sender<QuickControlCmd>,
    join: Option<JoinHandle<()>>,
}

impl QuickControlWorkerHandle {
    pub fn spawn(hwnd: HWND) -> (Self, QuickControlRequester, QuickControlReceiver) {
        let (cmd_tx, cmd_rx) = mpsc::channel::<QuickControlCmd>();
        let (snap_tx, snap_rx) = mpsc::channel::<QuickControlSnapshot>();
        let event_pending = Arc::new(AtomicBool::new(false));
        let worker_pending = Arc::clone(&event_pending);
        let hwnd_raw = hwnd.0 as isize;
        let requester = QuickControlRequester { tx: cmd_tx.clone() };

        let join = thread::Builder::new()
            .name("lyco-notch-quick-control".to_owned())
            .spawn(move || worker_loop(hwnd_raw, cmd_rx, snap_tx, worker_pending))
            .ok();

        (
            Self { tx: cmd_tx, join },
            requester,
            QuickControlReceiver {
                rx: snap_rx,
                event_pending,
            },
        )
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(QuickControlCmd::Shutdown);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for QuickControlWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn post_snapshot(
    hwnd_raw: isize,
    snap_tx: &Sender<QuickControlSnapshot>,
    event_pending: &AtomicBool,
    snap: &QuickControlSnapshot,
) {
    let _ = snap_tx.send(snap.clone());
    // Coalesce bursts into at most one queued `WM_APP_NOTCH_QC_EVENT` so background Wi-Fi work
    // never floods the UI message loop during Notch collapse animations.
    if !event_pending.swap(true, Ordering::AcqRel) {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        if !hwnd.is_invalid() {
            // SAFETY: Posting custom `WM_APP_NOTCH_QC_EVENT` to live Notch HWND is thread-safe.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_NOTCH_QC_EVENT, WPARAM(0), LPARAM(0)) };
        } else {
            event_pending.store(false, Ordering::Release);
        }
    }
}

fn refresh_summary_into(
    snap: &mut QuickControlSnapshot,
    allow_wmi_brightness: bool,
    preferred_bt_device: Option<u64>,
) {
    snap.wifi_status = query_wifi_adapter_status();
    snap.wifi_radio_on = query_wifi_radio_enabled().unwrap_or(snap.wifi_status.is_wifi_connected());

    let (bt_avail, bt_on, bt_devs) = query_bluetooth_status_and_devices();
    snap.bt_available = bt_avail;
    snap.bt_radio_on = bt_on;
    snap.set_bluetooth_devices(bt_devs, preferred_bt_device);

    if let Some(dnd) = query_dnd_enabled() {
        snap.dnd_enabled = dnd;
    }
    snap.power_mode = query_power_performance_mode();

    refresh_audio_summary_into(snap);

    if let Some(br) = query_display_brightness(allow_wmi_brightness) {
        snap.brightness_percent = br;
        snap.brightness_supported = true;
    } else if !snap.has_sample {
        // Keep slider interactive if WMI wasn't probed yet, or mark unsupported once probed.
        snap.brightness_supported = !allow_wmi_brightness;
    }

    snap.has_sample = true;
}

fn refresh_audio_summary_into(snap: &mut QuickControlSnapshot) {
    match query_audio_status() {
        AudioStatus::Active { percent, muted } => {
            snap.audio_available = true;
            snap.volume_percent = percent;
            snap.volume_muted = muted;
        }
        AudioStatus::Unavailable => {
            snap.audio_available = false;
        }
    }
    snap.audio_devices = query_audio_output_devices();
    let default_id = snap
        .audio_devices
        .iter()
        .find(|device| device.is_default)
        .map(|device| device.id.as_str());
    snap.audio_sessions
        .retain(|session| Some(session.key.device_id.as_str()) == default_id);
}

fn refresh_audio_into(snap: &mut QuickControlSnapshot) {
    refresh_audio_summary_into(snap);
    snap.audio_sessions = snap
        .audio_devices
        .iter()
        .find(|device| device.is_default)
        .map_or_else(Vec::new, |device| query_audio_app_sessions(&device.id));
}

fn worker_loop(
    hwnd_raw: isize,
    cmd_rx: Receiver<QuickControlCmd>,
    snap_tx: Sender<QuickControlSnapshot>,
    event_pending: Arc<AtomicBool>,
) {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut snap = QuickControlSnapshot::default();
    let mut wmi_brightness_probed = false;
    let mut preferred_bt_device = None;

    while let Ok(first_cmd) = cmd_rx.recv() {
        // Coalesce bursty slider drags and redundant Wi-Fi / summary refreshes so rapid
        // open/close or toggle bursts never queue back-to-back blocking wlanapi calls.
        let mut pending: Vec<QuickControlCmd> = vec![first_cmd];
        while let Ok(more) = cmd_rx.try_recv() {
            match &more {
                QuickControlCmd::SetVolume(_) => {
                    pending.retain(|c| !matches!(c, QuickControlCmd::SetVolume(_)));
                }
                QuickControlCmd::SetBrightness(_) => {
                    pending.retain(|c| !matches!(c, QuickControlCmd::SetBrightness(_)));
                }
                QuickControlCmd::RefreshAudioOutputs => {
                    pending.retain(|c| !matches!(c, QuickControlCmd::RefreshAudioOutputs));
                }
                QuickControlCmd::RefreshSummary => {
                    pending.retain(|c| !matches!(c, QuickControlCmd::RefreshSummary));
                }
                QuickControlCmd::RefreshWifi { trigger_scan } => {
                    let any_scan = *trigger_scan
                        || pending.iter().any(|c| {
                            matches!(c, QuickControlCmd::RefreshWifi { trigger_scan: true })
                        });
                    pending.retain(|c| !matches!(c, QuickControlCmd::RefreshWifi { .. }));
                    pending.push(QuickControlCmd::RefreshWifi {
                        trigger_scan: any_scan,
                    });
                    continue;
                }
                QuickControlCmd::SetWifiEnabled(_) => {
                    pending.retain(|c| !matches!(c, QuickControlCmd::SetWifiEnabled(_)));
                }
                QuickControlCmd::RefreshBluetooth => {
                    pending.retain(|c| !matches!(c, QuickControlCmd::RefreshBluetooth));
                }
                QuickControlCmd::SetAppVolume(next, _) => {
                    pending.retain(|c| {
                        !matches!(c, QuickControlCmd::SetAppVolume(prev, _) if prev == next)
                    });
                }
                _ => {}
            }
            pending.push(more);
        }

        for cmd in pending {
            match cmd {
                QuickControlCmd::Shutdown => {
                    if com_ok {
                        unsafe { CoUninitialize() };
                    }
                    return;
                }
                QuickControlCmd::RefreshSummary => {
                    let probe_wmi = !wmi_brightness_probed;
                    wmi_brightness_probed = true;
                    refresh_summary_into(&mut snap, probe_wmi, preferred_bt_device);
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::RefreshWifi { trigger_scan } => {
                    snap.wifi_scanning = true;
                    snap.wifi_error = None;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);

                    let (radio_opt, networks) = scan_wifi_networks(trigger_scan);
                    if trigger_scan {
                        // Brief settle window so newly scanned APs show up when list was stale.
                        thread::sleep(Duration::from_millis(280));
                        let (radio2, networks2) = scan_wifi_networks(false);
                        snap.wifi_radio_on = radio2.or(radio_opt).unwrap_or(false);
                        snap.wifi_networks = if networks2.is_empty() { networks } else { networks2 };
                    } else {
                        snap.wifi_radio_on = radio_opt.unwrap_or(false);
                        snap.wifi_networks = networks;
                    }
                    snap.wifi_status = query_wifi_adapter_status();
                    snap.wifi_scanning = false;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetWifiEnabled(enabled) => {
                    snap.wifi_error = None;
                    let _ = set_wifi_radio_enabled(enabled);
                    thread::sleep(Duration::from_millis(320));
                    snap.wifi_status = query_wifi_adapter_status();
                    let (radio_opt, networks) = scan_wifi_networks(enabled);
                    snap.wifi_radio_on = radio_opt.unwrap_or(enabled);
                    snap.wifi_networks = if snap.wifi_radio_on { networks } else { Vec::new() };
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::ConnectWifi {
                    ssid,
                    profile_name,
                    password,
                    is_wpa3,
                } => {
                    snap.wifi_connecting_ssid = Some(ssid.clone());
                    snap.wifi_error = None;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);

                    match connect_wifi_network(
                        &ssid,
                        profile_name.as_deref(),
                        password.as_deref(),
                        is_wpa3,
                    ) {
                        Ok(()) => {
                            // Poll briefly while Windows completes handshake.
                            for _ in 0..6 {
                                thread::sleep(Duration::from_millis(450));
                                let st = query_wifi_adapter_status();
                                if matches!(&st, WifiStatus::Connected { ssid: cur, .. } if cur == &ssid) {
                                    break;
                                }
                            }
                            let (radio_opt, networks) = scan_wifi_networks(false);
                            snap.wifi_radio_on = radio_opt.unwrap_or(true);
                            snap.wifi_networks = networks;
                            snap.wifi_status = query_wifi_adapter_status();
                        }
                        Err(err) => {
                            snap.wifi_error = Some((ssid, err));
                        }
                    }
                    snap.wifi_connecting_ssid = None;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::DisconnectWifi => {
                    let _ = disconnect_wifi_network();
                    thread::sleep(Duration::from_millis(250));
                    let (radio_opt, networks) = scan_wifi_networks(false);
                    snap.wifi_radio_on = radio_opt.unwrap_or(snap.wifi_radio_on);
                    snap.wifi_networks = networks;
                    snap.wifi_status = query_wifi_adapter_status();
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::ForgetWifi { ssid, profile_name } => {
                    snap.wifi_error = None;
                    if matches!(&snap.wifi_status, WifiStatus::Connected { ssid: cur, .. } if cur == &ssid) {
                        let _ = disconnect_wifi_network();
                        thread::sleep(Duration::from_millis(160));
                    }
                    if let Err(err) = forget_wifi_network(&ssid, profile_name.as_deref()) {
                        snap.wifi_error = Some((ssid, err));
                    }
                    thread::sleep(Duration::from_millis(220));
                    let (radio_opt, networks) = scan_wifi_networks(false);
                    snap.wifi_radio_on = radio_opt.unwrap_or(snap.wifi_radio_on);
                    snap.wifi_networks = networks;
                    snap.wifi_status = query_wifi_adapter_status();
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::RefreshBluetooth => {
                    snap.bt_status_msg = None;
                    let (avail, on, devs) = query_bluetooth_status_and_devices();
                    snap.bt_available = avail;
                    snap.bt_radio_on = on;
                    snap.set_bluetooth_devices(devs, preferred_bt_device);
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetBluetoothEnabled(enabled) => {
                    snap.bt_status_msg = None;
                    let _ = set_bluetooth_radio_enabled(enabled);
                    thread::sleep(Duration::from_millis(400));
                    let (avail, on, devs) = query_bluetooth_status_and_devices();
                    snap.bt_available = avail || enabled;
                    snap.bt_radio_on = on;
                    snap.set_bluetooth_devices(devs, preferred_bt_device);
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::ToggleBluetoothDevice { address, connect } => {
                    snap.bt_busy_addr = Some(address);
                    snap.bt_status_msg = None;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);

                    if let Err(msg) = toggle_bluetooth_device_connection(address, connect) {
                        snap.bt_status_msg = Some(msg);
                    } else {
                        if connect {
                            preferred_bt_device = Some(address);
                        } else if preferred_bt_device == Some(address) {
                            preferred_bt_device = None;
                        }
                        thread::sleep(Duration::from_millis(450));
                    }
                    let (avail, on, devs) = query_bluetooth_status_and_devices();
                    snap.bt_available = avail;
                    snap.bt_radio_on = on;
                    snap.set_bluetooth_devices(devs, preferred_bt_device);
                    snap.bt_busy_addr = None;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::RefreshAudioOutputs => {
                    refresh_audio_into(&mut snap);
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetAudioOutput(device_id) => {
                    snap.audio_busy_id = Some(device_id.clone());
                    snap.audio_switch_failed = false;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                    if let Err(err) = set_default_audio_output_device(&device_id) {
                        tracing::warn!(error = %err, "Failed to switch default audio output device");
                        snap.audio_switch_failed = true;
                    }
                    refresh_audio_into(&mut snap);
                    snap.audio_busy_id = None;
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetAppVolume(key, percent) => {
                    if set_audio_app_volume(&key, percent) {
                        if let Some(session) = snap.audio_sessions.iter_mut().find(|s| s.key == key)
                        {
                            session.percent = percent.min(100);
                        }
                    } else {
                        refresh_audio_into(&mut snap);
                    }
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetAppMute(key, muted) => {
                    if set_audio_app_mute(&key, muted) {
                        if let Some(session) = snap.audio_sessions.iter_mut().find(|s| s.key == key)
                        {
                            session.muted = muted;
                        }
                    } else {
                        refresh_audio_into(&mut snap);
                    }
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetDnd(enabled) => {
                    if set_dnd_enabled(enabled) {
                        snap.dnd_enabled = query_dnd_enabled().unwrap_or(enabled);
                    } else {
                        snap.dnd_enabled = enabled;
                    }
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetPowerMode(mode) => {
                    let _ = set_power_performance_mode(mode);
                    snap.power_mode = query_power_performance_mode();
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetBrightness(pct) => {
                    let clamped = pct.min(100);
                    let ok = set_display_brightness(clamped);
                    snap.brightness_percent = clamped;
                    if ok {
                        snap.brightness_supported = true;
                    }
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetVolume(pct) => {
                    let clamped = pct.min(100);
                    if set_master_volume_percent(clamped) {
                        snap.volume_percent = clamped;
                        if clamped > 0 {
                            snap.volume_muted = false;
                        }
                        snap.audio_available = true;
                    }
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
                QuickControlCmd::SetMute(muted) => {
                    if set_master_mute(muted) {
                        snap.volume_muted = muted;
                        snap.audio_available = true;
                    }
                    post_snapshot(hwnd_raw, &snap_tx, &event_pending, &snap);
                }
            }
        }
    }

    if com_ok {
        unsafe { CoUninitialize() };
    }
}
