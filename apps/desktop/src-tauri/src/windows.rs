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

/// Decide whether the Main window should be shown immediately on startup.
///
/// - Always shown on first launch (`!workspace_ready`) so the user can choose Local/Remote mode.
/// - Always shown when the system tray is unavailable (`!tray_available`) so the app never starts unreachable.
/// - Shown on explicit user launch (`!launched_silently`) when Dynamic Island is unsupported on this
///   display server (e.g. GNOME Wayland), so clicking the launcher icon opens the app right away.
/// - Remains silent when launched with `--silent` (autostart) or when Dynamic Island + tray are active.
pub fn should_open_main_on_start(
    workspace_ready: bool,
    tray_available: bool,
    island_supported: bool,
    launched_silently: bool,
) -> bool {
    !workspace_ready || !tray_available || (!launched_silently && !island_supported)
}

/// Decide whether closing the Main window should hide to background rather than quitting the process.
/// Only keep running in background when at least one entry point (tray icon or Dynamic Island) exists.
pub fn should_hide_main_on_close(tray_available: bool, island_supported: bool) -> bool {
    tray_available || island_supported
}

/// Create the top Dynamic Island (`island`, when supported by the current display server)
/// and the tray-silent mobile-style main window (`main`, hidden unless `open_main_on_start`).
pub fn create_app_windows<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
    open_main_on_start: bool,
    hide_main_on_close: bool,
) -> tauri::Result<()> {
    if crate::platform::platform_capabilities().island_supported {
        create_island_window(app, settings)?;
    } else {
        tracing::info!("Dynamic Island skipped on unsupported display server");
    }
    create_main_window(app, settings, open_main_on_start, hide_main_on_close)?;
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
    hide_on_close: bool,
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

    // Closing the Main window saves its resized dimensions and either hides back to the silent
    // tray/island or shuts down cleanly when neither background entry point is available.
    let win_clone = win.clone();
    let app_handle = app.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            persist_main_window_size(&app_handle, &win_clone);
            if hide_on_close {
                api.prevent_close();
                let _ = win_clone.hide();
            } else {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.shutdown();
                }
                app_handle.exit(0);
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_main_on_start_when_workspace_uninitialized() {
        assert!(should_open_main_on_start(false, true, true, true));
        assert!(should_open_main_on_start(false, true, true, false));
    }

    #[test]
    fn opens_main_on_start_when_tray_unavailable() {
        assert!(should_open_main_on_start(true, false, true, true));
        assert!(should_open_main_on_start(true, false, false, true));
        assert!(should_open_main_on_start(true, false, false, false));
    }

    #[test]
    fn opens_main_on_manual_launch_without_island_but_stays_silent_on_autostart() {
        assert!(should_open_main_on_start(true, true, false, false));
        assert!(!should_open_main_on_start(true, true, false, true));
    }

    #[test]
    fn stays_silent_when_tray_and_island_are_both_active() {
        assert!(!should_open_main_on_start(true, true, true, false));
        assert!(!should_open_main_on_start(true, true, true, true));
    }

    #[test]
    fn hides_main_on_close_only_when_tray_or_island_is_active() {
        assert!(should_hide_main_on_close(true, true));
        assert!(should_hide_main_on_close(true, false));
        assert!(should_hide_main_on_close(false, true));
        assert!(!should_hide_main_on_close(false, false));
    }

    #[test]
    fn linux_desktop_template_contains_required_freedesktop_fields() {
        let template = include_str!("../linux/odot-desktop.desktop");
        assert!(!template.contains('\r'), "desktop template must use LF line endings");
        assert!(template.contains("[Desktop Entry]"));
        assert!(template.contains("Type=Application"));
        assert!(template.contains("Name={{name}}"));
        assert!(template.contains("Exec={{exec}}{{exec_arg}}"));
        assert!(template.contains("TryExec={{exec}}"));
        assert!(template.contains("Categories=Office;Utility;Calendar;"));
        assert!(template.contains("Keywords="));
        assert!(template.contains("StartupWMClass={{exec}}"));

        let postinst = include_str!("../linux/postinst.sh");
        assert!(!postinst.contains('\r'), "postinst.sh must use LF line endings");
        assert!(postinst.contains("update-desktop-database"));
        assert!(postinst.contains("gtk-update-icon-cache"));
    }
}
