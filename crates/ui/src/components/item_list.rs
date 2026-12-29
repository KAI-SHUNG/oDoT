use crate::components::ItemRow;
use crate::format::ScheduleFormatContext;
use crate::icons::{IconArrowDown, IconArrowUp, IconClose, IconPin};
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, MoveTarget, Timestamp, TzName};

/// Shared item list used by Home sections and Collection views across Web and Windows.
///
/// - Row dividers live on `.dtd-clean-list > *` in `assets/styles/components.css`, guaranteeing
///   identical dividers on both platforms.
/// - When `on_move_item` is `Some` and the list has 2+ items, renders lightweight reorder controls
///   (pin-to-top for items below index 1, plus up/down buttons) inside the row so reordering works
///   identically across touch mobile and desktop without interfering with swipe-to-delete.
/// - When `wrap_row` is `Some` (e.g., Web's `<SwipeToDeleteRow>`), each row is wrapped by the
///   platform adapter; when `None` (desktop), renders the standard hover-delete icon button.
#[component]
pub fn ItemListView(
    items: Vec<Item>,
    today: CivilDate,
    now: Timestamp,
    tz: TzName,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_open_edit: Callback<Item>,
    on_delete_item: Callback<ItemId>,
    #[prop(default = false)] force_done: bool,
    #[prop(default = ScheduleFormatContext::Standalone)] schedule_ctx: ScheduleFormatContext,
    #[prop(optional_no_strip)] on_move_item: Option<Callback<(ItemId, MoveTarget)>>,
    #[prop(optional_no_strip)] wrap_row: Option<Callback<(ItemId, AnyView), AnyView>>,
) -> impl IntoView {
    if items.is_empty() {
        return view! { <div class="dtd-empty">"无"</div> }.into_any();
    }

    let total = items.len();
    let ids: Vec<ItemId> = items.iter().map(|i| i.id).collect();
    let show_reorder = on_move_item.is_some() && total > 1;

    view! {
        <div class="dtd-clean-list">
            {items
                .into_iter()
                .enumerate()
                .map(move |(idx, item)| {
                    let id = item.id;
                    let first_id = ids[0];
                    let prev_id = idx.checked_sub(1).map(|i| ids[i]);
                    let next_id = (idx + 1 < total).then(|| ids[idx + 1]);

                    let core_row = view! {
                        <ItemRow
                            item=item
                            today=today
                            now=now
                            tz=tz.clone()
                            on_toggle=on_toggle_item
                            on_select=on_open_edit
                            force_done=force_done
                            schedule_ctx=schedule_ctx
                        />
                    };

                    let row_view = if let (true, Some(move_cb)) = (show_reorder, on_move_item) {
                        view! {
                            <div class="dtd-reorder-row">
                                {core_row}
                                <div
                                    class="dtd-reorder-actions"
                                    on:click=move |ev: leptos::ev::MouseEvent| ev.stop_propagation()
                                >
                                    {(idx > 1).then(|| view! {
                                        <button
                                            type="button"
                                            class="dtd-reorder-btn"
                                            title="置顶"
                                            aria-label="置顶"
                                            on:click=move |_| move_cb.run((id, MoveTarget::BeforeId(first_id)))
                                        >
                                            <IconPin size=13 />
                                        </button>
                                    })}
                                    {prev_id.map(|pid| view! {
                                        <button
                                            type="button"
                                            class="dtd-reorder-btn"
                                            title="上移"
                                            aria-label="上移"
                                            on:click=move |_| move_cb.run((id, MoveTarget::BeforeId(pid)))
                                        >
                                            <IconArrowUp size=15 />
                                        </button>
                                    })}
                                    {next_id.map(|nid| view! {
                                        <button
                                            type="button"
                                            class="dtd-reorder-btn"
                                            title="下移"
                                            aria-label="下移"
                                            on:click=move |_| move_cb.run((id, MoveTarget::AfterId(nid)))
                                        >
                                            <IconArrowDown size=15 />
                                        </button>
                                    })}
                                </div>
                            </div>
                        }
                        .into_any()
                    } else {
                        core_row.into_any()
                    };

                    if let Some(wrapper) = wrap_row {
                        wrapper.run((id, row_view))
                    } else {
                        view! {
                            <div class=if show_reorder { "dtd-row-wrap has-reorder" } else { "dtd-row-wrap" }>
                                {row_view}
                                <button
                                    type="button"
                                    class="dtd-row-del"
                                    title="移入回收站"
                                    aria-label="删除"
                                    on:click=move |ev: leptos::ev::MouseEvent| {
                                        ev.stop_propagation();
                                        on_delete_item.run(id);
                                    }
                                >
                                    <IconClose size=15 />
                                </button>
                            </div>
                        }
                        .into_any()
                    }
                })
                .collect_view()}
        </div>
    }
    .into_any()
}
