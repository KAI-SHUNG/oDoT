use crate::bridge::ConnStatus;
use crate::components::main_item_list::MainItemList;
use dotodo_protocol::{
    CivilDate, Item, ItemId, Timestamp, TzName, all_open_items, done_items_desc,
    today_active_items, tomorrow_active_items, trash_items_desc,
};
use dotodo_ui::{
    Card, ConnDot, ConnState, IconButton, QuickAddBar, QuickAddSubmit,
    icons::{IconChevronRight, IconLogout, IconPlus, IconRedo, IconSettings, IconUndo},
};
use leptos::prelude::*;

#[component]
pub fn MainHomeView(
    all_items: Memo<Vec<Item>>,
    today: ReadSignal<CivilDate>,
    tz: ReadSignal<TzName>,
    conn: ReadSignal<ConnStatus>,
    can_undo: ReadSignal<bool>,
    can_redo: ReadSignal<bool>,
    on_quick_add: Callback<QuickAddSubmit>,
    on_open_new: Callback<()>,
    on_open_edit: Callback<Item>,
    on_open_done: Callback<()>,
    on_open_all: Callback<()>,
    on_open_trash: Callback<()>,
    on_open_settings: Callback<()>,
    on_logout: Callback<()>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
    on_undo: Callback<()>,
    on_redo: Callback<()>,
) -> impl IntoView {
    let today_items = Memo::new(move |_| {
        today_active_items(&all_items.get(), today.get(), Timestamp::now(), &tz.get())
    });
    let tomorrow_items = Memo::new(move |_| {
        tomorrow_active_items(&all_items.get(), today.get(), Timestamp::now(), &tz.get())
    });
    let done_count = Memo::new(move |_| {
        done_items_desc(&all_items.get(), today.get(), Timestamp::now(), &tz.get()).len()
    });
    let open_count = Memo::new(move |_| {
        all_open_items(&all_items.get(), today.get(), Timestamp::now(), &tz.get()).len()
    });
    let trash_count = Memo::new(move |_| trash_items_desc(&all_items.get()).len());

    let conn_state = Signal::derive(move || match conn.get() {
        ConnStatus::Online => ConnState::Connected,
        ConnStatus::Syncing => ConnState::Syncing,
        ConnStatus::Offline | ConnStatus::LoggedOut => ConnState::Offline,
    });

    view! {
        <main class="win-main-shell">
            <header class="win-home-header">
                <h1 class="win-home-title">"DoToDo"</h1>
                <div class="win-home-actions">
                    <IconButton label="设置" on_click=on_open_settings>
                        <IconSettings size=16 />
                    </IconButton>
                    <IconButton label="退出登录" on_click=on_logout>
                        <IconLogout size=16 />
                    </IconButton>
                </div>
            </header>

            <QuickAddBar
                today=today
                tz=tz
                placeholder="快速添加… 例如：明天 9点 开会 #工作"
                on_submit=on_quick_add
            />

            <Card class="win-day-card">
                <section class="win-day-section">
                    <div class="win-day-head">
                        <h2 class="win-day-title">"今天"</h2>
                        <ConnDot state=conn_state />
                    </div>
                    {move || view! {
                        <MainItemList
                            items=today_items.get()
                            today=today.get()
                            now=Timestamp::now()
                            tz=tz.get()
                            on_toggle_item=on_toggle_item
                            on_open_edit=on_open_edit
                            on_delete_item=on_delete_item
                        />
                    }}
                </section>

                <div class="win-day-divider" role="separator"></div>

                <section class="win-day-section">
                    <div class="win-day-head">
                        <h2 class="win-day-title">"明天"</h2>
                    </div>
                    {move || view! {
                        <MainItemList
                            items=tomorrow_items.get()
                            today=today.get()
                            now=Timestamp::now()
                            tz=tz.get()
                            on_toggle_item=on_toggle_item
                            on_open_edit=on_open_edit
                            on_delete_item=on_delete_item
                        />
                    }}
                </section>
            </Card>

            <div class="win-entry-stack">
                <button type="button" class="dtd-card win-entry-card" on:click=move |_| on_open_done.run(())>
                    <span class="win-entry-title">"完成"</span>
                    <span class="win-entry-meta">
                        <span class="win-entry-count">{move || count_str(done_count.get())}</span>
                        <IconChevronRight size=15 />
                    </span>
                </button>

                <button type="button" class="dtd-card win-entry-card" on:click=move |_| on_open_all.run(())>
                    <span class="win-entry-title">"全部"</span>
                    <span class="win-entry-meta">
                        <span class="win-entry-count">{move || count_str(open_count.get())}</span>
                        <IconChevronRight size=15 />
                    </span>
                </button>

                <button type="button" class="dtd-card win-entry-card" on:click=move |_| on_open_trash.run(())>
                    <span class="win-entry-title">"回收站"</span>
                    <span class="win-entry-meta">
                        <span class="win-entry-count">{move || count_str(trash_count.get())}</span>
                        <IconChevronRight size=15 />
                    </span>
                </button>
            </div>
        </main>

        <footer class="win-bottom-dock">
            <div class="win-bottom-inner">
                <button type="button" class="win-new-btn" on:click=move |_| on_open_new.run(())>
                    <span class="win-plus-circle"><IconPlus size=12 /></span>
                    <span>"新提醒事项"</span>
                </button>
                <div class="win-undo-group">
                    <button
                        type="button"
                        class="win-undo-btn"
                        title="撤销 (Ctrl+Z)"
                        disabled=move || !can_undo.get()
                        on:click=move |_| on_undo.run(())
                    >
                        <IconUndo size=14 />
                    </button>
                    <button
                        type="button"
                        class="win-undo-btn"
                        title="重做 (Ctrl+Y)"
                        disabled=move || !can_redo.get()
                        on:click=move |_| on_redo.run(())
                    >
                        <IconRedo size=14 />
                    </button>
                </div>
            </div>
        </footer>
    }
}

fn count_str(n: usize) -> String {
    if n > 0 { n.to_string() } else { String::new() }
}
