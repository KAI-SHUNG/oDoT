use crate::auth::{StoredCredential, clear_credential, load_credential};
use crate::backend::HttpBackend;
use crate::config::RuntimeConfig;
use crate::pages::{
    all::AllPage, done::DonePage, list::ListPage, login::LoginPage, new_item::ItemFormPage,
    settings::SettingsPage, trash::TrashPage,
};
use crate::router::{WebRoute, current_route, sync_browser_url};
use crate::services::WebServices;
use crate::shell_actions::{build_shell_actions, handle_shell_keydown, resolve_edit_deep_link};
use crate::store::AppStore;
use crate::sw_update;
use crate::sync::SyncController;
use crate::theme::set_page_surface;
use leptos::prelude::*;
use protocol::{Item, ItemId};
use std::time::Duration;
use ui::{BottomDock, Button, ConnState, ToastPill, UiError};

#[derive(Clone)]
struct ActiveSession {
    credential: StoredCredential,
    services: WebServices,
}

async fn bootstrap_session(
    services: WebServices,
    store: AppStore,
    sync_ctrl: SyncController,
    on_revoked: Callback<()>,
) {
    let _ = services.settings.refresh().await;
    if let Err(crate::services::SyncError::Unauthorized) =
        SyncController::run_sync(services.sync_gateway.as_ref(), store).await
    {
        on_revoked.run(());
        return;
    }
    sync_ctrl.connect(services.sync_gateway, services.settings, store, on_revoked);
}

