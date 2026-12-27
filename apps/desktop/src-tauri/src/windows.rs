use crate::island::geometry::{
    collapsed_host_rect, default_main_window_rect, select_monitor,
};
use crate::island::state_machine::IslandInput;
use crate::island::{CSS_SHADOW_PAD_LOGICAL, ISLAND_WINDOW_LABEL};
use crate::settings::LocalSettings;
use crate::state::AppState;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindowBuilder, WindowEvent,
};

pub const MAIN_WINDOW_LABEL: &str = "main";

/// Create the top Dynamic Island (`island`, when supported by the current display server)
/// and the tray-silent mobile-style main window (`main`, hidden unless `open_main_on_start`).
pub fn create_app_windows<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
    open_main_on_start: bool,
) -> tauri::Result<()> {
    if crate::platform::platform_capabilities().island_supported {
        create_island_window(app, settings)?;
    } else {
        tracing::info!("Dynamic Island skipped on unsupported display server");
    }
    create_main_window(app, settings, open_main_on_start)?;
    Ok(())
}

fn create_island_window<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
) -> tauri::Result<()> {
    let initial_width = (settings.island.expanded_width + CSS_SHADOW_PAD_LOGICAL * 2) as f64;
    let win = WebviewWindowBuilder::new(app, ISLAND_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
        .title("")
        .transparent(true)
        .decorations(false)
        .minimizable(false)
        .maximizable(false)
        .closable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .focused(false)
        .visible(false)
        .inner_size(initial_width, settings.island.collapsed_height as f64)
        .build()?;

    let monitors = crate::island::collect_monitors(app);
    if let Some(mon) = select_monitor(&monitors, &settings.island.monitor, None) {
        let rect = collapsed_host_rect(mon, &settings.island, CSS_SHADOW_PAD_LOGICAL);
        let _ = win.set_size(PhysicalSize::new(rect.width, rect.height));
        let _ = win.set_position(PhysicalPosition::new(rect.x, rect.y));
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

    // Show first (uses SW_SHOWNOACTIVATE because `.focused(false)` is set), then apply native
    // Win11 DWM backdrop / `WS_EX_NOACTIVATE` or Linux Wayland `wlr-layer-shell` anchoring.
    #[cfg(target_os = "linux")]
    if crate::platform::detect_display_backend()
        == crate::platform::DisplayBackend::LinuxWaylandLayerShell
    {
        crate::platform::linux_layer_shell::init_island_layer_window(
            &win,
            settings.island.top_margin,
        );
    }
    let _ = win.show();
    crate::island::effects::apply_island_surface(&win, settings.theme);
    #[cfg(windows)]
    if let Ok(hwnd) = win.hwnd() {
        crate::island::win32::set_window_no_activate(hwnd.0 as isize, true);
        crate::island::win32::set_window_click_through(hwnd.0 as isize, true);
    }
    Ok(())
}

/// Uniform WebView2 zoom for the Windows Main Window so a 320px physical desktop window
/// renders the exact 390 CSS px iPhone-16 proportions (320 / 390 ≈ 0.82) without any
/// divergent desktop CSS overrides.
const MAIN_WINDOW_ZOOM: f64 = 0.82;

fn create_main_window<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
    visible_on_start: bool,
) -> tauri::Result<()> {
    let win = WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
        .title("oDoT")
        .decorations(true)
        .minimizable(false)
        .maximizable(false)
        .resizable(true)
        .min_inner_size(320.0, 400.0)
        .inner_size(
            settings.main_window.width as f64,
            settings.main_window.height as f64,
        )
        .visible(false)
        .build()?;

    let _ = win.set_zoom(MAIN_WINDOW_ZOOM);

    let monitors = crate::island::collect_monitors(app);
    if let Some(mon) = select_monitor(&monitors, &crate::settings::MonitorPref::Primary, None) {
        let rect = default_main_window_rect(mon, &settings.main_window);
        let _ = win.set_position(PhysicalPosition::new(rect.x, rect.y));
    }

    // Closing the Main window saves its resized dimensions and hides back to the silent tray.
    let win_clone = win.clone();
    let app_handle = app.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            persist_main_window_size(&app_handle, &win_clone);
            let _ = win_clone.hide();
        }
        WindowEvent::Focused(false) => {
            persist_main_window_size(&app_handle, &win_clone);
        }
        _ => {}
    });

    if visible_on_start {
        let _ = win.unminimize();
        let _ = win.show();
        apply_main_opacity(&win);
        let _ = win.set_focus();
    }

    Ok(())
}

fn apply_main_opacity<R: Runtime>(win: &tauri::WebviewWindow<R>) {
    let _ = win.set_zoom(MAIN_WINDOW_ZOOM);
    #[cfg(windows)]
    if let Ok(hwnd) = win.hwnd() {
        crate::island::win32::set_window_opacity(hwnd.0 as isize, 0.955);
    }
    #[cfg(not(windows))]
    let _ = win;
}

fn persist_main_window_size<R: Runtime>(app: &AppHandle<R>, win: &tauri::WebviewWindow<R>) {
    let Ok(size) = win.inner_size() else { return };
    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    let logical_w = ((size.width as f64) / scale).round() as u32;
    let logical_h = ((size.height as f64) / scale).round() as u32;
    if logical_w > 0 && logical_h > 0 {
        if let Some(state) = app.try_state::<AppState>() {
            state.save_main_window_size(logical_w, logical_h);
        }
    }
}

pub fn toggle_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        if win.is_visible().unwrap_or(false) {
            persist_main_window_size(app, &win);
            let _ = win.hide();
        } else {
            let _ = win.unminimize();
            let _ = win.show();
            apply_main_opacity(&win);
            let _ = win.set_focus();
        }
    }
}

pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        apply_main_opacity(&win);
        let _ = win.set_focus();
    }
}

pub fn open_main_settings<R: Runtime>(app: &AppHandle<R>) {
    show_main_window(app);
    let _ = app.emit_to(MAIN_WINDOW_LABEL, "nav://settings", ());
}
