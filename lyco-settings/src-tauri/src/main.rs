// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dpapi;

use std::fs::{self, File};
use std::io::Write;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::Manager;
use toml_edit::{Array, DocumentMut, Item, Value};

const CONFIG_FILE_NAME: &str = "config.toml";
const APPDATA_SUBDIR: &str = "lyco-shell";
const PROGRAM_FILES_LYCO_DIR: &str = r"C:\Program Files\lyco-shell";
const SHELL_EXE_NAME: &str = "lyco-shell.exe";
const NOTCH_EXE_NAME: &str = "lyco-notch.exe";

/// Visual theme for `lyco-shell`'s Floating Bottom Dock, matching `src/config.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockTheme {
    #[default]
    Dark,
    Light,
    #[serde(alias = "frosted")]
    Acrylic,
    Translucent,
}

impl DockTheme {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Acrylic => "acrylic",
            Self::Translucent => "translucent",
        }
    }
}

/// Visual size preset for `lyco-shell`'s Floating Bottom Dock, matching `src/config.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockSize {
    #[default]
    Small,
    Medium,
    Large,
}

impl DockSize {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }
}

const fn default_dock_magnification() -> u8 {
    50
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockVisibilityMode {
    #[default]
    #[serde(alias = "always_visible")]
    AlwaysShow,
    #[serde(alias = "auto_hide_on_maximize")]
    SmartHide,
    AutoHide,
}

impl DockVisibilityMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AlwaysShow => "always_show",
            Self::SmartHide => "smart_hide",
            Self::AutoHide => "auto_hide",
        }
    }
}

pub const fn normalize_dock_magnification(raw: u8) -> u8 {
    if raw < 13 {
        0
    } else if raw < 38 {
        25
    } else if raw < 63 {
        50
    } else if raw < 88 {
        75
    } else {
        100
    }
}

const fn default_true() -> bool {
    true
}

const fn default_auto_collapse_delay_ms() -> u64 {
    2000
}

fn default_surface_style() -> String {
    "light".to_string()
}

fn default_language() -> String {
    "en".to_string()
}

fn normalize_language(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "id" => "id".to_string(),
        _ => "en".to_string(),
    }
}

/// Restricts surface_style to the values understood by lyco-shell (pitch, dark, crylic).
fn normalize_surface_style(value: &str) -> String {
    match value {
        "pitch" | "dark" | "light" => value.to_string(),
        "acrylic" => "light".to_string(),
        _ => default_surface_style(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryDisplayMode {
    Icon,
    #[default]
    IconAndPercent,
    Percent,
    None,
}

impl BatteryDisplayMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Icon => "icon",
            Self::IconAndPercent => "icon_and_percent",
            Self::Percent => "percent",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactDateFormat {
    #[default]
    DayMonthShort,
    DayMonthNumeric,
    None,
}

impl CompactDateFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DayMonthShort => "day_month_short",
            Self::DayMonthNumeric => "day_month_numeric",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinnedAppView {
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_exe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

fn default_pinned_apps() -> Vec<PinnedAppView> {
    vec![PinnedAppView {
        name: "File Explorer".to_owned(),
        path: r"C:\Windows\explorer.exe".to_owned(),
        args: None,
        match_exe: Some("explorer.exe".to_owned()),
        aumid: None,
        extra: toml::Table::new(),
    }]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAutoCloseMode {
    #[default]
    #[serde(rename = "auto_close_5s")]
    AutoClose5s,
    #[serde(rename = "esc_only")]
    EscOnly,
}

impl ShortcutAutoCloseMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutoClose5s => "auto_close_5s",
            Self::EscOnly => "esc_only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhatsAppNotifPrivacy {
    CountOnly,
    #[default]
    SenderOnly,
    Full,
}

impl WhatsAppNotifPrivacy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CountOnly => "count_only",
            Self::SenderOnly => "sender_only",
            Self::Full => "full",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LycoPalette {
    #[default]
    Default,
    Disable,
    Merah,
    Kuning,
    Hijau,
    Biru,
    Ungu,
    Pink,
    Orange,
}

impl LycoPalette {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Disable => "disable",
            Self::Merah => "merah",
            Self::Kuning => "kuning",
            Self::Hijau => "hijau",
            Self::Biru => "biru",
            Self::Ungu => "ungu",
            Self::Pink => "pink",
            Self::Orange => "orange",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotchLanguage {
    #[default]
    En,
    Id,
}

impl NotchLanguage {
    fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Id => "id",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LycoduckModeSetting {
    #[default]
    Auto,
    WakeUp,
    Productive,
    Sleep,
}

impl LycoduckModeSetting {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::WakeUp => "wake_up",
            Self::Productive => "productive",
            Self::Sleep => "sleep",
        }
    }
}

/// Which monitors show the notch. Unknown/legacy values fall back to `PrimaryFollowHover`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotchMonitorModeSetting {
    #[default]
    PrimaryFollowHover,
    AllMonitors,
}

impl NotchMonitorModeSetting {
    fn as_str(self) -> &'static str {
        match self {
            Self::PrimaryFollowHover => "primary_follow_hover",
            Self::AllMonitors => "all_monitors",
        }
    }
}

impl<'de> Deserialize<'de> for NotchMonitorModeSetting {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer).unwrap_or_default();
        Ok(match raw.trim().to_ascii_lowercase().as_str() {
            "all_monitors" => Self::AllMonitors,
            _ => Self::PrimaryFollowHover,
        })
    }
}

