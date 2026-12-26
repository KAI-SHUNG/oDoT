use crate::auth::{StoredCredential, clear_credential, load_credential};
use crate::backend::HttpBackend;
use crate::config::RuntimeConfig;
use crate::pages::{
    all::AllPage, done::DonePage, list::ListPage, login::LoginPage, new_item::ItemFormPage,
    settings::SettingsPage, trash::TrashPage,
};
use crate::router::{WebRoute, current_route, sync_browser_url};
use crate::services::WebServices;
use crate::store::AppStore;
use crate::sync::SyncController;
use crate::theme::set_page_surface;
use client_core::{HistoryAction, NavigationAction};
use leptos::prelude::*;
use protocol::{Item, ItemId};
use std::time::Duration;
use ui::{
    BottomDock, Button, ConnState, FocusZone, Key, KeyChord, QuickAddSubmit, ShortcutCapabilities,
    ShortcutContext, ShortcutOutcome, ToastPill, UiError, resolve_shortcut,
};
use wasm_bindgen::JsCast;

fn web_keyboard_event_to_chord(ev: &web_sys::KeyboardEvent) -> Option<KeyChord> {
    let key = match ev.key().as_str() {
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        " " | "Spacebar" => Key::Space,
        "Tab" => Key::Tab,
        "Delete" => Key::Delete,
        "ArrowUp" => Key::ArrowUp,
        "ArrowDown" => Key::ArrowDown,
        "Home" => Key::Home,
        "End" => Key::End,
        s => {
            let mut chars = s.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Char(ch)
        }
    };
    Some(KeyChord {
        key,
        ctrl: ev.ctrl_key(),
        shift: ev.shift_key(),
        alt: ev.alt_key(),
        meta: ev.meta_key(),
        repeat: ev.repeat(),
    })
}

