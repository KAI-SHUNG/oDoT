use crate::components::main_item_list::MainItemList;
use dotodo_protocol::{
    CivilDate, Item, ItemId, Timestamp, TzName, all_open_items, done_items_desc, trash_items_desc,
};
use dotodo_ui::{Button, Card, format::format_schedule, icons::IconChevronLeft};
use leptos::prelude::*;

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

    view! {
        <main class="win-main-shell">
            <header class="win-sub-header">
                <button type="button" class="win-back-btn" on:click=move |_| on_back.run(())>
                    <IconChevronLeft size=18 />
                    <span>"返回"</span>
                </button>
                <h2 class="win-sub-title">{title}</h2>
                <span class="win-sub-right" aria-hidden="true"></span>
            </header>

            <Card class="win-day-card">
                <section class="win-day-section">
                    {move || {
                        let items = filtered.get();
                        let t = today.get();
                        let z = tz.get();
                        if kind == CollectionKind::Trash {
                            if items.is_empty() {
                                return view! { <div class="dtd-empty">"无"</div> }.into_any();
                            }
                            return view! {
                                <div class="win-clean-list">
                                    {items.into_iter().map(move |item| {
                                        let id = item.id;
                                        let sched = item.schedule.as_ref().map(|s| format_schedule(s, t, &z));
                                        view! {
                                            <div class="win-trash-row">
                                                <div class="win-form-stack">
                                                    <div class="clean-row-title">{item.title}</div>
                                                    {sched.map(|lbl| view! {
                                                        <span class="clean-row-date">{lbl}</span>
                                                    })}
                                                </div>
                                                <Button on_click=Callback::new(move |_| on_restore_item.run(id))>
                                                    "恢复"
                                                </Button>
                                            </div>
                                        }
                                    }).collect_view()}
                                </div>
                            }.into_any();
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
