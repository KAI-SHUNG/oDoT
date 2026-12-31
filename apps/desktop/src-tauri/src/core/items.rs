use crate::core::api::ApiClient;
use crate::core::cache::CacheStore;
use crate::core::error::CoreError;
use crate::core::local_store::LocalStore;
use crate::core::session::{SessionService, UiEventSink};
use crate::core::store::{MemoryStore, StoreSnapshot};
use client_core::{
    ActionPlan, AppMode, HistoryDirection, HistoryEntry, HistoryStepError, ItemAction,
    MutationOrigin, plan_item_action,
};
use protocol::{Item, ItemId, MoveTarget, NewItem, PatchItem, View};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

pub use desktop_ipc_types::{HistoryActionResult, ImportBackupResult};

/// Adapts item CRUD, quick-add, and shared `client-core` undo/redo history to either
/// the standalone `LocalStore` (in `AppMode::Local`) or the remote `ApiClient` + `CacheStore`
/// (in `AppMode::Remote`), maintaining `MemoryStore` and UI delta broadcasts uniformly.
pub struct ItemService {
    api: Arc<dyn ApiClient>,
    cache: Arc<dyn CacheStore>,
    local_store: Arc<dyn LocalStore>,
    session: Arc<SessionService>,
    store: Arc<Mutex<MemoryStore>>,
    events: Arc<dyn UiEventSink>,
    local_wake: Arc<Notify>,
}

impl ItemService {
    pub fn new(
        api: Arc<dyn ApiClient>,
        cache: Arc<dyn CacheStore>,
        local_store: Arc<dyn LocalStore>,
        session: Arc<SessionService>,
        store: Arc<Mutex<MemoryStore>>,
        events: Arc<dyn UiEventSink>,
        local_wake: Arc<Notify>,
    ) -> Self {
        Self {
            api,
            cache,
            local_store,
            session,
            store,
            events,
            local_wake,
        }
    }

    fn is_local(&self) -> bool {
        self.session.mode() == AppMode::Local
    }

    pub fn store_snapshot(&self, view: Option<View>) -> StoreSnapshot {
        self.store.lock().unwrap().snapshot(view)
    }

    pub async fn item_get(&self, id: ItemId) -> Result<Item, CoreError> {
        if let Some(cached) = self.store.lock().unwrap().get(id).cloned() {
            return Ok(cached);
        }
        if self.is_local() {
            let item = self.local_store.get_item(id)?.ok_or(CoreError::NotFound)?;
            self.commit_item_change(item.clone(), None)?;
            return Ok(item);
        }
        let item = self.api.get_item(id).await?;
        self.commit_item_change(item.clone(), None)?;
        Ok(item)
    }

    pub async fn item_create(&self, input: NewItem) -> Result<Item, CoreError> {
        let created = if self.is_local() {
            self.local_store.create_item(&input)?
        } else {
            let idem = uuid::Uuid::now_v7().to_string();
            self.api.create_item(&input, Some(&idem)).await?
        };
        self.commit_item_change(created.clone(), Some(HistoryEntry::from_create(&created)))?;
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
        let new_item =
            quickadd::parse_quick_add_item_at(&text, today, protocol::Timestamp::now(), &tz, policy)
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
        let updated = if self.is_local() {
            self.local_store.patch_item(id, &patch, effective_version)?
        } else {
            self.api.patch_item(id, &patch, effective_version).await?
        };
        let history = before
            .as_ref()
            .and_then(|b| HistoryEntry::from_edit(b, &updated));
        self.commit_item_change(updated.clone(), history)?;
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
        let updated = if self.is_local() {
            self.local_store.set_completed(id, completed)?
        } else if completed {
            self.api.complete_item(id).await?
        } else {
            self.api.reopen_item(id).await?
        };
        let history =
            HistoryEntry::from_completion(id, updated.title.clone(), before_done, completed);
        self.commit_item_change(updated.clone(), history)?;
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
            None if self.is_local() => self.local_store.get_item(id)?.ok_or(CoreError::NotFound)?,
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
        let deleted = if self.is_local() {
            self.local_store.delete_item(id, Some(before.version))?
        } else {
            self.api.delete_item(id, Some(before.version)).await?;
            let mut d = before;
            d.deleted_at = Some(protocol::Timestamp::now());
            d
        };
        self.commit_item_change(deleted.clone(), Some(HistoryEntry::from_delete(&deleted)))?;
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
        let restored = if self.is_local() {
            self.local_store.restore_item(id)?
        } else {
            self.api.restore_item(id).await?
        };
        self.commit_item_change(
            restored.clone(),
            Some(HistoryEntry::from_restore(&restored)),
        )?;
        Ok(restored)
    }

