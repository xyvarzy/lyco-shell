use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{Interface, PCWSTR};

use crate::notch::NotchConfig;

const CONFIG_FILE_NAME: &str = "config.toml";
const APPDATA_SUBDIR: &str = "lyco-shell";

/// Visual theme for the Floating Bottom Dock pill, persisted in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockTheme {
    /// Semi-opaque dark monochrome (`#141416`, ~82% alpha) with light accents (default).
    #[default]
    Dark,
    /// Semi-opaque light monochrome (`#F2F2F5`, ~85% alpha) with dark high-contrast accents.
    Light,
    /// Translucent acrylic glass with subtle top inner highlight and soft hairline border.
    /// Legacy `"frosted"` configs map automatically here for backward compatibility.
    #[serde(alias = "frosted")]
    Acrylic,
    /// Fully transparent background (0% alpha; renders only app icons, dividers, and active dots).
    Translucent,
}

impl DockTheme {
    pub const fn cycle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Acrylic,
            Self::Acrylic => Self::Translucent,
            Self::Translucent => Self::Dark,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Acrylic => "Acrylic",
            Self::Translucent => "Translucent",
        }
    }
}

/// Size preset for the Floating Bottom Dock (`Small` = current baseline `1.0x`,
/// `Medium` ≈ `+14%`, `Large` ≈ `+28%`).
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

/// Visibility behavior for the Floating Bottom Dock, persisted in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockVisibilityMode {
    /// Always visible and reserves bottom screen work area via Win32 AppBar (`ABE_BOTTOM`).
    #[default]
    #[serde(alias = "always_visible")]
    AlwaysShow,
    /// Visible when clear; hides smoothly when any window on the monitor is maximized or overlaps the Dock.
    #[serde(alias = "auto_hide_on_maximize")]
    SmartHide,
    /// Hidden by default; reveals only when the cursor touches the bottom screen trigger zone.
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

/// Snaps any configured dock magnification percentage to the nearest supported discrete step:
/// `0`, `25`, `50`, `75`, or `100`.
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

const fn default_dock_magnification() -> u8 {
    50
}

const fn default_true() -> bool {
    true
}

fn default_spotlight_hotkey() -> String {
    "alt+space".to_owned()
}

const fn default_spotlight_max_results() -> usize {
    8
}

/// Persistent configuration for the built-in Spotlight Launcher (`[spotlight]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpotlightConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_spotlight_hotkey")]
    pub hotkey: String,
    #[serde(default = "default_spotlight_max_results")]
    pub max_results: usize,
    #[serde(default)]
    pub search_paths: Vec<String>,
    #[serde(default)]
    pub include_hidden: bool,
}

impl Default for SpotlightConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hotkey: default_spotlight_hotkey(),
            max_results: default_spotlight_max_results(),
            search_paths: Vec::new(),
            include_hidden: false,
        }
    }
}

fn default_settings_theme() -> String {
    "light".to_owned()
}

fn default_language() -> String {
    "en".to_owned()
}

/// Persistent configuration for `lyco-shell` stored in `config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppConfig {
    /// Cooperative runtime toggle controlled by `lyco-settings`.
    /// Automatically reset to `true` on startup; when changed externally to `false`,
    /// `lyco-shell` performs a graceful self-exit.
    #[serde(default = "default_true")]
    pub shell_enabled: bool,
    /// Visual theme of `lyco-settings` only (`"pitch" | "dark" | "light"`).
    /// Does not affect Notch or Dock themes.
    #[serde(default = "default_settings_theme")]
    pub settings_theme: String,
    /// UI language of `lyco-settings` (`"en" | "id"`).
    #[serde(default = "default_language")]
    pub language: String,
    /// Whether `lyco-shell`'s Floating Bottom Dock is enabled (`true` hides native Windows Taskbar;
    /// `false` hides `lyco-shell` Dock and restores native Windows Taskbar).
    #[serde(default = "default_true")]
    pub dock_enabled: bool,
    /// Visual theme of the Floating Bottom Dock (`"dark" | "light" | "acrylic" | "translucent"`).
    #[serde(default)]
    pub dock_theme: DockTheme,
    /// Discrete hover magnification strength (`0`, `25`, `50`, `75`, or `100` percent).
    #[serde(default = "default_dock_magnification")]
    pub dock_magnification: u8,
    /// Visual size preset of the Floating Bottom Dock (`"small" | "medium" | "large"`).
    #[serde(default)]
    pub dock_size: DockSize,
    /// Visibility policy of the Floating Bottom Dock (`"always_show" | "smart_hide" | "auto_hide"`).
    #[serde(default)]
    pub dock_visibility: DockVisibilityMode,
    /// Whether the horizontal DarkFade gradient scrim is drawn behind the left Alt+Tab switcher strip.
    #[serde(default = "default_true")]
    pub switcher_scrim_enabled: bool,
    /// Whether Dual-Swap Window Staging (Stage Manager) is active (`Ctrl+Shift+Alt+S`).
    #[serde(default)]
    pub stage_manager_enabled: bool,
    #[serde(default)]
    pub pinned_apps: Vec<PinnedApp>,
    /// Pinned tray / background utility apps rendered in the right utility group
    /// (`| [Recycle Bin] [Task Manager] [pinned_tray_apps...] [^]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_tray_apps: Vec<PinnedApp>,
    /// Lowercase keys (`aumid` / `exe` / `path`) of Windows Taskbar `.lnk` pins explicitly
    /// unpinned by the user from `lyco-shell`'s Dock so auto-sync does not re-add them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_taskbar_pins: Vec<String>,
    #[serde(default)]
    pub notch: NotchConfig,
    #[serde(default)]
    pub spotlight: SpotlightConfig,
}

