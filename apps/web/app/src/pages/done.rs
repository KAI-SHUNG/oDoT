use crate::components::SwipeToDeleteRow;
use crate::store::AppStore;
use leptos::prelude::*;
use protocol::{Item, ItemId, Timestamp};
use ui::{CollectionKind, CollectionView};

#[component]
pub fn DonePage(
    on_back: Callback<()>,
    on_open_edit: Callback<Item>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
    on_restore_item: Callback<ItemId>,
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
        <CollectionView
            kind=CollectionKind::Done
            all_items=all_items
            today=store.today
            now=now
            tz=store.tz
            on_back=on_back
            on_open_edit=on_open_edit
            on_toggle_item=on_toggle_item
            on_delete_item=on_delete_item
            on_restore_item=on_restore_item
            wrap_row=Some(wrap_row)
        />
    }
}
