pub mod autostart;
pub mod commands;
pub mod core;
pub mod hotkeys;
pub mod island;
pub mod notify;
pub mod platform;
pub mod settings;
pub mod settings_service;
pub mod single_instance;
pub mod state;
pub mod tray;
pub mod windows;

use crate::core::api::HttpApiClient;
use crate::core::cache::SqliteCacheStore;
use crate::core::credential::KeyringCredentialStore;
use crate::core::local_scheduler::run_local_scheduler;
use crate::core::local_store::{LocalStore, SqliteLocalStore};
use crate::core::sse::{SseSignal, run_sse_loop};
use crate::core::store::{ConnStatus, StoreDelta, StoreSnapshot};
use crate::core::sync::UiEventSink;
use crate::hotkeys::{HotkeyAction, HotkeyManager, TauriHotkeyRegistrar};
use crate::island::state_machine::IslandInput;
use crate::notify::toast::WinToastNotifier;
use crate::notify::{Notifier, ToastAction};
use crate::settings::{
    AppMode, default_cache_path, default_local_db_path, default_settings_path, ensure_device_id,
    load_settings_or_default, save_settings_atomic,
};
use crate::single_instance::{SingleInstanceGuard, WakeCommand};
use crate::state::AppState;
use crate::tray::{TrayHandles, setup_tray};
use crate::windows::{
    MAIN_WINDOW_LABEL, create_app_windows, should_hide_main_on_close, should_open_main_on_start,
    show_main_window, toggle_main_window,
};
use client_core::{
    CalendarSnapshot, ItemAction, NavigationAction, ToastDisplayOutcome,
    resolve_notification_interaction,
};
use protocol::{AckAction, NotificationPayload};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::{Notify, mpsc, watch};

struct TauriEventSink<R: Runtime> {
    app: AppHandle<R>,
    notifier: Arc<dyn Notifier>,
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

    fn emit_calendar(&self, calendar: &CalendarSnapshot) {
        let _ = self.app.emit("calendar://tick", calendar);
    }

    fn emit_auth_expired(&self) {
        let _ = self.app.emit("auth://expired", ());
        show_main_window(&self.app);
    }

    fn emit_notification(&self, payload: &NotificationPayload) {
        let _ = self.app.emit("notify://desktop", payload);

        let Some(state) = self.app.try_state::<AppState>() else {
            return;
        };
        let notify_cfg = state.settings().notify;
        let outcome = if !notify_cfg.toast {
            tracing::info!(
                notification_id = %payload.notification_id,
                is_test = payload.is_test,
                "native toast display skipped: desktop toast disabled in local settings"
            );
            ToastDisplayOutcome::DisabledInSettings
        } else if let Err(err) = self.notifier.show(payload, notify_cfg.sound) {
            tracing::warn!(
                notification_id = %payload.notification_id,
                is_test = payload.is_test,
                error = %err,
                "native toast display failed"
            );
            ToastDisplayOutcome::ShowFailed(err)
        } else {
            tracing::debug!(
                notification_id = %payload.notification_id,
                is_test = payload.is_test,
                "native toast shown"
            );
            ToastDisplayOutcome::Shown
        };

        if !payload.requires_ack() || state.mode() != AppMode::Remote {
            return;
        }

        let ack_action = outcome.ack_action();
        let app_ack = self.app.clone();
        let nid = payload.notification_id;
        tauri::async_runtime::spawn(async move {
            if let Some(st) = app_ack.try_state::<AppState>() {
                st.ack_notification(nid, ack_action).await;
            }
        });
    }

    fn dismiss_notification(&self, id: protocol::NotificationId) {
        let app_ack = self.app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(st) = app_ack.try_state::<AppState>() {
                st.ack_notification(id, AckAction::Dismissed).await;
            }
        });
    }
}

