use crate::core::error::IpcError;
use crate::core::store::StoreSnapshot;
use crate::state::{
    AppState, AuthStatus, ConnectServerArgs, ConnectServerResult, ImportBackupResult,
};
use protocol::SessionInfo;
use tauri::State;

pub use desktop_ipc_types::{ImportBackupArgs, LoginArgs};

#[tauri::command]
pub fn auth_status(state: State<'_, AppState>) -> AuthStatus {
    state.auth_status()
}

#[tauri::command]
pub fn auth_enter_local(state: State<'_, AppState>) -> Result<StoreSnapshot, IpcError> {
    state.enter_local_mode().map_err(IpcError::from)
}

#[tauri::command]
pub async fn auth_login(
    state: State<'_, AppState>,
    args: LoginArgs,
) -> Result<SessionInfo, IpcError> {
    state
        .login(args.server_url, args.password, args.device_name)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub async fn auth_connect_server(
    state: State<'_, AppState>,
    args: ConnectServerArgs,
) -> Result<ConnectServerResult, IpcError> {
    state
        .connect_server_from_local(
            args.server_url,
            args.password,
            args.device_name,
            args.migration,
        )
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub async fn auth_logout(state: State<'_, AppState>) -> Result<(), IpcError> {
    state.logout().await.map_err(IpcError::from)
}

#[tauri::command]
pub fn local_backup_export(state: State<'_, AppState>) -> Result<String, IpcError> {
    state.export_local_backup().map_err(IpcError::from)
}

#[tauri::command]
pub fn local_backup_import(
    state: State<'_, AppState>,
    args: ImportBackupArgs,
) -> Result<ImportBackupResult, IpcError> {
    state.import_local_backup(args.json).map_err(IpcError::from)
}
