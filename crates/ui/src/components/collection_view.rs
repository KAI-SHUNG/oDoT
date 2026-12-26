use crate::components::{ItemListView, SubpageHeader, TrashList};
use leptos::prelude::*;
use protocol::{
    CivilDate, Item, ItemId, Timestamp, TzName, all_open_items, done_items_desc, trash_items_desc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
    Done,
    All,
    Trash,
}

impl CollectionKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Done => "完成",
            Self::All => "全部",
            Self::Trash => "回收站",
        }
    }
}

/// Single-source-of-truth Collection screen (Done / All / Trash) shared by Web and Windows.
///
/// Uses the iOS-16 flat white/black plain surface (`data-surface="plain"`) and unified row dividers.
#[component]
pub fn CollectionView(
    kind: CollectionKind,
    #[prop(into)] all_items: Signal<Vec<Item>>,
    #[prop(into)] today: Signal<CivilDate>,
    #[prop(into)] now: Signal<Timestamp>,
    #[prop(into)] tz: Signal<TzName>,
    on_back: Callback<()>,
    on_open_edit: Callback<Item>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
    on_restore_item: Callback<ItemId>,
    #[prop(optional_no_strip)] wrap_row: Option<Callback<(ItemId, AnyView), AnyView>>,
) -> impl IntoView {
    let filtered = Memo::new(move |_| match kind {
        CollectionKind::Done => {
            done_items_desc(&all_items.get(), today.get(), now.get(), &tz.get())
        }
        CollectionKind::All => all_open_items(&all_items.get(), today.get(), now.get(), &tz.get()),
        CollectionKind::Trash => trash_items_desc(&all_items.get()),
    });

    let shell_cls = match kind {
        CollectionKind::Done => "dtd-main-stack dtd-done-view",
        CollectionKind::All | CollectionKind::Trash => "dtd-main-stack",
    };

    view! {
        <main class=shell_cls>
            <SubpageHeader title=kind.title() on_back=on_back />

            <section class="dtd-flat-list">
                {move || {
                    let items = filtered.get();
                    let td = today.get();
                    let cur_now = now.get();
                    let cur_tz = tz.get();
                    if kind == CollectionKind::Trash {
                        return view! {
                            <TrashList items=items today=td tz=cur_tz on_restore=on_restore_item />
                        }
                        .into_any();
                    }
                    view! {
                        <ItemListView
                            items=items
                            today=td
                            now=cur_now
                            tz=cur_tz
                            on_toggle_item=on_toggle_item
                            on_open_edit=on_open_edit
                            on_delete_item=on_delete_item
                            force_done=kind == CollectionKind::Done
                            wrap_row=wrap_row
                        />
                    }
                    .into_any()
                }}
            </section>
        </main>
    }
}
