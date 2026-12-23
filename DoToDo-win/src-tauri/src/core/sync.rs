use crate::core::api::ApiClient;
use crate::core::cache::CacheStore;
use crate::core::credential::CredentialStore;
use crate::core::error::CoreError;
use crate::core::store::{ConnStatus, MemoryStore, StoreDelta, StoreSnapshot};
use dotodo_protocol::{ItemId, NotificationId, NotificationLevel, SseEvent, Timestamp};
use serde::Serialize;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopNotificationPayload {
    pub id: NotificationId,
    pub item_id: ItemId,
    pub title: String,
    pub body: String,
    pub fire_at: Timestamp,
    pub level: NotificationLevel,
    pub actions: Vec<String>,
}

/// Narrow sink decoupling `core::sync` from Tauri `AppHandle::emit`, so all sync / SSE / expiry
/// orchestration is unit-testable without a Tauri runtime.
pub trait UiEventSink: Send + Sync {
    fn emit_snapshot(&self, snapshot: &StoreSnapshot);
    fn emit_delta(&self, delta: &StoreDelta);
    fn emit_conn_status(&self, status: ConnStatus);
    fn emit_auth_expired(&self);
    fn emit_notification(&self, payload: &DesktopNotificationPayload);
}

#[derive(Default)]
pub struct NoopEventSink;

impl UiEventSink for NoopEventSink {
    fn emit_snapshot(&self, _snapshot: &StoreSnapshot) {}
    fn emit_delta(&self, _delta: &StoreDelta) {}
    fn emit_conn_status(&self, _status: ConnStatus) {}
    fn emit_auth_expired(&self) {}
    fn emit_notification(&self, _payload: &DesktopNotificationPayload) {}
}

/// Coordinates cache hydration, incremental `/sync?since=rev`, SSE event processing,
/// notification deduplication, and `401` / `session_revoked` cleanup.
pub struct SyncService {
    api: Arc<dyn ApiClient>,
    creds: Arc<dyn CredentialStore>,
    cache: Arc<dyn CacheStore>,
    store: Arc<Mutex<MemoryStore>>,
    events: Arc<dyn UiEventSink>,
}

impl SyncService {
    pub fn new(
        api: Arc<dyn ApiClient>,
        creds: Arc<dyn CredentialStore>,
        cache: Arc<dyn CacheStore>,
        store: Arc<Mutex<MemoryStore>>,
        events: Arc<dyn UiEventSink>,
    ) -> Self {
        Self {
            api,
            creds,
            cache,
            store,
            events,
        }
    }

    /// Load cached snapshot for `server_origin` immediately on startup before hitting network.
    pub fn hydrate_from_cache(&self, server_origin: &str) -> Result<StoreSnapshot, CoreError> {
        let cached = self.cache.load_snapshot(server_origin)?;
        let snapshot = {
            let mut store = self.store.lock().unwrap();
            store.hydrate(cached.items, cached.rev);
            store.snapshot(None)
        };
        self.events.emit_snapshot(&snapshot);
        Ok(snapshot)
    }

    /// Run paginated incremental sync (`GET /sync?since=rev`) until caught up.
    pub async fn sync_once(&self) -> Result<u64, CoreError> {
        let origin = self.api.server_url();
        if origin.trim().is_empty() || self.api.token().is_none() {
            self.set_conn(ConnStatus::LoggedOut);
            return Err(CoreError::Unauthorized);
        }

        self.set_conn(ConnStatus::Syncing);
        let mut since = self.store.lock().unwrap().rev();
        let mut any_changes = Vec::new();

        loop {
            match self.api.sync(since, Some(200)).await {
                Ok(resp) => {
                    let next_rev = resp.next_rev;
                    let has_more = resp.has_more;
                    let delta = {
                        let mut store = self.store.lock().unwrap();
                        store.apply_sync(resp.changes, next_rev)
                    };
                    if !delta.upserted.is_empty() {
                        any_changes.extend(delta.upserted.clone());
                        self.events.emit_delta(&delta);
                    }
                    since = next_rev;
                    if !has_more {
                        break;
                    }
                }
                Err(CoreError::Unauthorized) => {
                    self.handle_auth_expired();
                    return Err(CoreError::Unauthorized);
                }
                Err(err) => {
                    self.set_conn(ConnStatus::Offline);
                    return Err(err);
                }
            }
        }

        let (all_items, final_rev) = {
            let mut store = self.store.lock().unwrap();
            store.set_conn(ConnStatus::Online);
            (store.all_items(), store.rev())
        };
        if let Err(err) = self.cache.save_snapshot(&origin, &all_items, final_rev) {
            tracing::warn!("failed to persist local cache snapshot: {err}");
        }
        self.events.emit_conn_status(ConnStatus::Online);
        Ok(final_rev)
    }

