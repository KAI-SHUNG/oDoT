use crate::components::ItemList;
use crate::store::AppStore;
use crate::view_model::done_items_desc;
use leptos::prelude::*;
use protocol::{Item, ItemId, Timestamp};
use ui::SubpageHeader;

#[component]
pub fn DonePage(
    on_back: Callback<()>,
    on_open_edit: Callback<Item>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
) -> impl IntoView {
    let store = expect_context::<AppStore>();

    let done_items = Memo::new(move |_| {
        let all = store.items.get().into_values().collect::<Vec<Item>>();
        done_items_desc(&all, store.today.get(), Timestamp::now(), &store.tz.get())
    });

    view! {
        <main class="web-main dtd-done-view">
            <SubpageHeader title="完成" on_back=on_back />

            <section class="flat-list-content">
                {move || {
                    view! {
                        <ItemList
                            items=done_items.get()
                            today=store.today.get()
                            now=Timestamp::now()
                            tz=store.tz.get()
                            on_toggle_item=on_toggle_item
                            on_open_edit=on_open_edit
                            on_delete_item=on_delete_item
                            force_done=true
                        />
                    }
                    .into_any()
                }}
            </section>
        </main>
    }
}