/// Mirrors `[notch]` in `lyco-shell`'s `config.toml` while preserving extra dimension keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredNotchConfig {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    monitor_index: usize,
    #[serde(default)]
    monitor_mode: NotchMonitorModeSetting,
    #[serde(default = "default_true")]
    auto_hide_fullscreen: bool,
    #[serde(default = "default_true")]
    auto_hide_maximized: bool,
    #[serde(default)]
    allow_hover_on_fullscreen: bool,
    #[serde(default)]
    show_bar_on_fullscreen: bool,
    #[serde(default = "default_true")]
    expand_on_hover: bool,
    #[serde(default)]
    floating_pill: bool,
    #[serde(default = "default_surface_style")]
    surface_style: String,
    #[serde(default = "default_true")]
    border_rim: bool,
    #[serde(default = "default_auto_collapse_delay_ms")]
    auto_collapse_delay_ms: u64,
    #[serde(default)]
    battery_display: BatteryDisplayMode,
    #[serde(default)]
    compact_date_format: CompactDateFormat,
    #[serde(default)]
    shortcut_auto_close_mode: ShortcutAutoCloseMode,
    #[serde(default)]
    whatsapp_notif_privacy: WhatsAppNotifPrivacy,
    #[serde(default = "default_true")]
    battery_alerts_enabled: bool,
    #[serde(default, rename = "lyco-palet", alias = "lyco_palet")]
    lyco_palet: LycoPalette,
    #[serde(default)]
    lycoduck_mode: LycoduckModeSetting,
    #[serde(default = "default_true")]
    home_animation_enabled: bool,
    #[serde(default)]
    home_nickname: String,
    #[serde(default)]
    notch_language: NotchLanguage,
    #[serde(default)]
    gemini_api_key: String,
    #[serde(default, alias = "google_calendar_ics_url")]
    calendar_ics_url: String,
    #[serde(flatten)]
    extra: toml::Table,
}

impl Default for StoredNotchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            monitor_index: 0,
            monitor_mode: NotchMonitorModeSetting::default(),
            auto_hide_fullscreen: true,
            auto_hide_maximized: true,
            allow_hover_on_fullscreen: false,
            show_bar_on_fullscreen: false,
            expand_on_hover: true,
            floating_pill: false,
            surface_style: default_surface_style(),
            border_rim: true,
            auto_collapse_delay_ms: default_auto_collapse_delay_ms(),
            battery_display: BatteryDisplayMode::default(),
            compact_date_format: CompactDateFormat::default(),
            shortcut_auto_close_mode: ShortcutAutoCloseMode::default(),
            whatsapp_notif_privacy: WhatsAppNotifPrivacy::default(),
            battery_alerts_enabled: true,
            lyco_palet: LycoPalette::default(),
            lycoduck_mode: LycoduckModeSetting::default(),
            home_animation_enabled: true,
            home_nickname: String::new(),
            notch_language: NotchLanguage::default(),
            gemini_api_key: String::new(),
            calendar_ics_url: String::new(),
            extra: toml::Table::new(),
        }
    }
}

/// Mirrors `lyco-shell`'s `AppConfig` while capturing any unknown future fields via `flatten`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default = "default_true")]
    shell_enabled: bool,
    #[serde(default = "default_surface_style")]
    settings_theme: String,
    #[serde(default = "default_language")]
    language: String,
    #[serde(default = "default_true")]
    dock_enabled: bool,
    #[serde(default)]
    dock_theme: DockTheme,
    #[serde(default = "default_dock_magnification")]
    dock_magnification: u8,
    #[serde(default)]
    dock_size: DockSize,
    #[serde(default)]
    dock_visibility: DockVisibilityMode,
    #[serde(default = "default_true")]
    switcher_scrim_enabled: bool,
    #[serde(default)]
    stage_manager_enabled: bool,
    #[serde(default = "default_pinned_apps")]
    pinned_apps: Vec<PinnedAppView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hidden_taskbar_pins: Vec<String>,
    #[serde(default)]
    notch: StoredNotchConfig,
    #[serde(flatten)]
    extra: toml::Table,
}

