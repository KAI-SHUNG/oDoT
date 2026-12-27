use crate::core::error::IpcError;
use crate::core::updater;
use crate::settings::LocalSettings;
use crate::state::AppState;
use crate::tray::TrayHandles;
use crate::windows::MAIN_WINDOW_LABEL;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
pub use desktop_ipc_types::{
    EVENT_UPDATE_AVAILABLE, HotkeyTestArgs, HotkeyTestResult, IgnoreUpdateArgs, OpenUrlArgs,
    PlatformCapabilities, UpdateCheckResult,
};

#[tauri::command]
pub fn platform_capabilities() -> PlatformCapabilities {
    crate::platform::platform_capabilities()
}

#[tauri::command]
pub async fn app_check_update<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> Result<UpdateCheckResult, IpcError> {
    let policy = updater::policy_from_settings(&state.settings().update);
    let result = updater::check_for_update(
        env!("CARGO_PKG_VERSION"),
        updater::DEFAULT_GITHUB_REPO,
        &policy,
        false,
    )
    .await
    .map_err(IpcError::from)?;

    state.record_update_checked(updater::now_epoch_secs());
    let cached = result.has_update.then(|| result.clone());
    state.set_cached_update(cached.clone());
    if let Some(tray) = app.try_state::<TrayHandles<R>>() {
        tray.set_update_available(cached.as_ref().map(|u| u.latest_version.as_str()));
    }
    let _ = app.emit_to(MAIN_WINDOW_LABEL, EVENT_UPDATE_AVAILABLE, &cached);
    Ok(result)
}

#[tauri::command]
pub fn app_cached_update(state: State<'_, AppState>) -> Option<UpdateCheckResult> {
    state.cached_update()
}

#[tauri::command]
pub fn app_ignore_update<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    args: IgnoreUpdateArgs,
) -> Result<LocalSettings, IpcError> {
    let saved = state
        .ignore_update_version(&args.version)
        .map_err(IpcError::from)?;
    if let Some(tray) = app.try_state::<TrayHandles<R>>() {
        tray.set_update_available(None);
    }
    let _ = app.emit_to(
        MAIN_WINDOW_LABEL,
        EVENT_UPDATE_AVAILABLE,
        &Option::<UpdateCheckResult>::None,
    );
    Ok(saved)
}

#[tauri::command]
pub fn app_open_external_url(args: OpenUrlArgs) {
    crate::platform::open_external_url(&args.url);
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
