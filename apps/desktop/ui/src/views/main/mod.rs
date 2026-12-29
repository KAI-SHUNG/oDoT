mod collection;
mod home;
mod item_form;
mod login;
mod settings;

use crate::bridge::{
    self, AppMode, ConnectServerResult, EVENT_AUTH_EXPIRED, EVENT_NAV_HOME, EVENT_NAV_ITEM,
    EVENT_NAV_SETTINGS, EVENT_SETTINGS_CHANGED, EVENT_UPDATE_AVAILABLE, LocalSettings,
    StoreSnapshot, UpdateCheckResult, WindowStoreSignals,
};
use crate::island_dom::{set_interval_ms, set_timeout_ms};
use crate::main_actions::{build_main_actions, handle_main_keydown, open_deep_link_target};
use client_core::PendingDeepLink;
use collection::{CollectionKind, MainCollectionView};
use home::MainHomeView;
use item_form::MainItemFormView;
use leptos::prelude::*;
use login::MainLoginView;
use protocol::{Item, ItemId, NotificationTarget, Timestamp};
use settings::MainSettingsView;
use ui::{BottomDock, ToastPill};
use wasm_bindgen_futures::spawn_local;

#[derive(Debug, Clone, PartialEq)]
enum MainRoute {
    Home,
    Collection(CollectionKind),
    NewItem,
    EditItem(Item),
    Settings,
}

impl MainRoute {
    fn is_list_view(&self) -> bool {
        matches!(self, Self::Home | Self::Collection(_))
    }
    fn is_plain_surface(&self) -> bool {
        matches!(self, Self::Collection(_))
    }
}

