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

const fn default_auto_collapse_delay_ms() -> u64 {
    2000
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
}

/// Controls the short date format displayed on the left side of `Compact` idle mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactDateFormat {
    #[default]
    DayMonthShort,
    DayMonthNumeric,
}

/// Persistent configuration for the `lyco-notch` module under `[notch]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotchConfig {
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
}

impl Default for NotchConfig {
    fn default() -> Self {
        Self {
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
        }
    }
}

impl NotchConfig {
    /// Runtime rule: when `allow_hover_on_fullscreen` is `false`, the fullscreen peek bar
    /// is always disabled regardless of the stored `show_bar_on_fullscreen` flag.
    pub const fn effective_show_bar_on_fullscreen(&self) -> bool {
        self.allow_hover_on_fullscreen && self.show_bar_on_fullscreen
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
