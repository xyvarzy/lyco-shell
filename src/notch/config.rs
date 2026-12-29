use serde::{Deserialize, Serialize};

const fn default_enabled() -> bool {
    true
}

const fn default_monitor_index() -> usize {
    0
}

const fn default_auto_hide_fullscreen() -> bool {
    true
}

const fn default_auto_hide_maximized() -> bool {
    true
}

const fn default_allow_hover_on_fullscreen() -> bool {
    false
}

const fn default_show_bar_on_fullscreen() -> bool {
    false
}

const fn default_compact_width() -> f32 {
    164.0
}

const fn default_compact_height() -> f32 {
    34.0
}

const fn default_expanded_width() -> f32 {
    420.0
}

const fn default_expanded_height() -> f32 {
    150.0
}

const fn default_spotlight_width() -> f32 {
    640.0
}

const fn default_spotlight_height() -> f32 {
    380.0
}

const fn default_lyrics_offset_ms() -> i64 {
    -300
}

const fn default_expand_on_hover() -> bool {
    true
}

const fn default_floating_pill() -> bool {
    false
}

const fn default_frosted() -> bool {
    true
}

const fn default_auto_collapse_delay_ms() -> u64 {
    2000
}

const fn default_home_animation_enabled() -> bool {
    true
}

fn default_battery_alerts_enabled() -> bool {
    true
}

/// Default Windows WAV file played in a loop when the countdown timer completes.
pub const DEFAULT_TIMER_ALARM_WAV: &str = r"C:\Windows\Media\Alarm04.wav";

/// Default Gemini model identifier (`""` = auto-detect latest Flash model via Gemini API).
pub const DEFAULT_GEMINI_MODEL: &str = "";

/// Default polling interval (minutes) for read-only Google Calendar `.ics` feeds (10–15 min window).
pub const DEFAULT_ICS_POLL_INTERVAL_MINS: u64 = 12;
pub const MIN_ICS_POLL_INTERVAL_MINS: u64 = 10;
pub const MAX_ICS_POLL_INTERVAL_MINS: u64 = 15;

fn default_gemini_model() -> String {
    DEFAULT_GEMINI_MODEL.to_owned()
}

const fn default_ics_poll_interval_mins() -> u64 {
    DEFAULT_ICS_POLL_INTERVAL_MINS
}

/// Safe clamp bounds for `NotchConfig::lyrics_offset_ms`.
pub const LYRICS_OFFSET_MIN_MS: i64 = -5000;
pub const LYRICS_OFFSET_MAX_MS: i64 = 5000;

/// Safe clamp bounds for `NotchConfig::auto_collapse_delay_ms` (`0` = Instant).
pub const AUTO_COLLAPSE_MIN_MS: u64 = 0;
pub const AUTO_COLLAPSE_MAX_MS: u64 = 15_000;

/// Controls how the battery indicator is rendered in `Compact` and the hover status strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryDisplayMode {
    Icon,
    #[default]
    IconAndPercent,
    Percent,
    None,
}

/// Controls the short date format displayed on the left side of `Compact` idle mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactDateFormat {
    #[default]
    DayMonthShort,
    DayMonthNumeric,
    None,
}

/// Auto-close behavior after opening the expanded notch via the `Ctrl + Alt + N` shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAutoCloseMode {
    /// Automatically collapses smoothly after 5 seconds without activity (default).
    #[default]
    #[serde(rename = "auto_close_5s")]
    AutoClose5s,
    /// Stays open until the user presses `Esc` or presses `Ctrl + Alt + N` again.
    #[serde(rename = "esc_only")]
    EscOnly,
}

/// Ambient aura palette (`lyco-palet`) for expanded notch panels and Spotlight.
/// Excludes Ask Gemini, Translate, WhatsApp toast, Timer Done toast, and Battery toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LycoPalette {
    /// Per-tab semantic aura colors (default).
    #[default]
    Default,
    /// Disables all non-essential ambient auras (keeps album-art Media, Translate, Ask Gemini, and Timer Done).
    Disable,
    /// Solid Red (`#EF4444`).
    Merah,
    /// Solid Yellow (`#EAB308`).
    Kuning,
    /// Solid Green (`#10B981`).
    Hijau,
    /// Solid Blue (`#3B82F6`).
    Biru,
    /// Solid Purple (`#8B5CF6`).
    Ungu,
    /// Solid Pink (`#EC4899`).
    Pink,
    /// Solid Orange (`#F97316`).
    Orange,
}

