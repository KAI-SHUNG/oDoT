use crate::services::{SettingsService, SyncError, SyncGateway};
use crate::store::AppStore;
use client_core::{
    SyncErrorDirective, SyncFailure, SyncFlightCoalescer, SyncLoopState, SyncPageConfig,
    SyncPageDirective, SyncSessionEpoch,
};
use leptos::prelude::*;
use protocol::Timestamp;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use ui::ConnState;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

struct ActiveSse {
    es: web_sys::EventSource,
    _on_open: Closure<dyn FnMut(web_sys::Event)>,
    _on_changed: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _on_settings_changed: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _on_session_revoked: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for ActiveSse {
    fn drop(&mut self) {
        self.es.close();
    }
}

struct LifecycleGuards {
    window: web_sys::Window,
    document: Option<web_sys::Document>,
    on_visibility: Option<Closure<dyn FnMut(web_sys::Event)>>,
    on_pageshow: Closure<dyn FnMut(web_sys::Event)>,
    on_online: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for LifecycleGuards {
    fn drop(&mut self) {
        if let (Some(doc), Some(cb)) = (&self.document, &self.on_visibility) {
            let _ = doc.remove_event_listener_with_callback(
                "visibilitychange",
                cb.as_ref().unchecked_ref(),
            );
        }
        let _ = self.window.remove_event_listener_with_callback(
            "pageshow",
            self.on_pageshow.as_ref().unchecked_ref(),
        );
        let _ = self.window.remove_event_listener_with_callback(
            "online",
            self.on_online.as_ref().unchecked_ref(),
        );
    }
}

fn to_sync_failure(err: &SyncError) -> SyncFailure {
    match err {
        SyncError::Unauthorized => SyncFailure::Unauthorized,
        SyncError::ResyncRequired => SyncFailure::ResyncRequired,
        SyncError::RateLimited(secs) => SyncFailure::RateLimited {
            retry_after_secs: *secs,
        },
        SyncError::Other(e) => SyncFailure::Transient(e.to_string()),
    }
}

/// Manages incremental sync, midnight calendar ticks, and SSE lifecycle (connection ownership,
/// listener cleanup, single-flight sync coalescing, browser wake-up hooks, exponential backoff
/// reconnection with fresh tickets, and session-generation isolation on logout).
#[derive(Clone)]
pub struct SyncController {
    active: Rc<RefCell<Option<ActiveSse>>>,
    lifecycle: Rc<RefCell<Option<LifecycleGuards>>>,
    epoch: Rc<Cell<SyncSessionEpoch>>,
    backoff_attempt: Rc<Cell<u32>>,
    coalescer: Rc<Cell<SyncFlightCoalescer>>,
}

impl SyncController {
    pub fn new() -> Self {
        Self {
            active: Rc::new(RefCell::new(None)),
            lifecycle: Rc::new(RefCell::new(None)),
            epoch: Rc::new(Cell::new(SyncSessionEpoch::default())),
            backoff_attempt: Rc::new(Cell::new(0)),
            coalescer: Rc::new(Cell::new(SyncFlightCoalescer::default())),
        }
    }

    pub fn current_epoch(&self) -> u64 {
        self.epoch.get().current()
    }

    fn is_epoch_current(&self, captured: u64) -> bool {
        self.epoch.get().is_current(captured)
    }

    /// Close any open SSE connection, detach browser lifecycle listeners, advance session epoch
    /// so in-flight responses are discarded, and cancel pending reconnect/calendar timers.
    pub fn disconnect(&self) {
        let mut ep = self.epoch.get();
        ep.advance();
        self.epoch.set(ep);
        self.backoff_attempt.set(0);
        let mut c = self.coalescer.get();
        c.reset();
        self.coalescer.set(c);
        self.active.borrow_mut().take();
        self.lifecycle.borrow_mut().take();
    }

    /// Perform paginated incremental sync using shared `client_core::SyncLoopState`,
    /// falling back to a single 410 remote-mirror reset and calibrating business clock.
    pub async fn run_sync(gateway: &dyn SyncGateway, store: AppStore) -> Result<(), SyncError> {
        Self::run_sync_guarded(gateway, store, || true).await
    }

