use crate::store::AppStore;
use leptos::prelude::*;
use protocol::{Item, ItemId, Timestamp};
use ui::{CollectionKind, CollectionView};

#[component]
pub fn TrashPage(
    on_back: Callback<()>,
    on_restore_item: Callback<ItemId>,
) -> impl IntoView {
    let store = expect_context::<AppStore>();
    let all_items = Memo::new(move |_| store.items.get().into_values().collect::<Vec<Item>>());
    let now = Signal::derive(move || {
        let _ = store.now_tick.get();
        store.calendar.get_untracked().effective_now(Timestamp::now())
    });

    view! {
        <CollectionView
            kind=CollectionKind::Trash
            all_items=all_items
            today=store.today
            now=now
            tz=store.tz
            on_back=on_back
            on_open_edit=Callback::new(|_| {})
            on_toggle_item=Callback::new(|_| {})
            on_delete_item=Callback::new(|_| {})
            on_restore_item=on_restore_item
        />
    }
}