/// Single pinned application entry displayed on the Floating Bottom Dock.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PinnedApp {
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_exe: Option<String>,
    /// Optional AppUserModelID for UWP / Microsoft Store / WinUI 3 apps (e.g. WhatsApp, Calculator).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
}

impl PinnedApp {
    /// Returns the lowercase executable filename used to match running Win32 windows
    /// (`match_exe` if explicitly set, otherwise the filename component of `path`).
    pub fn effective_match_exe_lower(&self) -> Option<String> {
        if let Some(explicit) = self.match_exe.as_deref() {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return Some(extract_exe_filename_lower(trimmed));
            }
        }
        let path_trimmed = self.path.trim();
        if path_trimmed.is_empty() {
            return None;
        }
        let exe = extract_exe_filename_lower(path_trimmed);
        if exe.ends_with(".lnk") {
            None
        } else {
            Some(exe)
        }
    }

    /// Returns the trimmed lowercase AUMID when this pinned entry targets a Store / MSIX app.
    pub fn effective_aumid_lower(&self) -> Option<String> {
        self.aumid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
    }

    /// Returns a canonical deduplication key for comparing manual `config.toml` entries
    /// against auto-imported Windows Taskbar `.lnk` shortcuts.
    pub fn dedup_key(&self) -> String {
        if let Some(aumid) = self.effective_aumid_lower() {
            return format!("aumid:{aumid}");
        }
        if let Some(exe) = self.effective_match_exe_lower() {
            if exe != "applicationframehost.exe" {
                return format!("exe:{exe}");
            }
        }
        format!("path:{}", self.path.trim().to_ascii_lowercase())
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            shell_enabled: true,
            settings_theme: default_settings_theme(),
            language: default_language(),
            dock_enabled: true,
            dock_theme: DockTheme::Dark,
            dock_magnification: default_dock_magnification(),
            dock_size: DockSize::Small,
            dock_visibility: DockVisibilityMode::AlwaysShow,
            switcher_scrim_enabled: true,
            stage_manager_enabled: false,
            pinned_apps: vec![PinnedApp {
                name: "File Explorer".to_owned(),
                path: r"C:\Windows\explorer.exe".to_owned(),
                args: None,
                match_exe: Some("explorer.exe".to_owned()),
                aumid: None,
            }],
            pinned_tray_apps: Vec::new(),
            hidden_taskbar_pins: Vec::new(),
            notch: NotchConfig::default(),
            spotlight: SpotlightConfig::default(),
        }
    }
}