impl Default for StoredConfig {
    fn default() -> Self {
        Self {
            shell_enabled: true,
            settings_theme: default_surface_style(),
            language: default_language(),
            dock_enabled: true,
            dock_theme: DockTheme::Dark,
            dock_magnification: default_dock_magnification(),
            dock_size: DockSize::Small,
            dock_visibility: DockVisibilityMode::AlwaysShow,
            switcher_scrim_enabled: true,
            stage_manager_enabled: false,
            pinned_apps: default_pinned_apps(),
            hidden_taskbar_pins: Vec::new(),
            notch: StoredNotchConfig::default(),
            extra: toml::Table::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotchConfigPayload {
    pub enabled: bool,
    pub auto_hide_fullscreen: bool,
    pub auto_hide_maximized: bool,
    pub allow_hover_on_fullscreen: bool,
    pub show_bar_on_fullscreen: bool,
    pub expand_on_hover: bool,
    pub floating_pill: bool,
    pub surface_style: String,
    pub border_rim: bool,
    pub auto_collapse_delay_ms: u64,
    pub battery_display: BatteryDisplayMode,
    pub compact_date_format: CompactDateFormat,
    pub shortcut_auto_close_mode: ShortcutAutoCloseMode,
    pub whatsapp_notif_privacy: WhatsAppNotifPrivacy,
    pub battery_alerts_enabled: bool,
    pub lyco_palet: LycoPalette,
    pub lycoduck_mode: LycoduckModeSetting,
    pub home_animation_enabled: bool,
    pub home_nickname: String,
    pub notch_language: NotchLanguage,
    pub gemini_api_key: String,
    pub calendar_ics_url: String,
    pub monitor_index: usize,
    pub monitor_mode: NotchMonitorModeSetting,
}

/// Typed payload returned to the React frontend by `get_config` and `save_config`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPayload {
    pub config_path: String,
    pub file_exists: bool,
    pub shell_enabled: bool,
    pub settings_theme: String,
    pub language: String,
    pub dock_enabled: bool,
    pub dock_theme: DockTheme,
    pub dock_magnification: u8,
    pub dock_size: DockSize,
    pub dock_visibility: DockVisibilityMode,
    pub switcher_scrim_enabled: bool,
    pub stage_manager_enabled: bool,
    pub pinned_apps_count: usize,
    pub hidden_taskbar_pins_count: usize,
    pub notch: NotchConfigPayload,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotchSaveInput {
    pub enabled: Option<bool>,
    pub auto_hide_fullscreen: Option<bool>,
    pub auto_hide_maximized: Option<bool>,
    pub allow_hover_on_fullscreen: Option<bool>,
    pub show_bar_on_fullscreen: Option<bool>,
    pub expand_on_hover: Option<bool>,
    pub floating_pill: Option<bool>,
    pub surface_style: Option<String>,
    pub border_rim: Option<bool>,
    pub auto_collapse_delay_ms: Option<u64>,
    pub battery_display: Option<BatteryDisplayMode>,
    pub compact_date_format: Option<CompactDateFormat>,
    pub shortcut_auto_close_mode: Option<ShortcutAutoCloseMode>,
    pub whatsapp_notif_privacy: Option<WhatsAppNotifPrivacy>,
    pub battery_alerts_enabled: Option<bool>,
    pub lyco_palet: Option<LycoPalette>,
    pub lycoduck_mode: Option<LycoduckModeSetting>,
    pub home_animation_enabled: Option<bool>,
    pub home_nickname: Option<String>,
    pub notch_language: Option<NotchLanguage>,
    pub gemini_api_key: Option<String>,
    pub calendar_ics_url: Option<String>,
    pub monitor_mode: Option<NotchMonitorModeSetting>,
}

/// Partial update accepted by `save_config`. Fields omitted (`None`) stay untouched in `config.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveConfigInput {
    pub shell_enabled: Option<bool>,
    pub settings_theme: Option<String>,
    pub language: Option<String>,
    pub dock_enabled: Option<bool>,
    pub dock_theme: Option<DockTheme>,
    pub dock_magnification: Option<u8>,
    pub dock_size: Option<DockSize>,
    pub dock_visibility: Option<DockVisibilityMode>,
    pub switcher_scrim_enabled: Option<bool>,
    pub stage_manager_enabled: Option<bool>,
    pub clear_hidden_taskbar_pins: Option<bool>,
    pub notch: Option<NotchSaveInput>,
}

/// Detection result for installed and running `lyco-shell` / `lyco-notch` binaries.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleStatusPayload {
    pub shell_installed: bool,
    pub shell_running: bool,
    pub shell_path: Option<String>,
    pub notch_installed: bool,
    pub notch_running: bool,
    pub notch_path: Option<String>,
}

struct ConfigWriteLock(Mutex<()>);

/// Searches for `exe_name` in:
/// 1. Same directory as `lyco-settings.exe` (`current_exe().parent()`)
/// 2. `C:\Program Files\lyco-shell\`
fn detect_module_binary(exe_name: &str) -> Option<PathBuf> {
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let program_files_candidate = Path::new(PROGRAM_FILES_LYCO_DIR).join(exe_name);
    if program_files_candidate.is_file() {
        return Some(program_files_candidate);
    }

    None
}

#[cfg(windows)]
mod win_autostart {
    use std::path::Path;

    const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001
    const KEY_READ: u32 = 0x0002_0019;
    const KEY_SET_VALUE: u32 = 0x0000_0002;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "LycoShell";

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            lp_value_name: *const u16,
            lp_reserved: *const u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: isize, lp_value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn is_enabled() -> Result<bool, String> {
        let subkey = to_wide_null(RUN_SUBKEY);
        let value_name = to_wide_null(VALUE_NAME);
        let mut hkey: isize = 0;

        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(format!("Failed to open HKCU Run registry key (code {status})"));
        }

        let mut value_type: u32 = 0;
        let mut byte_len: u32 = 0;
        let query_status = unsafe {
            RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                std::ptr::null(),
                &mut value_type,
                std::ptr::null_mut(),
                &mut byte_len,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }

        if query_status == ERROR_FILE_NOT_FOUND {
            Ok(false)
        } else if query_status == ERROR_SUCCESS {
            Ok(value_type == REG_SZ && byte_len > 2)
        } else {
            Err(format!("Failed to query autostart entry (code {query_status})"))
        }
    }

