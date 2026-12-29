pub mod events;
pub mod invoke;
pub mod theme;
pub mod window;

pub use events::{WindowStoreSignals, listen_event, listen_event_ready, subscribe_store_events};
pub use invoke::{
    app_cached_update, app_check_update, app_ignore_update, app_open_external_url, connect_server,
    enter_local_mode, export_local_backup, fetch_auth_status, fetch_platform_capabilities,
    fetch_settings, fetch_snapshot, fetch_snapshot_with_retry, history_redo, history_undo,
    hotkey_record_test, import_local_backup, invoke, invoke_unit, island_blur, island_collapse,
    island_collapsed, island_drag_end, island_drag_move, island_expand, island_set_composing,
    island_set_expanded_height, island_set_pill_width, item_complete, item_create, item_delete, item_get, item_move,
    item_quick, item_reopen, item_restore, item_update, login, logout, save_settings,
};
pub use theme::apply_theme_and_glass;
pub use window::{current_window_label, set_document_compact, set_page_surface};
pub use desktop_ipc_types::{
    AppMode, AuthStatus, BackdropKind, ConnStatus, ConnectServerResult, EVENT_AUTH_EXPIRED,
    EVENT_CALENDAR_TICK, EVENT_CONN_STATUS, EVENT_ISLAND_COLLAPSE, EVENT_ISLAND_EXPAND,
    EVENT_NAV_HOME, EVENT_NAV_ITEM, EVENT_NAV_SETTINGS, EVENT_SETTINGS_CHANGED, EVENT_STORE_DELTA,
    EVENT_STORE_SNAPSHOT, EVENT_UPDATE_AVAILABLE, HistoryActionResult, HotkeyAction,
    HotkeySettings, HotkeyTestResult, ImportBackupResult, IslandSettings, LocalMigrationMode,
    LocalSettings, MainWindowSettings, MonitorPref, NotifySettings, PlatformCapabilities,
    StartupSettings, StoreDelta, StoreSnapshot, ThemePref, UpdateCheckResult, UpdateSettings,
};
