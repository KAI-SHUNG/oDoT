pub use client_core::{AppMode, LocalMigrationMode};
use protocol::{CivilDate, Item, ItemId, PatchItem, SessionInfo, TzName, View};
use serde::{Deserialize, Serialize};

// ---- Shared IPC event names ----

pub const EVENT_STORE_SNAPSHOT: &str = "store://snapshot";
pub const EVENT_STORE_DELTA: &str = "store://delta";
pub const EVENT_CONN_STATUS: &str = "conn://status";
pub const EVENT_CALENDAR_TICK: &str = "calendar://tick";
pub const EVENT_SETTINGS_CHANGED: &str = "settings://changed";
pub const EVENT_AUTH_EXPIRED: &str = "auth://expired";
pub const EVENT_ISLAND_EXPAND: &str = "island://expand";
pub const EVENT_ISLAND_COLLAPSE: &str = "island://collapse";
pub const EVENT_NAV_SETTINGS: &str = "nav://settings";
pub const EVENT_NAV_HOME: &str = "nav://home";
pub const EVENT_NAV_ITEM: &str = "nav://item";
pub const EVENT_NOTIFY_DESKTOP: &str = "notify://desktop";
pub const EVENT_UPDATE_AVAILABLE: &str = "update://available";

// ---- Connection, store, auth & history payloads ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnStatus {
    Online,
    Syncing,
    Offline,
    LoggedOut,
    Local,
}

fn default_week_start() -> u8 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSnapshot {
    pub items: Vec<Item>,
    pub rev: u64,
    pub today: CivilDate,
    pub tz: TzName,
    #[serde(default = "default_week_start")]
    pub week_start: u8,
    pub conn: ConnStatus,
    #[serde(default)]
    pub can_undo: bool,
    #[serde(default)]
    pub can_redo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreDelta {
    pub upserted: Vec<Item>,
    pub rev: u64,
    #[serde(default)]
    pub can_undo: bool,
    #[serde(default)]
    pub can_redo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatus {
    #[serde(default)]
    pub mode: AppMode,
    pub logged_in: bool,
    #[serde(default)]
    pub local_item_count: usize,
    pub server_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_base_url: Option<String>,
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryActionResult {
    pub applied: bool,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub can_undo: bool,
    #[serde(default)]
    pub can_redo: bool,
}

/// Structured error payload exchanged across the Tauri IPC boundary, preserving
/// conflict items (`412`) and rate-limit advice (`429`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_item: Option<Box<Item>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_secs: Option<u64>,
}

// ---- Local settings & Dynamic Island glass visual rules ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    IslandToggle,
    MainToggle,
}

impl HotkeyAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::IslandToggle => "灵动岛展开/收起",
            Self::MainToggle => "显示/隐藏主体窗口",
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

impl ThemePref {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_str_lossy(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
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
    /// Base translucent glass tint alpha (`0.32..=0.76`, default `0.64`).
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

/// Production glass opacity & veil CSS variables computed from `IslandSettings` and resolved theme.
/// Single source of truth shared between UI rendering and unit tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IslandGlassVars {
    pub pill_alpha: f64,
    pub expanded_alpha: f64,
    pub veil_pill_alpha: f64,
    pub veil_expanded_alpha: f64,
}

pub fn compute_island_glass_vars(island: &IslandSettings, dark_mode: bool) -> IslandGlassVars {
    let a = island.glass_alpha.clamp(0.32, 0.76);
    if dark_mode {
        IslandGlassVars {
            pill_alpha: (a * 0.65).clamp(0.20, 0.50),
            expanded_alpha: (a + 0.32).clamp(0.68, 0.90),
            veil_pill_alpha: (island.glass_veil_alpha * 0.50).clamp(0.04, 0.14),
            veil_expanded_alpha: (island.glass_veil_alpha * 0.65).clamp(0.06, 0.18),
        }
    } else {
        IslandGlassVars {
            pill_alpha: (a * 0.52).clamp(0.16, 0.44),
            expanded_alpha: (a + 0.28).clamp(0.64, 0.88),
            veil_pill_alpha: island.glass_veil_alpha.clamp(0.06, 0.28),
            veil_expanded_alpha: (island.glass_veil_alpha + 0.08).clamp(0.14, 0.34),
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    pub auto_check: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<i64>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check: true,
            ignored_version: None,
            last_checked_at: None,
        }
    }
}

pub fn default_device_name() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        for key in ["COMPUTERNAME", "HOSTNAME"] {
            if let Ok(name) = std::env::var(key) {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    "Desktop-PC".into()
}

/// Local non-secret settings stored at `%APPDATA%\oDoT\settings.toml` (Windows) or
/// `~/.config/oDoT/settings.toml` (Linux) and exchanged over IPC.
/// Intentionally omits `deny_unknown_fields` for forward compatibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSettings {
    /// Active runtime mode (`unconfigured` shows pre-login fork, `local` runs standalone,
    /// `remote` connects to a deployed server).
    #[serde(default)]
    pub mode: AppMode,
    /// Configurable backend origin including optional port (e.g. `https://api.todo.example.com`
    /// or `http://127.0.0.1:8080`). Empty until the user configures/logs in.
    pub server_url: String,
    /// Optional explicit web app URL (including port) for "Open Web App"; falls back to `server_url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_base_url: Option<String>,
    /// Persistent per-installation UUID so this machine cleanly rebinds its desktop channel
    /// across logouts/renames without colliding with other machines sharing a hostname.
    #[serde(default)]
    pub device_id: String,
    pub device_name: String,
    pub theme: ThemePref,
    pub island: IslandSettings,
    pub main_window: MainWindowSettings,
    pub hotkeys: HotkeySettings,
    pub notify: NotifySettings,
    pub startup: StartupSettings,
    #[serde(default)]
    pub update: UpdateSettings,
}

impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            mode: AppMode::Unconfigured,
            server_url: String::new(),
            web_base_url: None,
            device_id: String::new(),
            device_name: default_device_name(),
            theme: ThemePref::System,
            island: IslandSettings::default(),
            main_window: MainWindowSettings::default(),
            hotkeys: HotkeySettings::default(),
            notify: NotifySettings::default(),
            startup: StartupSettings::default(),
            update: UpdateSettings::default(),
        }
    }
}

