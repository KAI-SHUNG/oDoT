use crate::history::{HistoryAction, item_to_patch};
use crate::store::AppStore;
use async_trait::async_trait;
use protocol::{Item, ItemId, NewItem, PatchItem, Timestamp};
use ui::{Backend, UiError};
use leptos::prelude::{GetUntracked, Update};
use std::sync::Arc;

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

/// Coordinates item mutations between `Backend` and local `AppStore` cache.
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
        Ok(created)
    }

    pub async fn patch_item(
        &self,
        id: ItemId,
        patch: PatchItem,
        version: u32,
    ) -> Result<Item, UiError> {
        let before = self
            .store
            .items
            .get_untracked()
            .get(&id)
            .map(item_to_patch);
        let updated = self.backend.patch_item(id, patch, version).await?;
        let after = item_to_patch(&updated);
        self.store.upsert_item(updated.clone());
        if let Some(before) = before {
            self.store
                .history
                .update(|h| h.push(HistoryAction::Edit { id, before, after }));
        }
        Ok(updated)
    }

    pub async fn toggle_complete(&self, id: ItemId, done: bool) -> Result<Item, UiError> {
        let updated = self.apply_toggle_complete(id, done).await?;
        self.store
            .history
            .update(|h| h.push(HistoryAction::ToggleComplete { id, done }));
        Ok(updated)
    }

    pub async fn delete_item(&self, id: ItemId) -> Result<(), UiError> {
        self.backend.delete_item(id).await?;
        self.store.mark_item_deleted(id, Timestamp::now());
        self.store
            .history
            .update(|h| h.push(HistoryAction::Delete { id }));
        Ok(())
    }

    pub async fn restore_item(&self, id: ItemId) -> Result<Item, UiError> {
        let restored = self.backend.restore_item(id).await?;
        self.store.upsert_item(restored.clone());
        Ok(restored)
    }

    pub async fn undo(&self) -> Result<bool, UiError> {
        let mut popped = None;
        self.store.history.update(|h| popped = h.pop_undo());
        let Some(action) = popped else {
            return Ok(false);
        };

        let res = match &action {
            HistoryAction::Delete { id } => self.restore_item(*id).await.map(|_| ()),
            HistoryAction::ToggleComplete { id, done } => {
                self.apply_toggle_complete(*id, !done).await.map(|_| ())
            }
            HistoryAction::Edit { id, before, .. } => {
                self.apply_history_patch(*id, before.clone()).await
            }
        };

        match res {
            Ok(()) => {
                self.store.history.update(|h| h.push_redo(action));
                Ok(true)
            }
            Err(err) => {
                self.store
                    .history
                    .update(|h| h.push_undo_without_clearing_redo(action));
                Err(err)
            }
        }
    }

    pub async fn redo(&self) -> Result<bool, UiError> {
        let mut popped = None;
        self.store.history.update(|h| popped = h.pop_redo());
        let Some(action) = popped else {
            return Ok(false);
        };

        let res = match &action {
            HistoryAction::Delete { id } => match self.backend.delete_item(*id).await {
                Ok(()) => {
                    self.store.mark_item_deleted(*id, Timestamp::now());
                    Ok(())
                }
                Err(err) => Err(err),
            },
            HistoryAction::ToggleComplete { id, done } => {
                self.apply_toggle_complete(*id, *done).await.map(|_| ())
            }
            HistoryAction::Edit { id, after, .. } => {
                self.apply_history_patch(*id, after.clone()).await
            }
        };

        match res {
            Ok(()) => {
                self.store
                    .history
                    .update(|h| h.push_undo_without_clearing_redo(action));
                Ok(true)
            }
            Err(err) => {
                self.store.history.update(|h| h.push_redo(action));
                Err(err)
            }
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

    async fn apply_history_patch(&self, id: ItemId, patch: PatchItem) -> Result<(), UiError> {
        let version = match self.store.items.get_untracked().get(&id) {
            Some(it) => it.version,
            None => self.backend.get_item(id).await?.version,
        };
        let updated = self.backend.patch_item(id, patch, version).await?;
        self.store.upsert_item(updated);
        Ok(())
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
