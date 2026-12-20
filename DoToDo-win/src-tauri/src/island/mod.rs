pub mod effects;
pub mod geometry;
pub mod state_machine;
pub mod watcher;
pub mod win32;

use crate::island::geometry::{
    MonitorInfo, Rect, collapsed_pill_rect, expanded_host_rect, select_monitor,
};
use crate::island::state_machine::{IslandConfig, IslandEffect, IslandInput, IslandState, step};
use crate::settings::{IslandSettings, LocalSettings};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime};

pub const ISLAND_WINDOW_LABEL: &str = "island";
const SHADOW_PAD_LOGICAL: u32 = 0;
const DEFAULT_EXPANDED_HEIGHT_LOGICAL: u32 = 220;

/// Coordinates pure `state_machine` transitions + `geometry` calculations and applies resulting
/// side effects on the main UI thread (host resize, Win32 foreground focus capture/restore, DWM).
pub struct IslandController {
    state: Arc<Mutex<IslandState>>,
    prev_foreground_hwnd: Arc<Mutex<Option<isize>>>,
}

impl Default for IslandController {
    fn default() -> Self {
        Self::new()
    }
}

impl IslandController {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(IslandState::Collapsed)),
            prev_foreground_hwnd: Arc::new(Mutex::new(None)),
        }
    }

    pub fn current_state(&self) -> IslandState {
        *self.state.lock().unwrap()
    }

    pub fn dispatch<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        settings: &IslandSettings,
        input: IslandInput,
    ) {
        let cfg = IslandConfig {
            hide_on_fullscreen: settings.hide_on_fullscreen,
        };
        let effects = {
            let mut st = self.state.lock().unwrap();
            let (next, effects) = step(cfg, *st, input);
            *st = next;
            effects
        };
        if effects.is_empty() {
            return;
        }
        let app_clone = app.clone();
        let settings_clone = settings.clone();
        let state_arc = self.state.clone();
        let prev_hwnd = self.prev_foreground_hwnd.clone();
        let _ = app.run_on_main_thread(move || {
            apply_effects_on_ui_thread(&app_clone, &settings_clone, &state_arc, &prev_hwnd, &effects);
        });
    }

    pub fn reposition_collapsed<R: Runtime>(&self, app: &AppHandle<R>, settings: &IslandSettings) {
        if self.current_state() == IslandState::Collapsed {
            let app_clone = app.clone();
            let settings_clone = settings.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(rect) = compute_rect(&app_clone, &settings_clone, false, None) {
                    apply_window_rect(&app_clone, rect);
                }
            });
        }
    }

    /// Resize the expanded native window to tightly match measured content height.
    pub fn sync_expanded_height<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        settings: &IslandSettings,
        content_height_logical: u32,
    ) {
        if matches!(self.current_state(), IslandState::Expanded { .. }) {
            let app_clone = app.clone();
            let settings_clone = settings.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(rect) =
                    compute_rect(&app_clone, &settings_clone, true, Some(content_height_logical))
                {
                    apply_window_rect(&app_clone, rect);
                }
            });
        }
    }

    pub fn sync_visual_effects<R: Runtime>(&self, app: &AppHandle<R>, settings: &LocalSettings) {
        let app_clone = app.clone();
        let backdrop = settings.island.backdrop;
        let theme = settings.theme;
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = app_clone.get_webview_window(ISLAND_WINDOW_LABEL) {
                effects::apply_island_backdrop(&win, backdrop, theme);
            }
        });
    }
}

fn island_hwnd<R: Runtime>(app: &AppHandle<R>) -> Option<isize> {
    #[cfg(windows)]
    {
        app.get_webview_window(ISLAND_WINDOW_LABEL)
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        None
    }
}