impl AppConfig {
    /// Loads `config.toml` from the executable directory (or `%APPDATA%\lyco-shell\config.toml`
    /// fallback). If no config file exists yet, creates one with default `File Explorer` pinned.
    pub fn load_or_create() -> (Self, PathBuf) {
        let primary = exe_dir_config_path();
        let fallback = appdata_config_path();

        for candidate in [primary.as_ref(), fallback.as_ref()].into_iter().flatten() {
            if candidate.exists() {
                match fs::read_to_string(candidate) {
                    Ok(contents) => match toml::from_str::<Self>(&contents) {
                        Ok(cfg) => {
                            tracing::info!(
                                path = %candidate.display(),
                                pinned_count = cfg.pinned_apps.len(),
                                "Loaded lyco-shell config.toml"
                            );
                            return (cfg, candidate.clone());
                        }
                        Err(err) => {
                            tracing::warn!(
                                path = %candidate.display(),
                                error = %err,
                                "Failed to parse config.toml; using default in-memory config"
                            );
                            return (Self::default(), candidate.clone());
                        }
                    },
                    Err(err) => {
                        tracing::warn!(
                            path = %candidate.display(),
                            error = %err,
                            "Failed to read existing config.toml"
                        );
                    }
                }
            }
        }

        let default_cfg = Self::default();
        if let Some(ref primary_path) = primary {
            if default_cfg.save_to_path(primary_path).is_ok() {
                tracing::info!(
                    path = %primary_path.display(),
                    "Created default config.toml in executable directory"
                );
                return (default_cfg, primary_path.clone());
            }
        }

        if let Some(ref fallback_path) = fallback {
            if default_cfg.save_to_path(fallback_path).is_ok() {
                tracing::info!(
                    path = %fallback_path.display(),
                    "Created default config.toml in %APPDATA% fallback directory"
                );
                return (default_cfg, fallback_path.clone());
            }
        }

        let target = primary
            .or(fallback)
            .unwrap_or_else(|| PathBuf::from(CONFIG_FILE_NAME));
        tracing::warn!(
            path = %target.display(),
            "Could not write initial config.toml; running with in-memory defaults"
        );
        (default_cfg, target)
    }

    /// Reads and parses `config.toml` from `path` without modifying disk or panicking.
    /// Intended for external live-reload polling (transient read/parse errors during writes
    /// are returned as `Err` so the caller can retry on the next poll tick).
    pub fn try_load_from_path(path: &Path) -> Result<Self, String> {
        let contents = fs::read_to_string(path)
            .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
        toml::from_str::<Self>(&contents)
            .map_err(|err| format!("failed to parse {}: {err}", path.display()))
    }

    /// Saves this configuration to `preferred_path`, automatically falling back to
    /// `%APPDATA%\lyco-shell\config.toml` if `preferred_path` is not writable.
    pub fn save(&self, preferred_path: &mut PathBuf) -> Result<(), String> {
        match self.save_to_path(preferred_path) {
            Ok(()) => Ok(()),
            Err(primary_err) => {
                if let Some(fallback) = appdata_config_path() {
                    if fallback != *preferred_path {
                        self.save_to_path(&fallback).map_err(|fb_err| {
                            format!(
                                "failed to save config to primary ({primary_err}) and fallback ({fb_err})"
                            )
                        })?;
                        *preferred_path = fallback;
                        return Ok(());
                    }
                }
                Err(primary_err)
            }
        }
    }

    fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("create_dir_all({}) failed: {err}", parent.display()))?;
            }
        }
        let serialized = toml::to_string_pretty(self)
            .map_err(|err| format!("toml serialization failed: {err}"))?;
        fs::write(path, serialized)
            .map_err(|err| format!("failed to write {}: {err}", path.display()))?;
        tracing::debug!(path = %path.display(), pinned = self.pinned_apps.len(), "Saved config.toml");
        Ok(())
    }

    /// Appends `app` to `pinned_apps` if not already pinned (matching by AUMID or exe filename).
    /// Also removes it from `hidden_taskbar_pins` if it was previously hidden.
    pub fn pin_app(&mut self, app: PinnedApp) -> bool {
        let new_key = app.dedup_key();
        self.hidden_taskbar_pins.retain(|k| k != &new_key);
        if self
            .pinned_apps
            .iter()
            .any(|existing| existing.dedup_key() == new_key)
        {
            return false;
        }
        self.pinned_apps.push(app);
        true
    }

    /// Removes the manual pinned entry at `index` if valid.
    pub fn unpin_app_at(&mut self, index: usize) -> Option<PinnedApp> {
        if index < self.pinned_apps.len() {
            Some(self.pinned_apps.remove(index))
        } else {
            None
        }
    }

    /// Appends `app` to `pinned_tray_apps` (right Dock utility group) if not already pinned.
    pub fn pin_tray_app(&mut self, app: PinnedApp) -> bool {
        let new_key = app.dedup_key();
        if self
            .pinned_tray_apps
            .iter()
            .any(|existing| existing.dedup_key() == new_key)
        {
            return false;
        }
        self.pinned_tray_apps.push(app);
        true
    }

    /// Removes the pinned tray utility entry at `index` if valid.
    pub fn unpin_tray_app_at(&mut self, index: usize) -> Option<PinnedApp> {
        if index < self.pinned_tray_apps.len() {
            Some(self.pinned_tray_apps.remove(index))
        } else {
            None
        }
    }

    /// Records a Windows Taskbar `.lnk` dedup key as hidden so it stays unpinned on the Dock.
    pub fn hide_taskbar_pin(&mut self, dedup_key: String) {
        if !self.hidden_taskbar_pins.iter().any(|k| k == &dedup_key) {
            self.hidden_taskbar_pins.push(dedup_key);
        }
    }

    pub fn is_taskbar_pin_hidden(&self, dedup_key: &str) -> bool {
        self.hidden_taskbar_pins.iter().any(|k| k == dedup_key)
    }
}

