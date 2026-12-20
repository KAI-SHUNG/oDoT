use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use url::Url;

/// Local non-secret settings stored at `%APPDATA%\DoToDo\settings.toml`.
/// Note: intentionally does NOT use `deny_unknown_fields` to remain forward-compatible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSettings {
    /// Configurable backend origin including optional port (e.g. `https://api.todo.example.com`
    /// or `http://127.0.0.1:8080`). Empty until the user configures/logs in.
    pub server_url: String,
    /// Optional explicit web app URL (including port) for "Open Web App"; falls back to `server_url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_base_url: Option<String>,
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
            web_base_url: None,
            device_name: default_device_name(),
            theme: ThemePref::System,
            island: IslandSettings::default(),
            main_window: MainWindowSettings::default(),
            hotkeys: HotkeySettings::default(),
            notify: NotifySettings::default(),
            startup: StartupSettings::default(),
        }
    }
}

fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Windows-PC".into())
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
    Acrylic,
    Mica,
    #[default]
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
            top_margin: 8,
            offset_x: 0,
            position_locked: true,
            collapsed_width: 268,
            collapsed_height: 30,
            expanded_width: 384,
            expanded_max_height_ratio: 0.65,
            glass_alpha: 0.64,
            glass_veil_alpha: 0.20,
            backdrop: BackdropKind::None,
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
            width: 367,
            height: 607,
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
            island_toggle: "Alt+/".into(),
            main_toggle: "Alt+Shift+/".into(),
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
    #[error("settings I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid server URL: {0}")]
    InvalidUrl(String),
}

/// Validate and canonicalize a configurable HTTP(S) server URL (preserving host and custom port,
/// stripping trailing `/api/v1` and `/`).
pub fn validate_server_url(raw: &str) -> Result<String, SettingsError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(SettingsError::InvalidUrl("服务器地址不能为空".into()));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| SettingsError::InvalidUrl(format!("URL 格式无效（需含 http:// 或 https://）：{e}")))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(SettingsError::InvalidUrl(format!(
                "仅支持 http:// 或 https://，不支持 {other}://"
            )));
        }
    }
    if parsed.host_str().is_none() {
        return Err(SettingsError::InvalidUrl("缺少主机名或 IP 地址".into()));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(SettingsError::InvalidUrl("服务器地址不能包含查询参数或锚点".into()));
    }
    let mut normalized = parsed.as_str().trim_end_matches('/').to_string();
    if let Some(stripped) = normalized.strip_suffix("/api/v1") {
        normalized = stripped.trim_end_matches('/').to_string();
    }
    Ok(normalized)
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

    /// Validate configurable URLs (allowing empty `server_url` when not yet configured) and clamp numbers.
    pub fn validate_and_normalize(&mut self) -> Result<(), SettingsError> {
        if !self.server_url.trim().is_empty() {
            self.server_url = validate_server_url(&self.server_url)?;
        } else {
            self.server_url.clear();
        }
        if let Some(web) = self.web_base_url.as_deref() {
            if web.trim().is_empty() {
                self.web_base_url = None;
            } else {
                self.web_base_url = Some(validate_server_url(web)?);
            }
        }
        self.normalize();
        Ok(())
    }

    /// Clamp all numeric settings into valid design bounds so hand-edited TOML cannot break layout.
    pub fn normalize(&mut self) {
        let trimmed_url = self.server_url.trim().trim_end_matches('/');
        self.server_url = trimmed_url
            .strip_suffix("/api/v1")
            .unwrap_or(trimmed_url)
            .trim_end_matches('/')
            .to_string();
        if let Some(web) = &mut self.web_base_url {
            let trimmed = web.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                self.web_base_url = None;
            } else {
                *web = trimmed.to_string();
            }
        }
        self.device_name = self.device_name.trim().to_string();
        if self.device_name.is_empty() {
            self.device_name = default_device_name();
        }

        self.island.top_margin = self.island.top_margin.clamp(0, 64);
        self.island.collapsed_width = self.island.collapsed_width.clamp(200, 360);
        self.island.collapsed_height = self.island.collapsed_height.clamp(26, 40);
        self.island.expanded_width = self.island.expanded_width.clamp(320, 480);
        self.island.expanded_max_height_ratio =
            self.island.expanded_max_height_ratio.clamp(0.35, 0.85);
        self.island.glass_alpha = self.island.glass_alpha.clamp(0.32, 0.76);
        self.island.glass_veil_alpha = self.island.glass_veil_alpha.clamp(0.0, 0.30);
        // Always use large-radius translucent canvas (8px native DWM acrylic option removed).
        self.island.backdrop = BackdropKind::None;

        self.main_window.width = self.main_window.width.clamp(320, 1200);
        self.main_window.height = self.main_window.height.clamp(380, 1100);

        self.hotkeys.island_toggle = self.hotkeys.island_toggle.trim().to_string();
        self.hotkeys.main_toggle = self.hotkeys.main_toggle.trim().to_string();
    }

    /// Effective web base URL for opening the browser UI (`web_base_url` override or `server_url`).
    pub fn effective_web_url(&self) -> Option<&str> {
        self.web_base_url
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.server_url.is_empty()).then_some(self.server_url.as_str()))
    }

    /// Compute effective white veil alpha for the active resolved theme (`dark` uses ~0.45x
    /// so dark frosted glass remains smooth without washing out).
    pub fn effective_veil_alpha(&self, dark_mode: bool) -> f64 {
        let base = self.island.glass_veil_alpha.clamp(0.0, 0.30);
        if dark_mode { base * 0.45 } else { base }
    }
}