    async fn run_sync_guarded<F>(
        gateway: &dyn SyncGateway,
        store: AppStore,
        is_current: F,
    ) -> Result<(), SyncError>
    where
        F: Fn() -> bool,
    {
        if !is_current() {
            return Ok(());
        }
        store.conn.set(ConnState::Syncing);
        let mut loop_state =
            SyncLoopState::new(store.rev.get_untracked(), SyncPageConfig::default());

        loop {
            let since = loop_state.next_since();
            let limit = loop_state.page_limit();
            match gateway.sync(since, Some(limit)).await {
                Ok(resp) => {
                    if !is_current() {
                        return Ok(());
                    }
                    let next_rev = resp.next_rev;
                    let has_more = resp.has_more;
                    store.apply_changes(resp.changes, next_rev);
                    store.calibrate_clock(resp.server_time, Timestamp::now());

                    match loop_state.on_page_ok(next_rev, has_more) {
                        SyncPageDirective::Continue { .. } => continue,
                        SyncPageDirective::Done => {
                            store.conn.set(ConnState::Connected);
                            return Ok(());
                        }
                        SyncPageDirective::PausedAtPageLimit { .. } => {
                            // Explicitly remain in Syncing rather than falsely claiming full convergence.
                            store.conn.set(ConnState::Syncing);
                            return Ok(());
                        }
                    }
                }
                Err(err) => {
                    if !is_current() {
                        return Ok(());
                    }
                    let failure = to_sync_failure(&err);
                    match loop_state.on_error(&failure) {
                        SyncErrorDirective::FullResetAndRetry => {
                            store.clear_remote_mirror();
                            continue;
                        }
                        SyncErrorDirective::AuthExpired => {
                            store.conn.set(ConnState::Offline);
                            return Err(SyncError::Unauthorized);
                        }
                        SyncErrorDirective::RetryAfter { secs } => {
                            store.conn.set(ConnState::Offline);
                            return Err(SyncError::RateLimited(secs));
                        }
                        SyncErrorDirective::AbortResyncLoop => {
                            store.conn.set(ConnState::Offline);
                            return Err(SyncError::ResyncRequired);
                        }
                        SyncErrorDirective::Offline(_) => {
                            store.conn.set(ConnState::Offline);
                            return Err(err);
                        }
                    }
                }
            }
        }
    }

    /// Trigger a coalesced single-flight incremental sync; invokes `on_session_revoked` on 401.
    pub fn trigger_sync(
        &self,
        epoch: u64,
        gateway: Arc<dyn SyncGateway>,
        store: AppStore,
        on_session_revoked: Callback<()>,
    ) {
        if !self.is_epoch_current(epoch) {
            return;
        }
        let mut c = self.coalescer.get();
        let started = c.try_start();
        self.coalescer.set(c);
        if !started {
            return;
        }

        let ctrl = self.clone();
        wasm_bindgen_futures::spawn_local(async move {
            loop {
                if !ctrl.is_epoch_current(epoch) {
                    let mut c = ctrl.coalescer.get();
                    c.reset();
                    ctrl.coalescer.set(c);
                    break;
                }
                let ctrl_check = ctrl.clone();
                match SyncController::run_sync_guarded(gateway.as_ref(), store, move || {
                    ctrl_check.is_epoch_current(epoch)
                })
                .await
                {
                    Err(SyncError::Unauthorized) if ctrl.is_epoch_current(epoch) => {
                        let mut c = ctrl.coalescer.get();
                        c.reset();
                        ctrl.coalescer.set(c);
                        on_session_revoked.run(());
                        break;
                    }
                    Err(SyncError::RateLimited(secs)) if ctrl.is_epoch_current(epoch) => {
                        let mut c = ctrl.coalescer.get();
                        c.reset();
                        ctrl.coalescer.set(c);
                        let ctrl2 = ctrl.clone();
                        let gw2 = gateway.clone();
                        set_timeout(
                            move || {
                                ctrl2.trigger_sync(epoch, gw2, store, on_session_revoked);
                            },
                            Duration::from_secs(secs.min(300)),
                        );
                        break;
                    }
                    _ => {}
                }

                let mut c = ctrl.coalescer.get();
                let run_again = c.finish_round();
                ctrl.coalescer.set(c);
                if !run_again {
                    break;
                }
            }
        });
    }

