use client::{normalize_api_base_url, normalize_web_base_url};
use std::path::{Path, PathBuf};
use thiserror::Error;
use url::Url;

pub use desktop_ipc_types::{
    AppMode, BackdropKind, HotkeySettings, IslandSettings, LocalSettings, MainWindowSettings,
    MonitorPref, NotifySettings, StartupSettings, ThemePref,
};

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

fn validate_http_url(raw: &str) -> Result<String, SettingsError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(SettingsError::InvalidUrl("服务器地址不能为空".into()));
    }
    let parsed = Url::parse(trimmed).map_err(|e| {
        SettingsError::InvalidUrl(format!("URL 格式无效（需含 http:// 或 https://）：{e}"))
    })?;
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
        return Err(SettingsError::InvalidUrl(
            "服务器地址不能包含查询参数或锚点".into(),
        ));
    }
    Ok(parsed.as_str().to_string())
}

/// Validate and canonicalize a configurable HTTP(S) API server URL (preserving host, custom port,
/// and subpaths, stripping trailing `/api/v1` and `/`).
pub fn validate_server_url(raw: &str) -> Result<String, SettingsError> {
    let parsed = validate_http_url(raw)?;
    Ok(normalize_api_base_url(&parsed))
}

/// Validate and canonicalize an optional Web UI base URL.
/// Unlike [`validate_server_url`], never strips `/api/v1`.
pub fn validate_web_base_url(raw: &str) -> Result<String, SettingsError> {
    let parsed = validate_http_url(raw)?;
    Ok(normalize_web_base_url(&parsed))
}

/// Normalize a `LocalSettings` value in place (shared API/Web URL normalization + numeric clamps).
pub fn normalize_settings(settings: &mut LocalSettings) {
    settings.server_url = normalize_api_base_url(&settings.server_url);
    if let Some(web) = &mut settings.web_base_url {
        let normalized = normalize_web_base_url(web);
        if normalized.is_empty() {
            settings.web_base_url = None;
        } else {
            *web = normalized;
        }
    }
    settings.clamp_bounds();
}

/// Validate configurable URLs (allowing empty `server_url` when not yet configured) and clamp numbers.
pub fn validate_and_normalize_settings(settings: &mut LocalSettings) -> Result<(), SettingsError> {
    if !settings.server_url.trim().is_empty() {
        settings.server_url = validate_server_url(&settings.server_url)?;
    } else {
        settings.server_url.clear();
    }
    if let Some(web) = settings.web_base_url.as_deref() {
        if web.trim().is_empty() {
            settings.web_base_url = None;
        } else {
            settings.web_base_url = Some(validate_web_base_url(web)?);
        }
    }
    settings.clamp_bounds();
    Ok(())
}

/// Parse from TOML and clamp numeric values into safe UI/geometry ranges.
pub fn parse_settings_toml(input: &str) -> Result<LocalSettings, SettingsError> {
    let mut parsed: LocalSettings = toml::from_str(input)?;
    normalize_settings(&mut parsed);
    Ok(parsed)
}

pub fn serialize_settings_toml(settings: &LocalSettings) -> Result<String, SettingsError> {
    let mut normalized = settings.clone();
    normalize_settings(&mut normalized);
    Ok(toml::to_string_pretty(&normalized)?)
}

/// Resolve per-user config directory (`%APPDATA%\oDoT` on Windows, `$XDG_CONFIG_HOME/oDoT`
/// or `~/.config/oDoT` on Linux/Unix).
pub fn default_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA")
            && !appdata.trim().is_empty()
        {
            return PathBuf::from(appdata).join("oDoT");
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("oDoT");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home).join(".config").join("oDoT");
        }
    }
    PathBuf::from("oDoT")
}

/// Resolve per-user data directory (`%LOCALAPPDATA%\oDoT` on Windows, `$XDG_DATA_HOME/oDoT`
/// or `~/.local/share/oDoT` on Linux/Unix).
pub fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return PathBuf::from(local).join("oDoT");
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("oDoT");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home).join(".local").join("share").join("oDoT");
        }
    }
    PathBuf::from("oDoT")
}

/// Resolve `settings.toml` path.
pub fn default_settings_path() -> PathBuf {
    default_config_dir().join("settings.toml")
}

/// Resolve remote mirror cache SQLite path (`cache.db`).
pub fn default_cache_path() -> PathBuf {
    default_data_dir().join("cache.db")
}

/// Resolve standalone local database SQLite path (`local.db`), isolated from `cache.db`.
pub fn default_local_db_path() -> PathBuf {
    default_data_dir().join("local.db")
}

/// Ensure `settings.device_id` holds a persistent UUID, generating one if missing/blank.
/// Returns `true` when a new ID was assigned (caller should persist `settings.toml`).
pub fn ensure_device_id(settings: &mut LocalSettings) -> bool {
    if settings.device_id.trim().is_empty() {
        settings.device_id = uuid::Uuid::now_v7().to_string();
        true
    } else {
        settings.device_id = settings.device_id.trim().to_string();
        false
    }
}

pub fn load_settings_or_default(path: &Path) -> Result<LocalSettings, SettingsError> {
    match std::fs::read_to_string(path) {
        Ok(contents) => parse_settings_toml(&contents),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(LocalSettings::default()),
        Err(e) => Err(SettingsError::Io(e)),
    }
}

pub fn save_settings_atomic(path: &Path, settings: &LocalSettings) -> Result<(), SettingsError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serialize_settings_toml(settings)?;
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
    fn validates_server_url_and_preserves_web_base_url_paths() {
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
        // Web base URL must NOT strip `/api/v1` like API URLs do.
        assert_eq!(
            validate_web_base_url("https://todo.example.com:8443/api/v1/").unwrap(),
            "https://todo.example.com:8443/api/v1"
        );
        assert_eq!(
            validate_web_base_url("http://127.0.0.1:5173/app/").unwrap(),
            "http://127.0.0.1:5173/app"
        );

        assert!(validate_server_url("ftp://example.com").is_err());
        assert!(validate_server_url("127.0.0.1:8080").is_err());
        assert!(validate_server_url("http://127.0.0.1:8080?x=1").is_err());
        assert!(validate_server_url("   ").is_err());
        assert!(validate_web_base_url("ftp://example.com").is_err());
    }

    #[test]
    fn clamps_out_of_range_values_and_ignores_unknown_fields() {
        let raw = r#"
            server_url = "https://todo.example.com:9443/api/v1/"
            web_base_url = "https://todo.example.com:9443/app/api/v1/"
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
        let parsed = parse_settings_toml(raw).unwrap();
        assert_eq!(parsed.server_url, "https://todo.example.com:9443");
        assert_eq!(
            parsed.web_base_url.as_deref(),
            Some("https://todo.example.com:9443/app/api/v1")
        );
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
        let encoded = serialize_settings_toml(&s).unwrap();
        let decoded = parse_settings_toml(&encoded).unwrap();
        assert_eq!(decoded, s);
        assert_eq!(decoded.effective_web_url(), Some("http://127.0.0.1:5173"));

        assert!(ensure_device_id(&mut s));
        let generated = s.device_id.clone();
        assert!(!generated.is_empty());
        assert!(!ensure_device_id(&mut s), "existing device_id must stay stable");
        assert_eq!(s.device_id, generated);
        let reencoded = serialize_settings_toml(&s).unwrap();
        assert_eq!(parse_settings_toml(&reencoded).unwrap().device_id, generated);
    }
}
