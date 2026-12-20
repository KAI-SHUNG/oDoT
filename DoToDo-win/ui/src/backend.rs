use crate::bridge;
use async_trait::async_trait;
use dotodo_protocol::{Item, ItemId, MoveTarget, NewItem, PatchItem};
use dotodo_ui::{Backend, UiError};

/// Windows client implementation of the shared `dotodo_ui::Backend` trait.
/// Delegates all mutations to the Rust core via Tauri IPC — never touches HTTP or tokens directly.
#[derive(Debug, Clone, Default)]
pub struct TauriBackend;

#[async_trait(?Send)]
impl Backend for TauriBackend {
    async fn get_item(&self, id: ItemId) -> Result<Item, UiError> {
        bridge::item_get(id).await
    }

    async fn create_item(&self, input: NewItem) -> Result<Item, UiError> {
        bridge::item_create(input).await
    }

    async fn quick_create(&self, text: String) -> Result<Item, UiError> {
        bridge::item_quick(text, true).await
    }

    async fn patch_item(
        &self,
        id: ItemId,
        patch: PatchItem,
        version: u32,
    ) -> Result<Item, UiError> {
        bridge::item_update(id, patch, Some(version)).await
    }

    async fn complete_item(&self, id: ItemId) -> Result<Item, UiError> {
        bridge::item_complete(id).await
    }

    async fn reopen_item(&self, id: ItemId) -> Result<Item, UiError> {
        bridge::item_reopen(id).await
    }

    async fn delete_item(&self, id: ItemId) -> Result<(), UiError> {
        bridge::item_delete(id).await.map(|_| ())
    }

    async fn restore_item(&self, id: ItemId) -> Result<Item, UiError> {
        bridge::item_restore(id).await
    }

    async fn move_item(&self, id: ItemId, target: MoveTarget) -> Result<Item, UiError> {
        bridge::item_move(id, target).await
    }
}