    /// Process a single decoded SSE event from `core::sse`.
    pub async fn handle_sse_event(&self, event: SseEvent) {
        match event {
            SseEvent::Hello { rev, .. } => {
                self.set_conn(ConnStatus::Online);
                let local_rev = self.store.lock().unwrap().rev();
                if rev > local_rev {
                    let _ = self.sync_once().await;
                }
            }
            SseEvent::Changed { rev, .. } => {
                let local_rev = self.store.lock().unwrap().rev();
                if rev > local_rev {
                    let _ = self.sync_once().await;
                }
            }
            SseEvent::Notification {
                id,
                item_id,
                title,
                body,
                fire_at,
                level,
                actions,
            } => {
                let already_seen = self.cache.has_seen_notification(id).unwrap_or(false);
                if already_seen {
                    return;
                }
                let _ = self.cache.record_seen_notification(id);
                self.events.emit_notification(&DesktopNotificationPayload {
                    id,
                    item_id,
                    title,
                    body,
                    fire_at,
                    level,
                    actions,
                });
            }
            SseEvent::SettingsChanged { .. } => {
                let _ = self.sync_once().await;
            }
            SseEvent::SessionRevoked { .. } => {
                self.handle_auth_expired();
            }
        }
    }

    pub fn handle_disconnected(&self) {
        let is_logged_out = self.api.token().is_none();
        self.set_conn(if is_logged_out {
            ConnStatus::LoggedOut
        } else {
            ConnStatus::Offline
        });
    }

    pub fn handle_auth_expired(&self) {
        let origin = self.api.server_url();
        let _ = self.creds.delete_token(&origin);
        self.api.configure(origin, None);
        {
            let mut store = self.store.lock().unwrap();
            store.clear_on_logout();
        }
        self.events.emit_conn_status(ConnStatus::LoggedOut);
        self.events.emit_auth_expired();
    }

