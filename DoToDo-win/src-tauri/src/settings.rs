use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Local non-secret settings stored at `%APPDATA%\DoToDo\settings.toml`.
/// Note: intentionally does NOT use `deny_unknown_fields` to remain forward-compatible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSettings {
    pub server_url: String,
    pub device_name: String,
    pub theme: ThemePref,
    pub island: IslandSettings,
    pub main_window: MainWindowSettings,
    pub hotkeys: HotkeySettings,
    pub notify: NotifySettings,
    pub startup: StartupSettings,
}

impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            server_url: String::new(),
            device_name: "Windows-PC".into(),
            theme: ThemePref::System,
            island: IslandSettings::default(),
            main_window: MainWindowSettings::default(),
            hotkeys: HotkeySettings::default(),
            notify: NotifySettings::default(),
            startup: StartupSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackdropKind {
    #[default]
    Acrylic,
    Mica,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MonitorPref {
    #[default]
    Primary,
    Cursor,
    Named(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandSettings {
    pub monitor: MonitorPref,
    pub top_margin: i32,
    pub offset_x: i32,
    pub position_locked: bool,
    pub collapsed_width: u32,
    pub collapsed_height: u32,
    pub expanded_width: u32,
    pub expanded_max_height_ratio: f64,
    /// Base translucent glass tint alpha (`0.32..=0.76`, default `0.52`).
    pub glass_alpha: f64,
    /// Extra white translucent veil alpha to gently dampen bright/saturated colors (`0.0..=0.30`).
    pub glass_veil_alpha: f64,
    pub backdrop: BackdropKind,
    pub hide_on_fullscreen: bool,
}

impl Default for IslandSettings {
    fn default() -> Self {
        Self {
            monitor: MonitorPref::Primary,
            top_margin: 4,
            offset_x: 0,
            position_locked: true,
            collapsed_width: 268,
            collapsed_height: 30,
            expanded_width: 384,
            expanded_max_height_ratio: 0.65,
            glass_alpha: 0.52,
            glass_veil_alpha: 0.16,
            backdrop: BackdropKind::Acrylic,
            hide_on_fullscreen: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MainWindowSettings {
    pub width: u32,
    pub height: u32,
}

impl Default for MainWindowSettings {
    fn default() -> Self {
        Self {
            width: 420,
            height: 760,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeySettings {
    pub island_toggle: String,
    pub main_toggle: String,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            island_toggle: "Win+/".into(),
            main_toggle: "Win+Shift+/".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifySettings {
    pub toast: bool,
    pub sound: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            toast: true,
            sound: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartupSettings {
    pub autostart: bool,
}

impl Default for StartupSettings {
    fn default() -> Self {
        Self { autostart: true }
    }
}

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("failed to parse settings TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize settings TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
}

impl LocalSettings {
    /// Parse from TOML and clamp numeric values into safe UI/geometry ranges.
    pub fn from_toml_str(input: &str) -> Result<Self, SettingsError> {
        let mut parsed: Self = toml::from_str(input)?;
        parsed.normalize();
        Ok(parsed)
    }

    pub fn to_toml_string(&self) -> Result<String, SettingsError> {
        let mut normalized = self.clone();
        normalized.normalize();
        Ok(toml::to_string_pretty(&normalized)?)
    }

    /// Clamp all numeric settings into valid design bounds so hand-edited TOML cannot break layout.
    pub fn normalize(&mut self) {
        self.server_url = self.server_url.trim().trim_end_matches('/').to_string();
        self.device_name = self.device_name.trim().to_string();
        if self.device_name.is_empty() {
            self.device_name = "Windows-PC".into();
        }

        self.island.top_margin = self.island.top_margin.clamp(0, 64);
        self.island.collapsed_width = self.island.collapsed_width.clamp(200, 360);
        self.island.collapsed_height = self.island.collapsed_height.clamp(26, 40);
        self.island.expanded_width = self.island.expanded_width.clamp(320, 480);
        self.island.expanded_max_height_ratio =
            self.island.expanded_max_height_ratio.clamp(0.35, 0.85);
        self.island.glass_alpha = self.island.glass_alpha.clamp(0.32, 0.76);
        self.island.glass_veil_alpha = self.island.glass_veil_alpha.clamp(0.0, 0.30);

        self.main_window.width = self.main_window.width.clamp(360, 960);
        self.main_window.height = self.main_window.height.clamp(560, 1200);

        self.hotkeys.island_toggle = self.hotkeys.island_toggle.trim().to_string();
        self.hotkeys.main_toggle = self.hotkeys.main_toggle.trim().to_string();
    }

    /// Compute effective white veil alpha for the active resolved theme (`dark` uses ~0.45x
    /// so dark frosted glass remains smooth without washing out).
    pub fn effective_veil_alpha(&self, dark_mode: bool) -> f64 {
        let base = self.island.glass_veil_alpha.clamp(0.0, 0.30);
        if dark_mode { base * 0.45 } else { base }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design_spec() {
        let s = LocalSettings::default();
        assert_eq!(s.hotkeys.island_toggle, "Win+/");
        assert_eq!(s.hotkeys.main_toggle, "Win+Shift+/");
        assert!(s.island.position_locked);
        assert_eq!(s.island.collapsed_width, 268);
        assert_eq!(s.island.collapsed_height, 30);
        assert_eq!(s.island.expanded_width, 384);
        assert!((s.island.glass_alpha - 0.52).abs() < 1e-9);
        assert!((s.island.glass_veil_alpha - 0.16).abs() < 1e-9);
        assert_eq!(s.main_window.width, 420);
        assert_eq!(s.main_window.height, 760);
    }

    #[test]
    fn clamps_out_of_range_values_and_ignores_unknown_fields() {
        let raw = r#"
            server_url = "https://todo.example.com/"
            device_name = "  "
            future_unknown_key = true

            [island]
            top_margin = -10
            collapsed_width = 999
            expanded_width = 100
            glass_alpha = 0.05
            glass_veil_alpha = 0.99

            [main_window]
            width = 100
            height = 5000
        "#;
        let parsed = LocalSettings::from_toml_str(raw).unwrap();
        assert_eq!(parsed.server_url, "https://todo.example.com");
        assert_eq!(parsed.device_name, "Windows-PC");
        assert_eq!(parsed.island.top_margin, 0);
        assert_eq!(parsed.island.collapsed_width, 360);
        assert_eq!(parsed.island.expanded_width, 320);
        assert!((parsed.island.glass_alpha - 0.32).abs() < 1e-9);
        assert!((parsed.island.glass_veil_alpha - 0.30).abs() < 1e-9);
        assert_eq!(parsed.main_window.width, 360);
        assert_eq!(parsed.main_window.height, 1200);
    }

    #[test]
    fn roundtrip_toml_serialization() {
        let mut s = LocalSettings::default();
        s.server_url = "https://api.example.com".into();
        s.island.offset_x = 120;
        s.island.position_locked = false;
        let encoded = s.to_toml_string().unwrap();
        let decoded = LocalSettings::from_toml_str(&encoded).unwrap();
        assert_eq!(decoded, s);
        assert!((decoded.effective_veil_alpha(false) - 0.16).abs() < 1e-9);
        assert!((decoded.effective_veil_alpha(true) - 0.072).abs() < 1e-9);
    }
}