/// Lightweight fingerprint of `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar`
/// used to detect Pin/Unpin changes every ~3 seconds without invoking COM when unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskbarPinsSignature {
    pub file_count: usize,
    pub content_hash: u64,
}

/// Computes a fast filesystem-only signature of the Windows Taskbar pinned `.lnk` folder.
pub fn compute_taskbar_pins_signature() -> Option<TaskbarPinsSignature> {
    let dir = windows_taskbar_pins_dir()?;
    let read_dir = fs::read_dir(&dir).ok()?;

    let mut entries: Vec<(String, u128)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !is_lnk_file(&path) {
            continue;
        }
        let name = entry
            .file_name()
            .to_string_lossy()
            .to_ascii_lowercase();
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        entries.push((name, mtime));
    }

    entries.sort_unstable();
    let mut hasher = DefaultHasher::new();
    entries.hash(&mut hasher);
    Some(TaskbarPinsSignature {
        file_count: entries.len(),
        content_hash: hasher.finish(),
    })
}

/// Scans `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\*.lnk`,
/// resolves shortcut targets via `IShellLinkW` + `IPersistFile` (falling back safely to the
/// `.lnk` path itself), and returns deduplicated [`PinnedApp`] entries.
/// Must be called on a COM-initialized STA thread (the UI thread).
pub fn scan_windows_taskbar_pins() -> Vec<PinnedApp> {
    let Some(dir) = windows_taskbar_pins_dir() else {
        return Vec::new();
    };
    let Ok(read_dir) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut lnk_paths: Vec<PathBuf> = read_dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_lnk_file(p))
        .collect();
    lnk_paths.sort_unstable();

    let mut result = Vec::with_capacity(lnk_paths.len());
    for lnk_path in lnk_paths {
        let Some(stem) = lnk_path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let name = stem.trim().to_owned();
        if name.is_empty() {
            continue;
        }

        let lnk_str = lnk_path.to_string_lossy().into_owned();
        let (target_path, resolved_args) = resolve_lnk_target(&lnk_path);

        let (launch_path, args, match_exe) = match target_path {
            Some(target) if !target.trim().is_empty() => {
                let exe = extract_exe_filename_lower(&target);
                let match_exe = if exe.ends_with(".exe") {
                    Some(exe)
                } else {
                    None
                };
                // Keep `.lnk` for launch if target does not exist (e.g. Store/virtual shortcut),
                // otherwise use the resolved target path directly.
                if Path::new(&target).exists() {
                    (target, resolved_args, match_exe)
                } else {
                    (lnk_str, None, match_exe)
                }
            }
            _ => (lnk_str, None, None),
        };

        let pin = PinnedApp {
            name,
            path: launch_path,
            args,
            match_exe,
            aumid: None,
        };
        let key = pin.dedup_key();
        if !result.iter().any(|p: &PinnedApp| p.dedup_key() == key) {
            result.push(pin);
        }
    }

    tracing::debug!(
        imported = result.len(),
        "Scanned Windows Taskbar pinned .lnk shortcuts"
    );
    result
}