impl LycoPalette {
    /// Returns `true` when non-essential ambient auras are disabled.
    pub const fn is_disabled(self) -> bool {
        matches!(self, Self::Disable)
    }

    /// Returns `Some([r, g, b])` for solid override modes, or `None` for per-tab `Default`/`Disable`.
    pub const fn solid_rgb(self) -> Option<[f32; 3]> {
        match self {
            Self::Default | Self::Disable => None,
            Self::Merah => Some([0xEF as f32 / 255.0, 0x44 as f32 / 255.0, 0x44 as f32 / 255.0]),
            Self::Kuning => Some([0xEA as f32 / 255.0, 0xB3 as f32 / 255.0, 0x08 as f32 / 255.0]),
            Self::Hijau => Some([0x10 as f32 / 255.0, 0xB9 as f32 / 255.0, 0x81 as f32 / 255.0]),
            Self::Biru => Some([0x3B as f32 / 255.0, 0x82 as f32 / 255.0, 0xF6 as f32 / 255.0]),
            Self::Ungu => Some([0x8B as f32 / 255.0, 0x5C as f32 / 255.0, 0xF6 as f32 / 255.0]),
            Self::Pink => Some([0xEC as f32 / 255.0, 0x48 as f32 / 255.0, 0x99 as f32 / 255.0]),
            Self::Orange => Some([0xF9 as f32 / 255.0, 0x73 as f32 / 255.0, 0x16 as f32 / 255.0]),
        }
    }
}

/// Privacy display mode for WhatsApp Dynamic Island toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhatsAppNotifPrivacy {
    /// Show only notification count (e.g. `"1 notification"` or `"3 notifications"`).
    CountOnly,
    /// Show sender/group name while hiding message body (`"Message hidden"`).
    #[default]
    SenderOnly,
    /// Show sender/group name and a 1-line message preview (truncated with ellipsis).
    Full,
}

/// Maximum character count allowed for the Home tab nickname (`[notch].home_nickname`).
pub const HOME_NICKNAME_MAX_CHARS: usize = 10;

/// Trims whitespace and clamps a Home nickname to at most [`HOME_NICKNAME_MAX_CHARS`] characters.
pub fn sanitize_home_nickname(raw: &str) -> String {
    raw.trim().chars().take(HOME_NICKNAME_MAX_CHARS).collect()
}

/// Dedicated language setting for Notch Home UI (`[notch].notch_language`), independent of Settings language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotchLanguage {
    #[default]
    En,
    Id,
}

/// User-selectable Lycoduck Home animation mode persisted in `config.toml` (`[notch].lycoduck_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LycoduckModeSetting {
    #[default]
    Auto,
    WakeUp,
    Productive,
    Sleep,
}

/// Multi-monitor placement policy for the Notch (`[notch].monitor_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotchMonitorMode {
    /// One Notch instance on every detected monitor.
    AllMonitors,
    /// Notch lives on the primary monitor and follows the cursor when it dwells on the top
    /// edge of a secondary monitor (default). Unknown values fall back here.
    #[default]
    #[serde(other)]
    PrimaryFollowHover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotchTheme {
    #[default]
    Dark,
    Light,
}

/// Notch surface finish selectable from lyco-settings (`Appearance` -> `Surface Style`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotchSurfaceStyle {
    /// Pure OLED black, fully opaque.
    Pitch,
    /// Elevated dark gray opaque surface, clearly distinct from Pitch Black.
    Dark,
    /// Clean soft off-white light surface (maps legacy `"acrylic"` configs here).
    #[default]
    #[serde(alias = "acrylic")]
    Light,
}

fn default_border_rim() -> bool {
    true
}

