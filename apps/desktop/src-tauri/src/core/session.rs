use crate::core::api::ApiClient;
use crate::core::cache::CacheStore;
use crate::core::credential::CredentialStore;
use crate::core::error::CoreError;
use crate::core::store::{ConnStatus, MemoryStore, StoreDelta, StoreSnapshot};
use client_core::{CalendarSnapshot, SyncSessionEpoch};
use protocol::{
    AckAction, AckRequest, ChannelId, CivilDate, ItemId, NotificationId, NotificationPayload,
    SessionInfo, Timestamp,
};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

pub use desktop_ipc_types::AuthStatus;

/// Grace window around SSE connect/reconnect during which at most one catch-up notification
/// is surfaced per item (30s, strictly below the 60s minimum snooze interval).
const STARTUP_BACKLOG_GRACE_MS: i64 = 30_000;

/// Narrow sink decoupling `core::session` / `core::sync` / `core::items` from Tauri
/// `AppHandle::emit`, so all orchestration is unit-testable without a Tauri runtime.
pub trait UiEventSink: Send + Sync {
    fn emit_snapshot(&self, snapshot: &StoreSnapshot);
    fn emit_delta(&self, delta: &StoreDelta);
    fn emit_conn_status(&self, status: ConnStatus);
    fn emit_calendar(&self, _calendar: &CalendarSnapshot) {}
    fn emit_auth_expired(&self);
    fn emit_notification(&self, payload: &NotificationPayload);
    fn dismiss_notification(&self, id: NotificationId);
}

#[derive(Default)]
pub struct NoopEventSink;

impl UiEventSink for NoopEventSink {
    fn emit_snapshot(&self, _snapshot: &StoreSnapshot) {}
    fn emit_delta(&self, _delta: &StoreDelta) {}
    fn emit_conn_status(&self, _status: ConnStatus) {}
    fn emit_auth_expired(&self) {}
    fn emit_notification(&self, _payload: &NotificationPayload) {}
    fn dismiss_notification(&self, _id: NotificationId) {}
}

#[derive(Default)]
struct NotificationGuardState {
    sse_connected_at: Option<Timestamp>,
    backlog_notified_items: HashSet<ItemId>,
}

/// Reason why the active session is being reset or transitioned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionResetReason {
    /// Explicit user logout: clear token & local origin cache, clear memory & broadcast empty view.
    Logout { origin: String },
    /// Server rejected credentials (`401` / `session_revoked`): delete token, clear memory,
    /// broadcast empty view + `auth://expired`.
    AuthExpired,
    /// Switching configured `server_url` from one origin to another: preserve each origin's
    /// isolated keyring/cache, drop old desktop channel & dedup state, hydrate new origin if logged in.
    ServerSwitch { new_origin: String },
}

/// Single owner of Windows session lifecycle: startup bootstrap, login, server switching,
/// explicit logout, `401`/`session_revoked` expiry, desktop notification channel identity,
/// session epoch, and notification backlog deduplication state.
pub struct SessionService {
    api: Arc<dyn ApiClient>,
    creds: Arc<dyn CredentialStore>,
    cache: Arc<dyn CacheStore>,
    store: Arc<Mutex<MemoryStore>>,
    events: Arc<dyn UiEventSink>,
    sse_wake: Arc<Notify>,
    desktop_channel_id: Mutex<Option<ChannelId>>,
    epoch: Mutex<SyncSessionEpoch>,
    notif_guard: Mutex<NotificationGuardState>,
    last_calendar_day: Mutex<Option<CivilDate>>,
}

impl SessionService {
    pub fn new(
        api: Arc<dyn ApiClient>,
        creds: Arc<dyn CredentialStore>,
        cache: Arc<dyn CacheStore>,
        store: Arc<Mutex<MemoryStore>>,
        events: Arc<dyn UiEventSink>,
        sse_wake: Arc<Notify>,
    ) -> Self {
        Self {
            api,
            creds,
            cache,
            store,
            events,
            sse_wake,
            desktop_channel_id: Mutex::new(None),
            epoch: Mutex::new(SyncSessionEpoch::default()),
            notif_guard: Mutex::new(NotificationGuardState::default()),
            last_calendar_day: Mutex::new(None),
        }
    }

    pub fn advance_session_epoch(&self) -> u64 {
        self.epoch.lock().unwrap().advance()
    }

    pub fn current_epoch(&self) -> u64 {
        self.epoch.lock().unwrap().current()
    }

