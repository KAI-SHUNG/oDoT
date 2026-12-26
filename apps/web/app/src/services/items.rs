use crate::store::AppStore;
use async_trait::async_trait;
use client_core::{
    ActionPlan, HistoryDirection, HistoryEntry, HistoryStepError, ItemAction, MutationOrigin,
    plan_item_action,
};
use leptos::prelude::{GetUntracked, Update};
use protocol::{Item, ItemId, ItemStatus, NewItem, PatchItem, Timestamp};
use std::sync::Arc;
use ui::{Backend, UiError};

#[async_trait(?Send)]
pub trait ItemBackendPort: Send + Sync {
    async fn get_item(&self, id: ItemId) -> Result<Item, UiError>;
    async fn create_item(&self, input: NewItem) -> Result<Item, UiError>;
    async fn patch_item(&self, id: ItemId, patch: PatchItem, version: u32)
        -> Result<Item, UiError>;
    async fn complete_item(&self, id: ItemId) -> Result<Item, UiError>;
    async fn reopen_item(&self, id: ItemId) -> Result<Item, UiError>;
    async fn delete_item(&self, id: ItemId) -> Result<(), UiError>;
    async fn restore_item(&self, id: ItemId) -> Result<Item, UiError>;
}

#[async_trait(?Send)]
impl<B: Backend + Send + Sync> ItemBackendPort for B {
    async fn get_item(&self, id: ItemId) -> Result<Item, UiError> {
        Backend::get_item(self, id).await
    }

    async fn create_item(&self, input: NewItem) -> Result<Item, UiError> {
        Backend::create_item(self, input).await
    }

    async fn patch_item(
        &self,
        id: ItemId,
        patch: PatchItem,
        version: u32,
    ) -> Result<Item, UiError> {
        Backend::patch_item(self, id, patch, version).await
    }

    async fn complete_item(&self, id: ItemId) -> Result<Item, UiError> {
        Backend::complete_item(self, id).await
    }

    async fn reopen_item(&self, id: ItemId) -> Result<Item, UiError> {
        Backend::reopen_item(self, id).await
    }

    async fn delete_item(&self, id: ItemId) -> Result<(), UiError> {
        Backend::delete_item(self, id).await
    }

    async fn restore_item(&self, id: ItemId) -> Result<Item, UiError> {
        Backend::restore_item(self, id).await
    }
}

/// Coordinates item mutations between `Backend`, shared `client_core::HistoryStack`, and `AppStore`.
#[derive(Clone)]
pub struct ItemService {
    backend: Arc<dyn ItemBackendPort>,
    store: AppStore,
}

impl ItemService {
    pub fn new(backend: Arc<dyn ItemBackendPort>, store: AppStore) -> Self {
        Self { backend, store }
    }

    pub async fn fetch_item(&self, id: ItemId) -> Result<Item, UiError> {
        let item = self.backend.get_item(id).await?;
        self.store.upsert_item(item.clone());
        Ok(item)
    }

    pub async fn create_item(&self, input: NewItem) -> Result<Item, UiError> {
        let created = self.backend.create_item(input).await?;
        self.store.upsert_item(created.clone());
        self.store
            .history
            .update(|h| h.record(HistoryEntry::from_create(&created)));
        Ok(created)
    }

    pub async fn patch_item(
        &self,
        id: ItemId,
        patch: PatchItem,
        version: u32,
    ) -> Result<Item, UiError> {
        let before = self.store.items.get_untracked().get(&id).cloned();
        let updated = self.backend.patch_item(id, patch, version).await?;
        self.store.upsert_item(updated.clone());
        if let Some(before) = before
            && let Some(entry) = HistoryEntry::from_edit(&before, &updated)
        {
            self.store.history.update(|h| h.record(entry));
        }
        Ok(updated)
    }

