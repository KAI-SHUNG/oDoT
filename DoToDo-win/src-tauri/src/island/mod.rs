pub mod geometry;
pub mod state_machine;

use crate::island::geometry::{MonitorInfo, Rect, collapsed_pill_rect, expanded_host_rect, select_monitor};
use crate::island::state_machine::{IslandConfig, IslandEffect, IslandInput, IslandState, step};
use crate::settings::IslandSettings;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime};

pub const ISLAND_WINDOW_LABEL: &str = "island";
const SHADOW_PAD_LOGICAL: u32 = 24;

/// Coordinates pure `state_machine` transitions + `geometry` calculations and applies resulting
/// side effects to the `island` Tauri window. (Win32 focus restore & vibrancy polish extend this in F5.)
pub struct IslandController {
    state: Mutex<IslandState>,
}

impl Default for IslandController {
    fn default() -> Self {
        Self::new()
    }
}

impl IslandController {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(IslandState::Collapsed),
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
        self.apply_effects(app, settings, &effects);
    }

    pub fn reposition_collapsed<R: Runtime>(&self, app: &AppHandle<R>, settings: &IslandSettings) {
        if let Some(rect) = compute_rect(app, settings, false) {
            apply_window_rect(app, rect);
        }
    }

    fn apply_effects<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        settings: &IslandSettings,
        effects: &[IslandEffect],
    ) {
        let Some(win) = app.get_webview_window(ISLAND_WINDOW_LABEL) else {
            return;
        };
        for effect in effects {
            match effect {
                IslandEffect::CaptureForegroundWindow => {
                    // Win32 HWND capture wired in F5 (`island/win32.rs`).
                }
                IslandEffect::ShowHostWindow => {
                    let _ = win.show();
                }
                IslandEffect::HideHostWindow => {
                    let _ = win.hide();
                }
                IslandEffect::ExpandHostWindow => {
                    if let Some(rect) = compute_rect(app, settings, true) {
                        apply_window_rect(app, rect);
                    }
                    let _ = win.show();
                    let _ = win.set_focus();
                }
                IslandEffect::EmitExpand => {
                    let _ = app.emit_to(ISLAND_WINDOW_LABEL, "island://expand", ());
                }
                IslandEffect::EmitCollapse => {
                    let _ = app.emit_to(ISLAND_WINDOW_LABEL, "island://collapse", ());
                }
                IslandEffect::ShrinkHostToPill => {
                    if let Some(rect) = compute_rect(app, settings, false) {
                        apply_window_rect(app, rect);
                    }
                }
                IslandEffect::RestoreForegroundWindow => {
                    // Win32 HWND restore wired in F5 (`island/win32.rs`).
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
) -> Option<Rect> {
    let monitors = collect_monitors(app);
    let monitor = select_monitor(&monitors, &settings.monitor, None)?;
    if expanded {
        Some(expanded_host_rect(monitor, settings, SHADOW_PAD_LOGICAL))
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
