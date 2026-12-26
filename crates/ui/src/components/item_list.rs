use crate::components::ItemRow;
use crate::format::ScheduleFormatContext;
use crate::icons::IconClose;
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, Timestamp, TzName};

/// Shared item list used by Home day sections and Collection views across Web and Windows.
///
/// - Row dividers live on `.dtd-clean-list > *` in `assets/styles/components.css`, guaranteeing
///   identical dividers on both platforms.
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
    #[prop(optional_no_strip)] wrap_row: Option<Callback<(ItemId, AnyView), AnyView>>,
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
                    let row_view = view! {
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
                    }
                    .into_any();

                    if let Some(wrapper) = wrap_row {
                        wrapper.run((id, row_view))
                    } else {
                        view! {
                            <div class="dtd-row-wrap">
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