#[component]
fn AuthenticatedShell(
    app_name: String,
    services: WebServices,
    route: ReadSignal<WebRoute>,
    set_route: WriteSignal<WebRoute>,
    on_logout: Callback<()>,
) -> impl IntoView {
    let store = expect_context::<AppStore>();
    let items_svc = StoredValue::new(services.items.clone());
    provide_context(services);

    let (return_route, set_return_route) = signal(WebRoute::List);
    let (deep_link_error, set_deep_link_error) = signal(Option::<(ItemId, String)>::None);
    let (toast, set_toast) = signal(Option::<String>::None);

    let show_toast = Callback::new(move |msg: String| {
        set_toast.set(Some(msg.clone()));
        set_timeout(
            move || {
                if toast.get_untracked().as_deref() == Some(msg.as_str()) {
                    set_toast.set(None);
                }
            },
            Duration::from_millis(2200),
        );
    });

    Effect::new(move |_| {
        if let WebRoute::EditItem(id) = route.get() {
            resolve_edit_deep_link(id, store, items_svc, set_deep_link_error);
        } else {
            set_deep_link_error.set(None);
        }
    });

    let navigate = move |next: WebRoute| {
        sync_browser_url(&next);
        set_route.set(next);
    };

    Effect::new(move |_| {
        let surface = matches!(route.get(), WebRoute::Done | WebRoute::All | WebRoute::Trash)
            .then_some("plain");
        set_page_surface(surface);
    });
    on_cleanup(|| set_page_surface(None));

    let actions = build_shell_actions(items_svc, store, show_toast);
    let show_dock = Signal::derive(move || {
        matches!(
            route.get(),
            WebRoute::List | WebRoute::All | WebRoute::Done | WebRoute::Trash
        )
    });

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        let cur_route = route.get_untracked();
        handle_shell_keydown(
            &ev,
            &cur_route,
            return_route,
            actions,
            navigate,
            move || {
                set_return_route.set(WebRoute::List);
                navigate(WebRoute::NewItem);
            },
        );
    };

    view! {
        <div class="dtd-app-shell" tabindex="-1" on:keydown=on_keydown>
            {move || match route.get() {
                WebRoute::List => view! {
                    <ListPage
                        app_name=app_name.clone()
                        quick_add_busy=actions.quick_add_busy.into()
                        on_quick_add=actions.on_quick_add
                        on_open_edit=Callback::new(move |it: Item| {
                            set_return_route.set(WebRoute::List);
                            navigate(WebRoute::EditItem(it.id));
                        })
                        on_open_done=Callback::new(move |_| navigate(WebRoute::Done))
                        on_open_all=Callback::new(move |_| navigate(WebRoute::All))
                        on_open_trash=Callback::new(move |_| navigate(WebRoute::Trash))
                        on_open_settings=Callback::new(move |_| navigate(WebRoute::Settings))
                        on_logout=on_logout
                        on_toggle_item=actions.on_toggle_item
                        on_delete_item=actions.on_delete_item
                        on_move_item=actions.on_move_item
                    />
                }
                .into_any(),
                WebRoute::All => view! {
                    <AllPage
                        on_back=Callback::new(move |_| navigate(WebRoute::List))
                        on_open_edit=Callback::new(move |it: Item| {
                            set_return_route.set(WebRoute::All);
                            navigate(WebRoute::EditItem(it.id));
                        })
                        on_toggle_item=actions.on_toggle_item
                        on_delete_item=actions.on_delete_item
                        on_restore_item=actions.on_restore_item
                    />
                }
                .into_any(),
                WebRoute::Done => view! {
                    <DonePage
                        on_back=Callback::new(move |_| navigate(WebRoute::List))
                        on_open_edit=Callback::new(move |it: Item| {
                            set_return_route.set(WebRoute::Done);
                            navigate(WebRoute::EditItem(it.id));
                        })
                        on_toggle_item=actions.on_toggle_item
                        on_delete_item=actions.on_delete_item
                        on_restore_item=actions.on_restore_item
                    />
                }
                .into_any(),
                WebRoute::Trash => view! {
                    <TrashPage
                        on_back=Callback::new(move |_| navigate(WebRoute::List))
                        on_restore_item=actions.on_restore_item
                    />
                }
                .into_any(),
                WebRoute::NewItem => view! {
                    <ItemFormPage
                        item=None
                        default_date_enabled=false
                        on_close=Callback::new(move |_| navigate(return_route.get_untracked()))
                    />
                }
                .into_any(),
                WebRoute::EditItem(id) => {
                    let existing = store.items.get().get(&id).cloned();
                    match existing {
                        Some(it) => view! {
                            <ItemFormPage
                                item=Some(it)
                                on_close=Callback::new(move |_| navigate(return_route.get_untracked()))
                            />
                        }
                        .into_any(),
                        None => {
                            let err_msg = deep_link_error
                                .get()
                                .and_then(|(eid, msg)| (eid == id).then_some(msg));
                            match err_msg {
                                Some(msg) => view! {
                                    <div class="dtd-empty">
                                        <p>{msg}</p>
                                        <Button on_click=Callback::new(move |_| navigate(WebRoute::List))>
                                            "返回首页"
                                        </Button>
                                    </div>
                                }
                                .into_any(),
                                None => view! { <div class="dtd-empty">"正在加载事项…"</div> }.into_any(),
                            }
                        }
                    }
                }
                WebRoute::Settings => view! {
                    <SettingsPage on_back=Callback::new(move |_| navigate(WebRoute::List)) />
                }
                .into_any(),
            }}
            <Show when=move || show_dock.get()>
                <BottomDock
                    show_new_button=Signal::derive(move || matches!(route.get(), WebRoute::List))
                    can_undo=Signal::derive(move || store.history.get().can_undo())
                    can_redo=Signal::derive(move || store.history.get().can_redo())
                    busy=actions.history_busy
                    on_open_new=Callback::new(move |_| {
                        set_return_route.set(WebRoute::List);
                        navigate(WebRoute::NewItem);
                    })
                    on_undo=actions.on_undo
                    on_redo=actions.on_redo
                />
            </Show>
            <ToastPill message=toast />
        </div>
    }
}