    pub fn is_epoch_current(&self, captured: u64) -> bool {
        self.epoch.lock().unwrap().is_current(captured)
    }

    pub fn desktop_channel_id(&self) -> Option<ChannelId> {
        *self.desktop_channel_id.lock().unwrap()
    }

    /// Initialize auth state from keyring and hydrate local cache on startup.
    /// Returns `true` if a token is available for the configured server URL.
    pub fn bootstrap_from_disk(&self, server_url: &str) -> bool {
        if server_url.trim().is_empty() {
            return false;
        }
        let token = self.creds.get_token(server_url).ok().flatten();
        let logged_in = token.is_some();
        self.api.configure(server_url.to_string(), token);
        let _ = self.hydrate_from_cache(server_url);
        if logged_in {
            {
                let mut store = self.store.lock().unwrap();
                store.set_conn(ConnStatus::Syncing);
            }
            self.events.emit_conn_status(ConnStatus::Syncing);
            self.sse_wake.notify_one();
        }
        logged_in
    }

    /// Load cached snapshot for `server_origin` into memory and broadcast it.
    pub fn hydrate_from_cache(&self, server_origin: &str) -> Result<StoreSnapshot, CoreError> {
        let cached = self.cache.load_snapshot(server_origin)?;
        let snapshot = {
            let mut store = self.store.lock().unwrap();
            store.hydrate(cached.items, cached.rev);
            store.snapshot(None)
        };
        *self.last_calendar_day.lock().unwrap() = Some(snapshot.today);
        self.events.emit_snapshot(&snapshot);
        Ok(snapshot)
    }

    pub fn auth_status(
        &self,
        server_url: String,
        web_base_url: Option<String>,
        device_name: String,
    ) -> AuthStatus {
        AuthStatus {
            logged_in: self.api.token().is_some() && !server_url.is_empty(),
            server_url,
            web_base_url,
            device_name,
        }
    }

    /// Authenticate against `origin`, reset any prior session state (channel ID, history, dedup),
    /// persist token to OS Credential Manager, register a fresh desktop channel, and hydrate cache.
    pub async fn login(
        &self,
        origin: &str,
        password: &str,
        device_name: &str,
    ) -> Result<SessionInfo, CoreError> {
        if password.is_empty() {
            return Err(CoreError::Validation("密码不能为空".into()));
        }

        let resp = self.api.login(origin, password, device_name).await?;
        self.reset_ephemeral_runtime();
        self.creds.set_token(origin, &resp.token)?;
        self.api.configure(origin.to_string(), Some(resp.token));

        {
            let mut store = self.store.lock().unwrap();
            store.clear_on_logout();
            store.set_conn(ConnStatus::Syncing);
        }

        // Best-effort idempotent desktop channel registration for this server/session.
        match self.api.register_desktop_channel(device_name).await {
            Ok(ch) => *self.desktop_channel_id.lock().unwrap() = Some(ch.id),
            Err(err) => tracing::warn!("desktop channel registration failed after login: {err}"),
        }

        let _ = self.hydrate_from_cache(origin);
        self.events.emit_conn_status(ConnStatus::Syncing);
        self.sse_wake.notify_one();

        Ok(resp.session)
    }

    /// Explicit user logout: best-effort server revoke + unified session reset.
    pub async fn logout(&self, configured_origin: &str) -> Result<(), CoreError> {
        self.advance_session_epoch();
        let _ = self.api.logout().await;
        let origin = if configured_origin.is_empty() {
            self.api.server_url()
        } else {
            configured_origin.to_string()
        };
        self.apply_reset(SessionResetReason::Logout { origin });
        Ok(())
    }

    /// Switch configured server origin: never reuses the previous server's channel ID, items,
    /// history, or dedup state.
    pub fn switch_server(&self, new_origin: String) {
        self.apply_reset(SessionResetReason::ServerSwitch { new_origin });
    }

    /// Handle `401` / `session_revoked`: clear token, reset channel/dedup/history/items,
    /// broadcast an empty snapshot + `LoggedOut` + `auth://expired`.
    pub fn handle_auth_expired(&self) {
        self.apply_reset(SessionResetReason::AuthExpired);
    }

