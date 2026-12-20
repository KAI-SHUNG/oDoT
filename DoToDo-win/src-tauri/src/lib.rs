pub mod commands;
pub mod core;
pub mod hotkeys;
pub mod island;
pub mod settings;
pub mod state;
pub mod tray;
pub mod windows;

use crate::core::api::HttpApiClient;
use crate::core::cache::SqliteCacheStore;
use crate::core::credential::KeyringCredentialStore;
use crate::core::sse::{SseSignal, run_sse_loop};
use crate::core::store::{ConnStatus, StoreDelta, StoreSnapshot};
use crate::core::sync::{DesktopNotificationPayload, UiEventSink};
use crate::hotkeys::{HotkeyAction, HotkeyManager, TauriHotkeyRegistrar};
use crate::island::state_machine::IslandInput;
use crate::settings::{default_cache_path, default_settings_path, load_settings_or_default};
use crate::state::AppState;
use crate::tray::setup_tray;
use crate::windows::{create_app_windows, show_main_window, toggle_main_window};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::{Notify, watch};

struct TauriEventSink<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> UiEventSink for TauriEventSink<R> {
    fn emit_snapshot(&self, snapshot: &StoreSnapshot) {
        let _ = self.app.emit("store://snapshot", snapshot);
    }

    fn emit_delta(&self, delta: &StoreDelta) {
        let _ = self.app.emit("store://delta", delta);
    }

    fn emit_conn_status(&self, status: ConnStatus) {
        let _ = self.app.emit("conn://status", status);
    }

    fn emit_auth_expired(&self) {
        let _ = self.app.emit("auth://expired", ());
        show_main_window(&self.app);
    }

    fn emit_notification(&self, payload: &DesktopNotificationPayload) {
        let _ = self.app.emit("notify://desktop", payload);
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            let settings_path = default_settings_path();
            let initial_settings = load_settings_or_default(&settings_path).unwrap_or_default();

            let cache_path = default_cache_path();
            let cache: Arc<dyn crate::core::cache::CacheStore> = match SqliteCacheStore::open(&cache_path) {
                Ok(c) => Arc::new(c),
                Err(err) => {
                    tracing::warn!("falling back to in-memory cache: {err}");
                    Arc::new(SqliteCacheStore::open_in_memory().expect("in-memory sqlite"))
                }
            };

            let api: Arc<dyn crate::core::api::ApiClient> = Arc::new(HttpApiClient::new());
            let creds: Arc<dyn crate::core::credential::CredentialStore> =
                Arc::new(KeyringCredentialStore);
            let events: Arc<dyn UiEventSink> = Arc::new(TauriEventSink {
                app: handle.clone(),
            });

            let hk_handle = handle.clone();
            let registrar = Arc::new(TauriHotkeyRegistrar::new(
                handle.clone(),
                Arc::new(move |action| match action {
                    HotkeyAction::IslandToggle => {
                        if let Some(st) = hk_handle.try_state::<AppState>() {
                            let cfg = st.settings().island;
                            st.island()
                                .dispatch(&hk_handle, &cfg, IslandInput::HotkeyToggle);
                        }
                    }
                    HotkeyAction::MainToggle => toggle_main_window(&hk_handle),
                }),
            ));
            let hotkey_manager = HotkeyManager::new(registrar);

            let sse_wake = Arc::new(Notify::new());
            let (shutdown_tx, shutdown_rx) = watch::channel(false);

            let state = AppState::new(
                settings_path,
                initial_settings.clone(),
                api.clone(),
                creds,
                cache,
                events,
                hotkey_manager,
                sse_wake.clone(),
                shutdown_tx,
            );

            let logged_in = state.bootstrap_from_disk();

            // Create silent tray + dual windows (`island` always visible, `main` silent unless first login).
            let tray_handles = setup_tray(&handle, &initial_settings)?;
            let settings_handle = handle.clone();
            state.set_settings_hook(Arc::new(move |updated| {
                tray_handles.sync_from_settings(updated);
                let _ = settings_handle.emit("settings://changed", updated);
            }));

            create_app_windows(&handle, &initial_settings, !logged_in)?;

            for err in state.register_initial_hotkeys() {
                tracing::warn!("initial global hotkey registration warning: {err}");
            }

            let sync_svc = state.sync_service();
            app.manage(state);

            // Spawn low-frequency fullscreen watcher for Dynamic Island hide_on_fullscreen.
            let watcher_handle = handle.clone();
            let watcher_shutdown = shutdown_rx.clone();
            tauri::async_runtime::spawn(async move {
                crate::island::watcher::run_fullscreen_watcher(watcher_handle, watcher_shutdown)
                    .await;
            });

            // Spawn background SSE & initial sync loop on Tauri's async runtime.
            tauri::async_runtime::spawn(async move {
                if logged_in {
                    let _ = sync_svc.sync_once().await;
                }
                let sync_for_sse = sync_svc.clone();
                run_sse_loop(api, sse_wake, shutdown_rx, move |signal| {
                    let svc = sync_for_sse.clone();
                    async move {
                        match signal {
                            SseSignal::Event(ev) => svc.handle_sse_event(ev).await,
                            SseSignal::Disconnected => svc.handle_disconnected(),
                            SseSignal::Unauthorized => svc.handle_auth_expired(),
                        }
                    }
                })
                .await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::auth::auth_status,
            commands::auth::auth_login,
            commands::auth::auth_logout,
            commands::items::store_snapshot,
            commands::items::item_get,
            commands::items::item_create,
            commands::items::item_quick,
            commands::items::item_update,
            commands::items::item_complete,
            commands::items::item_reopen,
            commands::items::item_delete,
            commands::items::item_restore,
            commands::items::item_move,
            commands::items::history_undo,
            commands::items::history_redo,
            commands::settings::local_settings_get,
            commands::settings::local_settings_set,
            commands::settings::hotkey_record_test,
            commands::island::island_expand,
            commands::island::island_collapse,
            commands::island::island_blur,
            commands::island::island_collapsed,
            commands::island::island_set_expanded_height,
            commands::island::island_set_composing,
            commands::island::island_drag_move,
            commands::island::island_drag_end,
            commands::island::main_toggle,
            commands::island::main_open_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running DoToDo-win");
}