    pub async fn toggle_complete(&self, id: ItemId, done: bool) -> Result<Item, UiError> {
        let current = self.store.items.get_untracked().get(&id).cloned();
        let plan = plan_item_action(
            ItemAction::SetCompleted {
                id,
                completed: done,
            },
            current.as_ref(),
            MutationOrigin::User,
        );
        if matches!(plan, ActionPlan::Noop)
            && let Some(existing) = current
        {
            return Ok(existing);
        }
        let before_done = current
            .as_ref()
            .map(|i| i.status == ItemStatus::Done)
            .unwrap_or(!done);
        let updated = self.apply_toggle_complete(id, done).await?;
        if let Some(entry) =
            HistoryEntry::from_completion(id, updated.title.clone(), before_done, done)
        {
            self.store.history.update(|h| h.record(entry));
        }
        Ok(updated)
    }

    pub async fn delete_item(&self, id: ItemId) -> Result<(), UiError> {
        let current = self.store.items.get_untracked().get(&id).cloned();
        let plan = plan_item_action(
            ItemAction::Delete {
                id,
                base_version: None,
            },
            current.as_ref(),
            MutationOrigin::User,
        );
        if matches!(plan, ActionPlan::Noop) {
            return Ok(());
        }
        self.backend.delete_item(id).await?;
        self.store.mark_item_deleted(id, Timestamp::now());
        let entry = current
            .as_ref()
            .map(HistoryEntry::from_delete)
            .unwrap_or(HistoryEntry::Delete {
                id,
                title: String::new(),
                version: 1,
            });
        self.store.history.update(|h| h.record(entry));
        Ok(())
    }

    pub async fn restore_item(&self, id: ItemId) -> Result<Item, UiError> {
        let current = self.store.items.get_untracked().get(&id).cloned();
        let plan = plan_item_action(
            ItemAction::Restore { id },
            current.as_ref(),
            MutationOrigin::User,
        );
        if matches!(plan, ActionPlan::Noop)
            && let Some(existing) = current
        {
            return Ok(existing);
        }
        let restored = self.backend.restore_item(id).await?;
        self.store.upsert_item(restored.clone());
        self.store
            .history
            .update(|h| h.record(HistoryEntry::from_restore(&restored)));
        Ok(restored)
    }

    pub async fn undo(&self) -> Result<bool, UiError> {
        self.run_history_step(HistoryDirection::Undo).await
    }

    pub async fn redo(&self) -> Result<bool, UiError> {
        self.run_history_step(HistoryDirection::Redo).await
    }

    async fn run_history_step(&self, direction: HistoryDirection) -> Result<bool, UiError> {
        let mut begin_res = Ok(None);
        self.store.history.update(|h| {
            begin_res = match direction {
                HistoryDirection::Undo => h.begin_undo(),
                HistoryDirection::Redo => h.begin_redo(),
            };
        });
        let entry = match begin_res {
            Ok(Some(e)) => e,
            Ok(None) => return Ok(false),
            Err(HistoryStepError::Busy) => return Ok(false),
            Err(err) => return Err(UiError::Message(err.to_string())),
        };

        let current = self.store.items.get_untracked().get(&entry.item_id()).cloned();
        let res = match entry.plan_action(direction, current.as_ref()) {
            Ok(action) => self.execute_history_action(action).await,
            Err(err) => Err(UiError::Message(err.to_string())),
        };

        let succeeded = res.is_ok();
        self.store.history.update(|h| match direction {
            HistoryDirection::Undo => h.finish_undo(succeeded),
            HistoryDirection::Redo => h.finish_redo(succeeded),
        });
        res.map(|()| true)
    }

    async fn execute_history_action(&self, action: ItemAction) -> Result<(), UiError> {
        match action {
            ItemAction::Delete { id, .. } => {
                self.backend.delete_item(id).await?;
                self.store.mark_item_deleted(id, Timestamp::now());
                Ok(())
            }
            ItemAction::Restore { id } => {
                let restored = self.backend.restore_item(id).await?;
                self.store.upsert_item(restored);
                Ok(())
            }
            ItemAction::SetCompleted { id, completed } => {
                self.apply_toggle_complete(id, completed).await.map(|_| ())
            }
            ItemAction::Edit {
                id,
                patch,
                base_version,
            } => {
                let version = match base_version {
                    Some(v) => v,
                    None => self.backend.get_item(id).await?.version,
                };
                let updated = self.backend.patch_item(id, patch, version).await?;
                self.store.upsert_item(updated);
                Ok(())
            }
            ItemAction::Create { .. } | ItemAction::Move { .. } => Ok(()),
        }
    }

