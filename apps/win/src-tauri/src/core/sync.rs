use crate::core::api::ApiClient;
use crate::core::cache::CacheStore;
use crate::core::credential::CredentialStore;
use crate::core::error::CoreError;
use crate::core::store::{ConnStatus, MemoryStore, StoreDelta, StoreSnapshot};
use client_core::{
    CalendarSnapshot, SyncErrorDirective, SyncFailure, SyncFlightCoalescer, SyncLoopState,
    SyncPageConfig, SyncPageDirective, SyncSessionEpoch,
};
use protocol::{
    CivilDate, ItemId, ItemStatus, NotificationId, NotificationPayload, NotificationTarget,
    Settings, SseEvent, Timestamp,
};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Grace window around SSE connect/reconnect during which at most one catch-up notification
/// is surfaced per item (30s, strictly below the 60s minimum snooze interval).
const STARTUP_BACKLOG_GRACE_MS: i64 = 30_000;

#[derive(Default)]
struct NotificationGuardState {
    sse_connected_at: Option<Timestamp>,
    backlog_notified_items: HashSet<ItemId>,
}

/// Narrow sink decoupling `core::sync` from Tauri `AppHandle::emit`, so all sync / SSE / expiry
/// orchestration is unit-testable without a Tauri runtime.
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

fn core_err_to_sync_failure(err: &CoreError) -> SyncFailure {
    match err {
        CoreError::Unauthorized => SyncFailure::Unauthorized,
        CoreError::ResyncRequired => SyncFailure::ResyncRequired,
        CoreError::RateLimited(secs) => SyncFailure::RateLimited {
            retry_after_secs: *secs,
        },
        other => SyncFailure::Transient(other.to_string()),
    }
}

