#[cfg(windows)]
use crate::island::state_machine::{IslandInput, IslandState};
#[cfg(windows)]
use crate::island::{ISLAND_WINDOW_LABEL, collapsed_pill_hit_rect, win32};
#[cfg(windows)]
use crate::state::AppState;
#[cfg(windows)]
use std::time::Duration;
use tauri::{AppHandle, Runtime};
#[cfg(windows)]
use tauri::Manager;
use tokio::sync::watch;

#[cfg(windows)]
const HIT_POLL_INTERVAL: Duration = Duration::from_millis(32);
#[cfg(windows)]
const FULLSCREEN_POLL_STRIDE: u32 = 16; // ~512ms

/// Lightweight background watcher driving two Dynamic Island behaviors on Windows:
/// 1. Transparent side-strip click-through while collapsed, keeping the fixed-width host
///    zero-jitter while passing mouse clicks outside the 268x30 pill straight through.
/// 2. Fullscreen game/video auto-hide detection (~500ms stride).
#[cfg(windows)]
pub async fn run_fullscreen_watcher<R: Runtime>(
    app: AppHandle<R>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut last_fullscreen = false;
    let mut last_click_through = true;
    let mut tick: u32 = 0;

    loop {
        if *shutdown.borrow() {
            break;
        }

        let hwnd_opt = app
            .get_webview_window(ISLAND_WINDOW_LABEL)
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize);

        if let (Some(hwnd), Some(state)) = (hwnd_opt, app.try_state::<AppState>()) {
            let cfg = state.settings().island;
            let cur_state = state.island().current_state();

            let want_click_through =
                if cur_state == IslandState::Collapsed && !state.island().is_dragging() {
                    let cursor = win32::cursor_pos();
                    let mut hit_cfg = cfg.clone();
                    hit_cfg.collapsed_width = state.island().effective_collapsed_width(&cfg);
                    let pill = collapsed_pill_hit_rect(&app, &hit_cfg);
                    let over_pill = matches!(
                        (cursor, pill),
                        (Some((cx, cy)), Some(rect)) if rect.contains_point(cx, cy)
                    );
                    !over_pill
                } else {
                    false
                };

            if want_click_through != last_click_through {
                last_click_through = want_click_through;
                let _ = app.run_on_main_thread(move || {
                    win32::set_window_click_through(hwnd, want_click_through);
                });
            }

            if tick % FULLSCREEN_POLL_STRIDE == 0 {
                let is_fs = win32::foreground_is_fullscreen(Some(hwnd));
                if is_fs != last_fullscreen {
                    last_fullscreen = is_fs;
                    state
                        .island()
                        .dispatch(&app, &cfg, IslandInput::FullscreenChanged(is_fs));
                }
            }
        }

        tick = tick.wrapping_add(1);
        tokio::select! {
            _ = tokio::time::sleep(HIT_POLL_INTERVAL) => {}
            _ = shutdown.changed() => break,
        }
    }
}

/// Non-Windows targets do not poll Win32 HWNDs; wait cleanly for shutdown.
#[cfg(not(windows))]
pub async fn run_fullscreen_watcher<R: Runtime>(
    _app: AppHandle<R>,
    mut shutdown: watch::Receiver<bool>,
) {
    if !*shutdown.borrow() {
        let _ = shutdown.changed().await;
    }
}
