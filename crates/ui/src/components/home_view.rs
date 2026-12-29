use crate::components::{Card, ConnDot, ConnState, EntryCard, ItemListView, QuickAddBar, QuickAddSubmit};
use crate::format::ScheduleFormatContext;
use crate::icons::{IconLogout, IconSettings};
use crate::IconButton;
use client_core::compute_home_view_data;
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, MoveTarget, Timestamp, TzName};

/// Single-source-of-truth Home screen shared by Web (iOS 16 / desktop) and Windows Main Window.
///
/// Renders header, `QuickAddBar`, Untimed ("待办") + Today + Tomorrow grouped card with row
/// dividers, and Done / All / Trash entry cards using identical spacing and view-model computation.
#[component]
pub fn HomeView(
    #[prop(into)] title: String,
    #[prop(into)] all_items: Signal<Vec<Item>>,
    #[prop(into)] today: Signal<CivilDate>,
    #[prop(into)] now: Signal<Timestamp>,
    #[prop(into)] tz: Signal<TzName>,
    #[prop(into)] conn: Signal<ConnState>,
    #[prop(optional, into)] quick_add_busy: Signal<bool>,
    #[prop(optional, into)] settings_badge: Signal<bool>,
    on_quick_add: Callback<QuickAddSubmit>,
    on_open_edit: Callback<Item>,
    on_open_done: Callback<()>,
    on_open_all: Callback<()>,
    on_open_trash: Callback<()>,
    on_open_settings: Callback<()>,
    on_logout: Callback<()>,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_delete_item: Callback<ItemId>,
    #[prop(optional)] on_move_item: Option<Callback<(ItemId, MoveTarget)>>,
    #[prop(optional_no_strip)] wrap_row: Option<Callback<(ItemId, AnyView), AnyView>>,
) -> impl IntoView {
    let home_data = Memo::new(move |_| {
        compute_home_view_data(&all_items.get(), today.get(), now.get(), &tz.get())
    });
    let done_count = Signal::derive(move || home_data.get().done_count);
    let open_count = Signal::derive(move || home_data.get().open_count);
    let trash_count = Signal::derive(move || home_data.get().trash_count);

    view! {
        <main class="dtd-main-stack">
            <header class="dtd-home-header">
                <h1 class="dtd-home-title">{title}</h1>
                <div class="dtd-home-actions">
                    <IconButton label="设置" on_click=on_open_settings>
                        <IconSettings size=20 />
                        <Show when=move || settings_badge.get()>
                            <span class="dtd-badge-dot" aria-label="有可用更新"></span>
                        </Show>
                    </IconButton>
                    <IconButton label="退出登录" on_click=on_logout>
                        <IconLogout size=20 />
                    </IconButton>
                </div>
            </header>

            <QuickAddBar
                today=today
                tz=tz
                busy=quick_add_busy
                on_submit=on_quick_add
            />

            <Card class="dtd-day-card">
                <section class="dtd-day-section">
                    <div class="dtd-day-head">
                        <h2 class="dtd-day-title">"待办"</h2>
                        <ConnDot state=conn />
                    </div>
                    {move || {
                        let td = today.get();
                        let cur_now = now.get();
                        let cur_tz = tz.get();
                        let items = home_data.get().untimed_items;
                        view! {
                            <ItemListView
                                items=items
                                today=td
                                now=cur_now
                                tz=cur_tz
                                on_toggle_item=on_toggle_item
                                on_open_edit=on_open_edit
                                on_delete_item=on_delete_item
                                on_move_item=on_move_item
                                wrap_row=wrap_row
                            />
                        }
                    }}
                </section>

                <div class="dtd-day-divider" role="separator"></div>

                <section class="dtd-day-section">
                    <div class="dtd-day-head">
                        <h2 class="dtd-day-title">"今天"</h2>
                    </div>
                    {move || {
                        let td = today.get();
                        let cur_now = now.get();
                        let cur_tz = tz.get();
                        let items = home_data.get().today_items;
                        view! {
                            <ItemListView
                                items=items
                                today=td
                                now=cur_now
                                tz=cur_tz
                                schedule_ctx=ScheduleFormatContext::GroupedDay(td)
                                on_toggle_item=on_toggle_item
                                on_open_edit=on_open_edit
                                on_delete_item=on_delete_item
                                wrap_row=wrap_row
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
                        let td = today.get();
                        let cur_now = now.get();
                        let cur_tz = tz.get();
                        let items = home_data.get().tomorrow_items;
                        let tmr_ctx = td.tomorrow().ok().map_or(
                            ScheduleFormatContext::Standalone,
                            ScheduleFormatContext::GroupedDay,
                        );
                        view! {
                            <ItemListView
                                items=items
                                today=td
                                now=cur_now
                                tz=cur_tz
                                schedule_ctx=tmr_ctx
                                on_toggle_item=on_toggle_item
                                on_open_edit=on_open_edit
                                on_delete_item=on_delete_item
                                wrap_row=wrap_row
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
    }
}
