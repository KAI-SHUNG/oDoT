use crate::components::{FloatingNewReminderBar, ItemList};
use crate::store::AppStore;
use crate::view_model::{
    all_open_items, done_items_desc, today_active_items, tomorrow_active_items, trash_items_desc,
};
use leptos::prelude::*;
use protocol::{Item, ItemId, Timestamp};
use ui::{
    Card, ConnDot, EntryCard, IconButton,
    format::ScheduleFormatContext,
    icons::{IconLogout, IconSettings},
};

#[component]
pub fn ListPage(
    app_name: String,
    on_open_new: Callback<()>,
    on_open_edit: Callback<Item>,
    on_open_done: Callback<()>,
    on_open_all: Callback<()>,
    on_open_trash: Callback<()>,
    on_open_settings: Callback<()>,
    on_logout: Callback<()>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
) -> impl IntoView {
    let store = expect_context::<AppStore>();

    let all_items = Memo::new(move |_| store.items.get().into_values().collect::<Vec<Item>>());

    let today_items = Memo::new(move |_| {
        let _ = store.now_tick.get();
        let now = store.calendar.get_untracked().effective_now(Timestamp::now());
        today_active_items(&all_items.get(), store.today.get(), now, &store.tz.get())
    });

    let tomorrow_items = Memo::new(move |_| {
        let _ = store.now_tick.get();
        let now = store.calendar.get_untracked().effective_now(Timestamp::now());
        tomorrow_active_items(&all_items.get(), store.today.get(), now, &store.tz.get())
    });

    let done_count = Memo::new(move |_| {
        let _ = store.now_tick.get();
        let now = store.calendar.get_untracked().effective_now(Timestamp::now());
        done_items_desc(&all_items.get(), store.today.get(), now, &store.tz.get()).len()
    });

    let open_count = Memo::new(move |_| {
        let _ = store.now_tick.get();
        let now = store.calendar.get_untracked().effective_now(Timestamp::now());
        all_open_items(&all_items.get(), store.today.get(), now, &store.tz.get()).len()
    });

    let trash_count = Memo::new(move |_| trash_items_desc(&all_items.get()).len());

    view! {
        <main class="web-main">
            <header class="dtd-home-header">
                <h1 class="dtd-home-title">{app_name}</h1>
                <div class="dtd-home-actions">
                    <IconButton label="设置" on_click=on_open_settings>
                        <IconSettings size=20 />
                    </IconButton>
                    <IconButton label="退出登录" on_click=on_logout>
                        <IconLogout size=20 />
                    </IconButton>
                </div>
            </header>

            <Card class="dtd-day-card">
                <section class="dtd-day-section">
                    <div class="dtd-day-head">
                        <h2 class="dtd-day-title">"今天"</h2>
                        <ConnDot state=Signal::derive(move || store.conn.get()) />
                    </div>

                    {move || {
                        let items = today_items.get();
                        let today = store.today.get();
                        let tz = store.tz.get();
                        let now = Timestamp::now();

                        view! {
                            <ItemList
                                items=items
                                today=today
                                now=now
                                tz=tz
                                schedule_ctx=ScheduleFormatContext::GroupedDay(today)
                                on_toggle_item=on_toggle_item
                                on_open_edit=on_open_edit
                                on_delete_item=on_delete_item
                            />
                        }
                    }}
                </section>

                <div class="dtd-day-divider" role="separator"></div>

                <section class="dtd-day-section">
                    <div class="dtd-day-head">
                        <h2 class="dtd-day-title">"明天"</h2>
                    </div>

                    {move || {
                        let items = tomorrow_items.get();
                        let today = store.today.get();
                        let tz = store.tz.get();
                        let now = Timestamp::now();
                        let tmr_ctx = today.tomorrow().ok().map_or(
                            ScheduleFormatContext::Standalone,
                            ScheduleFormatContext::GroupedDay,
                        );

                        view! {
                            <ItemList
                                items=items
                                today=today
                                now=now
                                tz=tz
                                schedule_ctx=tmr_ctx
                                on_toggle_item=on_toggle_item
                                on_open_edit=on_open_edit
                                on_delete_item=on_delete_item
                            />
                        }
                    }}
                </section>
            </Card>

            <div class="dtd-entry-stack">
                <EntryCard title="完成" count=done_count on_click=on_open_done />
                <EntryCard title="全部" count=open_count on_click=on_open_all />
                <EntryCard title="回收站" count=trash_count on_click=on_open_trash />
            </div>
        </main>

        <FloatingNewReminderBar on_open_new=on_open_new />
    }
}