    pub fn set_enabled(enabled: bool, exe_path: Option<&Path>) -> Result<bool, String> {
        let subkey = to_wide_null(RUN_SUBKEY);
        let value_name = to_wide_null(VALUE_NAME);
        let mut hkey: isize = 0;

        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!(
                "Failed to open HKCU Run registry key for writing (code {status})"
            ));
        }

        let result = if enabled {
            let Some(path) = exe_path else {
                unsafe {
                    RegCloseKey(hkey);
                }
                return Err("lyco-shell.exe is not installed".to_owned());
            };
            let quoted = format!("\"{}\"", path.display());
            let data = to_wide_null(&quoted);
            let byte_len = (data.len() * 2) as u32;
            let write_status = unsafe {
                RegSetValueExW(
                    hkey,
                    value_name.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr() as *const u8,
                    byte_len,
                )
            };
            if write_status == ERROR_SUCCESS {
                Ok(true)
            } else {
                Err(format!("Failed to write autostart entry (code {write_status})"))
            }
        } else {
            let del_status = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
            if del_status == ERROR_SUCCESS || del_status == ERROR_FILE_NOT_FOUND {
                Ok(false)
            } else {
                Err(format!("Failed to remove autostart entry (code {del_status})"))
            }
        };

        unsafe {
            RegCloseKey(hkey);
        }
        result
    }
}

#[cfg(not(windows))]
mod win_autostart {
    use std::path::Path;

    pub fn is_enabled() -> Result<bool, String> {
        Ok(false)
    }

    pub fn set_enabled(_enabled: bool, _exe_path: Option<&Path>) -> Result<bool, String> {
        Ok(false)
    }
}

#[cfg(windows)]
mod win_proc {
    use super::size_of;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[repr(C)]
    struct PROCESSENTRY32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> isize;
        fn Process32FirstW(h_snapshot: isize, lppe: *mut PROCESSENTRY32W) -> i32;
        fn Process32NextW(h_snapshot: isize, lppe: *mut PROCESSENTRY32W) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterWindowMessageW(lp_string: *const u16) -> u32;
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> isize;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    /// Notifies a specific running `lyco-shell` window class to immediately reload `config.toml`.
    pub fn notify_window_reload(target_class: &str) {
        let msg_name: Vec<u16> = "LycoShell_ReloadConfig\0".encode_utf16().collect();
        let msg_id = unsafe { RegisterWindowMessageW(msg_name.as_ptr()) };
        if msg_id == 0 {
            return;
        }
        let class_name: Vec<u16> = target_class.encode_utf16().collect();
        let hwnd = unsafe { FindWindowW(class_name.as_ptr(), std::ptr::null()) };
        if hwnd != 0 {
            let _ = unsafe { PostMessageW(hwnd, msg_id, 0, 0) };
        }
    }

    /// Notifies the running `LycoNotchWindow` and `LycoShellBottomDockWindow` inside `lyco-shell`
    /// to immediately reload `config.toml`.
    pub fn notify_notch_reload() {
        notify_window_reload("LycoNotchWindow\0");
        notify_window_reload("LycoShellBottomDockWindow\0");
    }

    /// Requests a full graceful process restart of the running `lyco-shell` executable.
    pub fn notify_shell_restart() {
        let msg_name: Vec<u16> = "LycoShell_RestartProcess\0".encode_utf16().collect();
        let msg_id = unsafe { RegisterWindowMessageW(msg_name.as_ptr()) };
        if msg_id == 0 {
            return;
        }
        let class_name: Vec<u16> = "LycoShellBottomDockWindow\0".encode_utf16().collect();
        let hwnd = unsafe { FindWindowW(class_name.as_ptr(), std::ptr::null()) };
        if hwnd != 0 {
            let _ = unsafe { PostMessageW(hwnd, msg_id, 0, 0) };
        }
    }

    /// Checks in a single `CreateToolhelp32Snapshot` pass whether `lyco-shell.exe`
    /// and/or `lyco-notch.exe` are currently running.
    pub fn check_modules_running(shell_exe: &str, notch_exe: &str) -> (bool, bool) {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == 0 || snapshot == INVALID_HANDLE_VALUE {
            return (false, false);
        }

        let mut shell_running = false;
        let mut notch_running = false;

        let mut entry = PROCESSENTRY32W {
            dw_size: size_of::<PROCESSENTRY32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        };

        if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
            loop {
                let len = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let name = String::from_utf16_lossy(&entry.sz_exe_file[..len]);
                if name.eq_ignore_ascii_case(shell_exe) {
                    shell_running = true;
                } else if name.eq_ignore_ascii_case(notch_exe) {
                    notch_running = true;
                }
                if shell_running && notch_running {
                    break;
                }
                if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                    break;
                }
            }
        }

        unsafe {
            CloseHandle(snapshot);
        }
        (shell_running, notch_running)
    }
}

#[cfg(not(windows))]
mod win_proc {
    pub fn check_modules_running(_shell_exe: &str, _notch_exe: &str) -> (bool, bool) {
        (false, false)
    }

    pub fn notify_window_reload(_target_class: &str) {}
    pub fn notify_notch_reload() {}
    pub fn notify_shell_restart() {}
}

fn collect_module_status() -> ModuleStatusPayload {
    let shell_bin = detect_module_binary(SHELL_EXE_NAME);
    let notch_bin = detect_module_binary(NOTCH_EXE_NAME).or_else(|| shell_bin.clone());
    let (shell_running, standalone_notch_running) =
        win_proc::check_modules_running(SHELL_EXE_NAME, NOTCH_EXE_NAME);

    let notch_enabled = read_stored_config(&resolve_active_config_path())
        .map(|(cfg, _)| cfg.notch.enabled)
        .unwrap_or(true);
    let notch_running = standalone_notch_running || (shell_running && notch_enabled);

    ModuleStatusPayload {
        shell_installed: shell_bin.is_some(),
        shell_running,
        shell_path: shell_bin.map(|p| p.display().to_string()),
        notch_installed: notch_bin.is_some(),
        notch_running,
        notch_path: notch_bin.map(|p| p.display().to_string()),
    }
}

