mod collection;
mod home;
mod item_form;
mod login;
mod settings;

use crate::bridge::{self, ConnStatus, LocalSettingsDto, StoreDeltaDto, StoreSnapshotDto};
use crate::island_dom::{set_interval_ms, set_timeout_ms};
use crate::main_actions::{build_main_actions, handle_main_keydown, open_deep_link_target};
use client_core::{CalendarSnapshot, PendingDeepLink};
use collection::{CollectionKind, MainCollectionView};
use home::MainHomeView;
use item_form::MainItemFormView;
use leptos::prelude::*;
use login::MainLoginView;
use protocol::{Item, ItemId, NotificationTarget, Timestamp, TzName};
use settings::MainSettingsView;
use std::collections::BTreeMap;
use ui::{BottomDock, ToastPill};
use wasm_bindgen_futures::spawn_local;

#[derive(Debug, Clone, PartialEq)]
enum MainRoute {
    Home,
    Done,
    All,
    Trash,
    NewItem,
    EditItem(Item),
    Settings,
}

impl MainRoute {
    fn is_list_view(&self) -> bool {
        matches!(self, Self::Home | Self::Done | Self::All | Self::Trash)
    }
    fn is_plain_surface(&self) -> bool {
        matches!(self, Self::Done | Self::All | Self::Trash)
    }
}

