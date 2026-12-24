// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
    Frosted,
    Acrylic,
    Translucent,
}

impl DockTheme {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Frosted => "frosted",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryDisplayMode {
    Icon,
    #[default]
    IconAndPercent,
    Percent,
}

impl BatteryDisplayMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Icon => "icon",
            Self::IconAndPercent => "icon_and_percent",
            Self::Percent => "percent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactDateFormat {
    #[default]
    DayMonthShort,
    DayMonthNumeric,
}

impl CompactDateFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DayMonthShort => "day_month_short",
            Self::DayMonthNumeric => "day_month_numeric",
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

/// Mirrors `[notch]` in `lyco-shell`'s `config.toml` while preserving extra dimension keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredNotchConfig {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    monitor_index: usize,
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
    #[serde(default = "default_auto_collapse_delay_ms")]
    auto_collapse_delay_ms: u64,
    #[serde(default)]
    battery_display: BatteryDisplayMode,
    #[serde(default)]
    compact_date_format: CompactDateFormat,
    #[serde(flatten)]
    extra: toml::Table,
}

impl Default for StoredNotchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            monitor_index: 0,
            auto_hide_fullscreen: true,
            auto_hide_maximized: true,
            allow_hover_on_fullscreen: false,
            show_bar_on_fullscreen: false,
            expand_on_hover: true,
            floating_pill: false,
            auto_collapse_delay_ms: default_auto_collapse_delay_ms(),
            battery_display: BatteryDisplayMode::default(),
            compact_date_format: CompactDateFormat::default(),
            extra: toml::Table::new(),
        }
    }
}

/// Mirrors `lyco-shell`'s `AppConfig` while capturing any unknown future fields via `flatten`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default = "default_true")]
    shell_enabled: bool,
    #[serde(default = "default_true")]
    dock_enabled: bool,
    #[serde(default)]
    dock_theme: DockTheme,
    #[serde(default = "default_dock_magnification")]
    dock_magnification: u8,
    #[serde(default)]
    dock_size: DockSize,
    #[serde(default = "default_true")]
    switcher_scrim_enabled: bool,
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
            dock_enabled: true,
            dock_theme: DockTheme::Dark,
            dock_magnification: default_dock_magnification(),
            dock_size: DockSize::Small,
            switcher_scrim_enabled: true,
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
    pub auto_collapse_delay_ms: u64,
    pub battery_display: BatteryDisplayMode,
    pub compact_date_format: CompactDateFormat,
    pub monitor_index: usize,
}

/// Typed payload returned to the React frontend by `get_config` and `save_config`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPayload {
    pub config_path: String,
    pub file_exists: bool,
    pub shell_enabled: bool,
    pub dock_enabled: bool,
    pub dock_theme: DockTheme,
    pub dock_magnification: u8,
    pub dock_size: DockSize,
    pub switcher_scrim_enabled: bool,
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
    pub auto_collapse_delay_ms: Option<u64>,
    pub battery_display: Option<BatteryDisplayMode>,
    pub compact_date_format: Option<CompactDateFormat>,
}

/// Partial update accepted by `save_config`. Fields omitted (`None`) stay untouched in `config.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveConfigInput {
    pub shell_enabled: Option<bool>,
    pub dock_enabled: Option<bool>,
    pub dock_theme: Option<DockTheme>,
    pub dock_magnification: Option<u8>,
    pub dock_size: Option<DockSize>,
    pub switcher_scrim_enabled: Option<bool>,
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

    /// Notifies the running `LycoNotchWindow` inside `lyco-shell` to immediately reload `config.toml`.
    pub fn notify_notch_reload() {
        let msg_name: Vec<u16> = "LycoShell_ReloadConfig\0".encode_utf16().collect();
        let class_name: Vec<u16> = "LycoNotchWindow\0".encode_utf16().collect();
        let msg_id = unsafe { RegisterWindowMessageW(msg_name.as_ptr()) };
        if msg_id == 0 {
            return;
        }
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

    pub fn notify_notch_reload() {}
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
        dock_enabled: cfg.dock_enabled,
        dock_theme: cfg.dock_theme,
        dock_magnification: normalize_dock_magnification(cfg.dock_magnification),
        dock_size: cfg.dock_size,
        switcher_scrim_enabled: cfg.switcher_scrim_enabled,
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
            auto_collapse_delay_ms: cfg.notch.auto_collapse_delay_ms,
            battery_display: cfg.notch.battery_display,
            compact_date_format: cfg.notch.compact_date_format,
            monitor_index: cfg.notch.monitor_index,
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
    if let Some(scrim_enabled) = input.switcher_scrim_enabled {
        doc["switcher_scrim_enabled"] = Item::Value(Value::from(scrim_enabled));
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
fn get_module_status() -> ModuleStatusPayload {
    collect_module_status()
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
            get_module_status,
            launch_module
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