    pub async fn item_move(&self, id: ItemId, target: MoveTarget) -> Result<Item, CoreError> {
        let ordered_before: Vec<ItemId> = {
            let store = self.store.lock().unwrap();
            let all = store.all_items();
            protocol::untimed_open_items(&all)
                .into_iter()
                .map(|i| i.id)
                .collect()
        };
        let moved = if self.is_local() {
            self.local_store.move_item(id, &target)?
        } else {
            self.api.move_item(id, &target).await?
        };
        let history = HistoryEntry::from_move(id, moved.title.clone(), &ordered_before, target);
        self.commit_item_change(moved.clone(), Some(history))?;
        Ok(moved)
    }

    pub fn export_local_backup(&self) -> Result<String, CoreError> {
        self.local_store.export_backup_json()
    }

    pub fn import_local_backup(&self, json: &str) -> Result<ImportBackupResult, CoreError> {
        let imported_count = self.local_store.import_backup_json(json)?;
        if self.is_local() {
            let _ = self.session.hydrate_from_local();
            self.local_wake.notify_one();
        }
        Ok(ImportBackupResult { imported_count })
    }

    pub async fn history_undo(&self) -> Result<HistoryActionResult, CoreError> {
        self.run_history_step(HistoryDirection::Undo).await
    }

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
                let (can_undo, can_redo) = self.store.lock().unwrap().history_flags();
                return Ok(HistoryActionResult {
                    applied: false,
                    summary: None,
                    can_undo,
                    can_redo,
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
                    self.commit_item_change(item, None)?;
                }
                let (can_undo, can_redo) = self.store.lock().unwrap().history_flags();
                let verb = match direction {
                    HistoryDirection::Undo => "已撤销",
                    HistoryDirection::Redo => "已重做",
                };
                Ok(HistoryActionResult {
                    applied: true,
                    summary: Some(format!("{verb}：{}", entry.summary())),
                    can_undo,
                    can_redo,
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
        if self.is_local() {
            return match action {
                ItemAction::Delete { id, base_version } => {
                    Ok(Some(self.local_store.delete_item(id, base_version)?))
                }
                ItemAction::Restore { id } => Ok(Some(self.local_store.restore_item(id)?)),
                ItemAction::SetCompleted { id, completed } => {
                    Ok(Some(self.local_store.set_completed(id, completed)?))
                }
                ItemAction::Edit {
                    id,
                    patch,
                    base_version,
                } => Ok(Some(self.local_store.patch_item(id, &patch, base_version)?)),
                ItemAction::Move { id, target } => Ok(Some(self.local_store.move_item(id, &target)?)),
                ItemAction::Create { input } => Ok(Some(self.local_store.create_item(&input)?)),
            };
        }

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

    /// Commit a confirmed single-item mutation into memory, persist to the active store
    /// (`local.db` already committed in Local mode; per-row `cache.db` in Remote mode),
    /// emit delta with updated history flags, and wake local scheduler if in Local mode.
    fn commit_item_change(
        &self,
        item: Item,
        history: Option<HistoryEntry>,
    ) -> Result<(), CoreError> {
        let delta = {
            let mut store = self.store.lock().unwrap();
            store.upsert_item_with_history(item.clone(), history)
        };
        self.events.emit_delta(&delta);
        if self.is_local() {
            self.local_wake.notify_one();
        } else {
            let origin = self.api.server_url();
            if !origin.is_empty() {
                self.cache
                    .upsert_items(&origin, std::slice::from_ref(&item), None)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cache::{CachedSnapshot, SqliteCacheStore};
    use crate::core::credential::MemoryCredentialStore;
    use crate::core::local_store::SqliteLocalStore;
    use crate::core::store::StoreDelta;
    use async_trait::async_trait;
    use protocol::{
        AckRequest, Channel, ItemKind, ItemStatus, LoginResponse, NotificationId,
        NotificationPayload, Priority, SessionInfo, Settings, SortKey, SyncResponse, Timestamp,
    };
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct MockItemsApi {
        origin: String,
        items: Mutex<HashMap<ItemId, Item>>,
        fail_next_reopen: AtomicBool,
        network_calls: AtomicUsize,
    }

    impl MockItemsApi {
        fn new(origin: &str) -> Self {
            Self {
                origin: origin.into(),
                items: Mutex::new(HashMap::new()),
                fail_next_reopen: AtomicBool::new(false),
                network_calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl ApiClient for MockItemsApi {
        fn configure(&self, _: String, _: Option<String>) {}
        fn server_url(&self) -> String {
            self.origin.clone()
        }
        fn token(&self) -> Option<String> {
            Some("tok".into())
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
        async fn get_settings(&self) -> Result<Settings, CoreError> {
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
            self.network_calls.fetch_add(1, Ordering::SeqCst);
            self.items
                .lock()
                .unwrap()
                .get(&id)
                .cloned()
                .ok_or(CoreError::NotFound)
        }
        async fn create_item(&self, input: &NewItem, _: Option<&str>) -> Result<Item, CoreError> {
            self.network_calls.fetch_add(1, Ordering::SeqCst);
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
            self.network_calls.fetch_add(1, Ordering::SeqCst);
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
            self.network_calls.fetch_add(1, Ordering::SeqCst);
            let mut map = self.items.lock().unwrap();
            let item = map.get_mut(&id).unwrap();
            item.status = ItemStatus::Done;
            item.rev += 1;
            Ok(item.clone())
        }
        async fn reopen_item(&self, id: ItemId) -> Result<Item, CoreError> {
            self.network_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_next_reopen.swap(false, Ordering::SeqCst) {
                return Err(CoreError::Network("temporary failure".into()));
            }
            let mut map = self.items.lock().unwrap();
            let item = map.get_mut(&id).unwrap();
            item.status = ItemStatus::Open;
            item.rev += 1;
            Ok(item.clone())
        }
        async fn delete_item(&self, id: ItemId, _: Option<u32>) -> Result<(), CoreError> {
            self.network_calls.fetch_add(1, Ordering::SeqCst);
            let mut map = self.items.lock().unwrap();
            if let Some(item) = map.get_mut(&id) {
                item.deleted_at = Some("2026-12-20T11:31:00+08:00".parse().unwrap());
            }
            Ok(())
        }
        async fn restore_item(&self, id: ItemId) -> Result<Item, CoreError> {
            self.network_calls.fetch_add(1, Ordering::SeqCst);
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

    struct SpyCache {
        inner: SqliteCacheStore,
        save_snapshot_calls: AtomicUsize,
        upsert_items_calls: AtomicUsize,
        fail_writes: AtomicBool,
    }

    impl SpyCache {
        fn new() -> Self {
            Self {
                inner: SqliteCacheStore::open_in_memory().unwrap(),
                save_snapshot_calls: AtomicUsize::new(0),
                upsert_items_calls: AtomicUsize::new(0),
                fail_writes: AtomicBool::new(false),
            }
        }
    }

    impl CacheStore for SpyCache {
        fn load_snapshot(&self, server_origin: &str) -> Result<CachedSnapshot, CoreError> {
            self.inner.load_snapshot(server_origin)
        }
        fn save_snapshot(&self, origin: &str, items: &[Item], rev: u64) -> Result<(), CoreError> {
            self.save_snapshot_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_writes.load(Ordering::SeqCst) {
                return Err(CoreError::Storage("disk full".into()));
            }
            self.inner.save_snapshot(origin, items, rev)
        }
        fn upsert_items(
            &self,
            origin: &str,
            items: &[Item],
            rev: Option<u64>,
        ) -> Result<(), CoreError> {
            self.upsert_items_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_writes.load(Ordering::SeqCst) {
                return Err(CoreError::Storage("disk full".into()));
            }
            self.inner.upsert_items(origin, items, rev)
        }
        fn clear_origin(&self, origin: &str) -> Result<(), CoreError> {
            self.inner.clear_origin(origin)
        }
        fn has_seen_notification(&self, origin: &str, id: NotificationId) -> Result<bool, CoreError> {
            self.inner.has_seen_notification(origin, id)
        }
        fn record_seen_notification(&self, origin: &str, id: NotificationId) -> Result<(), CoreError> {
            self.inner.record_seen_notification(origin, id)
        }
    }

    #[derive(Default)]
    struct DeltaRecorder {
        deltas: Mutex<Vec<StoreDelta>>,
    }

    impl UiEventSink for DeltaRecorder {
        fn emit_snapshot(&self, _: &StoreSnapshot) {}
        fn emit_delta(&self, delta: &StoreDelta) {
            self.deltas.lock().unwrap().push(delta.clone());
        }
        fn emit_conn_status(&self, _: crate::core::store::ConnStatus) {}
        fn emit_auth_expired(&self) {}
        fn emit_notification(&self, _: &NotificationPayload) {}
        fn dismiss_notification(&self, _: NotificationId) {}
    }

    #[tokio::test]
    async fn single_item_mutations_persist_per_row_and_emit_history_flags_in_delta() {
        let origin = "http://127.0.0.1:8080";
        let api = Arc::new(MockItemsApi::new(origin));
        let cache = Arc::new(SpyCache::new());
        let local = Arc::new(SqliteLocalStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(DeltaRecorder::default());
        let local_wake = Arc::new(Notify::new());
        let session = Arc::new(SessionService::new(
            api.clone(),
            Arc::new(MemoryCredentialStore::default()),
            cache.clone(),
            local.clone(),
            store.clone(),
            sink.clone(),
            Arc::new(Notify::new()),
            local_wake.clone(),
        ));
        let svc = ItemService::new(
            api.clone(),
            cache.clone(),
            local,
            session,
            store.clone(),
            sink.clone(),
            local_wake,
        );

        let created = svc.item_quick("写文档".into(), true).await.unwrap();
        assert_eq!(created.kind, ItemKind::Todo);
        assert!(created.schedule.is_some());
        assert_eq!(cache.save_snapshot_calls.load(Ordering::SeqCst), 0);
        assert_eq!(cache.upsert_items_calls.load(Ordering::SeqCst), 1);

        let last_delta = sink.deltas.lock().unwrap().last().cloned().unwrap();
        assert!(last_delta.can_undo);
        assert!(!last_delta.can_redo);

        svc.item_complete(created.id).await.unwrap();
        assert_eq!(cache.save_snapshot_calls.load(Ordering::SeqCst), 0);
        assert_eq!(cache.upsert_items_calls.load(Ordering::SeqCst), 2);

        api.fail_next_reopen.store(true, Ordering::SeqCst);
        assert!(svc.history_undo().await.is_err());

        let undone = svc.history_undo().await.unwrap();
        assert!(undone.applied);
        assert!(undone.can_redo);
        let delta_after_undo = sink.deltas.lock().unwrap().last().cloned().unwrap();
        assert!(delta_after_undo.can_redo);

        let redone = svc.history_redo().await.unwrap();
        assert!(redone.applied);
        assert_eq!(
            store.lock().unwrap().get(created.id).unwrap().status,
            ItemStatus::Done
        );
    }

    #[tokio::test]
    async fn local_mode_executes_full_crud_and_undo_with_zero_network_calls() {
        let api = Arc::new(MockItemsApi::new(""));
        let cache = Arc::new(SpyCache::new());
        let local = Arc::new(SqliteLocalStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(DeltaRecorder::default());
        let local_wake = Arc::new(Notify::new());
        let session = Arc::new(SessionService::new(
            api.clone(),
            Arc::new(MemoryCredentialStore::default()),
            cache.clone(),
            local.clone(),
            store.clone(),
            sink.clone(),
            Arc::new(Notify::new()),
            local_wake.clone(),
        ));
        session.enter_local_mode().unwrap();

        let svc = ItemService::new(
            api.clone(),
            cache.clone(),
            local.clone(),
            session,
            store.clone(),
            sink,
            local_wake,
        );

        let created = svc.item_quick("离线本地待办".into(), true).await.unwrap();
        svc.item_complete(created.id).await.unwrap();
        let undone = svc.history_undo().await.unwrap();
        assert!(undone.applied);
        assert_eq!(
            local.get_item(created.id).unwrap().unwrap().status,
            ItemStatus::Open
        );
        svc.item_delete(created.id).await.unwrap();
        svc.item_restore(created.id).await.unwrap();

        assert_eq!(api.network_calls.load(Ordering::SeqCst), 0);
        assert_eq!(cache.upsert_items_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn cache_write_failure_surfaces_storage_error_instead_of_faking_success() {
        let origin = "http://127.0.0.1:8080";
        let api = Arc::new(MockItemsApi::new(origin));
        let cache = Arc::new(SpyCache::new());
        cache.fail_writes.store(true, Ordering::SeqCst);
        let local = Arc::new(SqliteLocalStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(DeltaRecorder::default());
        let local_wake = Arc::new(Notify::new());
        let session = Arc::new(SessionService::new(
            api.clone(),
            Arc::new(MemoryCredentialStore::default()),
            cache.clone(),
            local.clone(),
            store.clone(),
            sink.clone(),
            Arc::new(Notify::new()),
            local_wake.clone(),
        ));
        let svc = ItemService::new(api, cache, local, session, store, sink, local_wake);

        let err = svc
            .item_create(NewItem {
                title: "持久化失败测试".into(),
                priority: Priority::NONE,
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)));
    }

    #[tokio::test]
    async fn local_move_item_records_undo_and_redo_history() {
        let api = Arc::new(MockItemsApi::new(""));
        let cache = Arc::new(SpyCache::new());
        let local = Arc::new(SqliteLocalStore::open_in_memory().unwrap());
        let store = Arc::new(Mutex::new(MemoryStore::default()));
        let sink = Arc::new(DeltaRecorder::default());
        let local_wake = Arc::new(Notify::new());
        let session = Arc::new(SessionService::new(
            api.clone(),
            Arc::new(MemoryCredentialStore::default()),
            cache.clone(),
            local.clone(),
            store.clone(),
            sink.clone(),
            Arc::new(Notify::new()),
            local_wake.clone(),
        ));
        session.enter_local_mode().unwrap();

        let svc = ItemService::new(api, cache, local, session, store.clone(), sink, local_wake);
        let a = svc.item_quick("第一条".into(), false).await.unwrap();
        let b = svc.item_quick("第二条".into(), false).await.unwrap();
        let c = svc.item_quick("第三条".into(), false).await.unwrap();
        assert!(a.schedule.is_none() && b.schedule.is_none() && c.schedule.is_none());

        let order = || {
            let all = store.lock().unwrap().all_items();
            protocol::untimed_open_items(&all)
                .into_iter()
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(), vec![a.id, b.id, c.id]);

        // Move C to top (before A)
        svc.item_move(c.id, MoveTarget::BeforeId(a.id)).await.unwrap();
        assert_eq!(order(), vec![c.id, a.id, b.id]);

        // Undo restores [A, B, C]
        let undone = svc.history_undo().await.unwrap();
        assert!(undone.applied);
        assert_eq!(order(), vec![a.id, b.id, c.id]);

        // Redo re-applies [C, A, B]
        let redone = svc.history_redo().await.unwrap();
        assert!(redone.applied);
        assert_eq!(order(), vec![c.id, a.id, b.id]);
    }
}