fn exe_dir_config_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(dir.join(CONFIG_FILE_NAME))
}

fn appdata_config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    if appdata.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(appdata)
            .join(APPDATA_SUBDIR)
            .join(CONFIG_FILE_NAME),
    )
}

/// Resolves `config.toml` using the exact same priority order as `lyco-shell`'s `src/config.rs`:
/// 1. `<exe_dir>\config.toml`
/// 2. `%APPDATA%\lyco-shell\config.toml`
fn resolve_active_config_path() -> PathBuf {
    let primary = exe_dir_config_path();
    let fallback = appdata_config_path();

    for candidate in [primary.as_ref(), fallback.as_ref()].into_iter().flatten() {
        if candidate.exists() {
            return candidate.clone();
        }
    }

    primary
        .or(fallback)
        .unwrap_or_else(|| PathBuf::from(CONFIG_FILE_NAME))
}

fn build_payload(cfg: &StoredConfig, path: &Path, file_exists: bool) -> ConfigPayload {
    ConfigPayload {
        config_path: path.display().to_string(),
        file_exists,
        shell_enabled: cfg.shell_enabled,
        settings_theme: normalize_surface_style(&cfg.settings_theme),
        language: normalize_language(&cfg.language),
        dock_enabled: cfg.dock_enabled,
        dock_theme: cfg.dock_theme,
        dock_magnification: normalize_dock_magnification(cfg.dock_magnification),
        dock_size: cfg.dock_size,
        dock_visibility: cfg.dock_visibility,
        switcher_scrim_enabled: cfg.switcher_scrim_enabled,
        stage_manager_enabled: cfg.stage_manager_enabled,
        pinned_apps_count: cfg.pinned_apps.len(),
        hidden_taskbar_pins_count: cfg.hidden_taskbar_pins.len(),
        notch: NotchConfigPayload {
            enabled: cfg.notch.enabled,
            auto_hide_fullscreen: cfg.notch.auto_hide_fullscreen,
            auto_hide_maximized: cfg.notch.auto_hide_maximized,
            allow_hover_on_fullscreen: cfg.notch.allow_hover_on_fullscreen,
            show_bar_on_fullscreen: cfg.notch.allow_hover_on_fullscreen
                && cfg.notch.show_bar_on_fullscreen,
            expand_on_hover: cfg.notch.expand_on_hover,
            floating_pill: cfg.notch.floating_pill,
            surface_style: normalize_surface_style(&cfg.notch.surface_style),
            border_rim: cfg.notch.border_rim,
            auto_collapse_delay_ms: cfg.notch.auto_collapse_delay_ms,
            battery_display: cfg.notch.battery_display,
            compact_date_format: cfg.notch.compact_date_format,
            shortcut_auto_close_mode: cfg.notch.shortcut_auto_close_mode,
            whatsapp_notif_privacy: cfg.notch.whatsapp_notif_privacy,
            battery_alerts_enabled: cfg.notch.battery_alerts_enabled,
            lyco_palet: cfg.notch.lyco_palet,
            lycoduck_mode: cfg.notch.lycoduck_mode,
            home_animation_enabled: cfg.notch.home_animation_enabled,
            home_nickname: cfg.notch.home_nickname.trim().chars().take(10).collect(),
            notch_language: cfg.notch.notch_language,
            gemini_api_key: match dpapi::unprotect_string(&cfg.notch.gemini_api_key) {
                Ok(plain) => plain,
                Err(err) => {
                    eprintln!("lyco-settings: {err}");
                    String::new()
                }
            },
            calendar_ics_url: cfg.notch.calendar_ics_url.clone(),
            monitor_index: cfg.notch.monitor_index,
            monitor_mode: cfg.notch.monitor_mode,
        },
    }
}

fn read_stored_config(path: &Path) -> Result<(StoredConfig, bool), String> {
    if !path.exists() {
        return Ok((StoredConfig::default(), false));
    }
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    let parsed = toml::from_str::<StoredConfig>(&raw)
        .map_err(|err| format!("Failed to parse {}: {err}", path.display()))?;
    Ok((parsed, true))
}

/// Atomically writes `contents` to `target_path` by writing & syncing a sibling `.tmp` file
/// in the same directory and renaming it over `target_path`.
fn atomic_write_str(target_path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Failed to create directory {}: {err}", parent.display()))?;
        }
    }

    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(CONFIG_FILE_NAME);
    let tmp_name = format!(".{file_name}.{}.tmp", std::process::id());
    let tmp_path = target_path.with_file_name(tmp_name);

    {
        let mut tmp_file = File::create(&tmp_path)
            .map_err(|err| format!("Failed to create temp file {}: {err}", tmp_path.display()))?;
        tmp_file
            .write_all(contents.as_bytes())
            .map_err(|err| format!("Failed to write temp file {}: {err}", tmp_path.display()))?;
        tmp_file
            .sync_all()
            .map_err(|err| format!("Failed to flush temp file {}: {err}", tmp_path.display()))?;
    }

    let mut last_err = None;
    for attempt in 0..4 {
        match fs::rename(&tmp_path, target_path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                if attempt < 3 {
                    thread::sleep(Duration::from_millis(15));
                }
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(format!(
        "Failed to atomically rename {} -> {}: {}",
        tmp_path.display(),
        target_path.display(),
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "unknown error".to_owned())
    ))
}