/// Persistent configuration for the `lyco-notch` module under `[notch]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotchConfig {
    #[serde(default)]
    pub theme: NotchTheme,
    #[serde(default = "default_frosted")]
    pub frosted: bool,
    #[serde(default)]
    pub surface_style: NotchSurfaceStyle,
    #[serde(default = "default_border_rim")]
    pub border_rim: bool,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_monitor_index")]
    pub monitor_index: usize,
    #[serde(default = "default_auto_hide_fullscreen")]
    pub auto_hide_fullscreen: bool,
    #[serde(default = "default_auto_hide_maximized")]
    pub auto_hide_maximized: bool,
    #[serde(default = "default_allow_hover_on_fullscreen")]
    pub allow_hover_on_fullscreen: bool,
    #[serde(default = "default_show_bar_on_fullscreen")]
    pub show_bar_on_fullscreen: bool,
    #[serde(default = "default_compact_width")]
    pub compact_width: f32,
    #[serde(default = "default_compact_height")]
    pub compact_height: f32,
    #[serde(default = "default_expanded_width")]
    pub expanded_width: f32,
    #[serde(default = "default_expanded_height")]
    pub expanded_height: f32,
    #[serde(default = "default_spotlight_width")]
    pub spotlight_width: f32,
    #[serde(default = "default_spotlight_height")]
    pub spotlight_height: f32,
    /// Global timing compensation (ms) applied to synced lyrics queries:
    /// negative delays lyrics (default `-300`), positive advances them. Clamped to `-5000..=5000`.
    #[serde(default = "default_lyrics_offset_ms")]
    pub lyrics_offset_ms: i64,
    /// Battery indicator presentation (`"icon"`, `"icon_and_percent"`, or `"percent"`).
    #[serde(default)]
    pub battery_display: BatteryDisplayMode,
    /// Short date format on the left side of `Compact` idle (`"day_month_short"` or `"day_month_numeric"`).
    #[serde(default)]
    pub compact_date_format: CompactDateFormat,
    /// When `true` (default), hovering the compact pill expands it automatically;
    /// when `false`, left-clicking the compact pill opens it instead.
    #[serde(default = "default_expand_on_hover")]
    pub expand_on_hover: bool,
    /// When `true`, detaches the capsule below the top bezel as a full 4-corner rounded pill.
    #[serde(default = "default_floating_pill")]
    pub floating_pill: bool,
    /// Delay (ms) before collapsing back to compact mode after the pointer leaves (`0` = Instant, `1000`, `2000`).
    #[serde(default = "default_auto_collapse_delay_ms")]
    pub auto_collapse_delay_ms: u64,
    /// Optional Gemini API key for the Translate notch tab; falls back to `GEMINI_API_KEY` env var if empty/unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gemini_api_key: Option<String>,
    /// Gemini model identifier for the Translate notch tab (configurable in `config.toml`).
    #[serde(default = "default_gemini_model")]
    pub gemini_model: String,
    /// Optional secret read-only Google Calendar `.ics` feed URL (never hardcode or commit;
    /// falls back to `GOOGLE_CALENDAR_ICS_URL` environment variable when omitted/blank).
    /// Accepts both `calendar_ics_url` and legacy `google_calendar_ics_url`.
    #[serde(default, alias = "calendar_ics_url", skip_serializing_if = "Option::is_none")]
    pub google_calendar_ics_url: Option<String>,
    /// Polling interval in minutes (`10..=15`, default `12`) for refreshing the `.ics` feed.
    #[serde(default = "default_ics_poll_interval_mins")]
    pub google_calendar_poll_mins: u64,
    /// Auto-close behavior after opening the expanded notch via `Ctrl + Alt + N`
    /// (`"auto_close_5s"` or `"esc_only"`).
    #[serde(default)]
    pub shortcut_auto_close_mode: ShortcutAutoCloseMode,
    /// Privacy display mode for WhatsApp Dynamic Island toast notifications
    /// (`"count_only"`, `"sender_only"`, or `"full"`).
    #[serde(default)]
    pub whatsapp_notif_privacy: WhatsAppNotifPrivacy,
    /// Whether battery status toasts (Charging, On Battery, Low Battery) are displayed on the notch.
    #[serde(default = "default_battery_alerts_enabled")]
    pub battery_alerts_enabled: bool,
    /// Optional WAV file path played in a loop when the countdown timer completes
    /// (defaults to `C:\Windows\Media\Alarm04.wav`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer_alarm_wav: Option<String>,
    /// Ambient aura palette (`"default"`, `"merah"`, `"kuning"`, `"hijau"`, `"biru"`, `"ungu"`, `"pink"`, `"orange"`).
    #[serde(default, rename = "lyco-palet", alias = "lyco_palet")]
    pub lyco_palet: LycoPalette,
    /// Home tab Lycoduck animation mode (`"auto"`, `"wake_up"`, `"productive"`, `"sleep"`).
    #[serde(default)]
    pub lycoduck_mode: LycoduckModeSetting,
    /// When `true` (default), plays the 24 fps WebP Lycoduck sprite sheet on Home (~60 MiB GPU);
    /// when `false`, drops the sprite sheet and shows the lightweight static `256×256` icon (~0.25 MiB).
    #[serde(default = "default_home_animation_enabled")]
    pub home_animation_enabled: bool,
    /// Optional Home tab greeting nickname (max 10 characters; empty string hides it).
    #[serde(default)]
    pub home_nickname: String,
    /// Dedicated Notch UI language (`"en"` or `"id"`), independent from General Settings language.
    #[serde(default)]
    pub notch_language: NotchLanguage,
    /// Multi-monitor policy: `"primary_follow_hover"` (default) or `"all_monitors"`.
    #[serde(default)]
    pub monitor_mode: NotchMonitorMode,
}