    fn set_conn(&self, status: ConnStatus) {
        {
            let mut store = self.store.lock().unwrap();
            store.set_conn(status);
        }
        self.events.emit_conn_status(status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cache::SqliteCacheStore;
    use crate::core::credential::MemoryCredentialStore;
    use async_trait::async_trait;
    use dotodo_protocol::{
        Channel, Item, ItemKind, ItemStatus, LoginResponse, MoveTarget, NewItem, PatchItem,
        Priority, SessionId, SessionInfo, SortKey, SyncResponse,
    };
    use std::collections::VecDeque;
    use std::sync::RwLock;

    struct MockApi {
        url: RwLock<String>,
        token: RwLock<Option<String>>,
        sync_pages: Mutex<VecDeque<Result<SyncResponse, CoreError>>>,
    }

    impl MockApi {
        fn new(url: &str, token: Option<&str>, pages: Vec<Result<SyncResponse, CoreError>>) -> Self {
            Self {
                url: RwLock::new(url.into()),
                token: RwLock::new(token.map(str::to_string)),
                sync_pages: Mutex::new(pages.into()),
            }
        }
    }

    #[async_trait]
    impl ApiClient for MockApi {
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
            Some(format!("{}/api/v1/events", self.server_url()))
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
        async fn register_desktop_channel(&self, _: &str) -> Result<Channel, CoreError> {
            unreachable!()
        }
        async fn sync(&self, _: u64, _: Option<u32>) -> Result<SyncResponse, CoreError> {
            self.sync_pages
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(CoreError::Network("no page".into())))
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
        async fn ack_notification(
            &self,
            _: NotificationId,
            _: &dotodo_protocol::AckRequest,
        ) -> Result<(), CoreError> {
            Ok(())
        }
        async fn snooze_notification(&self, _: NotificationId, _: u32) -> Result<(), CoreError> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct RecordingSink {
        deltas: Mutex<Vec<StoreDelta>>,
        statuses: Mutex<Vec<ConnStatus>>,
        expired: Mutex<usize>,
        notifications: Mutex<Vec<NotificationId>>,
    }

    impl UiEventSink for RecordingSink {
        fn emit_snapshot(&self, _: &StoreSnapshot) {}
        fn emit_delta(&self, delta: &StoreDelta) {
            self.deltas.lock().unwrap().push(delta.clone());
        }
        fn emit_conn_status(&self, status: ConnStatus) {
            self.statuses.lock().unwrap().push(status);
        }
        fn emit_auth_expired(&self) {
            *self.expired.lock().unwrap() += 1;
        }
        fn emit_notification(&self, payload: &DesktopNotificationPayload) {
            self.notifications.lock().unwrap().push(payload.id);
        }
    }

    fn make_item(title: &str, rev: u64) -> Item {
        let now: Timestamp = "2026-12-20T11:00:00+08:00".parse().unwrap();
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
            rev,
        }
    }

    #[tokio::test]
    async fn sync_paginates_persists_cache_and_deduplicates_sse_notifications() {
        let now: Timestamp = "2026-12-20T11:00:00+08:00".parse().unwrap();
        let api = Arc::new(MockApi::new(
            "http://127.0.0.1:8080",
            Some("tok"),
            vec![
                Ok(SyncResponse {
                    changes: vec![make_item("A", 1)],
                    next_rev: 1,
                    has_more: true,
                    server_time: now,
                }),
                Ok(SyncResponse {
                    changes: vec![make_item("B", 2)],
                    next_rev: 2,
                    has_more: false,
                    server_time: now,
                }),
            ],
        ));
        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(RecordingSink::default());

        let svc = SyncService::new(api, creds, cache.clone(), store.clone(), sink.clone());
        assert_eq!(svc.sync_once().await.unwrap(), 2);
        assert_eq!(store.lock().unwrap().all_items().len(), 2);
        assert_eq!(cache.load_snapshot("http://127.0.0.1:8080").unwrap().rev, 2);

        // Duplicate notification SSE must emit only once.
        let nid = NotificationId::new();
        let ev = SseEvent::Notification {
            id: nid,
            item_id: ItemId::new(),
            title: "提醒".into(),
            body: "开会".into(),
            fire_at: now,
            level: NotificationLevel::TimeSensitive,
            actions: vec!["complete".into()],
        };
        svc.handle_sse_event(ev.clone()).await;
        svc.handle_sse_event(ev).await;
        assert_eq!(sink.notifications.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn session_revoked_clears_credential_and_emits_auth_expired() {
        let api = Arc::new(MockApi::new("http://127.0.0.1:8080", Some("tok"), vec![]));
        let creds = Arc::new(MemoryCredentialStore::default());
        creds.set_token("http://127.0.0.1:8080", "tok").unwrap();
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(RecordingSink::default());

        let svc = SyncService::new(api.clone(), creds.clone(), cache, store.clone(), sink.clone());
        svc.handle_sse_event(SseEvent::SessionRevoked {
            session_id: SessionId::new(),
        })
        .await;

        assert_eq!(creds.get_token("http://127.0.0.1:8080").unwrap(), None);
        assert_eq!(api.token(), None);
        assert_eq!(store.lock().unwrap().conn(), ConnStatus::LoggedOut);
        assert_eq!(*sink.expired.lock().unwrap(), 1);
    }
}