fn save_document_with_fallback(preferred_path: &Path, contents: &str) -> Result<PathBuf, String> {
    match atomic_write_str(preferred_path, contents) {
        Ok(()) => Ok(preferred_path.to_path_buf()),
        Err(primary_err) => {
            if let Some(fallback) = appdata_config_path() {
                if fallback != preferred_path {
                    atomic_write_str(&fallback, contents).map_err(|fb_err| {
                        format!(
                            "Failed writing primary ({primary_err}) and fallback ({fb_err})"
                        )
                    })?;
                    return Ok(fallback);
                }
            }
            Err(primary_err)
        }
    }
}

#[tauri::command]
fn get_config() -> Result<ConfigPayload, String> {
    let path = resolve_active_config_path();
    let (cfg, exists) = read_stored_config(&path)?;
    Ok(build_payload(&cfg, &path, exists))
}

#[tauri::command]
fn save_config(
    input: SaveConfigInput,
    lock: tauri::State<'_, ConfigWriteLock>,
) -> Result<ConfigPayload, String> {
    let _guard = lock
        .0
        .lock()
        .map_err(|_| "Configuration write lock poisoned".to_owned())?;

    let path = resolve_active_config_path();

    // Load existing TOML via `toml_edit::DocumentMut` so comments, key order, `[[pinned_apps]]`,
    // `hidden_taskbar_pins`, and any unknown future `lyco-shell` fields remain 100% intact.
    let mut doc: DocumentMut = if path.exists() {
        let raw = fs::read_to_string(&path)
            .map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
        raw.parse::<DocumentMut>()
            .map_err(|err| format!("Failed to parse {} for editing: {err}", path.display()))?
    } else {
        let default_raw = toml::to_string_pretty(&StoredConfig::default())
            .map_err(|err| format!("Failed to serialize default config: {err}"))?;
        default_raw
            .parse::<DocumentMut>()
            .map_err(|err| format!("Failed to prepare default TOML document: {err}"))?
    };

    if let Some(shell_enabled) = input.shell_enabled {
        doc["shell_enabled"] = Item::Value(Value::from(shell_enabled));
    }
    if let Some(theme) = input.settings_theme.as_deref() {
        doc["settings_theme"] = Item::Value(Value::from(normalize_surface_style(theme)));
    }
    if let Some(lang) = input.language.as_deref() {
        doc["language"] = Item::Value(Value::from(normalize_language(lang)));
    }
    if let Some(enabled) = input.dock_enabled {
        doc["dock_enabled"] = Item::Value(Value::from(enabled));
    }
    if let Some(theme) = input.dock_theme {
        doc["dock_theme"] = Item::Value(Value::from(theme.as_str()));
    }
    if let Some(mag) = input.dock_magnification {
        let normalized = normalize_dock_magnification(mag) as i64;
        doc["dock_magnification"] = Item::Value(Value::from(normalized));
    }
    if let Some(size) = input.dock_size {
        doc["dock_size"] = Item::Value(Value::from(size.as_str()));
    }
    if let Some(visibility) = input.dock_visibility {
        doc["dock_visibility"] = Item::Value(Value::from(visibility.as_str()));
    }
    if let Some(scrim_enabled) = input.switcher_scrim_enabled {
        doc["switcher_scrim_enabled"] = Item::Value(Value::from(scrim_enabled));
    }
    if let Some(stage_enabled) = input.stage_manager_enabled {
        doc["stage_manager_enabled"] = Item::Value(Value::from(stage_enabled));
    }
    if let Some(notch_patch) = input.notch {
        if !doc.contains_key("notch") {
            doc["notch"] = toml_edit::table();
        }
        if let Some(tbl) = doc["notch"].as_table_like_mut() {
            if let Some(enabled) = notch_patch.enabled {
                tbl.insert("enabled", Item::Value(Value::from(enabled)));
            }
            if let Some(auto_hide) = notch_patch.auto_hide_fullscreen {
                tbl.insert(
                    "auto_hide_fullscreen",
                    Item::Value(Value::from(auto_hide)),
                );
            }
            if let Some(auto_hide_max) = notch_patch.auto_hide_maximized {
                tbl.insert(
                    "auto_hide_maximized",
                    Item::Value(Value::from(auto_hide_max)),
                );
            }
            if let Some(allow_hover) = notch_patch.allow_hover_on_fullscreen {
                tbl.insert(
                    "allow_hover_on_fullscreen",
                    Item::Value(Value::from(allow_hover)),
                );
                if !allow_hover {
                    tbl.insert("show_bar_on_fullscreen", Item::Value(Value::from(false)));
                }
            }
            if let Some(show_bar) = notch_patch.show_bar_on_fullscreen {
                let effective_allow_hover = notch_patch.allow_hover_on_fullscreen.unwrap_or_else(|| {
                    tbl.get("allow_hover_on_fullscreen")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                });
                tbl.insert(
                    "show_bar_on_fullscreen",
                    Item::Value(Value::from(effective_allow_hover && show_bar)),
                );
            }
            if let Some(expand_on_hover) = notch_patch.expand_on_hover {
                tbl.insert("expand_on_hover", Item::Value(Value::from(expand_on_hover)));
            }
            if let Some(floating_pill) = notch_patch.floating_pill {
                tbl.insert("floating_pill", Item::Value(Value::from(floating_pill)));
            }
            if let Some(style) = notch_patch.surface_style.as_deref() {
                tbl.insert(
                    "surface_style",
                    Item::Value(Value::from(normalize_surface_style(style))),
                );
            }
            if let Some(border_rim) = notch_patch.border_rim {
                tbl.insert("border_rim", Item::Value(Value::from(border_rim)));
            }
            if let Some(delay_ms) = notch_patch.auto_collapse_delay_ms {
                let clamped = delay_ms.clamp(0, 15_000) as i64;
                tbl.insert("auto_collapse_delay_ms", Item::Value(Value::from(clamped)));
            }
            if let Some(battery_display) = notch_patch.battery_display {
                tbl.insert(
                    "battery_display",
                    Item::Value(Value::from(battery_display.as_str())),
                );
            }
            if let Some(compact_date_format) = notch_patch.compact_date_format {
                tbl.insert(
                    "compact_date_format",
                    Item::Value(Value::from(compact_date_format.as_str())),
                );
            }
            if let Some(shortcut_auto_close_mode) = notch_patch.shortcut_auto_close_mode {
                tbl.insert(
                    "shortcut_auto_close_mode",
                    Item::Value(Value::from(shortcut_auto_close_mode.as_str())),
                );
            }
            if let Some(whatsapp_notif_privacy) = notch_patch.whatsapp_notif_privacy {
                tbl.insert(
                    "whatsapp_notif_privacy",
                    Item::Value(Value::from(whatsapp_notif_privacy.as_str())),
                );
            }
            if let Some(battery_alerts_enabled) = notch_patch.battery_alerts_enabled {
                tbl.insert(
                    "battery_alerts_enabled",
                    Item::Value(Value::from(battery_alerts_enabled)),
                );
            }
            if let Some(lyco_palet) = notch_patch.lyco_palet {
                tbl.insert("lyco-palet", Item::Value(Value::from(lyco_palet.as_str())));
            }
            if let Some(lycoduck_mode) = notch_patch.lycoduck_mode {
                tbl.insert(
                    "lycoduck_mode",
                    Item::Value(Value::from(lycoduck_mode.as_str())),
                );
            }
            if let Some(monitor_mode) = notch_patch.monitor_mode {
                tbl.insert(
                    "monitor_mode",
                    Item::Value(Value::from(monitor_mode.as_str())),
                );
            }
            if let Some(home_animation_enabled) = notch_patch.home_animation_enabled {
                tbl.insert(
                    "home_animation_enabled",
                    Item::Value(Value::from(home_animation_enabled)),
                );
            }
            if let Some(notch_language) = notch_patch.notch_language {
                tbl.insert(
                    "notch_language",
                    Item::Value(Value::from(notch_language.as_str())),
                );
            }
            if let Some(nickname) = notch_patch.home_nickname.as_deref() {
                let sanitized: String = nickname.trim().chars().take(10).collect();
                if sanitized.is_empty() {
                    tbl.remove("home_nickname");
                } else {
                    tbl.insert("home_nickname", Item::Value(Value::from(sanitized)));
                }
            }
            if let Some(api_key) = notch_patch.gemini_api_key.as_deref() {
                let trimmed = api_key.trim();
                if trimmed.is_empty() {
                    tbl.remove("gemini_api_key");
                } else if dpapi::has_dpapi_prefix(trimmed) {
                    // Already DPAPI-protected: validate decryption succeeds before persisting as-is.
                    dpapi::unprotect_string(trimmed)?;
                    tbl.insert("gemini_api_key", Item::Value(Value::from(trimmed)));
                } else {
                    let protected = dpapi::protect_string(trimmed)?;
                    tbl.insert("gemini_api_key", Item::Value(Value::from(protected)));
                }
            }
            if let Some(ics_url) = notch_patch.calendar_ics_url.as_deref() {
                let raw = ics_url.trim();
                let trimmed = if raw.len() >= 2
                    && ((raw.starts_with('"') && raw.ends_with('"'))
                        || (raw.starts_with('\'') && raw.ends_with('\'')))
                {
                    raw[1..raw.len() - 1].trim()
                } else {
                    raw
                };
                tbl.remove("google_calendar_ics_url");
                if trimmed.is_empty() {
                    tbl.remove("calendar_ics_url");
                } else {
                    tbl.insert("calendar_ics_url", Item::Value(Value::from(trimmed)));
                }
            }
        }
    }
    if input.clear_hidden_taskbar_pins == Some(true) {
        doc.remove("hidden_taskbar_pins");
    } else if let Some(Item::Value(Value::Array(arr))) = doc.get("hidden_taskbar_pins") {
        if arr.is_empty() {
            let _ = Array::new();
            doc.remove("hidden_taskbar_pins");
        }
    }

    let serialized = doc.to_string();
    // Validate the resulting TOML against `StoredConfig` (with `#[serde(flatten)] extra`)
    // before touching disk so a malformed write is impossible.
    let validated: StoredConfig = toml::from_str(&serialized)
        .map_err(|err| format!("Generated config.toml failed validation: {err}"))?;

    let final_path = save_document_with_fallback(&path, &serialized)?;
    win_proc::notify_notch_reload();
    Ok(build_payload(&validated, &final_path, true))
}

