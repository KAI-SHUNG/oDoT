use crate::core::error::IpcError;
use crate::core::store::StoreSnapshot;
use crate::state::{AppState, HistoryActionResult};
use dotodo_protocol::{Item, ItemId, MoveTarget, NewItem, PatchItem, View};
use serde::Deserialize;
use tauri::State;

#[derive(Debug, Deserialize)]
pub struct SnapshotArgs {
    pub view: Option<View>,
}

#[derive(Debug, Deserialize)]
pub struct QuickArgs {
    pub text: String,
    #[serde(default = "default_true")]
    pub default_today: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct UpdateArgs {
    pub id: ItemId,
    pub patch: PatchItem,
    pub version: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct IdArgs {
    pub id: ItemId,
}

#[derive(Debug, Deserialize)]
pub struct MoveArgs {
    pub id: ItemId,
    pub after_id: Option<ItemId>,
    pub before_id: Option<ItemId>,
}

#[tauri::command]
pub fn store_snapshot(state: State<'_, AppState>, args: Option<SnapshotArgs>) -> StoreSnapshot {
    state.store_snapshot(args.and_then(|a| a.view))
}

#[tauri::command]
pub async fn item_get(state: State<'_, AppState>, args: IdArgs) -> Result<Item, IpcError> {
    state.item_get(args.id).await.map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_create(state: State<'_, AppState>, input: NewItem) -> Result<Item, IpcError> {
    state.item_create(input).await.map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_quick(state: State<'_, AppState>, args: QuickArgs) -> Result<Item, IpcError> {
    state
        .item_quick(args.text, args.default_today)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_update(state: State<'_, AppState>, args: UpdateArgs) -> Result<Item, IpcError> {
    state
        .item_update(args.id, args.patch, args.version)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_complete(state: State<'_, AppState>, args: IdArgs) -> Result<Item, IpcError> {
    state.item_complete(args.id).await.map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_reopen(state: State<'_, AppState>, args: IdArgs) -> Result<Item, IpcError> {
    state.item_reopen(args.id).await.map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_delete(state: State<'_, AppState>, args: IdArgs) -> Result<Item, IpcError> {
    state.item_delete(args.id).await.map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_restore(state: State<'_, AppState>, args: IdArgs) -> Result<Item, IpcError> {
    state.item_restore(args.id).await.map_err(IpcError::from)
}

#[tauri::command]
pub async fn item_move(state: State<'_, AppState>, args: MoveArgs) -> Result<Item, IpcError> {
    let target = match (args.after_id, args.before_id) {
        (Some(id), None) => MoveTarget::AfterId(id),
        (None, Some(id)) => MoveTarget::BeforeId(id),
        _ => {
            return Err(IpcError::from(crate::core::error::CoreError::Validation(
                "item_move 需要且仅需要 after_id 或 before_id 之一".into(),
            )));
        }
    };
    state
        .item_move(args.id, target)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub async fn history_undo(state: State<'_, AppState>) -> Result<HistoryActionResult, IpcError> {
    state.history_undo().await.map_err(IpcError::from)
}

#[tauri::command]
pub async fn history_redo(state: State<'_, AppState>) -> Result<HistoryActionResult, IpcError> {
    state.history_redo().await.map_err(IpcError::from)
}
