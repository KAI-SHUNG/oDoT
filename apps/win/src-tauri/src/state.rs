use crate::core::api::ApiClient;
use crate::core::cache::CacheStore;
use crate::core::credential::CredentialStore;
use crate::core::error::CoreError;
use client_core::{
    ActionPlan, HistoryDirection, HistoryEntry, HistoryStepError, ItemAction, MutationOrigin,
    plan_item_action,
};
use crate::core::store::{ConnStatus, MemoryStore, StoreSnapshot};
use crate::core::sync::{SyncService, UiEventSink};
use crate::hotkeys::{HotkeyAction, HotkeyManager};
use crate::island::IslandController;
use crate::settings::{LocalSettings, save_settings_atomic, validate_server_url};
use protocol::{
    AckAction, AckRequest, ChannelId, Item, ItemId, MoveTarget, NewItem, NotificationId, PatchItem,
    SessionInfo, View,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, watch};

#[derive(Debug, Clone, Serialize)]
pub struct AuthStatus {
    pub logged_in: bool,
    pub server_url: String,
    pub web_base_url: Option<String>,
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryActionResult {
    pub applied: bool,
    pub summary: Option<String>,
    pub can_undo: bool,
    pub can_redo: bool,
}

type SettingsHook = Arc<dyn Fn(&LocalSettings) + Send + Sync>;

/// Central dependency container bridging IPC commands, tray, hotkeys, sync, and window state.
/// Depends exclusively on narrow traits (`ApiClient`, `CredentialStore`, `CacheStore`,
/// `UiEventSink`, `HotkeyRegistrar`) so every use case is directly unit-testable.
pub struct AppState {
    settings_path: PathBuf,
    settings: Mutex<LocalSettings>,
    api: Arc<dyn ApiClient>,
    creds: Arc<dyn CredentialStore>,
    cache: Arc<dyn CacheStore>,
    store: Arc<Mutex<MemoryStore>>,
    sync: Arc<SyncService>,
    events: Arc<dyn UiEventSink>,
    hotkeys: Mutex<HotkeyManager>,
    island: IslandController,
    ime_composing: AtomicBool,
    desktop_channel_id: Mutex<Option<ChannelId>>,
    sse_wake: Arc<Notify>,
    shutdown_tx: watch::Sender<bool>,
    on_settings_changed: Mutex<Option<SettingsHook>>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        settings_path: PathBuf,
        initial_settings: LocalSettings,
        api: Arc<dyn ApiClient>,
        creds: Arc<dyn CredentialStore>,
        cache: Arc<dyn CacheStore>,
        events: Arc<dyn UiEventSink>,
        hotkeys: HotkeyManager,
        sse_wake: Arc<Notify>,
        shutdown_tx: watch::Sender<bool>,
    ) -> Self {
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sync = Arc::new(SyncService::new(
            api.clone(),
            creds.clone(),
            cache.clone(),
            store.clone(),
            events.clone(),
        ));
        Self {
            settings_path,
            settings: Mutex::new(initial_settings),
            api,
            creds,
            cache,
            store,
            sync,
            events,
            hotkeys: Mutex::new(hotkeys),
            island: IslandController::new(),
            ime_composing: AtomicBool::new(false),
            desktop_channel_id: Mutex::new(None),
            sse_wake,
            shutdown_tx,
            on_settings_changed: Mutex::new(None),
        }
    }

    pub fn set_settings_hook(&self, hook: SettingsHook) {
        *self.on_settings_changed.lock().unwrap() = Some(hook);
    }

