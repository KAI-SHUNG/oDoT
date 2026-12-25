use crate::store::AppStore;
use crate::view_model::trash_items_desc;
use leptos::prelude::*;
use protocol::{Item, ItemId};
use ui::{SubpageHeader, TrashList};

#[component]
pub fn TrashPage(
    on_back: Callback<()>,
    on_restore_item: Callback<ItemId>,
) -> impl IntoView {
    let store = expect_context::<AppStore>();

    let trashed_items = Memo::new(move |_| {
        let all = store.items.get().into_values().collect::<Vec<Item>>();
        trash_items_desc(&all)
    });

    view! {
        <main class="web-main trash-page">
            <SubpageHeader title="回收站" on_back=on_back />

            <section class="flat-list-content">
                {move || {
                    view! {
                        <TrashList
                            items=trashed_items.get()
                            today=store.today.get()
                            tz=store.tz.get()
                            on_restore=on_restore_item
                        />
                    }
                }}
            </section>
        </main>
    }
}