#[component]
pub fn MainWindowView() -> impl IntoView {
    let (logged_in, set_logged_in) = signal(false);
    let (login_url, set_login_url) = signal(String::new());
    let (login_device, set_login_device) = signal(String::new());
    let (login_error, set_login_error) = signal(String::new());

    let (items_map, set_items_map) = signal(BTreeMap::<ItemId, Item>::new());
    let (today, set_today) = signal(Timestamp::now().to_civil_date(&TzName::default()));
    let (tz, set_tz) = signal(TzName::default());
    let (week_start, set_week_start) = signal(1u8);
    let (now_tick, set_now_tick) = signal(0u64);
    let (conn, set_conn) = signal(ConnStatus::LoggedOut);
    let (can_undo, set_can_undo) = signal(false);
    let (can_redo, set_can_redo) = signal(false);
    let (settings, set_settings) = signal(Option::<LocalSettingsDto>::None);
    let (route, set_route) = signal(MainRoute::Home);
    let (return_route, set_return_route) = signal(MainRoute::Home);
    let (toast, set_toast) = signal(Option::<String>::None);
    let (bootstrapped, set_bootstrapped) = signal(false);
    let pending_deep_link = StoredValue::new_local(PendingDeepLink::default());

    let show_toast = Callback::new(move |msg: String| {
        set_toast.set(Some(msg.clone()));
        set_timeout_ms(2200, move || {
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
        if !logged_in.get_untracked() || !bootstrapped.get_untracked() {
            pending_deep_link.update_value(|p| p.set(None, target));
            return;
        }
        open_deep_link_target(
            target, logged_in.get_untracked(), conn.get_untracked(),
            items_map, open_home_cb, open_item_cb, show_toast,
        );
    };

    let apply_snapshot = move |snap: StoreSnapshotDto| {
        set_items_map.set(snap.items.into_iter().map(|i| (i.id, i)).collect());
        set_today.set(snap.today);
        set_tz.set(snap.tz);
        set_week_start.set(snap.week_start);
        set_conn.set(snap.conn);
        set_can_undo.set(snap.can_undo);
        set_can_redo.set(snap.can_redo);
        set_bootstrapped.set(true);
        let ready = logged_in.get_untracked();
        if let Some((_, target)) = pending_deep_link.try_update_value(|p| p.take_when_ready(ready)).flatten() {
            open_deep_link_target(target, true, snap.conn, items_map, open_home_cb, open_item_cb, show_toast);
        }
    };

    Effect::new(move |_| {
        let surface = (logged_in.get() && route.get().is_plain_surface()).then_some("plain");
        bridge::set_page_surface(surface);
    });

    Effect::new(move |_| {
        bridge::set_document_compact(false);
        spawn_local(async move {
            bridge::listen_event_ready::<StoreSnapshotDto>("store://snapshot", move |s| apply_snapshot(s)).await;
            bridge::listen_event_ready::<StoreDeltaDto>("store://delta", move |delta| {
                set_items_map.update(|map| { for item in delta.upserted { map.insert(item.id, item); } });
                spawn_local(async move {
                    if let Ok(snap) = bridge::fetch_snapshot().await { set_can_undo.set(snap.can_undo); set_can_redo.set(snap.can_redo); }
                });
            }).await;
            bridge::listen_event_ready::<ConnStatus>("conn://status", move |st| set_conn.set(st)).await;
            bridge::listen_event_ready::<CalendarSnapshot>("calendar://tick", move |cal| {
                set_today.set(cal.today); set_tz.set(cal.tz); set_week_start.set(cal.week_start);
                set_now_tick.update(|n| *n = n.wrapping_add(1));
            }).await;
            if let Ok(s) = bridge::fetch_settings().await { bridge::apply_theme_and_glass(&s); set_settings.set(Some(s)); }
            if let Ok(st) = bridge::fetch_auth_status().await {
                set_logged_in.set(st.logged_in); set_login_url.set(st.server_url); set_login_device.set(st.device_name);
            }
            if let Ok(snap) = bridge::fetch_snapshot_with_retry().await { apply_snapshot(snap); }
        });
        set_interval_ms(30_000, move || set_now_tick.update(|n| *n = n.wrapping_add(1)));
        bridge::listen_event::<LocalSettingsDto>("settings://changed", move |s| { bridge::apply_theme_and_glass(&s); set_settings.set(Some(s)); });
        bridge::listen_event::<serde_json::Value>("auth://expired", move |_| {
            set_logged_in.set(false); set_login_error.set("会话已过期，请重新登录".into()); set_route.set(MainRoute::Home);
        });
        bridge::listen_event::<serde_json::Value>("nav://settings", move |_| { if logged_in.get_untracked() { set_route.set(MainRoute::Settings); } });
        bridge::listen_event::<serde_json::Value>("nav://home", move |_| dispatch_target(NotificationTarget::Home));
        bridge::listen_event::<ItemId>("nav://item", move |id| dispatch_target(NotificationTarget::Item { item_id: id }));
    });

    let all_items = Memo::new(move |_| items_map.get().into_values().collect::<Vec<Item>>());
    let now = Signal::derive(move || { let _ = now_tick.get(); Timestamp::now() });
    let actions = build_main_actions(today, set_can_undo, set_can_redo, show_toast);
    let on_logout = Callback::new(move |_| {
        spawn_local(async move {
            let _ = bridge::logout().await;
            set_logged_in.set(false);
            set_route.set(MainRoute::Home);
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
                            on_logged_in=Callback::new(move |url| {
                                set_login_url.set(url); set_login_error.set(String::new());
                                set_logged_in.set(true); set_route.set(MainRoute::Home);
                                spawn_local(async move {
                                    if let Ok(s) = bridge::fetch_settings().await { set_settings.set(Some(s)); }
                                    if let Ok(snap) = bridge::fetch_snapshot().await { apply_snapshot(snap); }
                                });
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
                                    all_items=all_items today=today now=now tz=tz conn=conn
                                    quick_add_busy=actions.quick_add_busy
                                    on_quick_add=actions.on_quick_add
                                    on_open_edit=open_edit(MainRoute::Home)
                                    on_open_done=Callback::new(move |_| set_route.set(MainRoute::Done))
                                    on_open_all=Callback::new(move |_| set_route.set(MainRoute::All))
                                    on_open_trash=Callback::new(move |_| set_route.set(MainRoute::Trash))
                                    on_open_settings=Callback::new(move |_| set_route.set(MainRoute::Settings))
                                    on_logout=on_logout
                                    on_toggle_item=actions.on_toggle_item on_delete_item=actions.on_delete_item
                                />
                            }.into_any(),
                            MainRoute::Done => view! {
                                <MainCollectionView kind=CollectionKind::Done all_items=all_items today=today now=now tz=tz
                                    on_back=back_home on_open_edit=open_edit(MainRoute::Done) on_toggle_item=actions.on_toggle_item
                                    on_delete_item=actions.on_delete_item on_restore_item=actions.on_restore_item />
                            }.into_any(),
                            MainRoute::All => view! {
                                <MainCollectionView kind=CollectionKind::All all_items=all_items today=today now=now tz=tz
                                    on_back=back_home on_open_edit=open_edit(MainRoute::All) on_toggle_item=actions.on_toggle_item
                                    on_delete_item=actions.on_delete_item on_restore_item=actions.on_restore_item />
                            }.into_any(),
                            MainRoute::Trash => view! {
                                <MainCollectionView kind=CollectionKind::Trash all_items=all_items today=today now=now tz=tz
                                    on_back=back_home on_open_edit=open_edit(MainRoute::Trash) on_toggle_item=actions.on_toggle_item
                                    on_delete_item=actions.on_delete_item on_restore_item=actions.on_restore_item />
                            }.into_any(),
                            MainRoute::NewItem => view! {
                                <MainItemFormView item=None today=today tz=tz week_start=week_start on_close=close_form />
                            }.into_any(),
                            MainRoute::EditItem(it) => view! {
                                <MainItemFormView item=Some(it) today=today tz=tz week_start=week_start on_close=close_form />
                            }.into_any(),
                            MainRoute::Settings => view! {
                                <MainSettingsView settings=settings on_back=back_home
                                    on_saved=Callback::new(move |s| set_settings.set(Some(s))) on_logout=on_logout />
                            }.into_any(),
                        }}
                        <Show when=move || route.get().is_list_view()>
                            <BottomDock
                                show_new_button=Signal::derive(move || route.get() == MainRoute::Home)
                                can_undo=can_undo can_redo=can_redo busy=actions.history_busy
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
