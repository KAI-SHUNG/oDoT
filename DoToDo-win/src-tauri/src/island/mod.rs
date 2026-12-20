pub mod effects;
pub mod geometry;
pub mod state_machine;
pub mod watcher;
pub mod win32;

use crate::island::geometry::{
    MonitorInfo, Rect, collapsed_host_rect, collapsed_pill_rect, ease_out_quart,
    expanded_host_rect, lerp_rect, select_monitor,
};
use crate::island::state_machine::{IslandConfig, IslandEffect, IslandInput, IslandState, step};
use crate::settings::{BackdropKind, IslandSettings, LocalSettings};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime};

pub const ISLAND_WINDOW_LABEL: &str = "island";
pub const CSS_SHADOW_PAD_LOGICAL: u32 = 24;
const DEFAULT_EXPANDED_HEIGHT_LOGICAL: u32 = 220;
const EXPAND_ANIM_MS: u64 = 200;
const COLLAPSE_ANIM_MS: u64 = 230;
const CSS_COLLAPSE_SETTLE_MS: u64 = 260;
const RESIZE_ANIM_MS: u64 = 150;
const ANIM_TICK_MS: u64 = 8;

/// Coordinates pure `state_machine` transitions + `geometry` calculations and applies resulting
/// side effects on the main UI thread (smooth atomic HWND morph, focus capture/restore, DWM).
pub struct IslandController {
    state: Arc<Mutex<IslandState>>,
    prev_foreground_hwnd: Arc<Mutex<Option<isize>>>,
    anim_gen: Arc<AtomicU64>,
    dragging: Arc<AtomicBool>,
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
            anim_gen: Arc::new(AtomicU64::new(0)),
            dragging: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn current_state(&self) -> IslandState {
        *self.state.lock().unwrap()
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.load(Ordering::SeqCst)
    }