#[tauri::command]
fn reload_shell() -> Result<(), String> {
    win_proc::notify_shell_restart();
    Ok(())
}

#[tauri::command]
fn reload_notch() -> Result<(), String> {
    win_proc::notify_window_reload("LycoNotchWindow\0");
    Ok(())
}

#[tauri::command]
fn get_module_status() -> ModuleStatusPayload {
    collect_module_status()
}

#[tauri::command]
fn get_autostart_enabled() -> Result<bool, String> {
    win_autostart::is_enabled()
}

#[tauri::command]
fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    let shell_bin = detect_module_binary(SHELL_EXE_NAME);
    win_autostart::set_enabled(enabled, shell_bin.as_deref())
}

#[tauri::command]
fn open_config_folder() -> Result<(), String> {
    let path = resolve_active_config_path();
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    if !folder.exists() {
        fs::create_dir_all(&folder)
            .map_err(|err| format!("Failed to create config folder {}: {err}", folder.display()))?;
    }

    if path.exists() {
        Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .map_err(|err| format!("Failed to open Explorer for {}: {err}", path.display()))?;
    } else {
        Command::new("explorer.exe")
            .arg(&folder)
            .spawn()
            .map_err(|err| format!("Failed to open Explorer for {}: {err}", folder.display()))?;
    }
    Ok(())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed != "https://aistudio.google.com/apikey" {
        return Err("Blocked external URL outside allowlist".to_owned());
    }
    Command::new("explorer.exe")
        .arg(trimmed)
        .spawn()
        .map_err(|err| format!("Failed to open browser: {err}"))?;
    Ok(())
}

