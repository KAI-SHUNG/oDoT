use crate::island::ISLAND_WINDOW_LABEL;
use crate::island::geometry::{collapsed_pill_rect, select_monitor};
use crate::island::state_machine::IslandInput;
use crate::settings::LocalSettings;
use crate::state::AppState;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindowBuilder, WindowEvent,
};

pub const MAIN_WINDOW_LABEL: &str = "main";

/// Create the always-visible top Dynamic Island (`island`) and the tray-silent mobile-style
/// main window (`main`, hidden by default unless `open_main_on_start` is true, e.g. first login).
pub fn create_app_windows<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
    open_main_on_start: bool,
) -> tauri::Result<()> {
    create_island_window(app, settings)?;
    create_main_window(app, settings, open_main_on_start)?;
    Ok(())
}

fn create_island_window<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
) -> tauri::Result<()> {
    let win = WebviewWindowBuilder::new(app, ISLAND_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
        .title("DoToDo Island")
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .focused(false)
        .visible(false)
        .inner_size(
            settings.island.collapsed_width as f64,
            settings.island.collapsed_height as f64,
        )
        .build()?;

    let monitors = crate::island::collect_monitors(app);
    if let Some(mon) = select_monitor(&monitors, &settings.island.monitor, None) {
        let rect = collapsed_pill_rect(mon, &settings.island);
        let _ = win.set_size(PhysicalSize::new(rect.width, rect.height));
        let _ = win.set_position(PhysicalPosition::new(rect.x, rect.y));
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            let radius = (15.0 * mon.scale_factor.max(0.5)).round() as u32;
            crate::island::win32::set_rounded_window_region(
                hwnd.0 as isize,
                rect.width,
                rect.height,
                radius,
            );
        }
    }

    // Apply silky frosted-glass backdrop and WS_EX_NOACTIVATE while collapsed.
    crate::island::effects::apply_island_backdrop(&win, settings.island.backdrop, settings.theme);
    #[cfg(windows)]
    if let Ok(hwnd) = win.hwnd() {
        crate::island::win32::set_window_no_activate(hwnd.0 as isize, true);
    }

    // Track focus gain / click-outside blur to drive Dynamic Island collapse immediately.
    let app_handle = app.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::Focused(true) => {
            if let Some(state) = app_handle.try_state::<AppState>() {
                let island_cfg = state.settings().island;
                state
                    .island()
                    .dispatch(&app_handle, &island_cfg, IslandInput::FocusGained);
            }
        }
        WindowEvent::Focused(false) => {
            if let Some(state) = app_handle.try_state::<AppState>() {
                let island_cfg = state.settings().island;
                let composing = state.is_ime_composing();
                state.island().dispatch(
                    &app_handle,
                    &island_cfg,
                    IslandInput::WindowBlur { composing },
                );
            }
        }
        _ => {}
    });

    let _ = win.show();
    Ok(())
}

fn create_main_window<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
    visible_on_start: bool,
) -> tauri::Result<()> {
    let win = WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
        .title("DoToDo")
        .decorations(true)
        .resizable(true)
        .min_inner_size(360.0, 560.0)
        .inner_size(
            settings.main_window.width as f64,
            settings.main_window.height as f64,
        )
        .center()
        .visible(false)
        .build()?;

    // Closing the Main window hides it back to the silent tray instead of exiting the process.
    let win_clone = win.clone();
    win.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = win_clone.hide();
        }
    });

    if visible_on_start {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }

    Ok(())
}

pub fn toggle_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn open_main_settings<R: Runtime>(app: &AppHandle<R>) {
    show_main_window(app);
    let _ = app.emit_to(MAIN_WINDOW_LABEL, "nav://settings", ());
}