    /// Live horizontal drag preview while collapsed & unlocked, snapping smoothly to center (`0`)
    /// when within `±24px`. Returns the snapped logical offset.
    pub fn preview_drag_offset<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        settings: &IslandSettings,
        raw_offset_x: i32,
    ) -> i32 {
        if self.current_state() != IslandState::Collapsed || settings.position_locked {
            return settings.offset_x;
        }
        self.dragging.store(true, Ordering::SeqCst);
        let monitors = collect_monitors(app);
        let work_w_logical = select_monitor(&monitors, &settings.monitor, None)
            .map(|m| ((m.work_area.width as f64) / m.scale_factor.max(0.5)).round() as u32)
            .unwrap_or(1920);
        let snapped = crate::island::geometry::snap_offset_x(
            raw_offset_x,
            work_w_logical,
            settings.collapsed_width,
        );
        let mut preview_cfg = settings.clone();
        preview_cfg.offset_x = snapped;
        let app_clone = app.clone();
        let anim_gen = self.anim_gen.clone();
        let _ = app.run_on_main_thread(move || {
            anim_gen.fetch_add(1, Ordering::SeqCst);
            if let Some(hwnd) = island_hwnd(&app_clone) {
                win32::set_window_click_through(hwnd, false);
            }
            if let Some(rect) = compute_rect(&app_clone, &preview_cfg, false, None) {
                apply_window_rect(&app_clone, rect);
            }
        });
        snapped
    }

    pub fn end_drag(&self) {
        self.dragging.store(false, Ordering::SeqCst);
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
        let anim_gen = self.anim_gen.clone();
        let _ = app.run_on_main_thread(move || {
            apply_effects_on_ui_thread(
                &app_clone,
                &settings_clone,
                &state_arc,
                &prev_hwnd,
                &anim_gen,
                &effects,
            );
        });
    }

    pub fn reposition_collapsed<R: Runtime>(&self, app: &AppHandle<R>, settings: &IslandSettings) {
        if self.current_state() == IslandState::Collapsed {
            let app_clone = app.clone();
            let settings_clone = settings.clone();
            let anim_gen = self.anim_gen.clone();
            let _ = app.run_on_main_thread(move || {
                anim_gen.fetch_add(1, Ordering::SeqCst);
                if let Some(rect) = compute_rect(&app_clone, &settings_clone, false, None) {
                    apply_window_rect(&app_clone, rect);
                }
            });
        }
    }

    /// Smoothly glide the expanded native window height to tightly match measured content height.
    pub fn sync_expanded_height<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        settings: &IslandSettings,
        content_height_logical: u32,
    ) {
        if matches!(self.current_state(), IslandState::Expanded { .. }) {
            let app_clone = app.clone();
            let settings_clone = settings.clone();
            let anim_gen = self.anim_gen.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(target) =
                    compute_rect(&app_clone, &settings_clone, true, Some(content_height_logical))
                {
                    if settings_clone.backdrop == BackdropKind::None {
                        anim_gen.fetch_add(1, Ordering::SeqCst);
                        apply_window_rect(&app_clone, target);
                    } else {
                        animate_window_rect(
                            app_clone,
                            anim_gen,
                            target,
                            Duration::from_millis(RESIZE_ANIM_MS),
                            None,
                        );
                    }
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
    anim_gen: &Arc<AtomicU64>,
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
                anim_gen.fetch_add(1, Ordering::SeqCst);
                let _ = win.hide();
            }
            IslandEffect::ExpandHostWindow => {
                if let Some(hwnd) = own_hwnd {
                    win32::set_window_click_through(hwnd, false);
                    win32::set_window_no_activate(hwnd, false);
                }
                if !win.is_visible().unwrap_or(true) {
                    let _ = win.show();
                }
                if let Some(target) =
                    compute_rect(app, settings, true, Some(DEFAULT_EXPANDED_HEIGHT_LOGICAL))
                {
                    if settings.backdrop == BackdropKind::None {
                        // Transparent HWND resizes invisibly once; CSS drives the 120fps spring morph.
                        anim_gen.fetch_add(1, Ordering::SeqCst);
                        apply_window_rect(app, target);
                    } else {
                        animate_window_rect(
                            app.clone(),
                            anim_gen.clone(),
                            target,
                            Duration::from_millis(EXPAND_ANIM_MS),
                            None,
                        );
                    }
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
                if let Some(hwnd) = own_hwnd {
                    win32::set_window_no_activate(hwnd, true);
                }
                // Restore keyboard focus immediately on Esc/hotkey dismiss so typing resumes
                // without waiting for the visual collapse morph to finish.
                let should_restore = matches!(
                    *state_arc.lock().unwrap(),
                    IslandState::Collapsing {
                        restore_focus: true
                    }
                );
                if should_restore {
                    if let Some(prev) = prev_foreground_hwnd.lock().unwrap().take() {
                        win32::restore_foreground_window(prev);
                    }
                }
                let st_done = state_arc.clone();
                let prev_done = prev_foreground_hwnd.clone();
                let cfg_done = settings.clone();
                let gen_done = anim_gen.clone();
                let finish_collapse: Box<dyn FnOnce(&AppHandle<R>) + Send + 'static> =
                    Box::new(move |app_end| {
                        let cfg = IslandConfig {
                            hide_on_fullscreen: cfg_done.hide_on_fullscreen,
                        };
                        let done_effects = {
                            let mut st = st_done.lock().unwrap();
                            let (next, eff) =
                                step(cfg, *st, IslandInput::CollapseAnimationFinished);
                            *st = next;
                            eff
                        };
                        if !done_effects.is_empty() {
                            apply_effects_on_ui_thread(
                                app_end,
                                &cfg_done,
                                &st_done,
                                &prev_done,
                                &gen_done,
                                &done_effects,
                            );
                        }
                    });
                if settings.backdrop == BackdropKind::None {
                    // Let CSS finish the GPU collapse morph before shrinking the transparent HWND.
                    schedule_after_delay(
                        app.clone(),
                        anim_gen.clone(),
                        Duration::from_millis(CSS_COLLAPSE_SETTLE_MS),
                        finish_collapse,
                    );
                } else if let Some(target) = compute_rect(app, settings, false, None) {
                    animate_window_rect(
                        app.clone(),
                        anim_gen.clone(),
                        target,
                        Duration::from_millis(COLLAPSE_ANIM_MS),
                        Some(finish_collapse),
                    );
                }
            }
            IslandEffect::ShrinkHostToPill => {
                anim_gen.fetch_add(1, Ordering::SeqCst);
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

fn schedule_after_delay<R: Runtime>(
    app: AppHandle<R>,
    anim_gen: Arc<AtomicU64>,
    delay: Duration,
    on_done: Box<dyn FnOnce(&AppHandle<R>) + Send + 'static>,
) {
    let token = anim_gen.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        if anim_gen.load(Ordering::SeqCst) != token {
            return;
        }
        let app_final = app.clone();
        let gen_final = anim_gen.clone();
        let _ = app.run_on_main_thread(move || {
            if gen_final.load(Ordering::SeqCst) != token {
                return;
            }
            on_done(&app_final);
        });
    });
}

fn current_window_rect<R: Runtime>(app: &AppHandle<R>) -> Option<Rect> {
    if let Some(hwnd) = island_hwnd(app) {
        if let Some((x, y, width, height)) = win32::get_window_rect(hwnd) {
            return Some(Rect {
                x,
                y,
                width,
                height,
            });
        }
    }
    let win = app.get_webview_window(ISLAND_WINDOW_LABEL)?;
    let pos = win.outer_position().ok()?;
    let size = win.outer_size().ok()?;
    Some(Rect {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
    })
}

fn animate_window_rect<R: Runtime>(
    app: AppHandle<R>,
    anim_gen: Arc<AtomicU64>,
    target: Rect,
    duration: Duration,
    on_done: Option<Box<dyn FnOnce(&AppHandle<R>) + Send + 'static>>,
) {
    let token = anim_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(start) = current_window_rect(&app) else {
        apply_window_rect(&app, target);
        if let Some(cb) = on_done {
            cb(&app);
        }
        return;
    };
    if start == target || duration.is_zero() {
        apply_window_rect(&app, target);
        if let Some(cb) = on_done {
            cb(&app);
        }
        return;
    }

    std::thread::spawn(move || {
        let begin = Instant::now();
        let total = duration.as_secs_f64();
        let tick = Duration::from_millis(ANIM_TICK_MS);
        let mut last = start;

        loop {
            if anim_gen.load(Ordering::SeqCst) != token {
                return;
            }
            let elapsed = begin.elapsed().as_secs_f64();
            let raw_t = (elapsed / total).clamp(0.0, 1.0);
            let eased = ease_out_quart(raw_t);
            let frame = if raw_t >= 1.0 {
                target
            } else {
                lerp_rect(start, target, eased)
            };

            if frame != last {
                last = frame;
                let app_step = app.clone();
                let _ = app.run_on_main_thread(move || {
                    apply_window_rect(&app_step, frame);
                });
            }

            if raw_t >= 1.0 {
                break;
            }
            std::thread::sleep(tick);
        }

        if anim_gen.load(Ordering::SeqCst) != token {
            return;
        }
        let app_final = app.clone();
        let gen_final = anim_gen.clone();
        let _ = app.run_on_main_thread(move || {
            if gen_final.load(Ordering::SeqCst) != token {
                return;
            }
            apply_window_rect(&app_final, target);
            if let Some(cb) = on_done {
                cb(&app_final);
            }
        });
    });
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
        let pad = if settings.backdrop == BackdropKind::None {
            CSS_SHADOW_PAD_LOGICAL
        } else {
            0
        };
        let mut rect = expanded_host_rect(monitor, settings, pad);
        if let Some(h_log) = height_logical {
            let desired_phys = (((h_log + pad) as f64) * scale).round().max(100.0) as u32;
            rect.height = desired_phys.min(rect.height);
        }
        Some(rect)
    } else if settings.backdrop == BackdropKind::None {
        // Keep identical x & width as expanded host to eliminate 1-frame left/right twitch.
        Some(collapsed_host_rect(monitor, settings, CSS_SHADOW_PAD_LOGICAL))
    } else {
        Some(collapsed_pill_rect(monitor, settings))
    }
}

/// Exact physical-pixel hit-test rect of the visible collapsed pill (`268 x 30`), used by the
/// watcher to keep transparent side margins click-through while the pill itself stays clickable.
pub fn collapsed_pill_hit_rect<R: Runtime>(
    app: &AppHandle<R>,
    settings: &IslandSettings,
) -> Option<Rect> {
    let monitors = collect_monitors(app);
    let cursor = win32::cursor_pos();
    let monitor = select_monitor(&monitors, &settings.monitor, cursor)?;
    Some(collapsed_pill_rect(monitor, settings))
}

fn apply_window_rect<R: Runtime>(app: &AppHandle<R>, rect: Rect) {
    #[cfg(windows)]
    if let Some(hwnd) = island_hwnd(app) {
        win32::set_window_rect_atomic(hwnd, rect.x, rect.y, rect.width, rect.height);
        return;
    }
    if let Some(win) = app.get_webview_window(ISLAND_WINDOW_LABEL) {
        let _ = win.set_size(PhysicalSize::new(rect.width, rect.height));
        let _ = win.set_position(PhysicalPosition::new(rect.x, rect.y));
    }
}