impl NotchConfig {
    /// Returns the effective light/dark text & ink theme derived from `surface_style`.
    pub fn effective_theme(&self) -> NotchTheme {
        match self.surface_style {
            NotchSurfaceStyle::Light => NotchTheme::Light,
            NotchSurfaceStyle::Pitch | NotchSurfaceStyle::Dark => NotchTheme::Dark,
        }
    }

    /// Translucent backdrop is disabled for solid Pitch Black, Dark, and Light surfaces.
    pub fn effective_frosted(&self) -> bool {
        false
    }
}

impl Default for NotchConfig {
    fn default() -> Self {
        Self {
            theme: NotchTheme::default(),
            frosted: default_frosted(),
            surface_style: NotchSurfaceStyle::default(),
            border_rim: default_border_rim(),
            enabled: default_enabled(),
            monitor_index: default_monitor_index(),
            auto_hide_fullscreen: default_auto_hide_fullscreen(),
            auto_hide_maximized: default_auto_hide_maximized(),
            allow_hover_on_fullscreen: default_allow_hover_on_fullscreen(),
            show_bar_on_fullscreen: default_show_bar_on_fullscreen(),
            compact_width: default_compact_width(),
            compact_height: default_compact_height(),
            expanded_width: default_expanded_width(),
            expanded_height: default_expanded_height(),
            spotlight_width: default_spotlight_width(),
            spotlight_height: default_spotlight_height(),
            lyrics_offset_ms: default_lyrics_offset_ms(),
            battery_display: BatteryDisplayMode::default(),
            compact_date_format: CompactDateFormat::default(),
            expand_on_hover: default_expand_on_hover(),
            floating_pill: default_floating_pill(),
            auto_collapse_delay_ms: default_auto_collapse_delay_ms(),
            gemini_api_key: None,
            gemini_model: default_gemini_model(),
            google_calendar_ics_url: None,
            google_calendar_poll_mins: default_ics_poll_interval_mins(),
            shortcut_auto_close_mode: ShortcutAutoCloseMode::default(),
            whatsapp_notif_privacy: WhatsAppNotifPrivacy::default(),
            battery_alerts_enabled: default_battery_alerts_enabled(),
            timer_alarm_wav: None,
            lyco_palet: LycoPalette::default(),
            lycoduck_mode: LycoduckModeSetting::default(),
            home_animation_enabled: default_home_animation_enabled(),
            home_nickname: String::new(),
            notch_language: NotchLanguage::default(),
            monitor_mode: NotchMonitorMode::default(),
        }
    }
}

impl NotchConfig {
    /// Runtime rule: when `allow_hover_on_fullscreen` is `false`, the fullscreen peek bar
    /// is always disabled regardless of the stored `show_bar_on_fullscreen` flag.
    pub const fn effective_show_bar_on_fullscreen(&self) -> bool {
        self.allow_hover_on_fullscreen && self.show_bar_on_fullscreen
    }

    /// Returns the sanitized Home nickname (trimmed, max 10 characters).
    pub fn effective_home_nickname(&self) -> String {
        sanitize_home_nickname(&self.home_nickname)
    }

    /// Returns `true` when the dedicated Notch language (`notch_language`) is Indonesian (`"id"`).
    pub const fn is_indonesian(&self) -> bool {
        matches!(self.notch_language, NotchLanguage::Id)
    }

    /// Returns `lyrics_offset_ms` safely clamped to `-5000..=5000` ms.
    pub const fn effective_lyrics_offset_ms(&self) -> i64 {
        if self.lyrics_offset_ms < LYRICS_OFFSET_MIN_MS {
            LYRICS_OFFSET_MIN_MS
        } else if self.lyrics_offset_ms > LYRICS_OFFSET_MAX_MS {
            LYRICS_OFFSET_MAX_MS
        } else {
            self.lyrics_offset_ms
        }
    }

