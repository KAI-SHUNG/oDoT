use crate::main_form::MainItemDraft;
use dotodo_protocol::{CivilDate, ItemKind};
use dotodo_ui::{
    InlineCalendar, IosTimeWheel, SegmentedControl, SegmentedOption, ToggleSwitch,
    icons::{IconBell, IconCalendar, IconClock},
};
use leptos::prelude::*;

/// Schedule & reminder card for the Main window ItemForm (reuses `dotodo-ui` InlineCalendar & TimeWheel).
#[component]
pub fn ScheduleCard(
    draft: ReadSignal<MainItemDraft>,
    set_draft: WriteSignal<MainItemDraft>,
    today: Signal<CivilDate>,
) -> impl IntoView {
    let (cal_open, set_cal_open) = signal(false);
    let (time_open, set_time_open) = signal(false);
    let (editing_end, set_editing_end) = signal(false);

    let kind_str = Signal::derive(move || match draft.get().kind {
        ItemKind::Todo => "todo".to_string(),
        ItemKind::Event => "event".to_string(),
    });
    let date_on = Signal::derive(move || {
        let d = draft.get();
        d.date_enabled || d.kind == ItemKind::Event
    });
    let time_on = Signal::derive(move || draft.get().time_enabled);
    let is_event = Signal::derive(move || draft.get().kind == ItemKind::Event);

    let time_wheel_val = Signal::derive(move || {
        let d = draft.get();
        if editing_end.get() && d.kind == ItemKind::Event {
            d.end_time
        } else {
            d.start_time
        }
    });

    view! {
        <section class="win-form-card">
            <div class="win-form-row">
                <span class="win-form-label">"类型"</span>
                <SegmentedControl
                    options=vec![
                        SegmentedOption::new("todo".to_string(), "待办"),
                        SegmentedOption::new("event".to_string(), "日程"),
                    ]
                    value=kind_str
                    aria_label="事项类型"
                    on_change=Callback::new(move |val: String| {
                        set_draft.update(|d| {
                            d.kind = if val == "event" { ItemKind::Event } else { ItemKind::Todo };
                            if d.kind == ItemKind::Event {
                                d.date_enabled = true;
                            }
                        });
                    })
                />
            </div>

            <div class="win-divider"></div>

            <div class="win-form-row clickable" on:click=move |_| set_cal_open.update(|v| *v = !*v)>
                <div class="win-form-lead">
                    <span class="win-form-icon"><IconCalendar size=16 /></span>
                    <div class="win-form-stack">
                        <span class="win-form-label">"日期"</span>
                        {move || date_on.get().then(|| {
                            let d = draft.get().selected_date;
                            view! { <span class="win-form-val">{format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())}</span> }
                        })}
                    </div>
                </div>
                <ToggleSwitch
                    checked=date_on
                    disabled=is_event
                    on_change=Callback::new(move |on| {
                        set_draft.update(|d| {
                            d.date_enabled = on;
                            if !on { d.time_enabled = false; }
                        });
                        set_cal_open.set(on);
                    })
                />
            </div>

            {move || (date_on.get() && cal_open.get()).then(|| view! {
                <div class="win-time-drawer">
                    <InlineCalendar
                        selected=Signal::derive(move || draft.get().selected_date)
                        today=today
                        on_select=Callback::new(move |date| {
                            set_draft.update(|d| {
                                d.selected_date = date;
                                d.date_range_end = None;
                            });
                        })
                    />
                </div>
            })}

            <div class="win-divider"></div>

            <div class="win-form-row clickable" on:click=move |_| {
                if date_on.get() { set_time_open.update(|v| *v = !*v); }
            }>
                <div class="win-form-lead">
                    <span class="win-form-icon"><IconClock size=16 /></span>
                    <div class="win-form-stack">
                        <span class="win-form-label">"时间"</span>
                        {move || time_on.get().then(|| {
                            let d = draft.get();
                            let lbl = if d.kind == ItemKind::Event {
                                format!("{} – {}", d.start_time, d.end_time)
                            } else {
                                d.start_time
                            };
                            view! { <span class="win-form-val">{lbl}</span> }
                        })}
                    </div>
                </div>
                <ToggleSwitch
                    checked=time_on
                    on_change=Callback::new(move |on| {
                        set_draft.update(|d| {
                            if on { d.date_enabled = true; }
                            d.time_enabled = on;
                        });
                        set_time_open.set(on);
                    })
                />
            </div>

            {move || (time_on.get() && time_open.get()).then(|| view! {
                <div class="win-time-drawer">
                    {move || is_event.get().then(|| view! {
                        <div class="win-slot-tabs">
                            <button type="button" class="win-slot-tab"
                                data-active=move || if !editing_end.get() { "true" } else { "false" }
                                on:click=move |_| set_editing_end.set(false)>
                                {move || format!("开始 {}", draft.get().start_time)}
                            </button>
                            <button type="button" class="win-slot-tab"
                                data-active=move || if editing_end.get() { "true" } else { "false" }
                                on:click=move |_| set_editing_end.set(true)>
                                {move || format!("结束 {}", draft.get().end_time)}
                            </button>
                        </div>
                    })}
                    <IosTimeWheel
                        value=time_wheel_val
                        on_change=Callback::new(move |hm: String| {
                            if editing_end.get_untracked() && is_event.get_untracked() {
                                set_draft.update(|d| d.end_time = hm);
                            } else {
                                set_draft.update(|d| d.set_start_time(hm));
                            }
                        })
                    />
                </div>
            })}

            <div class="win-divider"></div>

            <div class="win-form-row">
                <div class="win-form-lead">
                    <span class="win-form-icon"><IconBell size=16 /></span>
                    <span class="win-form-label">"提醒"</span>
                </div>
                <select
                    class="win-inline-select"
                    disabled=move || !date_on.get()
                    prop:value=move || draft.get().reminder_opt
                    on:change=move |ev| set_draft.update(|d| d.reminder_opt = event_target_value(&ev))
                >
                    <option value="default">"默认提醒"</option>
                    <option value="none">"无提醒"</option>
                    <option value="0">"准时提醒"</option>
                    <option value="15">"提前 15 分钟"</option>
                    <option value="30">"提前 30 分钟"</option>
                    <option value="60">"提前 1 小时"</option>
                    <option value="1440">"提前 1 天"</option>
                </select>
            </div>
        </section>
    }
}
