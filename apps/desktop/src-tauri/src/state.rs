use crate::core::api::ApiClient;
use crate::core::cache::CacheStore;
use crate::core::credential::CredentialStore;
use crate::core::error::CoreError;
use crate::core::items::ItemService;
use crate::core::local_store::LocalStore;
use crate::core::session::{SessionService, UiEventSink};
use crate::core::store::{MemoryStore, StoreSnapshot};
use crate::core::sync::SyncService;
use crate::hotkeys::{HotkeyAction, HotkeyManager};
use crate::island::IslandController;
use crate::settings::{AppMode, LocalSettings, ensure_device_id, validate_server_url};
use crate::settings_service::{SettingsHook, SettingsService};
use client_core::LocalMigrationMode;
use protocol::{
    AckAction, ChannelId, Item, ItemId, MoveTarget, NewItem, NotificationId, PatchItem,
    SessionInfo, View,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, watch};

pub use desktop_ipc_types::{
    AuthStatus, ConnectServerArgs, ConnectServerResult, HistoryActionResult, ImportBackupResult,
    UpdateCheckResult,
};

/// Thin composition facade wiring `SettingsService`, `SessionService`, `ItemService`,
/// `SyncService`, and `IslandController` for Tauri commands, tray, hotkeys, and startup tasks.
pub struct AppState {
    settings: SettingsService,
    session: Arc<SessionService>,
    items: ItemService,
    sync: Arc<SyncService>,
    api: Arc<dyn ApiClient>,
    local_store: Arc<dyn LocalStore>,
    island: IslandController,
    ime_composing: AtomicBool,
    latest_update: Mutex<Option<UpdateCheckResult>>,
    sse_wake: Arc<Notify>,
    local_wake: Arc<Notify>,
    shutdown_tx: watch::Sender<bool>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        settings_path: PathBuf,
        initial_settings: LocalSettings,
        api: Arc<dyn ApiClient>,
        creds: Arc<dyn CredentialStore>,
        cache: Arc<dyn CacheStore>,
        local_store: Arc<dyn LocalStore>,
        events: Arc<dyn UiEventSink>,
        hotkeys: HotkeyManager,
        sse_wake: Arc<Notify>,
        local_wake: Arc<Notify>,
        shutdown_tx: watch::Sender<bool>,
    ) -> Self {
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let settings = SettingsService::new(settings_path, initial_settings, hotkeys);
        let session = Arc::new(SessionService::new(
            api.clone(),
            creds,
            cache.clone(),
            local_store.clone(),
            store.clone(),
            events.clone(),
            sse_wake.clone(),
            local_wake.clone(),
        ));
        let sync = Arc::new(SyncService::new(
            api.clone(),
            cache.clone(),
            store.clone(),
            events.clone(),
            session.clone(),
        ));
        let items = ItemService::new(
            api.clone(),
            cache,
            local_store.clone(),
            session.clone(),
            store,
            events,
            local_wake.clone(),
        );
        Self {
            settings,
            session,
            items,
            sync,
            api,
            local_store,
            island: IslandController::new(),
            ime_composing: AtomicBool::new(false),
            latest_update: Mutex::new(None),
            sse_wake,
            local_wake,
            shutdown_tx,
        }
    }

    pub fn set_settings_hook(&self, hook: SettingsHook) {
        self.settings.set_hook(hook);
    }

    pub fn settings(&self) -> LocalSettings {
        self.settings.get()
    }

    pub fn island(&self) -> &IslandController {
        &self.island
    }

    pub fn sync_service(&self) -> Arc<SyncService> {
        self.sync.clone()
    }

    pub fn api(&self) -> Arc<dyn ApiClient> {
        self.api.clone()
    }

    pub fn sse_wake(&self) -> Arc<Notify> {
        self.sse_wake.clone()
    }

    pub fn local_wake(&self) -> Arc<Notify> {
        self.local_wake.clone()
    }

    pub fn local_store(&self) -> Arc<dyn LocalStore> {
        self.local_store.clone()
    }

    pub fn mode(&self) -> AppMode {
        self.session.mode()
    }

    pub fn session_service(&self) -> Arc<SessionService> {
        self.session.clone()
    }

    pub fn set_ime_composing(&self, composing: bool) {
        self.ime_composing.store(composing, Ordering::Relaxed);
    }

    pub fn is_ime_composing(&self) -> bool {
        self.ime_composing.load(Ordering::Relaxed)
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    pub fn cached_update(&self) -> Option<UpdateCheckResult> {
        self.latest_update
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    pub fn set_cached_update(&self, update: Option<UpdateCheckResult>) {
        if let Ok(mut guard) = self.latest_update.lock() {
            *guard = update;
        }
    }

    pub fn record_update_checked(&self, now_epoch_secs: i64) {
        let _ = self.settings.update_in_place(|next| {
            next.update.last_checked_at = Some(now_epoch_secs);
        });
    }

    pub fn ignore_update_version(&self, version: &str) -> Result<LocalSettings, CoreError> {
        let normalized = client_core::normalize_version(version);
        let (saved, _) = self.settings.update_in_place(|next| {
            next.update.ignored_version = (!normalized.is_empty()).then_some(normalized);
        })?;
        self.set_cached_update(None);
        Ok(saved)
    }

    // ---- Session, Mode & Notifications ----

    pub fn bootstrap_from_disk(&self) -> bool {
        let s = self.settings();
        self.session.bootstrap_from_disk(s.mode, &s.server_url)
    }

    pub fn auth_status(&self) -> AuthStatus {
        let s = self.settings();
        self.session
            .auth_status(s.server_url, s.web_base_url, s.device_name)
    }

    /// Enter standalone Local mode from the pre-login fork screen and persist `mode = local`.
    pub fn enter_local_mode(&self) -> Result<StoreSnapshot, CoreError> {
        let snap = self.session.enter_local_mode()?;
        self.settings.update_in_place(|next| {
            next.mode = AppMode::Local;
        })?;
        Ok(snap)
    }

    fn resolved_device_id(&self) -> Option<String> {
        let existing = self.settings().device_id;
        if !existing.trim().is_empty() {
            return Some(existing);
        }
        self.settings
            .update_in_place(|next| {
                ensure_device_id(next);
            })
            .ok()
            .map(|(saved, _)| saved.device_id)
            .filter(|s| !s.is_empty())
    }

    /// Connect to a deployed remote server from Local mode, optionally importing local items,
    /// and persist `mode = remote` + `server_url` + `device_name`.
    pub async fn connect_server_from_local(
        &self,
        server_url: String,
        password: String,
        device_name: String,
        migration: LocalMigrationMode,
    ) -> Result<ConnectServerResult, CoreError> {
        let origin = validate_server_url(&server_url)?;
        let dev = if device_name.trim().is_empty() {
            self.settings().device_name
        } else {
            device_name.trim().to_string()
        };
        let device_id = self.resolved_device_id();

        let result = self
            .session
            .connect_server_from_local(&origin, &password, &dev, device_id.as_deref(), migration)
            .await?;
        let origin_saved = origin.clone();
        let dev_saved = dev.clone();
        self.settings.update_in_place(move |next| {
            next.mode = AppMode::Remote;
            next.server_url = origin_saved;
            next.device_name = dev_saved;
        })?;

        let _ = self.sync.refresh_settings().await;
        let _ = self.sync.sync_once().await;
        Ok(result)
    }

    pub fn export_local_backup(&self) -> Result<String, CoreError> {
        self.items.export_local_backup()
    }

    pub fn import_local_backup(&self, json: String) -> Result<ImportBackupResult, CoreError> {
        self.items.import_local_backup(&json)
    }

    pub async fn login(
        &self,
        server_url: String,
        password: String,
        device_name: String,
    ) -> Result<SessionInfo, CoreError> {
        let origin = validate_server_url(&server_url)?;
        let dev = if device_name.trim().is_empty() {
            self.settings().device_name
        } else {
            device_name.trim().to_string()
        };
        let device_id = self.resolved_device_id();

        let session_info = self
            .session
            .login(&origin, &password, &dev, device_id.as_deref())
            .await?;
        let origin_saved = origin.clone();
        let dev_saved = dev.clone();
        self.settings.update_in_place(move |next| {
            next.mode = AppMode::Remote;
            next.server_url = origin_saved;
            next.device_name = dev_saved;
        })?;

        let _ = self.sync.refresh_settings().await;
        let _ = self.sync.sync_once().await;
        Ok(session_info)
    }

    pub async fn logout(&self) -> Result<(), CoreError> {
        let origin = self.settings().server_url;
        self.session.logout(&origin).await?;
        let _ = self.settings.update_in_place(|next| {
            next.mode = AppMode::Unconfigured;
        });
        Ok(())
    }

    pub async fn ensure_desktop_channel(&self) -> Option<ChannelId> {
        let dev = self.settings().device_name;
        let device_id = self.resolved_device_id();
        self.session
            .ensure_desktop_channel(&dev, device_id.as_deref())
            .await
    }

    pub async fn ack_notification(&self, id: NotificationId, action: AckAction) {
        let dev = self.settings().device_name;
        let device_id = self.resolved_device_id();
        self.session
            .ack_notification(id, action, &dev, device_id.as_deref())
            .await;
    }

    pub async fn snooze_notification(&self, id: NotificationId, minutes: u32) {
        self.session.snooze_notification(id, minutes).await;
    }

    // ---- Items & History ----

    pub fn store_snapshot(&self, view: Option<View>) -> StoreSnapshot {
        self.items.store_snapshot(view)
    }

    pub async fn item_get(&self, id: ItemId) -> Result<Item, CoreError> {
        self.items.item_get(id).await
    }

    pub async fn item_create(&self, input: NewItem) -> Result<Item, CoreError> {
        self.items.item_create(input).await
    }

    pub async fn item_quick(&self, text: String, default_today: bool) -> Result<Item, CoreError> {
        self.items.item_quick(text, default_today).await
    }

    pub async fn item_update(
        &self,
        id: ItemId,
        patch: PatchItem,
        version: Option<u32>,
    ) -> Result<Item, CoreError> {
        self.items.item_update(id, patch, version).await
    }

    pub async fn set_item_completed(&self, id: ItemId, completed: bool) -> Result<Item, CoreError> {
        self.items.set_item_completed(id, completed).await
    }

    pub async fn item_complete(&self, id: ItemId) -> Result<Item, CoreError> {
        self.items.item_complete(id).await
    }

    pub async fn item_reopen(&self, id: ItemId) -> Result<Item, CoreError> {
        self.items.item_reopen(id).await
    }

    pub async fn item_delete(&self, id: ItemId) -> Result<Item, CoreError> {
        self.items.item_delete(id).await
    }

    pub async fn item_restore(&self, id: ItemId) -> Result<Item, CoreError> {
        self.items.item_restore(id).await
    }

    pub async fn item_move(&self, id: ItemId, target: MoveTarget) -> Result<Item, CoreError> {
        self.items.item_move(id, target).await
    }

    pub async fn history_undo(&self) -> Result<HistoryActionResult, CoreError> {
        self.items.history_undo().await
    }

    pub async fn history_redo(&self) -> Result<HistoryActionResult, CoreError> {
        self.items.history_redo().await
    }

    // ---- Local Settings & Hotkeys ----

    pub fn hotkey_record_test(
        &self,
        accelerator: &str,
        for_action: Option<HotkeyAction>,
    ) -> Result<String, CoreError> {
        self.settings.test_accelerator(accelerator, for_action)
    }

    pub fn update_settings(&self, next: LocalSettings) -> Result<LocalSettings, CoreError> {
        let (saved, url_changed) = self.settings.update(next)?;
        if url_changed {
            self.session.switch_server(saved.server_url.clone());
        }
        Ok(saved)
    }

    pub fn update_settings_in_place<F>(&self, mutate: F) -> Result<LocalSettings, CoreError>
    where
        F: FnOnce(&mut LocalSettings),
    {
        let (saved, url_changed) = self.settings.update_in_place(mutate)?;
        if url_changed {
            self.session.switch_server(saved.server_url.clone());
        }
        Ok(saved)
    }

    pub fn save_main_window_size(&self, width: u32, height: u32) {
        self.settings.save_main_window_size(width, height);
    }

    pub fn register_initial_hotkeys(&self) -> Vec<CoreError> {
        self.settings.register_initial_hotkeys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cache::SqliteCacheStore;
    use crate::core::credential::MemoryCredentialStore;
    use crate::core::session::NoopEventSink;
    use crate::hotkeys::HotkeyRegistrar;
    use async_trait::async_trait;
    use protocol::{
        Channel, ItemKind, ItemStatus, LoginResponse, SessionInfo, SortKey, SyncResponse,
        Timestamp,
    };
    use std::collections::HashMap;
    use std::sync::RwLock;
    use tauri_plugin_global_shortcut::Shortcut;

    #[derive(Default)]
    struct NoopRegistrar;
    impl HotkeyRegistrar for NoopRegistrar {
        fn register(&self, _: Shortcut, _: HotkeyAction) -> Result<(), String> {
            Ok(())
        }
        fn unregister(&self, _: Shortcut) -> Result<(), String> {
            Ok(())
        }
        fn probe(&self, _: Shortcut) -> Result<(), String> {
            Ok(())
        }
    }

    struct StubApi {
        url: RwLock<String>,
        token: RwLock<Option<String>>,
        items: Mutex<HashMap<ItemId, Item>>,
    }

    impl StubApi {
        fn new() -> Self {
            Self {
                url: RwLock::new(String::new()),
                token: RwLock::new(None),
                items: Mutex::new(HashMap::new()),
            }
        }
    }

    #[async_trait]
    impl ApiClient for StubApi {
        fn configure(&self, url: String, token: Option<String>) {
            *self.url.write().unwrap() = url;
            *self.token.write().unwrap() = token;
        }
        fn server_url(&self) -> String {
            self.url.read().unwrap().clone()
        }
        fn token(&self) -> Option<String> {
            self.token.read().unwrap().clone()
        }
        fn events_stream_url(&self) -> Option<String> {
            None
        }
        async fn login(&self, _: &str, _: &str, _: &str) -> Result<LoginResponse, CoreError> {
            unreachable!()
        }
        async fn session(&self) -> Result<SessionInfo, CoreError> {
            unreachable!()
        }
        async fn logout(&self) -> Result<(), CoreError> {
            Ok(())
        }
        async fn get_settings(&self) -> Result<protocol::Settings, CoreError> {
            unreachable!()
        }
        async fn register_desktop_channel(
            &self,
            _: &str,
            _: Option<&str>,
        ) -> Result<Channel, CoreError> {
            unreachable!()
        }
        async fn sync(&self, _: u64, _: Option<u32>) -> Result<SyncResponse, CoreError> {
            unreachable!()
        }
        async fn get_item(&self, id: ItemId) -> Result<Item, CoreError> {
            self.items
                .lock()
                .unwrap()
                .get(&id)
                .cloned()
                .ok_or(CoreError::NotFound)
        }
        async fn create_item(&self, input: &NewItem, _: Option<&str>) -> Result<Item, CoreError> {
            let now: Timestamp = "2026-12-20T11:30:00+08:00".parse().unwrap();
            let item = Item {
                id: ItemId::new(),
                kind: input.kind,
                title: input.title.clone(),
                notes: input.notes.clone(),
                status: ItemStatus::Open,
                schedule: input.schedule.clone(),
                reminders: vec![],
                priority: input.priority,
                tags: input.tags.clone(),
                sort_key: SortKey::default(),
                completed_at: None,
                deleted_at: None,
                created_at: now,
                updated_at: now,
                version: 1,
                rev: 1,
            };
            self.items.lock().unwrap().insert(item.id, item.clone());
            Ok(item)
        }
        async fn patch_item(&self, id: ItemId, patch: &PatchItem, _: Option<u32>) -> Result<Item, CoreError> {
            let mut map = self.items.lock().unwrap();
            let item = map.get_mut(&id).unwrap();
            if let Some(t) = &patch.title {
                item.title = t.clone();
            }
            item.version += 1;
            item.rev += 1;
            Ok(item.clone())
        }
        async fn complete_item(&self, id: ItemId) -> Result<Item, CoreError> {
            let mut map = self.items.lock().unwrap();
            let item = map.get_mut(&id).unwrap();
            item.status = ItemStatus::Done;
            item.rev += 1;
            Ok(item.clone())
        }
        async fn reopen_item(&self, id: ItemId) -> Result<Item, CoreError> {
            let mut map = self.items.lock().unwrap();
            let item = map.get_mut(&id).unwrap();
            item.status = ItemStatus::Open;
            item.rev += 1;
            Ok(item.clone())
        }
        async fn delete_item(&self, id: ItemId, _: Option<u32>) -> Result<(), CoreError> {
            let mut map = self.items.lock().unwrap();
            if let Some(item) = map.get_mut(&id) {
                item.deleted_at = Some("2026-12-20T11:31:00+08:00".parse().unwrap());
            }
            Ok(())
        }
        async fn restore_item(&self, id: ItemId) -> Result<Item, CoreError> {
            let mut map = self.items.lock().unwrap();
            let item = map.get_mut(&id).unwrap();
            item.deleted_at = None;
            item.rev += 1;
            Ok(item.clone())
        }
        async fn move_item(&self, _: ItemId, _: &MoveTarget) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn ack_notification(&self, _: NotificationId, _: &protocol::AckRequest) -> Result<(), CoreError> {
            Ok(())
        }
        async fn snooze_notification(&self, _: NotificationId, _: u32) -> Result<(), CoreError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn composition_wiring_combines_settings_items_history_and_logout() {
        let dir = std::env::temp_dir().join(format!("odot-desktop-combo-{}", uuid::Uuid::now_v7()));
        let settings_path = dir.join("settings.toml");
        let api = Arc::new(StubApi::new());
        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let local = Arc::new(crate::core::local_store::SqliteLocalStore::open_in_memory().unwrap());
        let (shutdown_tx, _) = watch::channel(false);

        let state = AppState::new(
            settings_path,
            LocalSettings::default(),
            api.clone(),
            creds,
            cache,
            local,
            Arc::new(NoopEventSink),
            HotkeyManager::new(Arc::new(NoopRegistrar)),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
            shutdown_tx,
        );

        let mut s = state.settings();
        s.server_url = "http://127.0.0.1:8787/api/v1/".into();
        let saved = state.update_settings(s).unwrap();
        assert_eq!(saved.server_url, "http://127.0.0.1:8787");
        assert_eq!(api.server_url(), "http://127.0.0.1:8787");

        let created = state.item_quick("写文档".into(), true).await.unwrap();
        assert_eq!(created.kind, ItemKind::Todo);
        state.item_complete(created.id).await.unwrap();
        let undone = state.history_undo().await.unwrap();
        assert!(undone.applied);
        assert_eq!(state.store_snapshot(None).items[0].status, ItemStatus::Open);

        state.logout().await.unwrap();
        assert!(state.store_snapshot(None).items.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }
}
