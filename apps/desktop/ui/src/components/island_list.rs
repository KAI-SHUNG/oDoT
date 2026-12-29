use crate::bridge;
use crate::keymap::FocusZone;
use leptos::prelude::*;
use protocol::{
    CivilDate, Item, ItemId, ItemKind, MoveTarget, OverdueStage, Timestamp, TzName, overdue_stage,
};
use ui::format::{ScheduleFormatContext, format_schedule_in};
use ui::icons::IconEventCalendar;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn IslandExpandedList(
    active_timed: Signal<Vec<Item>>,
    untimed_items: Signal<Vec<Item>>,
    today: ReadSignal<CivilDate>,
    #[prop(into)] now: Signal<Timestamp>,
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
    on_reorder_untimed: Callback<(ItemId, MoveTarget)>,
) -> impl IntoView {
    let timed_base = Signal::derive(|| 0usize);
    let untimed_base = Signal::derive(move || active_timed.get().len());
    view! {
        <div class="island-list">
            <Show when=move || !active_timed.get().is_empty()>
                <IslandItemSection
                    title="当前"
                    grouped_day=Signal::derive(move || Some(today.get()))
                    items=active_timed base_idx=timed_base today=today now=now tz=tz
                    focus_zone=focus_zone selected_idx=selected_idx editing_id=editing_id
                    edit_text=edit_text set_focus_zone=set_focus_zone
                    set_selected_idx=set_selected_idx set_edit_text=set_edit_text
                    set_composing=set_composing on_toast=on_toast
                    show_time=true
                />
            </Show>
            <Show when=move || !active_timed.get().is_empty() && !untimed_items.get().is_empty()>
                <div class="island-divider"></div>
            </Show>
            <Show when=move || !untimed_items.get().is_empty()>
                <IslandItemSection
                    title="待办"
                    grouped_day=Signal::derive(|| None)
                    items=untimed_items base_idx=untimed_base today=today now=now tz=tz
                    focus_zone=focus_zone selected_idx=selected_idx editing_id=editing_id
                    edit_text=edit_text set_focus_zone=set_focus_zone
                    set_selected_idx=set_selected_idx set_edit_text=set_edit_text
                    set_composing=set_composing on_toast=on_toast
                    show_time=false
                    reorderable=true
                    on_reorder=on_reorder_untimed
                />
            </Show>
            <Show when=move || active_timed.get().is_empty() && untimed_items.get().is_empty()>
                <div class="island-empty gi-text">"暂无待办"</div>
            </Show>
        </div>
    }
}

#[component]
pub fn IslandItemSection(
    title: &'static str,
    #[prop(into)] grouped_day: Signal<Option<CivilDate>>,
    items: Signal<Vec<Item>>,
    base_idx: Signal<usize>,
    today: ReadSignal<CivilDate>,
    #[prop(into)] now: Signal<Timestamp>,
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
    #[prop(default = true)] show_time: bool,
    #[prop(default = false)] reorderable: bool,
    #[prop(optional)] on_reorder: Option<Callback<(ItemId, MoveTarget)>>,
) -> impl IntoView {
    let (dragging_id, set_dragging_id) = signal(Option::<ItemId>::None);
    let (drag_over_id, set_drag_over_id) = signal(Option::<ItemId>::None);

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
            let cur_now = now.get();
            let ids_order: Vec<ItemId> = list.iter().map(|i| i.id).collect();
            list.into_iter()
                .enumerate()
                .map(move |(offset, item)| {
                    let idx = base + offset;
                    let id = item.id;
                    let is_event = item.kind == ItemKind::Event;
                    let stage = if show_time {
                        overdue_stage(&item, td, cur_now)
                    } else {
                        OverdueStage::None
                    };
                    let time_label = if show_time {
                        item.schedule
                            .as_ref()
                            .map(|s| format_schedule_in(s, td, &zone, sched_ctx))
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let title_str = item.title.clone();
                    let done_title = item.title.clone();
                    let order_for_drop = ids_order.clone();
                    view! {
                        <div
                            class=move || {
                                let selected = focus_zone.get() == FocusZone::List
                                    && selected_idx.get() == Some(idx);
                                let drag_over = reorderable && drag_over_id.get() == Some(id);
                                match (selected, drag_over) {
                                    (true, true) => "island-row is-selected is-drag-over",
                                    (true, false) => "island-row is-selected",
                                    (false, true) => "island-row is-drag-over",
                                    (false, false) => "island-row",
                                }
                            }
                            draggable=move || if reorderable && editing_id.get() != Some(id) { "true" } else { "false" }
                            on:dragstart=move |_| {
                                if reorderable {
                                    set_dragging_id.set(Some(id));
                                }
                            }
                            on:dragover=move |ev: web_sys::DragEvent| {
                                if reorderable && dragging_id.get_untracked().is_some_and(|src| src != id) {
                                    ev.prevent_default();
                                    set_drag_over_id.set(Some(id));
                                }
                            }
                            on:dragleave=move |_| {
                                if drag_over_id.get_untracked() == Some(id) {
                                    set_drag_over_id.set(None);
                                }
                            }
                            on:drop=move |ev: web_sys::DragEvent| {
                                if !reorderable {
                                    return;
                                }
                                ev.prevent_default();
                                let src_opt = dragging_id.get_untracked();
                                set_dragging_id.set(None);
                                set_drag_over_id.set(None);
                                if let (Some(src), Some(cb)) = (src_opt, on_reorder)
                                    && src != id
                                {
                                    let src_pos = order_for_drop.iter().position(|&x| x == src);
                                    let dst_pos = order_for_drop.iter().position(|&x| x == id);
                                    let target = match (src_pos, dst_pos) {
                                        (Some(s), Some(d)) if s < d => MoveTarget::AfterId(id),
                                        _ => MoveTarget::BeforeId(id),
                                    };
                                    cb.run((src, target));
                                }
                            }
                            on:dragend=move |_| {
                                set_dragging_id.set(None);
                                set_drag_over_id.set(None);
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
                            {(!time_label.is_empty()).then(|| {
                                let time_cls = match stage {
                                    OverdueStage::Critical => "island-time gi-text is-overdue",
                                    OverdueStage::Grace => "island-time gi-text is-overdue-grace",
                                    OverdueStage::None => "island-time gi-text",
                                };
                                view! {
                                    <span class=time_cls>
                                        {time_label}
                                    </span>
                                }
                            })}
                        </div>
                    }
                })
                .collect_view()
                .into_any()
        }}
    }
}