    /// Open a managed SSE connection (replacing any previous one) with automatic reconnect,
    /// midnight/overdue calendar boundary timers, and browser wake-up listeners.
    pub fn connect(
        &self,
        gateway: Arc<dyn SyncGateway>,
        settings: SettingsService,
        store: AppStore,
        on_session_revoked: Callback<()>,
    ) {
        self.disconnect();
        let epoch = self.current_epoch();
        self.install_lifecycle_hooks(
            epoch,
            gateway.clone(),
            settings.clone(),
            store,
            on_session_revoked,
        );
        self.schedule_calendar_tick(epoch, store);
        let ctrl = self.clone();
        wasm_bindgen_futures::spawn_local(async move {
            ctrl.connect_attempt(epoch, gateway, settings, store, on_session_revoked)
                .await;
        });
    }

    /// Schedule a self-rescheduling timer at the exact next business-timezone midnight or
    /// overdue/event-end boundary so views roll over automatically even completely offline.
    fn schedule_calendar_tick(&self, epoch: u64, store: AppStore) {
        let delay_ms = store.next_refresh_delay_ms(Timestamp::now());
        let ctrl = self.clone();
        set_timeout(
            move || {
                if !ctrl.is_epoch_current(epoch) {
                    return;
                }
                store.refresh_calendar(Timestamp::now());
                ctrl.schedule_calendar_tick(epoch, store);
            },
            Duration::from_millis(delay_ms),
        );
    }

    fn install_lifecycle_hooks(
        &self,
        epoch: u64,
        gateway: Arc<dyn SyncGateway>,
        settings: SettingsService,
        store: AppStore,
        on_session_revoked: Callback<()>,
    ) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let document = window.document();

        let make_resume = |ctrl: SyncController,
                           gw: Arc<dyn SyncGateway>,
                           svc: SettingsService| {
            move || {
                if !ctrl.is_epoch_current(epoch) {
                    return;
                }
                // Immediately refresh calendar boundaries even before network responds (offline midnight!).
                store.refresh_calendar(Timestamp::now());
                ctrl.trigger_sync(epoch, gw.clone(), store, on_session_revoked);
                if ctrl.active.borrow().is_none() {
                    ctrl.backoff_attempt.set(0);
                    let ctrl2 = ctrl.clone();
                    let gw2 = gw.clone();
                    let svc2 = svc.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        ctrl2
                            .connect_attempt(epoch, gw2, svc2, store, on_session_revoked)
                            .await;
                    });
                }
            }
        };