    async fn apply_toggle_complete(&self, id: ItemId, done: bool) -> Result<Item, UiError> {
        let previous = self.store.set_item_status_local(id, done, Timestamp::now());
        let res = if done {
            self.backend.complete_item(id).await
        } else {
            self.backend.reopen_item(id).await
        };
        match res {
            Ok(updated) => {
                self.store.upsert_item(updated.clone());
                Ok(updated)
            }
            Err(err) => {
                if let Some(prev) = previous {
                    self.store.restore_item_local(prev);
                }
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leptos::prelude::Owner;
    use protocol::{ItemKind, ItemStatus, Priority, SortKey};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll, Waker};

    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(val) => val,
            Poll::Pending => panic!("mock future should resolve immediately"),
        }
    }

    fn sample_item(id: ItemId) -> Item {
        let now: Timestamp = "2026-12-12T10:00:00+08:00".parse().unwrap();
        Item {
            id,
            kind: ItemKind::Todo,
            title: "测试待办".into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule: None,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::from("V"),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        }
    }

    struct FailOnceDeleteBackend {
        item: Item,
        delete_calls: AtomicUsize,
        fail_on_call: usize,
    }

    #[async_trait(?Send)]
    impl ItemBackendPort for FailOnceDeleteBackend {
        async fn get_item(&self, _id: ItemId) -> Result<Item, UiError> {
            Ok(self.item.clone())
        }
        async fn create_item(&self, _input: NewItem) -> Result<Item, UiError> {
            Ok(self.item.clone())
        }
        async fn patch_item(
            &self,
            _id: ItemId,
            _patch: PatchItem,
            _version: u32,
        ) -> Result<Item, UiError> {
            Ok(self.item.clone())
        }
        async fn complete_item(&self, _id: ItemId) -> Result<Item, UiError> {
            Ok(self.item.clone())
        }
        async fn reopen_item(&self, _id: ItemId) -> Result<Item, UiError> {
            Ok(self.item.clone())
        }
        async fn delete_item(&self, _id: ItemId) -> Result<(), UiError> {
            let n = self.delete_calls.fetch_add(1, Ordering::SeqCst) + 1;
            if n == self.fail_on_call {
                Err(UiError::Network("temporary network error".into()))
            } else {
                Ok(())
            }
        }
        async fn restore_item(&self, _id: ItemId) -> Result<Item, UiError> {
            Ok(self.item.clone())
        }
    }

    #[test]
    fn redo_delete_failure_preserves_history_and_succeeds_on_retry() {
        let owner = Owner::new();
        owner.with(|| {
            let id = ItemId::new();
            let item = sample_item(id);
            let backend = Arc::new(FailOnceDeleteBackend {
                item: item.clone(),
                delete_calls: AtomicUsize::new(0),
                fail_on_call: 2, // 1st delete succeeds, 2nd (first redo) fails, 3rd (retry redo) succeeds
            });
            let store = AppStore::new();
            store.upsert_item(item);
            let svc = ItemService::new(backend.clone(), store);

            // Initial delete -> undo -> now redo stack holds Delete { id }
            block_on(svc.delete_item(id)).unwrap();
            assert!(block_on(svc.undo()).unwrap());
            assert!(store.history.get_untracked().can_redo());

            // First redo fails -> must keep Delete on redo stack and NOT mark deleted locally
            assert!(block_on(svc.redo()).is_err());
            assert!(
                store.history.get_untracked().can_redo(),
                "failed redo must roll back action onto redo stack"
            );
            assert!(store.items.get_untracked().get(&id).unwrap().deleted_at.is_none());

            // Second redo succeeds -> moves back to undo stack and marks deleted
            assert!(block_on(svc.redo()).unwrap());
            assert!(!store.history.get_untracked().can_redo());
            assert!(store.history.get_untracked().can_undo());
            assert!(store.items.get_untracked().get(&id).unwrap().deleted_at.is_some());
        });
    }
}
