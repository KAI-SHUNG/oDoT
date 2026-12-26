use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, Timestamp, TzName};
pub use ui::CollectionKind;
use ui::CollectionView;

#[component]
pub fn MainCollectionView(
    kind: CollectionKind,
    all_items: Memo<Vec<Item>>,
    today: ReadSignal<CivilDate>,
    now: Signal<Timestamp>,
    tz: ReadSignal<TzName>,
    on_back: Callback<()>,
    on_open_edit: Callback<Item>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
    on_restore_item: Callback<ItemId>,
) -> impl IntoView {
    view! {
        <CollectionView
            kind=kind
            all_items=all_items
            today=today
            now=now
            tz=tz
            on_back=on_back
            on_open_edit=on_open_edit
            on_toggle_item=on_toggle_item
            on_delete_item=on_delete_item
            on_restore_item=on_restore_item
        />
    }
}