/// Resolve `%APPDATA%\DoToDo\settings.toml` on Windows (or a local fallback for non-Windows tests).
pub fn default_settings_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join("DoToDo").join("settings.toml");
        }
    }
    PathBuf::from("DoToDo").join("settings.toml")
}

/// Resolve `%LOCALAPPDATA%\DoToDo\cache.db` on Windows.
pub fn default_cache_path() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("DoToDo").join("cache.db");
        }
    }
    PathBuf::from("DoToDo").join("cache.db")
}

pub fn load_settings_or_default(path: &Path) -> Result<LocalSettings, SettingsError> {
    match std::fs::read_to_string(path) {
        Ok(contents) => LocalSettings::from_toml_str(&contents),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(LocalSettings::default()),
        Err(e) => Err(SettingsError::Io(e)),
    }
}

pub fn save_settings_atomic(path: &Path, settings: &LocalSettings) -> Result<(), SettingsError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = settings.to_toml_string()?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, body)?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design_spec() {
        let s = LocalSettings::default();
        assert_eq!(s.hotkeys.island_toggle, "Alt+/");
        assert_eq!(s.hotkeys.main_toggle, "Alt+Shift+/");
        assert!(s.island.position_locked);
        assert_eq!(s.island.collapsed_width, 268);
        assert_eq!(s.island.collapsed_height, 30);
        assert_eq!(s.island.expanded_width, 384);
        assert!((s.island.glass_alpha - 0.64).abs() < 1e-9);
        assert!((s.island.glass_veil_alpha - 0.20).abs() < 1e-9);
        assert_eq!(s.island.top_margin, 8);
        assert_eq!(s.main_window.width, 367);
        assert_eq!(s.main_window.height, 607);
    }

    #[test]
    fn validates_configurable_url_and_custom_port() {
        assert_eq!(
            validate_server_url("http://127.0.0.1:8080/").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            validate_server_url("https://todo.home.arpa:8443/api/v1/").unwrap(),
            "https://todo.home.arpa:8443"
        );
        assert_eq!(
            validate_server_url("https://api.example.com/subpath/api/v1").unwrap(),
            "https://api.example.com/subpath"
        );
        assert!(validate_server_url("ftp://example.com").is_err());
        assert!(validate_server_url("127.0.0.1:8080").is_err());
        assert!(validate_server_url("http://127.0.0.1:8080?x=1").is_err());
        assert!(validate_server_url("   ").is_err());
    }

    #[test]
    fn clamps_out_of_range_values_and_ignores_unknown_fields() {
        let raw = r#"
            server_url = "https://todo.example.com:9443/api/v1/"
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
        assert_eq!(parsed.server_url, "https://todo.example.com:9443");
        assert!(!parsed.device_name.is_empty());
        assert_eq!(parsed.island.top_margin, 0);
        assert_eq!(parsed.island.collapsed_width, 360);
        assert_eq!(parsed.island.expanded_width, 320);
        assert!((parsed.island.glass_alpha - 0.32).abs() < 1e-9);
        assert!((parsed.island.glass_veil_alpha - 0.30).abs() < 1e-9);
        assert_eq!(parsed.main_window.width, 320);
        assert_eq!(parsed.main_window.height, 1100);
    }

    #[test]
    fn roundtrip_toml_serialization() {
        let mut s = LocalSettings::default();
        s.server_url = "http://127.0.0.1:3000".into();
        s.web_base_url = Some("http://127.0.0.1:5173".into());
        s.island.offset_x = 120;
        s.island.position_locked = false;
        let encoded = s.to_toml_string().unwrap();
        let decoded = LocalSettings::from_toml_str(&encoded).unwrap();
        assert_eq!(decoded, s);
        assert_eq!(decoded.effective_web_url(), Some("http://127.0.0.1:5173"));
        assert!((decoded.effective_veil_alpha(false) - 0.20).abs() < 1e-9);
        assert!((decoded.effective_veil_alpha(true) - 0.09).abs() < 1e-9);
    }
}
