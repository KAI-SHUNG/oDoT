use crate::core::error::IpcError;
use crate::state::{AppState, AuthStatus};
use protocol::SessionInfo;
use tauri::State;
pub use desktop_ipc_types::LoginArgs;

#[tauri::command]
pub fn auth_status(state: State<'_, AppState>) -> AuthStatus {
    state.auth_status()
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
pub async fn auth_logout(state: State<'_, AppState>) -> Result<(), IpcError> {
    state.logout().await.map_err(IpcError::from)
}