#[tauri::command]
fn reset_config_to_defaults(
    lock: tauri::State<'_, ConfigWriteLock>,
) -> Result<ConfigPayload, String> {
    let _guard = lock
        .0
        .lock()
        .map_err(|_| "Configuration write lock poisoned".to_owned())?;

    let path = resolve_active_config_path();
    let default_cfg = StoredConfig::default();
    let serialized = toml::to_string_pretty(&default_cfg)
        .map_err(|err| format!("Failed to serialize default config: {err}"))?;
    let validated: StoredConfig = toml::from_str(&serialized)
        .map_err(|err| format!("Default config failed validation: {err}"))?;

    let final_path = save_document_with_fallback(&path, &serialized)?;
    win_proc::notify_notch_reload();
    Ok(build_payload(&validated, &final_path, true))
}

#[tauri::command]
fn launch_module(module: String) -> Result<ModuleStatusPayload, String> {
    let exe_name = match module.trim().to_ascii_lowercase().as_str() {
        "shell" | "lyco-shell" => SHELL_EXE_NAME,
        "notch" | "lyco-notch" => NOTCH_EXE_NAME,
        other => return Err(format!("Unknown module `{other}`")),
    };

    let Some(binary_path) = detect_module_binary(exe_name) else {
        return Err(format!("{exe_name} is not installed"));
    };

    let (shell_running, notch_running) =
        win_proc::check_modules_running(SHELL_EXE_NAME, NOTCH_EXE_NAME);
    let already_running = if exe_name == SHELL_EXE_NAME {
        shell_running
    } else {
        notch_running
    };

    if !already_running {
        Command::new("explorer.exe")
            .arg(&binary_path)
            .spawn()
            .map_err(|err| {
                format!(
                    "Failed to launch {} via explorer.exe: {err}",
                    binary_path.display()
                )
            })?;
        // Brief pause so the subsequent status snapshot reflects the launched process when ready.
        thread::sleep(Duration::from_millis(200));
    }

    Ok(collect_module_status())
}

fn main() {
    tauri::Builder::default()
        .manage(ConfigWriteLock(Mutex::new(())))
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            reload_shell,
            reload_notch,
            get_module_status,
            launch_module,
            get_autostart_enabled,
            set_autostart_enabled,
            open_config_folder,
            open_external_url,
            reset_config_to_defaults
        ])
        .run(tauri::generate_context!())
        .expect("error while running lyco-settings");
}

#[cfg(test)]
mod tests {
    use super::{BatteryDisplayMode, CompactDateFormat, StoredConfig};
    use toml_edit::{DocumentMut, Item, Value};

    #[test]
    fn patching_notch_section_preserves_other_config_sections() -> Result<(), String> {
        let initial = r#"
shell_enabled = true
dock_enabled = true
dock_theme = "acrylic"
switcher_scrim_enabled = false

[[pinned_apps]]
name = "Terminal"
path = "C:\\Windows\\System32\\cmd.exe"

[notch]
enabled = true
compact_width = 164.0
"#;
        let mut doc = initial
            .parse::<DocumentMut>()
            .map_err(|err| err.to_string())?;
        if let Some(tbl) = doc["notch"].as_table_like_mut() {
            tbl.insert("expand_on_hover", Item::Value(Value::from(false)));
            tbl.insert("floating_pill", Item::Value(Value::from(true)));
            tbl.insert("auto_collapse_delay_ms", Item::Value(Value::from(0i64)));
            tbl.insert("battery_display", Item::Value(Value::from("percent")));
            tbl.insert(
                "compact_date_format",
                Item::Value(Value::from("day_month_numeric")),
            );
        }

        let rendered = doc.to_string();
        let parsed: StoredConfig =
            toml::from_str(&rendered).map_err(|err| err.to_string())?;
        assert!(parsed.shell_enabled);
        assert_eq!(parsed.pinned_apps.len(), 1);
        assert_eq!(parsed.pinned_apps[0].name, "Terminal");
        assert!(!parsed.notch.expand_on_hover);
        assert!(parsed.notch.floating_pill);
        assert_eq!(parsed.notch.auto_collapse_delay_ms, 0);
        assert_eq!(parsed.notch.battery_display, BatteryDisplayMode::Percent);
        assert_eq!(
            parsed.notch.compact_date_format,
            CompactDateFormat::DayMonthNumeric
        );
        Ok(())
    }
}