fn apply_effects_on_ui_thread<R: Runtime>(
    app: &AppHandle<R>,
    settings: &IslandSettings,
    state_arc: &Arc<Mutex<IslandState>>,
    prev_foreground_hwnd: &Arc<Mutex<Option<isize>>>,
    effects_list: &[IslandEffect],
) {
    let Some(win) = app.get_webview_window(ISLAND_WINDOW_LABEL) else {
        return;
    };
    let own_hwnd = island_hwnd(app);
    for effect in effects_list {
        match effect {
            IslandEffect::CaptureForegroundWindow => {
                let captured = win32::capture_foreground_window(own_hwnd);
                *prev_foreground_hwnd.lock().unwrap() = captured;
            }
            IslandEffect::ShowHostWindow => {
                let _ = win.show();
            }
            IslandEffect::HideHostWindow => {
                let _ = win.hide();
            }
            IslandEffect::ExpandHostWindow => {
                if let Some(hwnd) = own_hwnd {
                    win32::set_window_no_activate(hwnd, false);
                }
                if let Some(rect) =
                    compute_rect(app, settings, true, Some(DEFAULT_EXPANDED_HEIGHT_LOGICAL))
                {
                    apply_window_rect(app, rect);
                }
                if !win.is_visible().unwrap_or(true) {
                    let _ = win.show();
                }
                if let Some(hwnd) = own_hwnd {
                    win32::restore_foreground_window(hwnd);
                }
                let _ = win.set_focus();
                // Arm blur detection immediately after focus request so clicking the pill
                // (when the window may already hold focus) still collapses cleanly on click-outside.
                let mut st = state_arc.lock().unwrap();
                if matches!(*st, IslandState::Expanded { .. }) {
                    *st = IslandState::Expanded { focus_armed: true };
                }
            }
            IslandEffect::EmitExpand => {
                let _ = app.emit_to(ISLAND_WINDOW_LABEL, "island://expand", ());
            }
            IslandEffect::EmitCollapse => {
                let _ = app.emit_to(ISLAND_WINDOW_LABEL, "island://collapse", ());
            }
            IslandEffect::ShrinkHostToPill => {
                if let Some(rect) = compute_rect(app, settings, false, None) {
                    apply_window_rect(app, rect);
                }
                if let Some(hwnd) = own_hwnd {
                    win32::set_window_no_activate(hwnd, true);
                }
            }
            IslandEffect::RestoreForegroundWindow => {
                if let Some(prev) = prev_foreground_hwnd.lock().unwrap().take() {
                    win32::restore_foreground_window(prev);
                }
            }
        }
    }
}

pub fn collect_monitors<R: Runtime>(app: &AppHandle<R>) -> Vec<MonitorInfo> {
    let primary_name = app
        .primary_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().cloned());
    let Ok(list) = app.available_monitors() else {
        return Vec::new();
    };
    list.into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let name = m
                .name()
                .cloned()
                .unwrap_or_else(|| format!("MONITOR_{idx}"));
            let is_primary = primary_name.as_deref() == Some(name.as_str()) || idx == 0;
            let wa = m.work_area();
            MonitorInfo {
                name,
                is_primary,
                work_area: Rect {
                    x: wa.position.x,
                    y: wa.position.y,
                    width: wa.size.width,
                    height: wa.size.height,
                },
                scale_factor: m.scale_factor(),
            }
        })
        .collect()
}

fn compute_rect<R: Runtime>(
    app: &AppHandle<R>,
    settings: &IslandSettings,
    expanded: bool,
    height_logical: Option<u32>,
) -> Option<Rect> {
    let monitors = collect_monitors(app);
    let cursor = win32::cursor_pos();
    let monitor = select_monitor(&monitors, &settings.monitor, cursor)?;
    let scale = monitor.scale_factor.max(0.5);
    if expanded {
        let mut rect = expanded_host_rect(monitor, settings, SHADOW_PAD_LOGICAL);
        if let Some(h_log) = height_logical {
            let desired_phys = ((h_log as f64) * scale).round().max(100.0) as u32;
            rect.height = desired_phys.min(rect.height);
        }
        Some(rect)
    } else {
        Some(collapsed_pill_rect(monitor, settings))
    }
}

fn apply_window_rect<R: Runtime>(app: &AppHandle<R>, rect: Rect) {
    if let Some(win) = app.get_webview_window(ISLAND_WINDOW_LABEL) {
        let _ = win.set_size(PhysicalSize::new(rect.width, rect.height));
        let _ = win.set_position(PhysicalPosition::new(rect.x, rect.y));
    }
}
