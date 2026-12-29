use crate::bridge::ConnStatus;
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, MoveTarget, Timestamp, TzName};
use ui::{ConnState, HomeView, QuickAddSubmit};

#[component]
pub fn MainHomeView(
    all_items: Memo<Vec<Item>>,
    today: ReadSignal<CivilDate>,
    now: Signal<Timestamp>,
    tz: ReadSignal<TzName>,
    conn: ReadSignal<ConnStatus>,
    quick_add_busy: ReadSignal<bool>,
    settings_badge: Signal<bool>,
    on_quick_add: Callback<QuickAddSubmit>,
    on_open_edit: Callback<Item>,
    on_open_done: Callback<()>,
    on_open_all: Callback<()>,
    on_open_trash: Callback<()>,
    on_open_settings: Callback<()>,
    on_logout: Callback<()>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
    on_move_item: Callback<(ItemId, MoveTarget)>,
) -> impl IntoView {
    let conn_state = Signal::derive(move || match conn.get() {
        ConnStatus::Online => ConnState::Connected,
        ConnStatus::Syncing => ConnState::Syncing,
        ConnStatus::Local => ConnState::Local,
        ConnStatus::Offline | ConnStatus::LoggedOut => ConnState::Offline,
    });

    view! {
        <HomeView
            title="oDoT"
            all_items=all_items
            today=today
            now=now
            tz=tz
            conn=conn_state
            quick_add_busy=quick_add_busy
            settings_badge=settings_badge
            on_quick_add=on_quick_add
            on_open_edit=on_open_edit
            on_open_done=on_open_done
            on_open_all=on_open_all
            on_open_trash=on_open_trash
            on_open_settings=on_open_settings
            on_logout=on_logout
            on_toggle_item=on_toggle_item
            on_delete_item=on_delete_item
            on_move_item=on_move_item
        />
    }
}