    pub fn settings(&self) -> LocalSettings {
        self.settings.lock().unwrap().clone()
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

    pub fn set_ime_composing(&self, composing: bool) {
        self.ime_composing.store(composing, Ordering::Relaxed);
    }

    pub fn is_ime_composing(&self) -> bool {
        self.ime_composing.load(Ordering::Relaxed)
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Initialize auth state from keyring and hydrate local cache on startup.
    /// Returns `true` if a token is available for the configured server URL.
    pub fn bootstrap_from_disk(&self) -> bool {
        let settings = self.settings();
        if settings.server_url.is_empty() {
            return false;
        }
        let token = self.creds.get_token(&settings.server_url).ok().flatten();
        let logged_in = token.is_some();
        self.api.configure(settings.server_url.clone(), token);
        let _ = self.sync.hydrate_from_cache(&settings.server_url);
        if logged_in {
            self.store.lock().unwrap().set_conn(ConnStatus::Syncing);
            self.sse_wake.notify_one();
        }
        logged_in
    }

    pub fn auth_status(&self) -> AuthStatus {
        let settings = self.settings();
        AuthStatus {
            logged_in: self.api.token().is_some() && !settings.server_url.is_empty(),
            server_url: settings.server_url,
            web_base_url: settings.web_base_url,
            device_name: settings.device_name,
        }
    }

    /// Login against a configurable `server_url` (including custom port), persist token in OS
    /// Credential Manager, register desktop notification channel, persist settings, and sync.
    pub async fn login(
        &self,
        server_url: String,
        password: String,
        device_name: String,
    ) -> Result<SessionInfo, CoreError> {
        let origin = validate_server_url(&server_url)?;
        if password.is_empty() {
            return Err(CoreError::Validation("密码不能为空".into()));
        }
        let dev = if device_name.trim().is_empty() {
            self.settings().device_name
        } else {
            device_name.trim().to_string()
        };

        let resp = self.api.login(&origin, &password, &dev).await?;
        self.sync.advance_session_epoch();
        self.creds.set_token(&origin, &resp.token)?;
        self.api.configure(origin.clone(), Some(resp.token));

        // Best-effort idempotent desktop channel registration.
        match self.api.register_desktop_channel(&dev).await {
            Ok(ch) => *self.desktop_channel_id.lock().unwrap() = Some(ch.id),
            Err(err) => tracing::warn!("desktop channel registration failed after login: {err}"),
        }

        // Persist updated configurable server URL & device name.
        {
            let mut next = self.settings();
            next.server_url = origin.clone();
            next.device_name = dev;
            save_settings_atomic(&self.settings_path, &next)?;
            *self.settings.lock().unwrap() = next.clone();
            self.notify_settings_changed(&next);
        }

        let _ = self.sync.hydrate_from_cache(&origin);
        let _ = self.sync.refresh_settings().await;
        let _ = self.sync.sync_once().await;
        self.sse_wake.notify_one();

        Ok(resp.session)
    }

    pub async fn logout(&self) -> Result<(), CoreError> {
        self.sync.advance_session_epoch();
        let _ = self.api.logout().await;
        let origin = self.settings().server_url;
        if !origin.is_empty() {
            let _ = self.creds.delete_token(&origin);
            let _ = self.cache.clear_origin(&origin);
        }
        self.api.configure(origin, None);
        *self.desktop_channel_id.lock().unwrap() = None;
        {
            let mut store = self.store.lock().unwrap();
            store.clear_on_logout();
        }
        self.events.emit_conn_status(ConnStatus::LoggedOut);
        self.sse_wake.notify_one();
        Ok(())
    }

    /// Ensure this session has a registered desktop notification channel ID for ack calls.
    pub async fn ensure_desktop_channel(&self) -> Option<ChannelId> {
        if let Some(id) = *self.desktop_channel_id.lock().unwrap() {
            return Some(id);
        }
        let dev = self.settings().device_name;
        match self.api.register_desktop_channel(&dev).await {
            Ok(ch) => {
                *self.desktop_channel_id.lock().unwrap() = Some(ch.id);
                Some(ch.id)
            }
            Err(err) => {
                tracing::debug!("desktop channel registration skipped: {err}");
                None
            }
        }
    }

    pub async fn ack_notification(&self, id: NotificationId, action: AckAction) {
        if let Some(channel_id) = self.ensure_desktop_channel().await {
            let req = AckRequest { channel_id, action };
            if let Err(err) = self.api.ack_notification(id, &req).await {
                tracing::debug!("ack_notification failed: {err}");
            }
        }
    }

    pub async fn snooze_notification(&self, id: NotificationId, minutes: u32) {
        if let Err(err) = self.api.snooze_notification(id, minutes).await {
            tracing::warn!("snooze_notification failed: {err}");
        }
    }

    pub fn store_snapshot(&self, view: Option<View>) -> StoreSnapshot {
        self.store.lock().unwrap().snapshot(view)
    }

    pub async fn item_get(&self, id: ItemId) -> Result<Item, CoreError> {
        if let Some(cached) = self.store.lock().unwrap().get(id).cloned() {
            return Ok(cached);
        }
        let item = self.api.get_item(id).await?;
        self.commit_item_change(item.clone(), None);
        Ok(item)
    }

    pub async fn item_create(&self, input: NewItem) -> Result<Item, CoreError> {
        let idem = uuid::Uuid::now_v7().to_string();
        let created = self.api.create_item(&input, Some(&idem)).await?;
        self.commit_item_change(created.clone(), Some(HistoryEntry::from_create(&created)));
        Ok(created)
    }

    pub async fn item_quick(&self, text: String, default_today: bool) -> Result<Item, CoreError> {
        let (today, tz) = {
            let store = self.store.lock().unwrap();
            (store.today(), store.tz().clone())
        };
        let policy = if default_today {
            quickadd::DefaultDatePolicy::Today
        } else {
            quickadd::DefaultDatePolicy::None
        };
        let new_item = quickadd::parse_quick_add_item(&text, today, &tz, policy)
            .map_err(|msg| CoreError::Validation(msg.into()))?;
        self.item_create(new_item).await
    }

    pub async fn item_update(
        &self,
        id: ItemId,
        patch: PatchItem,
        version: Option<u32>,
    ) -> Result<Item, CoreError> {
        let before = self.store.lock().unwrap().get(id).cloned();
        let effective_version = version.or_else(|| before.as_ref().map(|b| b.version));
        let updated = self.api.patch_item(id, &patch, effective_version).await?;
        let history = before
            .as_ref()
            .and_then(|b| HistoryEntry::from_edit(b, &updated));
        self.commit_item_change(updated.clone(), history);
        Ok(updated)
    }

    pub async fn set_item_completed(&self, id: ItemId, completed: bool) -> Result<Item, CoreError> {
        let current = self.store.lock().unwrap().get(id).cloned();
        let plan = plan_item_action(
            ItemAction::SetCompleted { id, completed },
            current.as_ref(),
            MutationOrigin::User,
        );
        if matches!(plan, ActionPlan::Noop)
            && let Some(item) = current
        {
            return Ok(item);
        }
        let before_done = current
            .as_ref()
            .map(|i| i.status == protocol::ItemStatus::Done)
            .unwrap_or(!completed);
        let updated = if completed {
            self.api.complete_item(id).await?
        } else {
            self.api.reopen_item(id).await?
        };
        let history =
            HistoryEntry::from_completion(id, updated.title.clone(), before_done, completed);
        self.commit_item_change(updated.clone(), history);
        Ok(updated)
    }

    pub async fn item_complete(&self, id: ItemId) -> Result<Item, CoreError> {
        self.set_item_completed(id, true).await
    }

    pub async fn item_reopen(&self, id: ItemId) -> Result<Item, CoreError> {
        self.set_item_completed(id, false).await
    }

    pub async fn item_delete(&self, id: ItemId) -> Result<Item, CoreError> {
        let cached = self.store.lock().unwrap().get(id).cloned();
        let before = match cached {
            Some(item) => item,
            None => self.api.get_item(id).await?,
        };
        let plan = plan_item_action(
            ItemAction::Delete {
                id,
                base_version: Some(before.version),
            },
            Some(&before),
            MutationOrigin::User,
        );
        if matches!(plan, ActionPlan::Noop) {
            return Ok(before);
        }
        self.api.delete_item(id, Some(before.version)).await?;
        let mut deleted = before;
        deleted.deleted_at = Some(protocol::Timestamp::now());
        self.commit_item_change(deleted.clone(), Some(HistoryEntry::from_delete(&deleted)));
        Ok(deleted)
    }

    pub async fn item_restore(&self, id: ItemId) -> Result<Item, CoreError> {
        let before = self.store.lock().unwrap().get(id).cloned();
        let plan = plan_item_action(
            ItemAction::Restore { id },
            before.as_ref(),
            MutationOrigin::User,
        );
        if matches!(plan, ActionPlan::Noop)
            && let Some(existing) = before
        {
            return Ok(existing);
        }
        let restored = self.api.restore_item(id).await?;
        self.commit_item_change(
            restored.clone(),
            Some(HistoryEntry::from_restore(&restored)),
        );
        Ok(restored)
    }

    pub async fn item_move(&self, id: ItemId, target: MoveTarget) -> Result<Item, CoreError> {
        let moved = self.api.move_item(id, &target).await?;
        self.commit_item_change(moved.clone(), None);
        Ok(moved)
    }

    /// Execute `Ctrl+Z` undo against the remote API using the shared `client-core` history stack.
    pub async fn history_undo(&self) -> Result<HistoryActionResult, CoreError> {
        self.run_history_step(HistoryDirection::Undo).await
    }

    /// Execute `Ctrl+Y` / `Ctrl+Shift+Z` redo against the remote API using `client-core`.
    pub async fn history_redo(&self) -> Result<HistoryActionResult, CoreError> {
        self.run_history_step(HistoryDirection::Redo).await
    }

    async fn run_history_step(
        &self,
        direction: HistoryDirection,
    ) -> Result<HistoryActionResult, CoreError> {
        let begin = {
            let mut store = self.store.lock().unwrap();
            match direction {
                HistoryDirection::Undo => store.begin_undo(),
                HistoryDirection::Redo => store.begin_redo(),
            }
        };
        let entry = match begin {
            Ok(Some(e)) => e,
            Ok(None) | Err(HistoryStepError::Busy) => {
                let snap = self.store_snapshot(None);
                return Ok(HistoryActionResult {
                    applied: false,
                    summary: None,
                    can_undo: snap.can_undo,
                    can_redo: snap.can_redo,
                });
            }
            Err(err) => return Err(CoreError::Validation(err.to_string())),
        };

        let current = self.store.lock().unwrap().get(entry.item_id()).cloned();
        let result = match entry.plan_action(direction, current.as_ref()) {
            Ok(action) => self.execute_history_action(action, current).await,
            Err(err) => Err(CoreError::Validation(err.to_string())),
        };

        let succeeded = result.is_ok();
        {
            let mut store = self.store.lock().unwrap();
            match direction {
                HistoryDirection::Undo => store.finish_undo(succeeded),
                HistoryDirection::Redo => store.finish_redo(succeeded),
            }
        }

        match result {
            Ok(updated) => {
                if let Some(item) = updated {
                    self.commit_item_change(item, None);
                }
                let snap = self.store_snapshot(None);
                let verb = match direction {
                    HistoryDirection::Undo => "已撤销",
                    HistoryDirection::Redo => "已重做",
                };
                Ok(HistoryActionResult {
                    applied: true,
                    summary: Some(format!("{verb}：{}", entry.summary())),
                    can_undo: snap.can_undo,
                    can_redo: snap.can_redo,
                })
            }
            Err(err) => Err(err),
        }
    }

    async fn execute_history_action(
        &self,
        action: ItemAction,
        current: Option<Item>,
    ) -> Result<Option<Item>, CoreError> {
        match action {
            ItemAction::Delete { id, base_version } => {
                self.api.delete_item(id, base_version).await?;
                Ok(current.map(|mut item| {
                    item.deleted_at = Some(protocol::Timestamp::now());
                    item
                }))
            }
            ItemAction::Restore { id } => Ok(Some(self.api.restore_item(id).await?)),
            ItemAction::SetCompleted { id, completed } => {
                if completed {
                    Ok(Some(self.api.complete_item(id).await?))
                } else {
                    Ok(Some(self.api.reopen_item(id).await?))
                }
            }
            ItemAction::Edit {
                id,
                patch,
                base_version,
            } => Ok(Some(self.api.patch_item(id, &patch, base_version).await?)),
            ItemAction::Move { id, target } => Ok(Some(self.api.move_item(id, &target).await?)),
            ItemAction::Create { input } => {
                let idem = uuid::Uuid::now_v7().to_string();
                Ok(Some(self.api.create_item(&input, Some(&idem)).await?))
            }
        }
    }

    /// Test a candidate global shortcut string for syntax, self-conflict, and OS conflict.
    pub fn hotkey_record_test(
        &self,
        accelerator: &str,
        for_action: Option<HotkeyAction>,
    ) -> Result<String, CoreError> {
        self.hotkeys
            .lock()
            .unwrap()
            .test_accelerator(accelerator, for_action)
    }

    /// Validate configurable server URL (host+port), atomically rebind global hotkeys (with
    /// rollback on conflict), persist `settings.toml`, and notify listeners / SSE if URL changed.
    pub fn update_settings(&self, mut next: LocalSettings) -> Result<LocalSettings, CoreError> {
        next.validate_and_normalize()?;
        let old = self.settings();

        if next.hotkeys != old.hotkeys {
            let applied = self.hotkeys.lock().unwrap().apply(&next.hotkeys)?;
            next.hotkeys = applied;
        }

        save_settings_atomic(&self.settings_path, &next)?;
        *self.settings.lock().unwrap() = next.clone();

        if next.server_url != old.server_url {
            self.sync.advance_session_epoch();
            let token = if next.server_url.is_empty() {
                None
            } else {
                self.creds.get_token(&next.server_url).ok().flatten()
            };
            self.api.configure(next.server_url.clone(), token.clone());
            if token.is_some() {
                let _ = self.sync.hydrate_from_cache(&next.server_url);
            } else {
                self.store.lock().unwrap().clear_on_logout();
                self.events.emit_conn_status(ConnStatus::LoggedOut);
            }
            self.sse_wake.notify_one();
        }

        self.notify_settings_changed(&next);
        Ok(next)
    }

    /// Persist resized Main window logical dimensions (clamped to valid bounds) when changed.
    pub fn save_main_window_size(&self, width: u32, height: u32) {
        let mut next = self.settings();
        next.main_window.width = width;
        next.main_window.height = height;
        next.normalize();
        let changed = {
            let mut guard = self.settings.lock().unwrap();
            if guard.main_window == next.main_window {
                false
            } else {
                guard.main_window = next.main_window.clone();
                true
            }
        };
        if changed {
            let _ = save_settings_atomic(&self.settings_path, &next);
        }
    }

    /// Initial best-effort registration of configured global hotkeys during app startup.
    pub fn register_initial_hotkeys(&self) -> Vec<CoreError> {
        let hotkeys = self.settings().hotkeys;
        self.hotkeys.lock().unwrap().apply_startup(&hotkeys)
    }

    fn commit_item_change(&self, item: Item, history: Option<HistoryEntry>) {
        let origin = self.api.server_url();
        let (delta, all_items, rev) = {
            let mut store = self.store.lock().unwrap();
            let delta = store.upsert_item(item);
            if let Some(entry) = history {
                store.push_history(entry);
            }
            (delta, store.all_items(), store.rev())
        };
        if !origin.is_empty() {
            let _ = self.cache.save_snapshot(&origin, &all_items, rev);
        }
        self.events.emit_delta(&delta);
    }

    fn notify_settings_changed(&self, settings: &LocalSettings) {
        if let Some(hook) = self.on_settings_changed.lock().unwrap().clone() {
            hook(settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cache::SqliteCacheStore;
    use crate::core::credential::MemoryCredentialStore;
    use crate::core::sync::NoopEventSink;
    use crate::hotkeys::{HotkeyRegistrar, parse_accelerator};
    use async_trait::async_trait;
    use protocol::{
        Channel, ItemKind, ItemStatus, LoginResponse, SessionInfo, SortKey, SyncResponse,
        Timestamp,
    };
    use std::collections::{HashMap, HashSet};
    use std::sync::RwLock;
    use tauri_plugin_global_shortcut::Shortcut;

    #[derive(Default)]
    struct StubRegistrar {
        occupied: Mutex<HashSet<Shortcut>>,
        registered: Mutex<HashMap<Shortcut, HotkeyAction>>,
    }

    impl HotkeyRegistrar for StubRegistrar {
        fn register(&self, sc: Shortcut, action: HotkeyAction) -> Result<(), String> {
            if self.occupied.lock().unwrap().contains(&sc) {
                return Err("occupied".into());
            }
            self.registered.lock().unwrap().insert(sc, action);
            Ok(())
        }
        fn unregister(&self, sc: Shortcut) -> Result<(), String> {
            self.registered.lock().unwrap().remove(&sc);
            Ok(())
        }
        fn probe(&self, sc: Shortcut) -> Result<(), String> {
            if self.occupied.lock().unwrap().contains(&sc)
                || self.registered.lock().unwrap().contains_key(&sc)
            {
                return Err("occupied".into());
            }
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
            Ok(protocol::Settings {
                timezone: protocol::TzName::default(),
                week_start: 1,
                all_day_reminder_time: "09:00".into(),
                default_reminders: protocol::DefaultReminders::default(),
                quiet_hours: protocol::QuietHours::default(),
                web_base_url: None,
                updated_at: Timestamp::now(),
            })
        }
        async fn register_desktop_channel(&self, _: &str) -> Result<Channel, CoreError> {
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
                .ok_or_else(|| CoreError::Api("not found".into()))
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
        async fn ack_notification(&self, _: NotificationId, _: &AckRequest) -> Result<(), CoreError> {
            Ok(())
        }
        async fn snooze_notification(&self, _: NotificationId, _: u32) -> Result<(), CoreError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn settings_validates_url_port_and_rolls_back_conflicting_hotkeys() {
        let dir = std::env::temp_dir().join(format!("odot-win-test-{}", uuid::Uuid::now_v7()));
        let settings_path = dir.join("settings.toml");
        let reg = Arc::new(StubRegistrar::default());
        let (occupied_sc, _) = parse_accelerator("Ctrl+Alt+Z").unwrap();
        reg.occupied.lock().unwrap().insert(occupied_sc);

        let api = Arc::new(StubApi::new());
        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let (shutdown_tx, _) = watch::channel(false);

        let state = AppState::new(
            settings_path.clone(),
            LocalSettings::default(),
            api.clone(),
            creds,
            cache,
            Arc::new(NoopEventSink),
            HotkeyManager::new(reg),
            Arc::new(Notify::new()),
            shutdown_tx,
        );
        assert!(state.register_initial_hotkeys().is_empty());

        // Update configurable server URL with custom port.
        let mut s = state.settings();
        s.server_url = "http://127.0.0.1:8787/api/v1/".into();
        let saved = state.update_settings(s).unwrap();
        assert_eq!(saved.server_url, "http://127.0.0.1:8787");
        assert_eq!(api.server_url(), "http://127.0.0.1:8787");

        // Reject invalid URL.
        let mut bad_url = state.settings();
        bad_url.server_url = "not-a-url".into();
        assert!(matches!(
            state.update_settings(bad_url),
            Err(CoreError::Validation(_))
        ));

        // Reject conflicting hotkey and keep previous bindings & persisted URL intact.
        let mut conflict = state.settings();
        conflict.hotkeys.island_toggle = "Ctrl+Alt+Z".into();
        assert!(matches!(
            state.update_settings(conflict),
            Err(CoreError::HotkeyConflict(_))
        ));
        assert_eq!(state.settings().hotkeys.island_toggle, "Alt+/");

        // End-to-end item quick-create + complete + Ctrl+Z undo + Ctrl+Y redo.
        let created = state.item_quick("写文档".into(), true).await.unwrap();
        assert_eq!(created.kind, ItemKind::Todo);
        assert!(created.schedule.is_some());
        state.item_complete(created.id).await.unwrap();
        assert_eq!(
            state.store_snapshot(None).items[0].status,
            ItemStatus::Done
        );

        let undone = state.history_undo().await.unwrap();
        assert!(undone.applied);
        assert!(undone.can_redo);
        assert_eq!(
            state.store_snapshot(None).items[0].status,
            ItemStatus::Open
        );

        let redone = state.history_redo().await.unwrap();
        assert!(redone.applied);
        assert_eq!(
            state.store_snapshot(None).items[0].status,
            ItemStatus::Done
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}
