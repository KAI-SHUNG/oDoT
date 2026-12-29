use crate::components::SwipeToDeleteRow;
use crate::store::AppStore;
use leptos::prelude::*;
use protocol::{Item, ItemId, MoveTarget, Timestamp};
use ui::{HomeView, QuickAddSubmit};

#[component]
pub fn ListPage(
    app_name: String,
    quick_add_busy: Signal<bool>,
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
    let store = expect_context::<AppStore>();
    let all_items = Memo::new(move |_| store.items.get().into_values().collect::<Vec<Item>>());
    let now = Signal::derive(move || {
        let _ = store.now_tick.get();
        store.calendar.get_untracked().effective_now(Timestamp::now())
    });

    let wrap_row = Callback::new(move |(id, row): (ItemId, AnyView)| {
        view! {
            <SwipeToDeleteRow on_delete=Callback::new(move |_| on_delete_item.run(id))>
                {row}
            </SwipeToDeleteRow>
        }
        .into_any()
    });

    view! {
        <HomeView
            title=app_name
            all_items=all_items
            today=store.today
            now=now
            tz=store.tz
            conn=store.conn
            quick_add_busy=quick_add_busy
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
            wrap_row=Some(wrap_row)
        />
    }
}
