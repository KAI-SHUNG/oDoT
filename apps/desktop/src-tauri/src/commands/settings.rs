use crate::core::error::IpcError;
use crate::settings::LocalSettings;
use crate::state::AppState;
use tauri::{AppHandle, State};
pub use desktop_ipc_types::{HotkeyTestArgs, HotkeyTestResult, PlatformCapabilities};

#[tauri::command]
pub fn platform_capabilities() -> PlatformCapabilities {
    crate::platform::platform_capabilities()
}

#[tauri::command]
pub fn local_settings_get(state: State<'_, AppState>) -> LocalSettings {
    state.settings()
}

#[tauri::command]
pub fn local_settings_set(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: LocalSettings,
) -> Result<LocalSettings, IpcError> {
    let saved = state.update_settings(settings).map_err(IpcError::from)?;
    state.island().reposition_collapsed(&app, &saved.island);
    state.island().sync_visual_effects(&app, &saved);
    Ok(saved)
}

#[tauri::command]
pub fn hotkey_record_test(
    state: State<'_, AppState>,
    args: HotkeyTestArgs,
) -> Result<HotkeyTestResult, IpcError> {
    let normalized = state
        .hotkey_record_test(&args.accelerator, args.for_action)
        .map_err(IpcError::from)?;
    Ok(HotkeyTestResult { normalized })
}