    /// Resolves the configured timer alarm WAV path, defaulting to `C:\Windows\Media\Alarm04.wav`.
    pub fn effective_timer_alarm_wav(&self) -> &str {
        if let Some(ref path) = self.timer_alarm_wav {
            let trimmed = path.trim();
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
        DEFAULT_TIMER_ALARM_WAV
    }

    /// Returns `auto_collapse_delay_ms` safely clamped to `0..=15000` ms (`0` = Instant).
    pub const fn effective_auto_collapse_delay_ms(&self) -> u64 {
        if self.auto_collapse_delay_ms < AUTO_COLLAPSE_MIN_MS {
            AUTO_COLLAPSE_MIN_MS
        } else if self.auto_collapse_delay_ms > AUTO_COLLAPSE_MAX_MS {
            AUTO_COLLAPSE_MAX_MS
        } else {
            self.auto_collapse_delay_ms
        }
    }

    /// Lightweight check used during rendering to know whether any Gemini API key is configured
    /// without invoking Windows DPAPI on every paint frame.
    pub fn has_configured_gemini_api_key(&self) -> bool {
        if let Some(ref key) = self.gemini_api_key {
            if !key.trim().is_empty() {
                return true;
            }
        }
        if let Ok(env_key) = std::env::var("GEMINI_API_KEY") {
            if !env_key.trim().is_empty() {
                return true;
            }
        }
        false
    }

    /// Resolves and decrypts the active Gemini API key from `config.toml` (`[notch].gemini_api_key`),
    /// falling back to the `GEMINI_API_KEY` environment variable when unset or blank.
    ///
    /// - Values prefixed with `"dpapi:"` are decrypted with Windows DPAPI (`CryptUnprotectData`).
    /// - Plaintext values (`AIza...`) are returned trimmed as-is.
    /// - Never returns a string still prefixed with `"dpapi:"`; returns `Err(...)` if decryption fails.
    pub fn resolve_gemini_api_key(&self) -> Result<Option<String>, String> {
        let raw = self
            .gemini_api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                std::env::var("GEMINI_API_KEY")
                    .ok()
                    .map(|v| v.trim().to_owned())
                    .filter(|s| !s.is_empty())
            });

        let Some(raw) = raw else {
            return Ok(None);
        };

        if crate::win32::dpapi::has_dpapi_prefix(&raw) {
            let decrypted = crate::win32::dpapi::unprotect_string(&raw).map_err(|err| {
                tracing::warn!(error = %err, "Failed to decrypt DPAPI-protected gemini_api_key");
                format!("{err}. Please re-save your Gemini API key in Settings.")
            })?;
            let clean = decrypted.trim();
            if clean.is_empty() {
                return Ok(None);
            }
            if crate::win32::dpapi::has_dpapi_prefix(clean) {
                return Err(
                    "Failed to decrypt saved API key (DPAPI error). Please re-save your Gemini API key in Settings."
                        .to_owned(),
                );
            }
            return Ok(Some(clean.to_owned()));
        }

