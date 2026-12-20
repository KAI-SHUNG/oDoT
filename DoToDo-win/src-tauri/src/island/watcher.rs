use crate::island::ISLAND_WINDOW_LABEL;
use crate::island::state_machine::IslandInput;
use crate::island::win32;
use crate::state::AppState;
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::watch;

const FULLSCREEN_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Low-frequency background watcher notifying `IslandController` when a fullscreen game/video
/// enters or leaves the foreground. Emits only on transitions; exits cleanly on `shutdown`.
pub async fn run_fullscreen_watcher<R: Runtime>(
    app: AppHandle<R>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut last_fullscreen = false;
    loop {
        if *shutdown.borrow() {
            break;
        }
        let exclude = app
            .get_webview_window(ISLAND_WINDOW_LABEL)
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize);
        let is_fs = win32::foreground_is_fullscreen(exclude);
        if is_fs != last_fullscreen {
            last_fullscreen = is_fs;
            if let Some(state) = app.try_state::<AppState>() {
                let cfg = state.settings().island;
                state
                    .island()
                    .dispatch(&app, &cfg, IslandInput::FullscreenChanged(is_fs));
            }
        }

        tokio::select! {
            _ = tokio::time::sleep(FULLSCREEN_POLL_INTERVAL) => {}
            _ = shutdown.changed() => break,
        }
    }
}