        let on_visibility = document.as_ref().map(|doc| {
            let doc_clone = doc.clone();
            let resume = make_resume(self.clone(), gateway.clone(), settings.clone());
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev| {
                if doc_clone.visibility_state() == web_sys::VisibilityState::Visible {
                    resume();
                }
            });
            let _ = doc.add_event_listener_with_callback(
                "visibilitychange",
                cb.as_ref().unchecked_ref(),
            );
            cb
        });

        let resume_pageshow = make_resume(self.clone(), gateway.clone(), settings.clone());
        let on_pageshow = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev| {
            resume_pageshow();
        });
        let _ = window
            .add_event_listener_with_callback("pageshow", on_pageshow.as_ref().unchecked_ref());

        let resume_online = make_resume(self.clone(), gateway, settings);
        let on_online = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev| {
            resume_online();
        });
        let _ =
            window.add_event_listener_with_callback("online", on_online.as_ref().unchecked_ref());

        *self.lifecycle.borrow_mut() = Some(LifecycleGuards {
            window,
            document,
            on_visibility,
            on_pageshow,
            on_online,
        });
    }

    async fn connect_attempt(
        self,
        epoch: u64,
        gateway: Arc<dyn SyncGateway>,
        settings: SettingsService,
        store: AppStore,
        on_session_revoked: Callback<()>,
    ) {
        if !self.is_epoch_current(epoch) {
            return;
        }

        let ticket = match gateway.events_ticket().await {
            Ok(t) => t,
            Err(ui::UiError::Unauthorized) => {
                if self.is_epoch_current(epoch) {
                    on_session_revoked.run(());
                }
                return;
            }
            Err(_) => {
                if self.is_epoch_current(epoch) {
                    store.conn.set(ConnState::Offline);
                    self.schedule_reconnect(epoch, gateway, settings, store, on_session_revoked);
                }
                return;
            }
        };

        if !self.is_epoch_current(epoch) {
            return;
        }

        let url = gateway.events_url(&ticket.ticket);
        let Ok(es) = web_sys::EventSource::new(&url) else {
            store.conn.set(ConnState::Offline);
            self.schedule_reconnect(epoch, gateway, settings, store, on_session_revoked);
            return;
        };

        let ctrl_open = self.clone();
        let on_open = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev| {
            if !ctrl_open.is_epoch_current(epoch) {
                return;
            }
            ctrl_open.backoff_attempt.set(0);
            store.conn.set(ConnState::Connected);
        });

        let ctrl_changed = self.clone();
        let gw_changed = gateway.clone();
        let on_changed = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |_ev| {
            ctrl_changed.trigger_sync(epoch, gw_changed.clone(), store, on_session_revoked);
        });

        let ctrl_settings = self.clone();
        let settings_svc = settings.clone();
        let on_settings_changed = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |_ev| {
            if !ctrl_settings.is_epoch_current(epoch) {
                return;
            }
            let svc = settings_svc.clone();
            let ctrl_inner = ctrl_settings.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if ctrl_inner.is_epoch_current(epoch) {
                    let _ = svc.refresh().await;
                }
            });
        });

        let ctrl_revoked = self.clone();
        let on_session_revoked_cb = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |_ev| {
            if ctrl_revoked.is_epoch_current(epoch) {
                on_session_revoked.run(());
            }
        });

        let ctrl_err = self.clone();
        let gw_err = gateway.clone();
        let settings_err = settings.clone();
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev| {
            if !ctrl_err.is_epoch_current(epoch) {
                return;
            }
            ctrl_err.active.borrow_mut().take();
            store.conn.set(ConnState::Offline);
            ctrl_err.schedule_reconnect(
                epoch,
                gw_err.clone(),
                settings_err.clone(),
                store,
                on_session_revoked,
            );
        });

        let _ = es.add_event_listener_with_callback("open", on_open.as_ref().unchecked_ref());
        let _ = es.add_event_listener_with_callback("changed", on_changed.as_ref().unchecked_ref());
        let _ = es.add_event_listener_with_callback(
            "settings_changed",
            on_settings_changed.as_ref().unchecked_ref(),
        );
        let _ = es.add_event_listener_with_callback(
            "session_revoked",
            on_session_revoked_cb.as_ref().unchecked_ref(),
        );
        let _ = es.add_event_listener_with_callback("error", on_error.as_ref().unchecked_ref());

        *self.active.borrow_mut() = Some(ActiveSse {
            es,
            _on_open: on_open,
            _on_changed: on_changed,
            _on_settings_changed: on_settings_changed,
            _on_session_revoked: on_session_revoked_cb,
            _on_error: on_error,
        });
    }

    fn schedule_reconnect(
        &self,
        epoch: u64,
        gateway: Arc<dyn SyncGateway>,
        settings: SettingsService,
        store: AppStore,
        on_session_revoked: Callback<()>,
    ) {
        let next_attempt = self.backoff_attempt.get().saturating_add(1);
        self.backoff_attempt.set(next_attempt);
        let delay_secs = (2u64.saturating_pow(next_attempt.min(5))).min(30);
        let ctrl = self.clone();
        set_timeout(
            move || {
                if !ctrl.is_epoch_current(epoch) {
                    return;
                }
                let ctrl2 = ctrl.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let ctrl_check = ctrl2.clone();
                    match SyncController::run_sync_guarded(gateway.as_ref(), store, move || {
                        ctrl_check.is_epoch_current(epoch)
                    })
                    .await
                    {
                        Err(SyncError::Unauthorized) if ctrl2.is_epoch_current(epoch) => {
                            on_session_revoked.run(());
                            return;
                        }
                        Err(SyncError::RateLimited(secs)) if ctrl2.is_epoch_current(epoch) => {
                            let ctrl3 = ctrl2.clone();
                            set_timeout(
                                move || {
                                    if ctrl3.is_epoch_current(epoch) {
                                        let ctrl4 = ctrl3.clone();
                                        wasm_bindgen_futures::spawn_local(async move {
                                            ctrl4
                                                .connect_attempt(
                                                    epoch,
                                                    gateway,
                                                    settings,
                                                    store,
                                                    on_session_revoked,
                                                )
                                                .await;
                                        });
                                    }
                                },
                                Duration::from_secs(secs.min(300)),
                            );
                            return;
                        }
                        _ => {}
                    }
                    ctrl2
                        .connect_attempt(epoch, gateway, settings, store, on_session_revoked)
                        .await;
                });
            },
            Duration::from_secs(delay_secs),
        );
    }
}