fn is_web_text_input_target(ev: &web_sys::KeyboardEvent) -> bool {
    let Some(target) = ev.target() else {
        return false;
    };
    let Ok(el) = target.dyn_into::<web_sys::Element>() else {
        return false;
    };
    let tag = el.tag_name();
    if tag.eq_ignore_ascii_case("INPUT")
        || tag.eq_ignore_ascii_case("TEXTAREA")
        || tag.eq_ignore_ascii_case("SELECT")
    {
        return true;
    }
    el.get_attribute("contenteditable")
        .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"))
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
    let (quick_add_busy, set_quick_add_busy) = signal(false);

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
            let items = store.items.get_untracked();
            let cached = items.get(&id);
            let online = !matches!(store.conn.get_untracked(), ConnState::Offline);
            let decision = client_core::resolve_deep_link_open(client_core::DeepLinkOpenContext {
                target: protocol::NotificationTarget::Item { item_id: id },
                target_library: None,
                active_library: None,
                authenticated: true,
                online,
                cached_item: cached,
            });
            match decision {
                client_core::DeepLinkOpenDecision::OpenItem(_) => {
                    set_deep_link_error.set(None);
                }
                client_core::DeepLinkOpenDecision::ItemDeleted(_) => {
                    set_deep_link_error.set(Some((id, "该事项已在回收站中，可前往回收站恢复".to_string())));
                }
                client_core::DeepLinkOpenDecision::OfflineMissing(_) => {
                    set_deep_link_error.set(Some((id, "当前处于离线状态，暂无法加载该事项".to_string())));
                }
                client_core::DeepLinkOpenDecision::FetchRemote(fetch_id) => {
                    set_deep_link_error.set(None);
                    let svc = items_svc.get_value();
                    wasm_bindgen_futures::spawn_local(async move {
                        if let Err(err) = svc.fetch_item(fetch_id).await {
                            let msg = match err {
                                UiError::NotFound => "未找到该事项，可能已被删除".to_string(),
                                other => other.to_string(),
                            };
                            set_deep_link_error.set(Some((fetch_id, msg)));
                        }
                    });
                }
                client_core::DeepLinkOpenDecision::OpenHome
                | client_core::DeepLinkOpenDecision::NeedLogin
                | client_core::DeepLinkOpenDecision::LibraryMismatch => {
                    set_deep_link_error.set(None);
                }
            }
        } else {
            set_deep_link_error.set(None);
        }
    });

    let navigate = move |next: WebRoute| {
        sync_browser_url(&next);
        set_route.set(next);
    };

    Effect::new(move |_| {
        let surface = matches!(
            route.get(),
            WebRoute::Done | WebRoute::All | WebRoute::Trash
        )
        .then_some("plain");
        set_page_surface(surface);
    });
    on_cleanup(|| set_page_surface(None));

    // Shell-scoped callbacks survive List <-> Done route transitions so pending completions commit cleanly.
    let on_quick_add = Callback::new(move |sub: QuickAddSubmit| {
        if quick_add_busy.get_untracked() {
            return;
        }
        let input = match sub.into_new_item(Some(store.today.get_untracked())) {
            Ok(it) => it,
            Err(msg) => {
                show_toast.run(msg.into());
                return;
            }
        };
        let svc = items_svc.get_value();
        set_quick_add_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.create_item(input).await {
                Ok(_) => show_toast.run("已添加".into()),
                Err(err) => show_toast.run(err.to_string()),
            }
            set_quick_add_busy.set(false);
        });
    });

    let on_toggle_item = Callback::new(move |(id, done): (ItemId, bool)| {
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(err) = svc.toggle_complete(id, done).await {
                show_toast.run(err.to_string());
            }
        });
    });

    let on_delete_item = Callback::new(move |id: ItemId| {
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.delete_item(id).await {
                Ok(()) => show_toast.run("已移入回收站".into()),
                Err(err) => show_toast.run(err.to_string()),
            }
        });
    });

    let on_restore_item = Callback::new(move |id: ItemId| {
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.restore_item(id).await {
                Ok(_) => show_toast.run("已恢复".into()),
                Err(err) => show_toast.run(err.to_string()),
            }
        });
    });

    let (history_busy, set_history_busy) = signal(false);
    let on_undo = Callback::new(move |()| {
        if history_busy.get_untracked() {
            return;
        }
        set_history_busy.set(true);
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.undo().await {
                Ok(true) => show_toast.run("已撤回".into()),
                Ok(false) => {}
                Err(err) => show_toast.run(err.to_string()),
            }
            set_history_busy.set(false);
        });
    });
    let on_redo = Callback::new(move |()| {
        if history_busy.get_untracked() {
            return;
        }
        set_history_busy.set(true);
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.redo().await {
                Ok(true) => show_toast.run("已重做".into()),
                Ok(false) => {}
                Err(err) => show_toast.run(err.to_string()),
            }
            set_history_busy.set(false);
        });
    });

    let show_dock = Signal::derive(move || {
        matches!(
            route.get(),
            WebRoute::List | WebRoute::All | WebRoute::Done | WebRoute::Trash
        )
    });

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        let is_composing = ev.is_composing() || ev.key_code() == 229;
        let Some(chord) = web_keyboard_event_to_chord(&ev) else {
            return;
        };
        let cur_route = route.get_untracked();
        let is_subpage = !matches!(cur_route, WebRoute::List);
        let can_undo_redo = matches!(
            cur_route,
            WebRoute::List | WebRoute::All | WebRoute::Done | WebRoute::Trash
        );
        let zone = if is_web_text_input_target(&ev) {
            FocusZone::TextInput
        } else {
            FocusZone::Page
        };
        let outcome = resolve_shortcut(
            ShortcutContext {
                zone,
                has_draft: false,
                list_len: 0,
                selected_idx: None,
                is_composing,
                is_subpage,
                capabilities: ShortcutCapabilities {
                    can_collapse: false,
                    can_type_to_input: false,
                    can_inline_edit: false,
                    can_open_new: matches!(cur_route, WebRoute::List),
                    can_undo_redo,
                },
            },
            chord,
        );
        match outcome {
            ShortcutOutcome::Unhandled => {}
            ShortcutOutcome::History(HistoryAction::Undo) => {
                ev.prevent_default();
                on_undo.run(());
            }
            ShortcutOutcome::History(HistoryAction::Redo) => {
                ev.prevent_default();
                on_redo.run(());
            }
            ShortcutOutcome::Navigation(NavigationAction::Back) => {
                ev.prevent_default();
                let back = match cur_route {
                    WebRoute::NewItem | WebRoute::EditItem(_) => return_route.get_untracked(),
                    _ => WebRoute::List,
                };
                navigate(back);
            }
            ShortcutOutcome::Navigation(NavigationAction::NewItem) => {
                ev.prevent_default();
                set_return_route.set(WebRoute::List);
                navigate(WebRoute::NewItem);
            }
            _ => {}
        }
    };

    view! {
        <div class="dtd-app-shell" tabindex="-1" on:keydown=on_keydown>
            {move || match route.get() {
                WebRoute::List => view! {
                    <ListPage
                        app_name=app_name.clone()
                        quick_add_busy=quick_add_busy.into()
                        on_quick_add=on_quick_add
                        on_open_edit=Callback::new(move |it: Item| {
                            set_return_route.set(WebRoute::List);
                            navigate(WebRoute::EditItem(it.id));
                        })
                        on_open_done=Callback::new(move |_| navigate(WebRoute::Done))
                        on_open_all=Callback::new(move |_| navigate(WebRoute::All))
                        on_open_trash=Callback::new(move |_| navigate(WebRoute::Trash))
                        on_open_settings=Callback::new(move |_| navigate(WebRoute::Settings))
                        on_logout=on_logout
                        on_toggle_item=on_toggle_item
                        on_delete_item=on_delete_item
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
                        on_toggle_item=on_toggle_item
                        on_delete_item=on_delete_item
                        on_restore_item=on_restore_item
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
                        on_toggle_item=on_toggle_item
                        on_delete_item=on_delete_item
                        on_restore_item=on_restore_item
                    />
                }
                .into_any(),
                WebRoute::Trash => view! {
                    <TrashPage
                        on_back=Callback::new(move |_| navigate(WebRoute::List))
                        on_restore_item=on_restore_item
                    />
                }
                .into_any(),
                WebRoute::NewItem => view! {
                    <ItemFormPage
                        item=None
                        default_date_enabled=true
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
                                None => view! {
                                    <div class="dtd-empty">"正在加载事项…"</div>
                                }
                                .into_any(),
                            }
                        }
                    }
                }
                WebRoute::Settings => view! {
                    <SettingsPage
                        on_back=Callback::new(move |_| navigate(WebRoute::List))
                    />
                }
                .into_any(),
            }}
            <Show when=move || show_dock.get()>
                <BottomDock
                    show_new_button=Signal::derive(move || matches!(route.get(), WebRoute::List))
                    can_undo=Signal::derive(move || store.history.get().can_undo())
                    can_redo=Signal::derive(move || store.history.get().can_redo())
                    busy=history_busy
                    on_open_new=Callback::new(move |_| {
                        set_return_route.set(WebRoute::List);
                        navigate(WebRoute::NewItem);
                    })
                    on_undo=on_undo
                    on_redo=on_redo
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

    let (config, set_config) = signal(Option::<RuntimeConfig>::None);
    let (credential, set_credential) = signal(Option::<StoredCredential>::None);
    let (route, set_route) = signal(current_route());
    let sync_ctrl = StoredValue::new_local(SyncController::new());

    // Keep a deep-linked plain surface from leaking onto the loading/login screens.
    Effect::new(move |_| {
        if config.get().is_some() && credential.get().is_none() {
            set_page_surface(None);
        }
    });

    let clear_local_session = Callback::new(move |()| {
        sync_ctrl.with_value(|c| c.disconnect());
        clear_credential();
        store.set_persist_snapshot(false);
        store.clear_all();
        set_credential.set(None);
        sync_browser_url(&WebRoute::List);
        set_route.set(WebRoute::List);
    });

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
                set_credential.set(Some(cred.clone()));
                let services =
                    HttpBackend::new(cfg.api_base, Some(cred.token)).into_services(store);
                match services.auth.verify_session().await {
                    Ok(_) => {
                        bootstrap_session(services, store, ctrl, clear_local_session).await;
                    }
                    Err(UiError::Unauthorized) => {
                        clear_local_session.run(());
                    }
                    Err(_) => {
                        store.conn.set(ConnState::Offline);
                        ctrl.connect(
                            services.sync_gateway,
                            services.settings,
                            store,
                            clear_local_session,
                        );
                    }
                }
            }
        });
    });

    let on_logged_in = Callback::new(move |cred: StoredCredential| {
        store.set_persist_snapshot(!cred.public_device);
        set_credential.set(Some(cred.clone()));
        if let Some(cfg) = config.get_untracked() {
            let services =
                HttpBackend::new(cfg.api_base, Some(cred.token)).into_services(store);
            let ctrl = sync_ctrl.with_value(|c| c.clone());
            wasm_bindgen_futures::spawn_local(async move {
                bootstrap_session(services, store, ctrl, clear_local_session).await;
            });
        }
    });

    let handle_logout = Callback::new(move |()| {
        sync_ctrl.with_value(|c| c.disconnect());
        clear_credential();
        store.set_persist_snapshot(false);
        if let (Some(cfg), Some(cred)) = (config.get_untracked(), credential.get_untracked()) {
            let services =
                HttpBackend::new(cfg.api_base, Some(cred.token)).into_services(store);
            wasm_bindgen_futures::spawn_local(async move {
                services.auth.logout().await;
            });
        }
        store.clear_all();
        set_credential.set(None);
        sync_browser_url(&WebRoute::List);
        set_route.set(WebRoute::List);
    });

    view! {
        {move || {
            let Some(cfg) = config.get() else {
                return view! { <div class="dtd-empty">"加载中…"</div> }.into_any();
            };
            let Some(cred) = credential.get() else {
                let auth = HttpBackend::new(cfg.api_base.clone(), None)
                    .into_services(store)
                    .auth;
                return view! {
                    <LoginPage api_base=cfg.api_base auth=auth on_logged_in=on_logged_in />
                }
                .into_any();
            };

            let services = HttpBackend::new(cfg.api_base, Some(cred.token)).into_services(store);
            view! {
                <AuthenticatedShell
                    app_name=cfg.app_name
                    services=services
                    route=route
                    set_route=set_route
                    on_logout=handle_logout
                />
            }
            .into_any()
        }}
    }
}