    /// Single unified state-reset routine parameterized by [`SessionResetReason`].
    pub fn apply_reset(&self, reason: SessionResetReason) {
        self.reset_ephemeral_runtime();

        match reason {
            SessionResetReason::Logout { origin } => {
                if !origin.is_empty() {
                    let _ = self.creds.delete_token(&origin);
                    let _ = self.cache.clear_origin(&origin);
                }
                self.api.configure(origin, None);
                let empty_snap = self.clear_store_and_snapshot();
                self.events.emit_snapshot(&empty_snap);
                self.events.emit_conn_status(ConnStatus::LoggedOut);
            }
            SessionResetReason::AuthExpired => {
                let origin = self.api.server_url();
                if !origin.is_empty() {
                    let _ = self.creds.delete_token(&origin);
                }
                self.api.configure(origin, None);
                let empty_snap = self.clear_store_and_snapshot();
                self.events.emit_snapshot(&empty_snap);
                self.events.emit_conn_status(ConnStatus::LoggedOut);
                self.events.emit_auth_expired();
            }
            SessionResetReason::ServerSwitch { new_origin } => {
                let token = if new_origin.is_empty() {
                    None
                } else {
                    self.creds.get_token(&new_origin).ok().flatten()
                };
                self.api.configure(new_origin.clone(), token.clone());
                let empty_snap = self.clear_store_and_snapshot();
                if token.is_some() {
                    {
                        let mut store = self.store.lock().unwrap();
                        store.set_conn(ConnStatus::Syncing);
                    }
                    if self.hydrate_from_cache(&new_origin).is_err() {
                        let snap = self.store.lock().unwrap().snapshot(None);
                        self.events.emit_snapshot(&snap);
                    }
                    self.events.emit_conn_status(ConnStatus::Syncing);
                } else {
                    self.events.emit_snapshot(&empty_snap);
                    self.events.emit_conn_status(ConnStatus::LoggedOut);
                }
            }
        }

        self.sse_wake.notify_one();
    }

    /// Ensure this session has a registered desktop notification channel ID for ack calls.
    pub async fn ensure_desktop_channel(&self, device_name: &str) -> Option<ChannelId> {
        if let Some(id) = *self.desktop_channel_id.lock().unwrap() {
            return Some(id);
        }
        let captured_epoch = self.current_epoch();
        match self.api.register_desktop_channel(device_name).await {
            Ok(ch) => {
                if self.is_epoch_current(captured_epoch) {
                    *self.desktop_channel_id.lock().unwrap() = Some(ch.id);
                    Some(ch.id)
                } else {
                    None
                }
            }
            Err(err) => {
                tracing::debug!("desktop channel registration skipped: {err}");
                None
            }
        }
    }

