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

/// Safe clamp bounds for `NotchConfig::lyrics_offset_ms`.
pub const LYRICS_OFFSET_MIN_MS: i64 = -5000;
pub const LYRICS_OFFSET_MAX_MS: i64 = 5000;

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
}

#[cfg(test)]
mod tests {
    use super::NotchConfig;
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