impl LocalSettings {
    /// Clamp numeric fields and trim strings into valid UI/geometry ranges.
    pub fn clamp_bounds(&mut self) {
        self.device_id = self.device_id.trim().to_string();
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
}

// ---- Shared IPC command argument & response payloads ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginArgs {
    pub server_url: String,
    pub password: String,
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectServerArgs {
    pub server_url: String,
    pub password: String,
    pub device_name: String,
    pub migration: LocalMigrationMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectServerResult {
    pub session: SessionInfo,
    pub imported_count: usize,
    pub failed_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportBackupArgs {
    pub json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportBackupResult {
    pub imported_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCapabilities {
    pub os: String,
    pub display_server: String,
    pub island_supported: bool,
    pub global_hotkeys_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub island_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub install_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_hint: Option<String>,
    #[serde(default)]
    pub ignored: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoreUpdateArgs {
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenUrlArgs {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotArgs {
    pub view: Option<View>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickArgs {
    pub text: String,
    #[serde(default)]
    pub default_today: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateArgs {
    pub id: ItemId,
    pub patch: PatchItem,
    pub version: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdArgs {
    pub id: ItemId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveArgs {
    pub id: ItemId,
    pub after_id: Option<ItemId>,
    pub before_id: Option<ItemId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyTestArgs {
    pub accelerator: String,
    pub for_action: Option<HotkeyAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyTestResult {
    pub normalized: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragOffsetPayload {
    pub offset_x: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposingArgs {
    pub composing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpandedHeightArgs {
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PillWidthArgs {
    pub width: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenWebArgs {
    #[serde(default)]
    pub path: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_use_identical_native_and_ui_defaults() {
        let minimal: LocalSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(minimal.island.top_margin, 8);
        assert_eq!(minimal.island.collapsed_width, 268);
        assert_eq!(minimal.island.collapsed_height, 30);
        assert_eq!(minimal.island.expanded_width, 384);
        assert!((minimal.island.expanded_max_height_ratio - 0.65).abs() < 1e-9);
        assert!((minimal.island.glass_alpha - 0.64).abs() < 1e-9);
        assert!((minimal.island.glass_veil_alpha - 0.20).abs() < 1e-9);
        assert!(minimal.island.position_locked);
        assert!(minimal.island.hide_on_fullscreen);
        assert_eq!(minimal.island.monitor, MonitorPref::Primary);
        assert_eq!(minimal.island.backdrop, BackdropKind::None);
        assert_eq!(minimal.main_window.width, 367);
        assert_eq!(minimal.main_window.height, 607);
        assert_eq!(minimal.theme, ThemePref::System);
        assert_eq!(minimal.hotkeys.island_toggle, "Alt+/");
        assert_eq!(minimal.hotkeys.main_toggle, "Alt+Shift+/");
    }

    #[test]
    fn legacy_partial_payload_and_unknown_fields_deserialize_cleanly() {
        let legacy_json = r#"{
            "server_url": "http://127.0.0.1:8080",
            "theme": "dark",
            "future_flag": 123,
            "island": {
                "offset_x": 42,
                "position_locked": false,
                "legacy_blur_radius": 20
            }
        }"#;
        let parsed: LocalSettings = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.server_url, "http://127.0.0.1:8080");
        assert_eq!(parsed.theme, ThemePref::Dark);
        assert_eq!(parsed.island.offset_x, 42);
        assert!(!parsed.island.position_locked);
        // Unspecified fields keep unified defaults (top_margin = 8, not 4).
        assert_eq!(parsed.island.top_margin, 8);
        assert_eq!(parsed.island.collapsed_width, 268);
    }

    #[test]
    fn full_settings_and_delta_roundtrip_consistently() {
        let mut s = LocalSettings::default();
        s.server_url = "https://api.example.com:8443".into();
        s.web_base_url = Some("https://web.example.com:8443/app".into());
        s.theme = ThemePref::Light;
        s.island.monitor = MonitorPref::Named("DISPLAY2".into());
        s.island.offset_x = -80;
        let json = serde_json::to_string(&s).unwrap();
        let decoded: LocalSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, s);

        let delta = StoreDelta {
            upserted: vec![],
            rev: 12,
            can_undo: true,
            can_redo: false,
        };
        let djson = serde_json::to_string(&delta).unwrap();
        let ddec: StoreDelta = serde_json::from_str(&djson).unwrap();
        assert_eq!(ddec, delta);

        // Legacy delta without history flags still deserializes safely.
        let legacy_delta: StoreDelta =
            serde_json::from_str(r#"{"upserted":[],"rev":5}"#).unwrap();
        assert_eq!(legacy_delta.rev, 5);
        assert!(!legacy_delta.can_undo);
        assert!(!legacy_delta.can_redo);
    }

    #[test]
    fn single_production_glass_rule_covers_light_and_dark_themes() {
        let island = IslandSettings::default();
        let light = compute_island_glass_vars(&island, false);
        assert!((light.pill_alpha - (0.64 * 0.52)).abs() < 1e-9);
        assert!((light.expanded_alpha - 0.88).abs() < 1e-9);
        assert!((light.veil_pill_alpha - 0.20).abs() < 1e-9);
        assert!((light.veil_expanded_alpha - 0.28).abs() < 1e-9);

        let dark = compute_island_glass_vars(&island, true);
        assert!((dark.pill_alpha - (0.64 * 0.65)).abs() < 1e-9);
        assert!((dark.expanded_alpha - 0.90).abs() < 1e-9);
        assert!((dark.veil_pill_alpha - 0.10).abs() < 1e-9);
        assert!((dark.veil_expanded_alpha - 0.13).abs() < 1e-9);
    }
}