    pub async fn ack_notification(&self, id: NotificationId, action: AckAction, device_name: &str) {
        if let Some(channel_id) = self.ensure_desktop_channel(device_name).await {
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

    // ---- Runtime coordination helpers used by SyncService ----

    pub(crate) fn on_sse_hello(&self, server_time: Timestamp) {
        let mut guard = self.notif_guard.lock().unwrap();
        guard.sse_connected_at = Some(server_time);
        guard.backlog_notified_items.clear();
    }

    /// Returns `true` if this startup backlog notification should be suppressed because
    /// another catch-up notification for the same item was already surfaced in the grace window.
    pub(crate) fn should_suppress_startup_backlog(
        &self,
        item_id: ItemId,
        fire_at: Timestamp,
    ) -> bool {
        let mut guard = self.notif_guard.lock().unwrap();
        if let Some(connected_at) = guard.sse_connected_at
            && fire_at.as_millisecond() <= connected_at.as_millisecond() + STARTUP_BACKLOG_GRACE_MS
        {
            !guard.backlog_notified_items.insert(item_id)
        } else {
            false
        }
    }

    /// Records the latest observed business calendar day; returns `true` if it changed.
    pub(crate) fn record_calendar_day(&self, today: CivilDate) -> bool {
        let mut last = self.last_calendar_day.lock().unwrap();
        if *last != Some(today) {
            *last = Some(today);
            true
        } else {
            false
        }
    }

    fn reset_ephemeral_runtime(&self) {
        self.advance_session_epoch();
        *self.desktop_channel_id.lock().unwrap() = None;
        {
            let mut guard = self.notif_guard.lock().unwrap();
            guard.sse_connected_at = None;
            guard.backlog_notified_items.clear();
        }
        *self.last_calendar_day.lock().unwrap() = None;
    }

    fn clear_store_and_snapshot(&self) -> StoreSnapshot {
        let mut store = self.store.lock().unwrap();
        store.clear_on_logout();
        store.snapshot(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cache::SqliteCacheStore;
    use crate::core::credential::MemoryCredentialStore;
    use async_trait::async_trait;
    use protocol::{
        Channel, ChannelConfig, ChannelType, DesktopConfig, Item, ItemKind, ItemStatus,
        LoginResponse, MoveTarget, NewItem, PatchItem, Priority, SessionId, Settings, SortKey,
        SyncResponse,
    };
    use std::sync::RwLock;

    struct StubSessionApi {
        url: RwLock<String>,
        token: RwLock<Option<String>>,
        channel_ids: Mutex<Vec<ChannelId>>,
        acked_channels: Mutex<Vec<ChannelId>>,
    }

    impl StubSessionApi {
        fn new(channels: Vec<ChannelId>) -> Self {
            Self {
                url: RwLock::new(String::new()),
                token: RwLock::new(None),
                channel_ids: Mutex::new(channels),
                acked_channels: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl ApiClient for StubSessionApi {
        fn configure(&self, server_url: String, token: Option<String>) {
            *self.url.write().unwrap() = server_url;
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
        async fn login(
            &self,
            _server_url: &str,
            _password: &str,
            device_name: &str,
        ) -> Result<LoginResponse, CoreError> {
            let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
            Ok(LoginResponse {
                token: format!("tok-{}", self.channel_ids.lock().unwrap().len()),
                token_type: "Bearer".into(),
                session: SessionInfo {
                    id: SessionId::new(),
                    name: device_name.into(),
                    kind: protocol::SessionKind::Win,
                    created_at: now,
                    last_seen_at: now,
                    expires_at: None,
                    current: true,
                },
            })
        }
        async fn session(&self) -> Result<SessionInfo, CoreError> {
            unreachable!()
        }
        async fn logout(&self) -> Result<(), CoreError> {
            Ok(())
        }
        async fn get_settings(&self) -> Result<Settings, CoreError> {
            unreachable!()
        }
        async fn register_desktop_channel(&self, device_name: &str) -> Result<Channel, CoreError> {
            let id = self.channel_ids.lock().unwrap().remove(0);
            Ok(Channel {
                id,
                kind: ChannelType::Desktop,
                name: device_name.into(),
                enabled: true,
                config: ChannelConfig::Desktop(DesktopConfig { platform: None }),
                session_id: None,
                created_at: Timestamp::now(),
                last_delivery: None,
            })
        }
        async fn sync(&self, _: u64, _: Option<u32>) -> Result<SyncResponse, CoreError> {
            unreachable!()
        }
        async fn get_item(&self, _: ItemId) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn create_item(&self, _: &NewItem, _: Option<&str>) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn patch_item(&self, _: ItemId, _: &PatchItem, _: Option<u32>) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn complete_item(&self, _: ItemId) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn reopen_item(&self, _: ItemId) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn delete_item(&self, _: ItemId, _: Option<u32>) -> Result<(), CoreError> {
            unreachable!()
        }
        async fn restore_item(&self, _: ItemId) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn move_item(&self, _: ItemId, _: &MoveTarget) -> Result<Item, CoreError> {
            unreachable!()
        }
        async fn ack_notification(&self, _: NotificationId, req: &AckRequest) -> Result<(), CoreError> {
            self.acked_channels.lock().unwrap().push(req.channel_id);
            Ok(())
        }
        async fn snooze_notification(&self, _: NotificationId, _: u32) -> Result<(), CoreError> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct RecordingSink {
        snapshots: Mutex<Vec<StoreSnapshot>>,
        statuses: Mutex<Vec<ConnStatus>>,
        expired: Mutex<usize>,
    }

    impl UiEventSink for RecordingSink {
        fn emit_snapshot(&self, snapshot: &StoreSnapshot) {
            self.snapshots.lock().unwrap().push(snapshot.clone());
        }
        fn emit_delta(&self, _delta: &StoreDelta) {}
        fn emit_conn_status(&self, status: ConnStatus) {
            self.statuses.lock().unwrap().push(status);
        }
        fn emit_auth_expired(&self) {
            *self.expired.lock().unwrap() += 1;
        }
        fn emit_notification(&self, _payload: &NotificationPayload) {}
        fn dismiss_notification(&self, _id: NotificationId) {}
    }

    fn sample_item(title: &str) -> Item {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind: ItemKind::Todo,
            title: title.into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule: None,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        }
    }

    #[tokio::test]
    async fn server_switch_resets_channel_id_history_and_isolates_origin_cache() {
        let ch_a = ChannelId::new();
        let ch_b = ChannelId::new();
        let api = Arc::new(StubSessionApi::new(vec![ch_a, ch_b]));
        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(RecordingSink::default());
        let wake = Arc::new(Notify::new());

        let item_a = sample_item("Server A task");
        let item_b = sample_item("Server B task");
        cache
            .save_snapshot("http://a.local:8080", &[item_a.clone()], 5)
            .unwrap();
        cache
            .save_snapshot("http://b.local:8080", &[item_b.clone()], 9)
            .unwrap();
        creds.set_token("http://b.local:8080", "tok-b").unwrap();

        let session = SessionService::new(
            api.clone(),
            creds.clone(),
            cache.clone(),
            store.clone(),
            sink.clone(),
            wake,
        );

        session.login("http://a.local:8080", "secret", "PC").await.unwrap();
        assert_eq!(session.desktop_channel_id(), Some(ch_a));
        assert_eq!(store.lock().unwrap().all_items().len(), 1);
        assert_eq!(store.lock().unwrap().all_items()[0].title, "Server A task");

        // Switch from Server A to Server B: must clear ch_a and load Server B's isolated cache.
        session.switch_server("http://b.local:8080".into());
        assert_eq!(session.desktop_channel_id(), None, "old channel ID must be cleared");
        assert_eq!(store.lock().unwrap().all_items().len(), 1);
        assert_eq!(store.lock().unwrap().all_items()[0].title, "Server B task");

        // Next ack registers a fresh desktop channel for Server B, never reusing ch_a.
        session
            .ack_notification(NotificationId::new(), AckAction::Shown, "PC")
            .await;
        assert_eq!(session.desktop_channel_id(), Some(ch_b));
        assert_eq!(*api.acked_channels.lock().unwrap(), vec![ch_b]);

        // Server A's isolated cache and token remain intact after switching away.
        assert_eq!(cache.load_snapshot("http://a.local:8080").unwrap().rev, 5);
        assert!(creds.get_token("http://a.local:8080").unwrap().is_some());
    }

    #[tokio::test]
    async fn logout_and_auth_expired_both_broadcast_empty_snapshots_and_reset_channel() {
        let ch_1 = ChannelId::new();
        let ch_2 = ChannelId::new();
        let api = Arc::new(StubSessionApi::new(vec![ch_1, ch_2]));
        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(RecordingSink::default());
        let wake = Arc::new(Notify::new());

        let origin = "http://srv.local:8080";
        cache
            .save_snapshot(origin, &[sample_item("Previous session task")], 3)
            .unwrap();

        let session = SessionService::new(
            api.clone(),
            creds.clone(),
            cache.clone(),
            store.clone(),
            sink.clone(),
            wake,
        );

        session.login(origin, "pw", "PC").await.unwrap();
        assert_eq!(session.desktop_channel_id(), Some(ch_1));
        assert_eq!(store.lock().unwrap().all_items().len(), 1);

        // Explicit logout clears token, cache, channel ID, and emits empty LoggedOut snapshot.
        session.logout(origin).await.unwrap();
        assert_eq!(session.desktop_channel_id(), None);
        assert!(creds.get_token(origin).unwrap().is_none());
        assert_eq!(cache.load_snapshot(origin).unwrap().rev, 0);
        let last_snap = sink.snapshots.lock().unwrap().last().cloned().unwrap();
        assert!(last_snap.items.is_empty());
        assert_eq!(last_snap.conn, ConnStatus::LoggedOut);
        assert_eq!(*sink.expired.lock().unwrap(), 0);

        // Re-login then auth expired: clears token, channel ID, emits empty snapshot + auth_expired.
        cache
            .save_snapshot(origin, &[sample_item("Second session task")], 4)
            .unwrap();
        session.login(origin, "pw", "PC").await.unwrap();
        assert_eq!(session.desktop_channel_id(), Some(ch_2));

        session.handle_auth_expired();
        assert_eq!(session.desktop_channel_id(), None);
        assert!(creds.get_token(origin).unwrap().is_none());
        let last_snap = sink.snapshots.lock().unwrap().last().cloned().unwrap();
        assert!(last_snap.items.is_empty());
        assert_eq!(last_snap.conn, ConnStatus::LoggedOut);
        assert_eq!(*sink.expired.lock().unwrap(), 1);
    }
}
