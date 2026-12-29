use crate::core::error::IpcError;
use crate::island::collect_monitors;
use crate::island::geometry::{select_monitor, snap_offset_x};
use crate::island::state_machine::IslandInput;
use crate::state::AppState;
use crate::windows::{open_main_settings, toggle_main_window};
use tauri::{AppHandle, State};
pub use desktop_ipc_types::{
    ComposingArgs, DragOffsetPayload, ExpandedHeightArgs, OpenWebArgs, PillWidthArgs,
};

#[tauri::command]
pub fn island_expand(app: AppHandle, state: State<'_, AppState>) {
    let cfg = state.settings().island;
    state.island().dispatch(&app, &cfg, IslandInput::PillClicked);
}

#[tauri::command]
pub fn island_collapse(app: AppHandle, state: State<'_, AppState>) {
    let cfg = state.settings().island;
    state.island().dispatch(&app, &cfg, IslandInput::Escape);
}

#[tauri::command]
pub fn island_blur(app: AppHandle, state: State<'_, AppState>) {
    let cfg = state.settings().island;
    let composing = state.is_ime_composing();
    state
        .island()
        .dispatch(&app, &cfg, IslandInput::WindowBlur { composing });
}

#[tauri::command]
pub fn island_collapsed(app: AppHandle, state: State<'_, AppState>) {
    let cfg = state.settings().island;
    state
        .island()
        .dispatch(&app, &cfg, IslandInput::CollapseAnimationFinished);
}

#[tauri::command]
pub fn island_set_expanded_height(
    app: AppHandle,
    state: State<'_, AppState>,
    args: ExpandedHeightArgs,
) {
    let cfg = state.settings().island;
    state
        .island()
        .sync_expanded_height(&app, &cfg, args.height);
}

#[tauri::command]
pub fn island_set_pill_width(state: State<'_, AppState>, args: PillWidthArgs) {
    state.island().set_pill_width_override(args.width);
}

#[tauri::command]
pub fn island_set_composing(state: State<'_, AppState>, args: ComposingArgs) {
    state.set_ime_composing(args.composing);
}

#[tauri::command]
pub fn island_drag_move(
    app: AppHandle,
    state: State<'_, AppState>,
    args: DragOffsetPayload,
) -> DragOffsetPayload {
    let cfg = state.settings().island;
    let snapped = state.island().preview_drag_offset(&app, &cfg, args.offset_x);
    DragOffsetPayload { offset_x: snapped }
}

#[tauri::command]
pub fn island_drag_end(
    app: AppHandle,
    state: State<'_, AppState>,
    args: DragOffsetPayload,
) -> Result<DragOffsetPayload, IpcError> {
    state.island().end_drag();
    let settings = state.settings();
    if settings.island.position_locked {
        return Ok(DragOffsetPayload {
            offset_x: settings.island.offset_x,
        });
    }
    let monitors = collect_monitors(&app);
    let work_w_logical = select_monitor(&monitors, &settings.island.monitor, None)
        .map(|m| ((m.work_area.width as f64) / m.scale_factor.max(0.5)).round() as u32)
        .unwrap_or(1920);
    let snapped = snap_offset_x(
        args.offset_x,
        work_w_logical,
        settings.island.collapsed_width,
    );
    let saved = state
        .update_settings_in_place(|next| {
            next.island.offset_x = snapped;
        })
        .map_err(IpcError::from)?;
    state.island().reposition_collapsed(&app, &saved.island);
    Ok(DragOffsetPayload { offset_x: snapped })
}

#[tauri::command]
pub fn open_web(state: State<'_, AppState>, args: Option<OpenWebArgs>) -> Result<(), IpcError> {
    let settings = state.settings();
    let Some(base) = settings.effective_web_url() else {
        return Err(IpcError::from(crate::core::error::CoreError::NotConfigured));
    };
    let path = args.map(|a| a.path).unwrap_or_default();
    let trimmed = path.trim();
    let full = if trimmed.is_empty() || trimmed == "/" {
        base.to_string()
    } else if trimmed.starts_with('/') {
        format!("{base}{trimmed}")
    } else {
        format!("{base}/{trimmed}")
    };
    crate::platform::open_external_url(&full);
    Ok(())
}

#[tauri::command]
pub fn main_toggle(app: AppHandle) {
    toggle_main_window(&app);
}

#[tauri::command]
pub fn main_open_settings(app: AppHandle) {
    open_main_settings(&app);
}
