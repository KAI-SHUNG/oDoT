use crate::bridge;
use crate::keymap::FocusZone;
use protocol::{CivilDate, Item, ItemId, ItemKind, Timestamp, TzName, is_overdue};
use ui::format::{ScheduleFormatContext, format_schedule_in};
use ui::icons::IconEventCalendar;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn IslandItemSection(
    title: &'static str,
    #[prop(into)] grouped_day: Signal<Option<CivilDate>>,
    items: Signal<Vec<Item>>,
    base_idx: Signal<usize>,
    today: ReadSignal<CivilDate>,
    tz: ReadSignal<TzName>,
    focus_zone: ReadSignal<FocusZone>,
    selected_idx: ReadSignal<Option<usize>>,
    editing_id: ReadSignal<Option<ItemId>>,
    edit_text: ReadSignal<String>,
    set_focus_zone: WriteSignal<FocusZone>,
    set_selected_idx: WriteSignal<Option<usize>>,
    set_edit_text: WriteSignal<String>,
    set_composing: WriteSignal<bool>,
    on_toast: Callback<String>,
) -> impl IntoView {
    view! {
        <div class="island-group gi-text">{title}</div>
        {move || {
            let list = items.get();
            if list.is_empty() {
                return view! { <div class="island-empty gi-text">"无"</div> }.into_any();
            }
            let td = today.get();
            let zone = tz.get();
            let sched_ctx = grouped_day
                .get()
                .map_or(ScheduleFormatContext::Standalone, ScheduleFormatContext::GroupedDay);
            let base = base_idx.get();
            let now = Timestamp::now();
            list.into_iter()
                .enumerate()
                .map(move |(offset, item)| {
                    let idx = base + offset;
                    let id = item.id;
                    let is_event = item.kind == ItemKind::Event;
                    let over = is_overdue(&item, td, now);
                    let time_label = item
                        .schedule
                        .as_ref()
                        .map(|s| format_schedule_in(s, td, &zone, sched_ctx))
                        .unwrap_or_default();
                    let title_str = item.title.clone();
                    let done_title = item.title.clone();
                    view! {
                        <div
                            class=move || {
                                if focus_zone.get() == FocusZone::List && selected_idx.get() == Some(idx) {
                                    "island-row is-selected"
                                } else {
                                    "island-row"
                                }
                            }
                            on:click=move |_| {
                                set_focus_zone.set(FocusZone::List);
                                set_selected_idx.set(Some(idx));
                            }
                        >
                            {if is_event {
                                view! {
                                    <span class="dtd-event-calendar island-event-calendar" aria-label="日程">
                                        <IconEventCalendar size=15 />
                                    </span>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <span
                                        class="island-cb"
                                        on:click=move |ev| {
                                            ev.stop_propagation();
                                            let t = done_title.clone();
                                            spawn_local(async move {
                                                if bridge::item_complete(id).await.is_ok() {
                                                    on_toast.run(format!("已完成「{t}」 · Ctrl+Z 撤销"));
                                                }
                                            });
                                        }
                                    ></span>
                                }.into_any()
                            }}
                            <span class="island-title gi-text">
                                {move || {
                                    if editing_id.get() == Some(id) {
                                        view! {
                                            <input
                                                id="island-inline-edit"
                                                class="island-inline-input"
                                                prop:value=move || edit_text.get()
                                                on:input=move |ev| set_edit_text.set(event_target_value(&ev))
                                                on:compositionstart=move |_| {
                                                    set_composing.set(true);
                                                    spawn_local(bridge::island_set_composing(true));
                                                }
                                                on:compositionend=move |_| {
                                                    set_composing.set(false);
                                                    spawn_local(bridge::island_set_composing(false));
                                                }
                                            />
                                        }.into_any()
                                    } else {
                                        view! { {title_str.clone()} }.into_any()
                                    }
                                }}
                            </span>
                            <span class=if over { "island-time gi-text is-overdue" } else { "island-time gi-text" }>
                                {time_label}
                            </span>
                        </div>
                    }
                })
                .collect_view()
                .into_any()
        }}
    }
}