/// Coordinates cache hydration, incremental `/sync?since=rev` (via `client_core::SyncLoopState`),
/// server settings/timezone refresh, calendar rollover checks, SSE event processing, notification
/// deduplication, and `401` / `session_revoked` cleanup with session-epoch isolation.
pub struct SyncService {
    api: Arc<dyn ApiClient>,
    creds: Arc<dyn CredentialStore>,
    cache: Arc<dyn CacheStore>,
    store: Arc<Mutex<MemoryStore>>,
    events: Arc<dyn UiEventSink>,
    notif_guard: Mutex<NotificationGuardState>,
    epoch: Mutex<SyncSessionEpoch>,
    coalescer: Mutex<SyncFlightCoalescer>,
    last_calendar_day: Mutex<Option<CivilDate>>,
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
            notif_guard: Mutex::new(NotificationGuardState::default()),
            epoch: Mutex::new(SyncSessionEpoch::default()),
            coalescer: Mutex::new(SyncFlightCoalescer::default()),
            last_calendar_day: Mutex::new(None),
        }
    }

    /// Advance the session generation (called on logout, login, auth expiry, or server switch)
    /// so any in-flight sync/settings/SSE result from the previous session is discarded.
    pub fn advance_session_epoch(&self) -> u64 {
        let next = self.epoch.lock().unwrap().advance();
        self.coalescer.lock().unwrap().reset();
        next
    }

    pub fn current_epoch(&self) -> u64 {
        self.epoch.lock().unwrap().current()
    }

    fn is_epoch_current(&self, captured: u64) -> bool {
        self.epoch.lock().unwrap().is_current(captured)
    }

    /// Load cached snapshot for `server_origin` immediately on startup before hitting network.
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

    /// Fetch remote server settings (`timezone`, `week_start`) and broadcast calendar update
    /// to both Main and Dynamic Island windows.
    pub async fn refresh_settings(&self) -> Result<Settings, CoreError> {
        let captured_epoch = self.current_epoch();
        if self.api.server_url().trim().is_empty() || self.api.token().is_none() {
            return Err(CoreError::Unauthorized);
        }
        let settings = self.api.get_settings().await?;
        if !self.is_epoch_current(captured_epoch) {
            return Ok(settings);
        }
        let cal = {
            let mut store = self.store.lock().unwrap();
            store.apply_settings(&settings);
            store.calendar_snapshot(Timestamp::now())
        };
        *self.last_calendar_day.lock().unwrap() = Some(cal.today);
        self.events.emit_calendar(&cal);
        Ok(settings)
    }

    /// Evaluate current calendar boundaries (midnight rollover & timed item boundaries),
    /// emit `calendar://tick` when date changes or refresh is due, and return next delay in ms.
    pub fn check_calendar_refresh(&self) -> u64 {
        let now = Timestamp::now();
        let (cal, delay_ms) = {
            let store = self.store.lock().unwrap();
            (
                store.calendar_snapshot(now),
                store.next_refresh_delay_ms(now),
            )
        };
        let mut last = self.last_calendar_day.lock().unwrap();
        let day_changed = *last != Some(cal.today);
        if day_changed {
            *last = Some(cal.today);
        }
        drop(last);
        // Always broadcast on day change or timed boundary ticks so both windows refresh immediately.
        if day_changed {
            self.events.emit_calendar(&cal);
        }
        delay_ms
    }

    /// Run paginated incremental sync (`GET /sync?since=rev`) via shared `client_core::SyncLoopState`
    /// with single-flight coalescing, single 410 full mirror reset, and session-epoch isolation.
    pub async fn sync_once(&self) -> Result<u64, CoreError> {
        let captured_epoch = self.current_epoch();
        let origin = self.api.server_url();
        if origin.trim().is_empty() || self.api.token().is_none() {
            self.set_conn(ConnStatus::LoggedOut);
            return Err(CoreError::Unauthorized);
        }

        if !self.coalescer.lock().unwrap().try_start() {
            return Ok(self.store.lock().unwrap().rev());
        }

        loop {
            let last_res = self.run_sync_round(captured_epoch, &origin).await;
            let run_again = if self.is_epoch_current(captured_epoch) && last_res.is_ok() {
                self.coalescer.lock().unwrap().finish_round()
            } else {
                self.coalescer.lock().unwrap().reset();
                false
            };
            if !run_again {
                return last_res;
            }
        }
    }

    async fn run_sync_round(&self, captured_epoch: u64, origin: &str) -> Result<u64, CoreError> {
        if !self.is_epoch_current(captured_epoch) {
            return Ok(self.store.lock().unwrap().rev());
        }
        self.set_conn(ConnStatus::Syncing);
        let initial_since = self.store.lock().unwrap().rev();
        let mut loop_state = SyncLoopState::new(
            initial_since,
            SyncPageConfig {
                page_limit: 200,
                max_pages: 50,
            },
        );
        let mut needs_full_snapshot_emit = false;

        loop {
            let since = loop_state.next_since();
            let limit = loop_state.page_limit();
            match self.api.sync(since, Some(limit)).await {
                Ok(resp) => {
                    if !self.is_epoch_current(captured_epoch) {
                        return Ok(self.store.lock().unwrap().rev());
                    }
                    let next_rev = resp.next_rev;
                    let has_more = resp.has_more;
                    let (delta, cal) = {
                        let mut store = self.store.lock().unwrap();
                        let delta = store.apply_sync(resp.changes, next_rev);
                        let now = Timestamp::now();
                        store.calibrate_clock(resp.server_time, now);
                        (delta, store.calendar_snapshot(now))
                    };

                    if !needs_full_snapshot_emit && !delta.upserted.is_empty() {
                        self.events.emit_delta(&delta);
                    }
                    self.maybe_emit_calendar(cal);

                    match loop_state.on_page_ok(next_rev, has_more) {
                        SyncPageDirective::Continue { .. } => continue,
                        SyncPageDirective::Done => break,
                        SyncPageDirective::PausedAtPageLimit { .. } => {
                            // Explicitly remain in Syncing rather than falsely reporting full convergence.
                            let (all_items, final_rev) = {
                                let store = self.store.lock().unwrap();
                                (store.all_items(), store.rev())
                            };
                            let _ = self.cache.save_snapshot(origin, &all_items, final_rev);
                            return Ok(final_rev);
                        }
                    }
                }
                Err(err) => {
                    if !self.is_epoch_current(captured_epoch) {
                        return Ok(self.store.lock().unwrap().rev());
                    }
                    let failure = core_err_to_sync_failure(&err);
                    match loop_state.on_error(&failure) {
                        SyncErrorDirective::FullResetAndRetry => {
                            {
                                let mut store = self.store.lock().unwrap();
                                store.clear_remote_mirror();
                            }
                            let _ = self.cache.clear_origin(origin);
                            needs_full_snapshot_emit = true;
                            continue;
                        }
                        SyncErrorDirective::AuthExpired => {
                            self.handle_auth_expired();
                            return Err(CoreError::Unauthorized);
                        }
                        SyncErrorDirective::RetryAfter { secs } => {
                            self.set_conn(ConnStatus::Offline);
                            return Err(CoreError::RateLimited(secs));
                        }
                        SyncErrorDirective::AbortResyncLoop => {
                            self.set_conn(ConnStatus::Offline);
                            return Err(CoreError::ResyncRequired);
                        }
                        SyncErrorDirective::Offline(_) => {
                            self.set_conn(ConnStatus::Offline);
                            return Err(err);
                        }
                    }
                }
            }
        }

        if !self.is_epoch_current(captured_epoch) {
            return Ok(self.store.lock().unwrap().rev());
        }

        let (all_items, final_rev, snapshot_opt) = {
            let mut store = self.store.lock().unwrap();
            store.set_conn(ConnStatus::Online);
            let snap = needs_full_snapshot_emit.then(|| store.snapshot(None));
            (store.all_items(), store.rev(), snap)
        };
        if let Err(err) = self.cache.save_snapshot(origin, &all_items, final_rev) {
            tracing::warn!("failed to persist local cache snapshot: {err}");
        }
        if let Some(snap) = snapshot_opt {
            self.events.emit_snapshot(&snap);
        }
        self.events.emit_conn_status(ConnStatus::Online);
        Ok(final_rev)
    }

    /// Process a single decoded SSE event from `core::sse`.
    pub async fn handle_sse_event(&self, event: SseEvent) {
        let captured_epoch = self.current_epoch();
        match event {
            SseEvent::Hello {
                rev, server_time, ..
            } => {
                {
                    let mut guard = self.notif_guard.lock().unwrap();
                    guard.sse_connected_at = Some(server_time);
                    guard.backlog_notified_items.clear();
                }
                let cal = {
                    let mut store = self.store.lock().unwrap();
                    let now = Timestamp::now();
                    store.calibrate_clock(server_time, now);
                    store.calendar_snapshot(now)
                };
                self.maybe_emit_calendar(cal);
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
            SseEvent::Notification { .. } | SseEvent::TestNotification { .. } => {
                let Some(payload) = event.to_notification_payload() else {
                    return;
                };
                let origin = self.api.server_url();
                let id = payload.notification_id;
                let already_seen = self.cache.has_seen_notification(&origin, id).unwrap_or(false);
                if already_seen {
                    if payload.requires_ack() {
                        self.events.dismiss_notification(id);
                    }
                    return;
                }

                if let NotificationTarget::Item { item_id } = payload.target {
                    let is_inactive = self.store.lock().unwrap().get(item_id).is_some_and(|item| {
                        item.status != ItemStatus::Open || item.deleted_at.is_some()
                    });
                    if is_inactive {
                        let _ = self.cache.record_seen_notification(&origin, id);
                        if payload.requires_ack() {
                            self.events.dismiss_notification(id);
                        }
                        return;
                    }

                    let suppressed_startup_dup = {
                        let mut guard = self.notif_guard.lock().unwrap();
                        if let Some(connected_at) = guard.sse_connected_at
                            && payload.fire_at.as_millisecond()
                                <= connected_at.as_millisecond() + STARTUP_BACKLOG_GRACE_MS
                        {
                            !guard.backlog_notified_items.insert(item_id)
                        } else {
                            false
                        }
                    };
                    if suppressed_startup_dup {
                        let _ = self.cache.record_seen_notification(&origin, id);
                        if payload.requires_ack() {
                            self.events.dismiss_notification(id);
                        }
                        return;
                    }
                }

                let _ = self.cache.record_seen_notification(&origin, id);
                self.events.emit_notification(&payload);
            }
            SseEvent::SettingsChanged { .. } => {
                if self.is_epoch_current(captured_epoch) {
                    let _ = self.refresh_settings().await;
                    let _ = self.sync_once().await;
                }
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
        self.advance_session_epoch();
        let origin = self.api.server_url();
        let _ = self.creds.delete_token(&origin);
        self.api.configure(origin, None);
        {
            let mut store = self.store.lock().unwrap();
            store.clear_on_logout();
        }
        {
            let mut guard = self.notif_guard.lock().unwrap();
            guard.sse_connected_at = None;
            guard.backlog_notified_items.clear();
        }
        *self.last_calendar_day.lock().unwrap() = None;
        self.events.emit_conn_status(ConnStatus::LoggedOut);
        self.events.emit_auth_expired();
    }

    fn maybe_emit_calendar(&self, cal: CalendarSnapshot) {
        let mut last = self.last_calendar_day.lock().unwrap();
        if *last != Some(cal.today) {
            *last = Some(cal.today);
            drop(last);
            self.events.emit_calendar(&cal);
        }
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
    use protocol::{
        Channel, Item, ItemKind, ItemStatus, LoginResponse, MoveTarget, NewItem, NotificationLevel,
        PatchItem, Priority, SessionId, SessionInfo, Settings, SortKey, SyncResponse, TzName,
    };
    use std::collections::VecDeque;
    use std::sync::RwLock;

    struct MockApi {
        url: RwLock<String>,
        token: RwLock<Option<String>>,
        sync_pages: Mutex<VecDeque<Result<SyncResponse, CoreError>>>,
        settings: Mutex<Settings>,
    }

    impl MockApi {
        fn new(url: &str, token: Option<&str>, pages: Vec<Result<SyncResponse, CoreError>>) -> Self {
            Self {
                url: RwLock::new(url.into()),
                token: RwLock::new(token.map(str::to_string)),
                sync_pages: Mutex::new(pages.into()),
                settings: Mutex::new(Settings {
                    timezone: TzName::new("Asia/Shanghai").unwrap(),
                    week_start: 1,
                    all_day_reminder_time: "09:00".into(),
                    default_reminders: protocol::DefaultReminders::default(),
                    quiet_hours: protocol::QuietHours::default(),
                    web_base_url: None,
                    updated_at: Timestamp::now(),
                }),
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
        async fn get_settings(&self) -> Result<Settings, CoreError> {
            Ok(self.settings.lock().unwrap().clone())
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
            _: &protocol::AckRequest,
        ) -> Result<(), CoreError> {
            Ok(())
        }
        async fn snooze_notification(&self, _: NotificationId, _: u32) -> Result<(), CoreError> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct RecordingSink {
        snapshots: Mutex<Vec<StoreSnapshot>>,
        deltas: Mutex<Vec<StoreDelta>>,
        statuses: Mutex<Vec<ConnStatus>>,
        calendars: Mutex<Vec<CalendarSnapshot>>,
        expired: Mutex<usize>,
        notifications: Mutex<Vec<NotificationId>>,
        dismissed: Mutex<Vec<NotificationId>>,
    }

    impl UiEventSink for RecordingSink {
        fn emit_snapshot(&self, snap: &StoreSnapshot) {
            self.snapshots.lock().unwrap().push(snap.clone());
        }
        fn emit_delta(&self, delta: &StoreDelta) {
            self.deltas.lock().unwrap().push(delta.clone());
        }
        fn emit_conn_status(&self, status: ConnStatus) {
            self.statuses.lock().unwrap().push(status);
        }
        fn emit_calendar(&self, calendar: &CalendarSnapshot) {
            self.calendars.lock().unwrap().push(calendar.clone());
        }
        fn emit_auth_expired(&self) {
            *self.expired.lock().unwrap() += 1;
        }
        fn emit_notification(&self, payload: &NotificationPayload) {
            self.notifications.lock().unwrap().push(payload.notification_id);
        }
        fn dismiss_notification(&self, id: NotificationId) {
            self.dismissed.lock().unwrap().push(id);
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
        assert_eq!(*sink.dismissed.lock().unwrap(), vec![nid]);
    }

    #[tokio::test]
    async fn sync_recovers_from_410_resync_required_with_single_full_reset() {
        let now: Timestamp = "2026-12-20T11:00:00+08:00".parse().unwrap();
        let fresh = make_item("Fresh after 410", 50);
        let api = Arc::new(MockApi::new(
            "http://127.0.0.1:8080",
            Some("tok"),
            vec![
                Err(CoreError::ResyncRequired),
                Ok(SyncResponse {
                    changes: vec![fresh.clone()],
                    next_rev: 50,
                    has_more: false,
                    server_time: now,
                }),
            ],
        ));
        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        store.lock().unwrap().hydrate(vec![make_item("Stale old item", 10)], 10);
        let sink = Arc::new(RecordingSink::default());

        let svc = SyncService::new(api, creds, cache, store.clone(), sink.clone());
        assert_eq!(svc.sync_once().await.unwrap(), 50);

        let items = store.lock().unwrap().all_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, fresh.id);
        assert_eq!(sink.snapshots.lock().unwrap().len(), 1, "full reset emits fresh snapshot");
    }

    #[tokio::test]
    async fn settings_changed_sse_updates_business_timezone_and_emits_calendar() {
        let now: Timestamp = "2026-12-20T11:00:00+08:00".parse().unwrap();
        let api = Arc::new(MockApi::new(
            "http://127.0.0.1:8080",
            Some("tok"),
            vec![Ok(SyncResponse {
                changes: vec![],
                next_rev: 0,
                has_more: false,
                server_time: now,
            })],
        ));
        api.settings.lock().unwrap().timezone = TzName::new("America/Los_Angeles").unwrap();
        api.settings.lock().unwrap().week_start = 7;

        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(RecordingSink::default());
        let svc = SyncService::new(api, creds, cache, store.clone(), sink.clone());

        svc.handle_sse_event(SseEvent::SettingsChanged { updated_at: now })
            .await;

        assert_eq!(store.lock().unwrap().tz().as_str(), "America/Los_Angeles");
        assert_eq!(store.lock().unwrap().snapshot(None).week_start, 7);
        assert!(!sink.calendars.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn filters_completed_deleted_items_and_dedups_startup_backlog_per_item() {
        let now: Timestamp = "2026-12-20T14:00:00+08:00".parse().unwrap();
        let mut open_item = make_item("未完成待办", 1);
        open_item.status = ItemStatus::Open;
        let mut done_item = make_item("已完成待办", 2);
        done_item.status = ItemStatus::Done;
        let mut deleted_item = make_item("已删除待办", 3);
        deleted_item.deleted_at = Some(now);

        let api = Arc::new(MockApi::new("http://127.0.0.1:8080", Some("tok"), vec![]));
        let creds = Arc::new(MemoryCredentialStore::default());
        let cache = Arc::new(SqliteCacheStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        store.lock().unwrap().hydrate(
            vec![open_item.clone(), done_item.clone(), deleted_item.clone()],
            3,
        );
        let sink = Arc::new(RecordingSink::default());
        let svc = SyncService::new(api, creds, cache, store, sink.clone());

        svc.handle_sse_event(SseEvent::Hello {
            session_id: SessionId::new(),
            rev: 3,
            server_time: now,
        })
        .await;

        let n_done = NotificationId::new();
        let n_del = NotificationId::new();
        svc.handle_sse_event(SseEvent::Notification {
            id: n_done,
            item_id: done_item.id,
            title: done_item.title.clone(),
            body: "到期".into(),
            fire_at: "2026-12-20T12:00:00+08:00".parse().unwrap(),
            level: NotificationLevel::Active,
            actions: vec!["complete".into()],
        })
        .await;
        svc.handle_sse_event(SseEvent::Notification {
            id: n_del,
            item_id: deleted_item.id,
            title: deleted_item.title.clone(),
            body: "到期".into(),
            fire_at: "2026-12-20T12:00:00+08:00".parse().unwrap(),
            level: NotificationLevel::Active,
            actions: vec!["complete".into()],
        })
        .await;
        assert!(sink.notifications.lock().unwrap().is_empty());
        assert_eq!(*sink.dismissed.lock().unwrap(), vec![n_done, n_del]);

        let n_open_1 = NotificationId::new();
        let n_open_2 = NotificationId::new();
        let n_open_3 = NotificationId::new();
        for (nid, fire_at) in [
            (n_open_1, "2026-12-20T11:00:00+08:00"),
            (n_open_2, "2026-12-20T12:00:00+08:00"),
            (n_open_3, "2026-12-20T13:00:00+08:00"),
        ] {
            svc.handle_sse_event(SseEvent::Notification {
                id: nid,
                item_id: open_item.id,
                title: open_item.title.clone(),
                body: "稍后提醒".into(),
                fire_at: fire_at.parse().unwrap(),
                level: NotificationLevel::Active,
                actions: vec!["complete".into(), "snooze".into()],
            })
            .await;
        }
        assert_eq!(*sink.notifications.lock().unwrap(), vec![n_open_1]);
        assert_eq!(
            *sink.dismissed.lock().unwrap(),
            vec![n_done, n_del, n_open_2, n_open_3]
        );

        let n_live = NotificationId::new();
        svc.handle_sse_event(SseEvent::Notification {
            id: n_live,
            item_id: open_item.id,
            title: open_item.title.clone(),
            body: "每小时提醒".into(),
            fire_at: "2026-12-20T15:00:00+08:00".parse().unwrap(),
            level: NotificationLevel::Active,
            actions: vec!["complete".into(), "snooze".into()],
        })
        .await;
        assert_eq!(*sink.notifications.lock().unwrap(), vec![n_open_1, n_live]);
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
        let before_epoch = svc.current_epoch();
        svc.handle_sse_event(SseEvent::SessionRevoked {
            session_id: SessionId::new(),
        })
        .await;

        assert_ne!(svc.current_epoch(), before_epoch);
        assert_eq!(creds.get_token("http://127.0.0.1:8080").unwrap(), None);
        assert_eq!(api.token(), None);
        assert_eq!(store.lock().unwrap().conn(), ConnStatus::LoggedOut);
        assert_eq!(*sink.expired.lock().unwrap(), 1);
    }
}