#[component]
pub fn MainWindowView() -> impl IntoView {
    let (logged_in, set_logged_in) = signal(false);
    let (app_mode, set_app_mode) = signal(AppMode::Unconfigured);
    let (local_item_count, set_local_item_count) = signal(0usize);
    let (login_url, set_login_url) = signal(String::new());
    let (login_device, set_login_device) = signal(String::new());
    let (login_error, set_login_error) = signal(String::new());

    let store = WindowStoreSignals::new();
    let (settings, set_settings) = signal(Option::<LocalSettings>::None);
    let (available_update, set_available_update) = signal(Option::<UpdateCheckResult>::None);
    let has_update = Signal::derive(move || available_update.get().is_some_and(|u| u.has_update));
    let (route, set_route) = signal(MainRoute::Home);
    let (return_route, set_return_route) = signal(MainRoute::Home);
    let (toast, set_toast) = signal(Option::<String>::None);
    let pending_deep_link = StoredValue::new_local(PendingDeepLink::default());

    let show_toast = Callback::new(move |msg: String| {
        set_toast.set(Some(msg.clone()));
        set_timeout_ms(2600, move || {
            if toast.get_untracked().as_deref() == Some(msg.as_str()) {
                set_toast.set(None);
            }
        });
    });

    let open_home_cb = Callback::new(move |()| set_route.set(MainRoute::Home));
    let open_item_cb = Callback::new(move |item: Item| {
        set_return_route.set(MainRoute::Home);
        set_route.set(MainRoute::EditItem(item));
    });
    let dispatch_target = move |target: NotificationTarget| {
        if !logged_in.get_untracked() || !store.bootstrapped.get_untracked() {
            pending_deep_link.update_value(|p| p.set(None, target));
            return;
        }
        open_deep_link_target(
            target, logged_in.get_untracked(), store.conn.get_untracked(),
            store.items_map, open_home_cb, open_item_cb, show_toast,
        );
    };

    let apply_snapshot = move |snap: StoreSnapshot| {
        let conn = snap.conn;
        store.apply_snapshot(snap);
        let ready = logged_in.get_untracked();
        if let Some((_, target)) = pending_deep_link.try_update_value(|p| p.take_when_ready(ready)).flatten() {
            open_deep_link_target(target, true, conn, store.items_map, open_home_cb, open_item_cb, show_toast);
        }
    };

    Effect::new(move |_| {
        let surface = (logged_in.get() && route.get().is_plain_surface()).then_some("plain");
        bridge::set_page_surface(surface);
    });

    Effect::new(move |_| {
        bridge::set_document_compact(false);
        spawn_local(async move {
            bridge::subscribe_store_events(store, apply_snapshot).await;
            if let Ok(s) = bridge::fetch_settings().await { bridge::apply_theme_and_glass(&s); set_settings.set(Some(s)); }
            if let Ok(st) = bridge::fetch_auth_status().await {
                set_app_mode.set(st.mode); set_local_item_count.set(st.local_item_count);
                set_logged_in.set(st.logged_in); set_login_url.set(st.server_url); set_login_device.set(st.device_name);
            }
            if let Ok(snap) = bridge::fetch_snapshot_with_retry().await { apply_snapshot(snap); }
            if let Ok(upd) = bridge::app_cached_update().await { set_available_update.set(upd); }
        });
        set_interval_ms(30_000, move || store.set_now_tick.update(|n| *n = n.wrapping_add(1)));
        bridge::listen_event::<LocalSettings>(EVENT_SETTINGS_CHANGED, move |s| { bridge::apply_theme_and_glass(&s); set_settings.set(Some(s)); });
        bridge::listen_event::<Option<UpdateCheckResult>>(EVENT_UPDATE_AVAILABLE, move |u| set_available_update.set(u));
        bridge::listen_event::<serde_json::Value>(EVENT_AUTH_EXPIRED, move |_| {
            set_logged_in.set(false); set_login_error.set("会话已过期，请重新登录".into()); set_route.set(MainRoute::Home);
        });
        bridge::listen_event::<serde_json::Value>(EVENT_NAV_SETTINGS, move |_| { if logged_in.get_untracked() { set_route.set(MainRoute::Settings); } });
        bridge::listen_event::<serde_json::Value>(EVENT_NAV_HOME, move |_| dispatch_target(NotificationTarget::Home));
        bridge::listen_event::<ItemId>(EVENT_NAV_ITEM, move |id| dispatch_target(NotificationTarget::Item { item_id: id }));
    });

    let all_items = Memo::new(move |_| store.items_map.get().into_values().collect::<Vec<Item>>());
    let now = Signal::derive(move || { let _ = store.now_tick.get(); Timestamp::now() });
    let actions = build_main_actions(store.today, store.tz, store.set_can_undo, store.set_can_redo, show_toast);
    let on_logout = Callback::new(move |_| {
        spawn_local(async move {
            if let Err(err) = bridge::logout().await { show_toast.run(err.to_string()); return; }
            if let Ok(st) = bridge::fetch_auth_status().await { set_local_item_count.set(st.local_item_count); }
            set_app_mode.set(AppMode::Unconfigured); set_logged_in.set(false); set_route.set(MainRoute::Home);
        });
    });

    let on_connected_server = Callback::new(move |res: ConnectServerResult| {
        set_app_mode.set(AppMode::Remote); set_logged_in.set(true); set_route.set(MainRoute::Home);
        let msg = if res.imported_count > 0 {
            format!("已连接服务器，成功导入 {} 条本地待办", res.imported_count)
        } else {
            "已切换到远程服务器".into()
        };
        show_toast.run(msg);
        spawn_local(async move {
            if let Ok(s) = bridge::fetch_settings().await { set_settings.set(Some(s)); }
            if let Ok(snap) = bridge::fetch_snapshot().await { apply_snapshot(snap); }
        });
    });

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        if !logged_in.get_untracked() { return; }
        let cur = route.get_untracked();
        let on_back = Callback::new(move |()| {
            let target = match route.get_untracked() {
                MainRoute::NewItem | MainRoute::EditItem(_) => return_route.get_untracked(),
                _ => MainRoute::Home,
            };
            set_route.set(target);
        });
        handle_main_keydown(
            &ev, cur != MainRoute::Home, cur.is_list_view(), actions, on_back,
            Callback::new(move |_| { set_return_route.set(MainRoute::Home); set_route.set(MainRoute::NewItem); }),
        );
    };

    view! {
        <div class="win-main-root" tabindex="-1" on:keydown=on_keydown>
            {move || {
                if !logged_in.get() {
                    return view! {
                        <MainLoginView
                            initial_url=login_url initial_device=login_device initial_error=login_error
                            local_item_count=local_item_count
                            on_logged_in=Callback::new(move |url| {
                                set_login_url.set(url); set_login_error.set(String::new());
                                set_app_mode.set(AppMode::Remote); set_logged_in.set(true); set_route.set(MainRoute::Home);
                                spawn_local(async move {
                                    if let Ok(s) = bridge::fetch_settings().await { set_settings.set(Some(s)); }
                                    if let Ok(snap) = bridge::fetch_snapshot().await { apply_snapshot(snap); }
                                });
                            })
                            on_entered_local=Callback::new(move |snap| {
                                set_login_error.set(String::new());
                                set_app_mode.set(AppMode::Local); set_logged_in.set(true); set_route.set(MainRoute::Home);
                                apply_snapshot(snap);
                                spawn_local(async move { if let Ok(s) = bridge::fetch_settings().await { set_settings.set(Some(s)); } });
                            })
                        />
                    }.into_any();
                }

                let back_home = Callback::new(move |_| set_route.set(MainRoute::Home));
                let close_form = Callback::new(move |_| set_route.set(return_route.get_untracked()));
                let open_edit = move |from: MainRoute| Callback::new(move |it: Item| {
                    set_return_route.set(from.clone());
                    set_route.set(MainRoute::EditItem(it));
                });

                view! {
                    <div class="dtd-app-shell">
                        {move || match route.get() {
                            MainRoute::Home => view! {
                                <MainHomeView
                                    all_items=all_items today=store.today now=now tz=store.tz conn=store.conn
                                    quick_add_busy=actions.quick_add_busy settings_badge=has_update on_quick_add=actions.on_quick_add
                                    on_open_edit=open_edit(MainRoute::Home)
                                    on_open_done=Callback::new(move |_| set_route.set(MainRoute::Collection(CollectionKind::Done)))
                                    on_open_all=Callback::new(move |_| set_route.set(MainRoute::Collection(CollectionKind::All)))
                                    on_open_trash=Callback::new(move |_| set_route.set(MainRoute::Collection(CollectionKind::Trash)))
                                    on_open_settings=Callback::new(move |_| {
                                        spawn_local(async move {
                                            if let Ok(st) = bridge::fetch_auth_status().await { set_local_item_count.set(st.local_item_count); }
                                        });
                                        set_route.set(MainRoute::Settings);
                                    })
                                    on_logout=on_logout
                                    on_toggle_item=actions.on_toggle_item on_delete_item=actions.on_delete_item
                                    on_move_item=actions.on_move_item
                                />
                            }.into_any(),
                            MainRoute::Collection(kind) => view! {
                                <MainCollectionView kind=kind all_items=all_items today=store.today now=now tz=store.tz
                                    on_back=back_home on_open_edit=open_edit(MainRoute::Collection(kind))
                                    on_toggle_item=actions.on_toggle_item on_delete_item=actions.on_delete_item
                                    on_restore_item=actions.on_restore_item />
                            }.into_any(),
                            MainRoute::NewItem => view! {
                                <MainItemFormView item=None today=store.today tz=store.tz week_start=store.week_start on_close=close_form />
                            }.into_any(),
                            MainRoute::EditItem(it) => view! {
                                <MainItemFormView item=Some(it) today=store.today tz=store.tz week_start=store.week_start on_close=close_form />
                            }.into_any(),
                            MainRoute::Settings => view! {
                                <MainSettingsView app_mode=app_mode local_item_count=local_item_count settings=settings cached_update=available_update on_back=back_home
                                    on_saved=Callback::new(move |s| set_settings.set(Some(s)))
                                    on_connected_server=on_connected_server on_logout=on_logout />
                            }.into_any(),
                        }}
                        <Show when=move || route.get().is_list_view()>
                            <BottomDock
                                show_new_button=Signal::derive(move || route.get() == MainRoute::Home)
                                can_undo=store.can_undo can_redo=store.can_redo busy=actions.history_busy
                                on_open_new=Callback::new(move |_| { set_return_route.set(MainRoute::Home); set_route.set(MainRoute::NewItem); })
                                on_undo=actions.on_undo on_redo=actions.on_redo
                            />
                        </Show>
                    </div>
                }.into_any()
            }}
            <ToastPill message=toast />
        </div>
    }
}