#[component]
pub fn App() -> impl IntoView {
    let store = AppStore::new();
    provide_context(store);
    let (sw_update_ready, set_sw_update_ready) = signal(false);

    Effect::new(move |_| {
        sw_update::watch_sw_update(Callback::new(move |()| set_sw_update_ready.set(true)));
    });

    let (config, set_config) = signal(Option::<RuntimeConfig>::None);
    // Reuse a single `WebServices` instance per authenticated session instead of rebuilding on render.
    let (session, set_session) = signal(Option::<ActiveSession>::None);
    let (route, set_route) = signal(current_route());
    let sync_ctrl = StoredValue::new_local(SyncController::new());

    // Keep a deep-linked plain surface from leaking onto the loading/login screens.
    Effect::new(move |_| {
        if config.get().is_some() && session.get().is_none() {
            set_page_surface(None);
        }
    });

    // Unified teardown shared by auth expiry (`revoke_remote = false`) and explicit logout (`true`).
    // Captures remote auth context first, clears browser credentials exactly once, then revokes remotely.
    let end_session = move |revoke_remote: bool| {
        let remote_auth = if revoke_remote {
            session.get_untracked().map(|s| s.services.auth)
        } else {
            None
        };
        sync_ctrl.with_value(|c| c.disconnect());
        clear_credential();
        store.set_persist_snapshot(false);
        store.clear_all();
        set_session.set(None);
        sync_browser_url(&WebRoute::List);
        set_route.set(WebRoute::List);
        if let Some(auth) = remote_auth {
            wasm_bindgen_futures::spawn_local(async move {
                auth.logout_remote().await;
            });
        }
    };

    let on_session_expired = Callback::new(move |()| end_session(false));
    let on_logout = Callback::new(move |()| end_session(true));

    Effect::new(move |_| {
        let ctrl = sync_ctrl.with_value(|c| c.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let cfg = RuntimeConfig::load().await;
            let cached = load_credential(&cfg.api_base);
            set_config.set(Some(cfg.clone()));

            if let Some(cred) = cached {
                store.set_persist_snapshot(!cred.public_device);
                if !cred.public_device {
                    store.restore_snapshot();
                }
                let services =
                    HttpBackend::new(cfg.api_base, Some(cred.token.clone())).into_services(store);
                set_session.set(Some(ActiveSession {
                    credential: cred,
                    services: services.clone(),
                }));
                match services.auth.verify_session().await {
                    Ok(_) => {
                        bootstrap_session(services, store, ctrl, on_session_expired).await;
                    }
                    Err(UiError::Unauthorized) => on_session_expired.run(()),
                    Err(_) => {
                        store.conn.set(ConnState::Offline);
                        ctrl.connect(
                            services.sync_gateway,
                            services.settings,
                            store,
                            on_session_expired,
                        );
                    }
                }
            }
        });
    });

    let on_logged_in = Callback::new(move |cred: StoredCredential| {
        store.set_persist_snapshot(!cred.public_device);
        if let Some(cfg) = config.get_untracked() {
            let services =
                HttpBackend::new(cfg.api_base, Some(cred.token.clone())).into_services(store);
            set_session.set(Some(ActiveSession {
                credential: cred,
                services: services.clone(),
            }));
            let ctrl = sync_ctrl.with_value(|c| c.clone());
            wasm_bindgen_futures::spawn_local(async move {
                bootstrap_session(services, store, ctrl, on_session_expired).await;
            });
        }
    });

    view! {
        {move || {
            let Some(cfg) = config.get() else {
                return view! { <div class="dtd-empty">"加载中…"</div> }.into_any();
            };
            let Some(active) = session.get() else {
                let auth = HttpBackend::new(cfg.api_base.clone(), None)
                    .into_services(store)
                    .auth;
                return view! {
                    <LoginPage api_base=cfg.api_base auth=auth on_logged_in=on_logged_in />
                }
                .into_any();
            };
            let _ = &active.credential;
            view! {
                <AuthenticatedShell
                    app_name=cfg.app_name
                    services=active.services
                    route=route
                    set_route=set_route
                    on_logout=on_logout
                />
            }
            .into_any()
        }}
        <Show when=move || sw_update_ready.get()>
            <button
                type="button"
                class="dtd-toast-pill is-action"
                on:click=move |_| sw_update::apply_sw_update()
            >
                "网页端已更新 · 点击刷新"
            </button>
        </Show>
    }
}