/// Resolves the target executable path and arguments from a `.lnk` file using `IShellLinkW` + `IPersistFile`.
fn resolve_lnk_target(lnk_path: &Path) -> (Option<String>, Option<String>) {
    let wide: Vec<u16> = lnk_path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: COM STA is initialized on the UI thread; all COM interfaces are RAII-owned.
    let Ok(shell_link) =
        (unsafe { CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) })
    else {
        return (None, None);
    };
    let Ok(persist_file) = shell_link.cast::<IPersistFile>() else {
        return (None, None);
    };
    if unsafe { persist_file.Load(PCWSTR(wide.as_ptr()), STGM_READ) }.is_err() {
        return (None, None);
    }

    let mut path_buf = [0u16; 1024];
    let mut find_data = WIN32_FIND_DATAW::default();
    let target = if unsafe { shell_link.GetPath(&mut path_buf, &mut find_data, 0) }.is_ok() {
        let end = path_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(path_buf.len());
        let s = String::from_utf16_lossy(&path_buf[..end]).trim().to_owned();
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };

    let mut args_buf = [0u16; 1024];
    let args = if unsafe { shell_link.GetArguments(&mut args_buf) }.is_ok() {
        let end = args_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(args_buf.len());
        let s = String::from_utf16_lossy(&args_buf[..end]).trim().to_owned();
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };

    (target, args)
}

fn is_lnk_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
}

fn windows_taskbar_pins_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    if appdata.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar"),
    )
}

/// Returns the last-modified timestamp of `path`, or `None` if unavailable.
pub fn file_modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// Extracts the lowercase filename portion from a Windows or POSIX path (e.g. `"C:\Windows\explorer.exe"` -> `"explorer.exe"`).
pub fn extract_exe_filename_lower(path_or_name: &str) -> String {
    let trimmed = path_or_name.trim().trim_matches('"');
    let file_part = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    file_part.to_ascii_lowercase()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_contains_file_explorer_and_roundtrips_toml() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.pinned_apps.len(), 1);
        assert_eq!(cfg.pinned_apps[0].name, "File Explorer");
        assert_eq!(
            cfg.pinned_apps[0].effective_match_exe_lower().as_deref(),
            Some("explorer.exe")
        );

        let serialized = toml::to_string_pretty(&cfg).expect("serialize default config");
        let parsed: AppConfig = toml::from_str(&serialized).expect("deserialize default config");
        assert_eq!(parsed, cfg);
        assert_eq!(parsed.dock_theme, DockTheme::Dark);

        // Legacy config without `dock_theme` / `dock_enabled` defaults cleanly.
        let legacy: AppConfig =
            toml::from_str("pinned_apps = []\n").expect("deserialize legacy config");
        assert!(legacy.dock_enabled);
        assert_eq!(legacy.dock_theme, DockTheme::Dark);

        let disabled: AppConfig =
            toml::from_str("dock_enabled = false\n").expect("deserialize dock_enabled=false");
        assert!(!disabled.dock_enabled);

        // All theme variants deserialize from lowercase TOML strings,
        // and legacy "frosted" maps automatically to DockTheme::Acrylic.
        for (raw, expected) in [
            ("dark", DockTheme::Dark),
            ("light", DockTheme::Light),
            ("frosted", DockTheme::Acrylic),
            ("acrylic", DockTheme::Acrylic),
            ("translucent", DockTheme::Translucent),
        ] {
            let parsed_theme: AppConfig =
                toml::from_str(&format!("dock_theme = \"{raw}\"\n")).expect("parse dock_theme");
            assert_eq!(parsed_theme.dock_theme, expected);
        }
    }

    #[test]
    fn pin_app_deduplicates_win32_and_aumid_independently() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.pin_app(PinnedApp {
            name: "Explorer Duplicate".to_owned(),
            path: r"C:\WINDOWS\EXPLORER.EXE".to_owned(),
            args: None,
            match_exe: None,
            aumid: None,
        }));
        assert!(cfg.pin_app(PinnedApp {
            name: "Calculator".to_owned(),
            path: String::new(),
            args: None,
            match_exe: Some("ApplicationFrameHost.exe".to_owned()),
            aumid: Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_owned()),
        }));
        assert!(cfg.pin_app(PinnedApp {
            name: "WhatsApp".to_owned(),
            path: String::new(),
            args: None,
            match_exe: Some("ApplicationFrameHost.exe".to_owned()),
            aumid: Some("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".to_owned()),
        }));
        // Both UWP apps coexist because they deduplicate by AUMID rather than ApplicationFrameHost.exe.
        assert_eq!(cfg.pinned_apps.len(), 3);
    }
}
