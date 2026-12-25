use crate::components::main_item_list::MainItemList;
use leptos::prelude::*;
use protocol::{
    CivilDate, Item, ItemId, Timestamp, TzName, all_open_items, done_items_desc, trash_items_desc,
};
use ui::{Card, SubpageHeader, TrashList};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
    Done,
    All,
    Trash,
}

#[component]
pub fn MainCollectionView(
    kind: CollectionKind,
    all_items: Memo<Vec<Item>>,
    today: ReadSignal<CivilDate>,
    tz: ReadSignal<TzName>,
    on_back: Callback<()>,
    on_open_edit: Callback<Item>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
    on_restore_item: Callback<ItemId>,
) -> impl IntoView {
    let title = match kind {
        CollectionKind::Done => "完成",
        CollectionKind::All => "全部",
        CollectionKind::Trash => "回收站",
    };

    let filtered = Memo::new(move |_| match kind {
        CollectionKind::Done => {
            done_items_desc(&all_items.get(), today.get(), Timestamp::now(), &tz.get())
        }
        CollectionKind::All => {
            all_open_items(&all_items.get(), today.get(), Timestamp::now(), &tz.get())
        }
        CollectionKind::Trash => trash_items_desc(&all_items.get()),
    });

    let shell_cls = if kind == CollectionKind::Done {
        "win-main-shell dtd-done-view"
    } else {
        "win-main-shell"
    };

    view! {
        <main class=shell_cls>
            <SubpageHeader title=title on_back=on_back />

            <Card class="dtd-day-card">
                <section class="dtd-day-section">
                    {move || {
                        let items = filtered.get();
                        let t = today.get();
                        let z = tz.get();
                        if kind == CollectionKind::Trash {
                            return view! {
                                <TrashList items=items today=t tz=z on_restore=on_restore_item />
                            }
                            .into_any();
                        }

                        view! {
                            <MainItemList
                                items=items
                                today=t
                                now=Timestamp::now()
                                tz=z
                                on_toggle_item=on_toggle_item
                                on_open_edit=on_open_edit
                                on_delete_item=on_delete_item
                                force_done=kind == CollectionKind::Done
                            />
                        }
                        .into_any()
                    }}
                </section>
            </Card>
        </main>
    }
}