        Ok(Some(raw))
    }

    /// Resolves the active Gemini API key from `config.toml` (`[notch].gemini_api_key`),
    /// falling back to the `GEMINI_API_KEY` environment variable when unset or blank.
    /// Returns `None` if unset or if DPAPI decryption fails.
    pub fn effective_gemini_api_key(&self) -> Option<String> {
        self.resolve_gemini_api_key().ok().flatten()
    }

    /// Resolves the configured Gemini model name, stripping an optional `"models/"` prefix
    /// and falling back to [`DEFAULT_GEMINI_MODEL`] if blank.
    pub fn effective_gemini_model(&self) -> &str {
        let trimmed = self.gemini_model.trim();
        let stripped = trimmed.strip_prefix("models/").unwrap_or(trimmed).trim();
        if stripped.is_empty() {
            DEFAULT_GEMINI_MODEL
        } else {
            stripped
        }
    }

    /// Resolves the secret read-only Google Calendar `.ics` feed URL from `config.toml`
    /// (`[notch].google_calendar_ics_url`), falling back to `GOOGLE_CALENDAR_ICS_URL` env var.
    pub fn effective_google_calendar_ics_url(&self) -> Option<String> {
        if let Some(ref url) = self.google_calendar_ics_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        if let Ok(env_url) = std::env::var("GOOGLE_CALENDAR_ICS_URL") {
            let trimmed = env_url.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        None
    }

    /// Returns the `.ics` background polling interval clamped safely to `10..=15` minutes.
    pub const fn effective_ics_poll_mins(&self) -> u64 {
        if self.google_calendar_poll_mins < MIN_ICS_POLL_INTERVAL_MINS {
            MIN_ICS_POLL_INTERVAL_MINS
        } else if self.google_calendar_poll_mins > MAX_ICS_POLL_INTERVAL_MINS {
            MAX_ICS_POLL_INTERVAL_MINS
        } else {
            self.google_calendar_poll_mins
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BatteryDisplayMode, CompactDateFormat, NotchConfig};
    use crate::config::AppConfig;

    #[test]
    fn empty_toml_deserializes_notch_config_to_defaults() -> Result<(), String> {
        let cfg: NotchConfig = toml::from_str("").map_err(|err| err.to_string())?;
        assert_eq!(cfg, NotchConfig::default());
        assert!(cfg.enabled);
        assert_eq!(cfg.monitor_index, 0);
        assert!(cfg.auto_hide_fullscreen);
        assert!(cfg.auto_hide_maximized);
        assert!(!cfg.allow_hover_on_fullscreen);
        assert!(!cfg.show_bar_on_fullscreen);
        assert!(!cfg.effective_show_bar_on_fullscreen());
        assert_eq!(cfg.compact_width, 164.0);
        assert_eq!(cfg.compact_height, 34.0);
        assert_eq!(cfg.expanded_width, 420.0);
        assert_eq!(cfg.expanded_height, 150.0);
        assert_eq!(cfg.spotlight_width, 640.0);
        assert_eq!(cfg.spotlight_height, 380.0);
        assert_eq!(cfg.lyrics_offset_ms, -300);
        assert_eq!(cfg.effective_lyrics_offset_ms(), -300);
        assert_eq!(cfg.battery_display, BatteryDisplayMode::IconAndPercent);
        assert_eq!(cfg.compact_date_format, CompactDateFormat::DayMonthShort);
        assert!(cfg.expand_on_hover);
        assert!(!cfg.floating_pill);
        assert_eq!(cfg.auto_collapse_delay_ms, 2000);
        assert_eq!(cfg.effective_auto_collapse_delay_ms(), 2000);
        Ok(())
    }

    #[test]
    fn floating_and_behavior_fields_deserialize_custom_values() -> Result<(), String> {
        let cfg: NotchConfig = toml::from_str(
            r#"
expand_on_hover = false
floating_pill = true
auto_collapse_delay_ms = 4000
"#,
        )
        .map_err(|err| err.to_string())?;
        assert!(!cfg.expand_on_hover);
        assert!(cfg.floating_pill);
        assert_eq!(cfg.auto_collapse_delay_ms, 4000);
        assert_eq!(cfg.effective_auto_collapse_delay_ms(), 4000);

        let instant: NotchConfig = toml::from_str("auto_collapse_delay_ms = 0")
            .map_err(|err| err.to_string())?;
        assert_eq!(instant.effective_auto_collapse_delay_ms(), 0);

        let over_max: NotchConfig = toml::from_str("auto_collapse_delay_ms = 99999")
            .map_err(|err| err.to_string())?;
        assert_eq!(over_max.effective_auto_collapse_delay_ms(), 15_000);
        Ok(())
    }

    #[test]
    fn battery_display_and_compact_date_format_deserialize_snake_case() -> Result<(), String> {
        let cfg_icon: NotchConfig = toml::from_str(
            r#"
battery_display = "icon"
compact_date_format = "day_month_numeric"
"#,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(cfg_icon.battery_display, BatteryDisplayMode::Icon);
        assert_eq!(
            cfg_icon.compact_date_format,
            CompactDateFormat::DayMonthNumeric
        );

        let cfg_pct: NotchConfig = toml::from_str(
            r#"
battery_display = "percent"
compact_date_format = "day_month_short"
"#,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(cfg_pct.battery_display, BatteryDisplayMode::Percent);
        assert_eq!(
            cfg_pct.compact_date_format,
            CompactDateFormat::DayMonthShort
        );
        Ok(())
    }

    #[test]
    fn legacy_v1_app_config_without_notch_section_uses_defaults() -> Result<(), String> {
        let legacy_toml = r#"
shell_enabled = true
dock_enabled = true
dock_theme = "dark"
pinned_apps = []
"#;
        let app_cfg: AppConfig = toml::from_str(legacy_toml).map_err(|err| err.to_string())?;
        assert_eq!(app_cfg.notch, NotchConfig::default());
        Ok(())
    }
}
