use crate::components::{
    InlineCalendar, IosTimeWheel, SegmentedControl, SegmentedOption, ToggleSwitch,
};
use crate::format::format_relative_date;
use crate::forms::ItemFormDraft;
use crate::icons::{IconBell, IconCalendar, IconClock};
use leptos::prelude::*;
use protocol::{CivilDate, ItemKind, Timestamp, TzName};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveDrawer {
    Date,
    Time,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimeSlot {
    Start,
    End,
}

/// Unified schedule & reminder card section shared by Web and Windows item forms.
#[component]
pub fn ScheduleCard(
    draft: ReadSignal<ItemFormDraft>,
    set_draft: WriteSignal<ItemFormDraft>,
    #[prop(into)] today: Signal<CivilDate>,
    #[prop(into)] now: Signal<Timestamp>,
    #[prop(into)] tz: Signal<TzName>,
    #[prop(optional, into)] week_start: Option<Signal<u8>>,
) -> impl IntoView {
    let (time_slot, set_time_slot) = signal(TimeSlot::Start);
    let (drawer, set_drawer) = signal(Option::<ActiveDrawer>::None);

    let kind_options = vec![
        SegmentedOption::new(ItemKind::Todo, "待办"),
        SegmentedOption::new(ItemKind::Event, "日程"),
    ];
    let is_event = Signal::derive(move || draft.get().kind == ItemKind::Event);
    let date_on = Signal::derive(move || {
        let d = draft.get();
        d.date_enabled || d.kind == ItemKind::Event
    });
    let time_on = Signal::derive(move || {
        let d = draft.get();
        d.time_enabled || d.kind == ItemKind::Event
    });

    view! {
        <section class="dtd-form-card">
            <div class="dtd-form-row">
                <span class="dtd-form-label">"类型"</span>
                <SegmentedControl
                    options=kind_options
                    aria_label="条目类型"
                    value=Signal::derive(move || draft.get().kind)
                    on_change=Callback::new(move |k: ItemKind| {
                        set_draft.update(|d| d.set_kind(k));
                    })
                />
            </div>

            <div class="dtd-form-divider"></div>

            <div
                class="dtd-form-row dtd-form-row-clickable"
                on:click=move |_| {
                    if !date_on.get_untracked() {
                        set_draft.update(|d| d.date_enabled = true);
                        set_drawer.set(Some(ActiveDrawer::Date));
                    } else if drawer.get_untracked() == Some(ActiveDrawer::Date) {
                        set_drawer.set(None);
                    } else {
                        set_drawer.set(Some(ActiveDrawer::Date));
                    }
                }
            >
                <div class="dtd-form-lead">
                    <span class="dtd-form-icon"><IconCalendar size=17 /></span>
                    <div class="dtd-form-stack">
                        <span class="dtd-form-label">"日期"</span>
                        {move || {
                            date_on.get().then(|| {
                                let label = format_relative_date(draft.get().selected_date, today.get());
                                view! { <span class="dtd-form-value">{label}</span> }
                            })
                        }}
                    </div>
                </div>
                <ToggleSwitch
                    checked=date_on
                    disabled=is_event
                    on_change=Callback::new(move |on: bool| {
                        if is_event.get_untracked() {
                            return;
                        }
                        set_draft.update(|d| {
                            d.date_enabled = on;
                            if !on {
                                d.time_enabled = false;
                            }
                        });
                        set_drawer.set(if on { Some(ActiveDrawer::Date) } else { None });
                    })
                />
            </div>

            <Show when=move || date_on.get() && drawer.get() == Some(ActiveDrawer::Date)>
                <div class="dtd-time-drawer">
                    <InlineCalendar
                        selected=Signal::derive(move || draft.get().selected_date)
                        today=today
                        week_start=Signal::derive(move || week_start.map_or(1, |s| s.get()))
                        on_select=Callback::new(move |date| set_draft.update(|d| d.select_date(date)))
                    />
                </div>
            </Show>

            <div class="dtd-form-divider"></div>

            <div
                class="dtd-form-row dtd-form-row-clickable"
                on:click=move |_| {
                    if !time_on.get_untracked() {
                        set_draft.update(|d| {
                            d.date_enabled = true;
                            d.time_enabled = true;
                        });
                        set_drawer.set(Some(ActiveDrawer::Time));
                    } else if drawer.get_untracked() == Some(ActiveDrawer::Time) {
                        set_drawer.set(None);
                    } else {
                        set_drawer.set(Some(ActiveDrawer::Time));
                    }
                }
            >
                <div class="dtd-form-lead">
                    <span class="dtd-form-icon"><IconClock size=17 /></span>
                    <div class="dtd-form-stack">
                        <span class="dtd-form-label">"时间"</span>
                        {move || {
                            let d = draft.get();
                            if d.time_enabled || d.kind == ItemKind::Event {
                                let label = if d.kind == ItemKind::Event {
                                    format!("{}–{}", d.start_time, d.end_time)
                                } else {
                                    d.start_time
                                };
                                Some(view! { <span class="dtd-form-value">{label}</span> })
                            } else if d.date_enabled {
                                let slot = d.default_slot_hm(now.get(), &tz.get());
                                Some(view! { <span class="dtd-form-value">{format!("默认 {slot}")}</span> })
                            } else {
                                None
                            }
                        }}
                    </div>
                </div>
                <ToggleSwitch
                    checked=time_on
                    disabled=is_event
                    on_change=Callback::new(move |on: bool| {
                        if is_event.get_untracked() {
                            return;
                        }
                        set_draft.update(|d| {
                            d.time_enabled = on;
                            if on {
                                d.date_enabled = true;
                            }
                        });
                        if on {
                            set_drawer.set(Some(ActiveDrawer::Time));
                        } else if drawer.get_untracked() == Some(ActiveDrawer::Time) {
                            set_drawer.set(None);
                        }
                    })
                />
            </div>

            <Show when=move || time_on.get() && drawer.get() == Some(ActiveDrawer::Time)>
                <div class="dtd-time-drawer">
                    <Show when=move || is_event.get()>
                        <div class="dtd-slot-tabs">
                            <button
                                type="button"
                                class="dtd-slot-tab"
                                data-active=move || if time_slot.get() == TimeSlot::Start { "true" } else { "false" }
                                on:click=move |_| set_time_slot.set(TimeSlot::Start)
                            >
                                {move || format!("开始 {}", draft.get().start_time)}
                            </button>
                            <button
                                type="button"
                                class="dtd-slot-tab"
                                data-active=move || if time_slot.get() == TimeSlot::End { "true" } else { "false" }
                                on:click=move |_| set_time_slot.set(TimeSlot::End)
                            >
                                {move || format!("结束 {}", draft.get().end_time)}
                            </button>
                        </div>
                    </Show>
                    <IosTimeWheel
                        value=Signal::derive(move || {
                            let d = draft.get();
                            if d.kind == ItemKind::Event && time_slot.get() == TimeSlot::End {
                                d.end_time
                            } else {
                                d.start_time
                            }
                        })
                        on_change=Callback::new(move |next: String| {
                            set_draft.update(|d| {
                                if d.kind == ItemKind::Event && time_slot.get_untracked() == TimeSlot::End {
                                    d.end_time = next;
                                } else {
                                    d.set_start_time(next);
                                }
                            });
                        })
                    />
                </div>
            </Show>

            <div class="dtd-form-divider"></div>

            <div class="dtd-form-row">
                <div class="dtd-form-lead">
                    <span class="dtd-form-icon"><IconBell size=17 /></span>
                    <span class="dtd-form-label">"提醒"</span>
                </div>
                <select
                    class="dtd-inline-select"
                    disabled=move || !date_on.get()
                    prop:value=move || draft.get().reminder_opt
                    on:change=move |ev| set_draft.update(|d| d.reminder_opt = event_target_value(&ev))
                >
                    <option value="default">
                        {move || {
                            if is_event.get() {
                                "默认（提前 1 小时）"
                            } else {
                                "默认（准时·每小时）"
                            }
                        }}
                    </option>
                    <option value="none">"不提醒"</option>
                    <option value="0">"准时"</option>
                    <option value="15">"提前 15 分钟"</option>
                    <option value="30">"提前 30 分钟"</option>
                    <option value="60">"提前 1 小时"</option>
                    <option value="1440">"提前 1 天"</option>
                </select>
            </div>
        </section>
    }
}
