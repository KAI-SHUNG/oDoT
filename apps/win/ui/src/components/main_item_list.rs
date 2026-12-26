use protocol::{CivilDate, Item, ItemId, Timestamp, TzName};
use ui::{ItemRow, format::ScheduleFormatContext, icons::IconClose};
use leptos::prelude::*;

/// Desktop item list wrapping shared `ui::ItemRow` with hover delete icon button.
#[component]
pub fn MainItemList(
    items: Vec<Item>,
    today: CivilDate,
    now: Timestamp,
    tz: TzName,
    on_toggle_item: Callback<(ItemId, bool)>,
    on_open_edit: Callback<Item>,
    on_delete_item: Callback<ItemId>,
    #[prop(default = false)] force_done: bool,
    #[prop(default = ScheduleFormatContext::Standalone)] schedule_ctx: ScheduleFormatContext,
) -> impl IntoView {
    if items.is_empty() {
        return view! { <div class="dtd-empty">"无"</div> }.into_any();
    }
    view! {
        <div class="dtd-clean-list">
            {items
                .into_iter()
                .map(move |item| {
                    let id = item.id;
                    view! {
                        <div class="win-row-wrap">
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
                            <button
                                type="button"
                                class="win-row-del"
                                title="移入回收站"
                                aria-label="删除"
                                on:click=move |ev: web_sys::MouseEvent| {
                                    ev.stop_propagation();
                                    on_delete_item.run(id);
                                }
                            >
                                <IconClose size=14 />
                            </button>
                        </div>
                    }
                })
                .collect_view()}
        </div>
    }
    .into_any()
}