pub fn run() {
    let Some(mut instance_guard) = SingleInstanceGuard::acquire() else {
        return;
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(move |app| {
            let handle = app.handle().clone();
            let wake_handle = handle.clone();
            instance_guard.spawn_wake_listener(move |cmd| match cmd {
                WakeCommand::ShowMain => show_main_window(&wake_handle),
                WakeCommand::ToggleMain => toggle_main_window(&wake_handle),
                WakeCommand::ToggleIsland => {
                    if let Some(st) = wake_handle.try_state::<AppState>() {
                        if crate::platform::platform_capabilities().island_supported {
                            let cfg = st.settings().island;
                            st.island()
                                .dispatch(&wake_handle, &cfg, IslandInput::HotkeyToggle);
                        } else {
                            toggle_main_window(&wake_handle);
                        }
                    }
                }
            });
            // Keep the single-instance guard alive for the entire Tauri process lifetime.
            app.manage(std::sync::Mutex::new(Some(instance_guard)));
            let settings_path = default_settings_path();
            let mut initial_settings = load_settings_or_default(&settings_path).unwrap_or_default();
            if ensure_device_id(&mut initial_settings)
                && let Err(err) = save_settings_atomic(&settings_path, &initial_settings)
            {
                tracing::debug!("failed to persist newly generated device_id: {err}");
            }

            if let Err(err) = autostart::sync_autostart(initial_settings.startup.autostart) {
                tracing::debug!("initial autostart sync skipped: {err}");
            }

            let cache_path = default_cache_path();
            let cache: Arc<dyn crate::core::cache::CacheStore> =
                match SqliteCacheStore::open(&cache_path) {
                    Ok(c) => Arc::new(c),
                    Err(err) => {
                        tracing::warn!("falling back to in-memory cache: {err}");
                        Arc::new(SqliteCacheStore::open_in_memory().expect("in-memory sqlite"))
                    }
                };

            let local_db_path = default_local_db_path();
            let local_store: Arc<dyn LocalStore> = match SqliteLocalStore::open(&local_db_path) {
                Ok(s) => Arc::new(s),
                Err(err) => {
                    tracing::warn!("falling back to in-memory local store: {err}");
                    Arc::new(SqliteLocalStore::open_in_memory().expect("in-memory local sqlite"))
                }
            };

            let (toast_tx, mut toast_rx) = mpsc::unbounded_channel::<ToastAction>();
            let notifier: Arc<dyn Notifier> = Arc::new(WinToastNotifier::new(toast_tx));

            let api: Arc<dyn crate::core::api::ApiClient> = Arc::new(HttpApiClient::new());
            let creds: Arc<dyn crate::core::credential::CredentialStore> =
                Arc::new(KeyringCredentialStore);
            let events: Arc<dyn UiEventSink> = Arc::new(TauriEventSink {
                app: handle.clone(),
                notifier,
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
            let local_wake = Arc::new(Notify::new());
            let (shutdown_tx, shutdown_rx) = watch::channel(false);

            let state = AppState::new(
                settings_path,
                initial_settings.clone(),
                api.clone(),
                creds,
                cache,
                local_store.clone(),
                events.clone(),
                hotkey_manager,
                sse_wake.clone(),
                local_wake.clone(),
                shutdown_tx,
            );

            let workspace_ready = state.bootstrap_from_disk();
            let startup_mode = state.mode();
            let session_for_sched = state.session_service();

            // Create silent tray + dual windows (`island` always visible when supported, `main`
            // opens on first login, when tray is unavailable, or on manual launch without island).
            let tray_handles = match setup_tray(&handle, &initial_settings) {
                Ok(h) => h,
                Err(err) => {
                    tracing::warn!("system tray initialization failed, continuing without tray: {err}");
                    TrayHandles::disabled()
                }
            };
            let tray_available = tray_handles.is_available();
            let island_supported = crate::platform::platform_capabilities().island_supported;
            let launched_silently = std::env::args().skip(1).any(|arg| arg == "--silent");
            let open_main_on_start = should_open_main_on_start(
                workspace_ready,
                tray_available,
                island_supported,
                launched_silently,
            );
            let hide_main_on_close = should_hide_main_on_close(tray_available, island_supported);
            app.manage(tray_handles.clone());
            let settings_handle = handle.clone();
            let tray_for_hook = tray_handles.clone();
            state.set_settings_hook(Arc::new(move |updated| {
                tray_for_hook.sync_from_settings(updated);
                if let Err(err) = autostart::sync_autostart(updated.startup.autostart) {
                    tracing::debug!("autostart sync warning: {err}");
                }
                let _ = settings_handle.emit("settings://changed", updated);
            }));

            for err in state.register_initial_hotkeys() {
                tracing::warn!("initial global hotkey registration warning: {err}");
            }

            let sync_svc = state.sync_service();
            // Register AppState BEFORE creating WebViews so early `store_snapshot` /
            // `local_settings_get` IPC calls from `island` or `main` never hit "state not managed".
            app.manage(state);

            create_app_windows(&handle, &initial_settings, open_main_on_start, hide_main_on_close)?;

            // Spawn standalone local reminder scheduler (active only in AppMode::Local).
            let local_sched_shutdown = shutdown_rx.clone();
            tauri::async_runtime::spawn(async move {
                run_local_scheduler(
                    local_store,
                    move || session_for_sched.mode(),
                    events,
                    local_wake,
                    local_sched_shutdown,
                )
                .await;
            });

            // Handle interactive Windows Toast callbacks (Complete / Snooze 10m / Open item).
            let toast_handle = handle.clone();
            let mut toast_shutdown = shutdown_rx.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::select! {
                        Some(action) = toast_rx.recv() => {
                            handle_toast_action(&toast_handle, action).await;
                        }
                        _ = toast_shutdown.changed() => break,
                    }
                }
            });

            // Spawn low-frequency cursor hit-test & fullscreen watcher for Dynamic Island.
            let watcher_handle = handle.clone();
            let watcher_shutdown = shutdown_rx.clone();
            tauri::async_runtime::spawn(async move {
                crate::island::watcher::run_fullscreen_watcher(watcher_handle, watcher_shutdown)
                    .await;
            });

            // Spawn background SSE, calendar rollover & initial sync loop on Tauri's async runtime.
            let cal_sync = sync_svc.clone();
            let mut cal_shutdown = shutdown_rx.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let delay_ms = cal_sync.check_calendar_refresh().min(60_000);
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_millis(delay_ms)) => {}
                        _ = cal_shutdown.changed() => break,
                    }
                }
            });

            // Delayed silent background update check (24h throttled, opt-out via settings or env).
            let upd_handle = handle.clone();
            let tray_for_upd = tray_handles.clone();
            let mut upd_shutdown = shutdown_rx.clone();
            tauri::async_runtime::spawn(async move {
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_secs(20)) => {}
                    _ = upd_shutdown.changed() => return,
                }
                let Some(st) = upd_handle.try_state::<AppState>() else {
                    return;
                };
                let upd_cfg = st.settings().update;
                if !crate::core::updater::should_run_auto_check(&upd_cfg) {
                    return;
                }
                let policy = crate::core::updater::policy_from_settings(&upd_cfg);
                match crate::core::updater::check_for_update(
                    env!("CARGO_PKG_VERSION"),
                    crate::core::updater::DEFAULT_GITHUB_REPO,
                    &policy,
                    true,
                )
                .await
                {
                    Ok(res) => {
                        st.record_update_checked(crate::core::updater::now_epoch_secs());
                        if res.has_update {
                            st.set_cached_update(Some(res.clone()));
                            tray_for_upd.set_update_available(Some(&res.latest_version));
                            let _ = upd_handle.emit_to(
                                MAIN_WINDOW_LABEL,
                                desktop_ipc_types::EVENT_UPDATE_AVAILABLE,
                                &Some(res),
                            );
                        }
                    }
                    Err(err) => {
                        tracing::debug!("background update check skipped: {err}");
                    }
                }
            });

            let sync_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                if workspace_ready && startup_mode == AppMode::Remote {
                    if let Some(st) = sync_handle.try_state::<AppState>() {
                        let _ = st.ensure_desktop_channel().await;
                    }
                    let _ = sync_svc.refresh_settings().await;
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
            commands::auth::auth_enter_local,
            commands::auth::auth_login,
            commands::auth::auth_connect_server,
            commands::auth::auth_logout,
            commands::auth::local_backup_export,
            commands::auth::local_backup_import,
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
            commands::settings::platform_capabilities,
            commands::settings::app_check_update,
            commands::settings::app_cached_update,
            commands::settings::app_ignore_update,
            commands::settings::app_open_external_url,
            commands::settings::local_settings_get,
            commands::settings::local_settings_set,
            commands::settings::hotkey_record_test,
            commands::island::island_expand,
            commands::island::island_collapse,
            commands::island::island_blur,
            commands::island::island_collapsed,
            commands::island::island_set_expanded_height,
            commands::island::island_set_pill_width,
            commands::island::island_set_composing,
            commands::island::island_drag_move,
            commands::island::island_drag_end,
            commands::island::open_web,
            commands::island::main_toggle,
            commands::island::main_open_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running apps/desktop");
}

async fn handle_toast_action<R: Runtime>(app: &AppHandle<R>, action: ToastAction) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let effect = resolve_notification_interaction(action);

    if let Some((ItemAction::SetCompleted { id, completed }, _origin)) = effect.item_action {
        match state.set_item_completed(id, completed).await {
            Ok(_) => tracing::debug!(%id, completed, "toast item completion committed"),
            Err(err) => tracing::warn!(%id, completed, error = %err, "toast item completion failed"),
        }
    }

    if let Some((nid, minutes)) = effect.snooze {
        state.snooze_notification(nid, minutes).await;
    }

    if let Some(nav) = effect.navigation {
        show_main_window(app);
        match nav {
            NavigationAction::OpenItem { id } => {
                let _ = app.emit_to(MAIN_WINDOW_LABEL, "nav://item", id);
            }
            NavigationAction::Home => {
                let _ = app.emit_to(MAIN_WINDOW_LABEL, "nav://home", ());
            }
            _ => {}
        }
    }

    if let Some((nid, ack_action)) = effect.ack {
        state.ack_notification(nid, ack_action).await;
    }
}
