use jiff::civil::{Date, Weekday};
use leptos::prelude::*;
use protocol::CivilDate;

const WEEKDAY_LABELS: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelativeDay {
    Today,
    Tomorrow,
}

impl RelativeDay {
    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "今天",
            Self::Tomorrow => "明天",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayCell {
    pub date: CivilDate,
    pub is_selected: bool,
    pub relative_day: Option<RelativeDay>,
}

impl DayCell {
    pub fn aria_label(self) -> String {
        let mut parts = vec![format!(
            "{}年{}月{}日",
            self.date.year(),
            self.date.month(),
            self.date.day()
        )];
        if let Some(rel) = self.relative_day {
            parts.push(rel.label().to_string());
        }
        if self.is_selected {
            parts.push("已选中".to_string());
        }
        parts.join("，")
    }

    pub fn css_class(self) -> &'static str {
        match (self.is_selected, self.relative_day) {
            (true, Some(RelativeDay::Today)) => "cal-day is-today is-selected",
            (true, Some(RelativeDay::Tomorrow)) => "cal-day is-tomorrow is-selected",
            (true, None) => "cal-day is-selected",
            (false, Some(RelativeDay::Today)) => "cal-day is-today",
            (false, Some(RelativeDay::Tomorrow)) => "cal-day is-tomorrow",
            (false, None) => "cal-day",
        }
    }
}

/// Pure calendar cell state: `is_selected` and `relative_day` (今天/明天) are orthogonal.
pub fn day_cell(date: CivilDate, selected: CivilDate, today: CivilDate) -> DayCell {
    let relative_day = if date == today {
        Some(RelativeDay::Today)
    } else if today.tomorrow().ok() == Some(date) {
        Some(RelativeDay::Tomorrow)
    } else {
        None
    };
    DayCell {
        date,
        is_selected: date == selected,
        relative_day,
    }
}

pub fn weekday_sunday_zero(w: Weekday) -> usize {
    match w {
        Weekday::Sunday => 0,
        Weekday::Monday => 1,
        Weekday::Tuesday => 2,
        Weekday::Wednesday => 3,
        Weekday::Thursday => 4,
        Weekday::Friday => 5,
        Weekday::Saturday => 6,
    }
}

/// Weekday column headers ordered according to `week_start` (`1` = Monday, `7`/`0` = Sunday).
pub fn weekday_headers(week_start: u8) -> [&'static str; 7] {
    let offset = (week_start % 7) as usize;
    let mut headers = [""; 7];
    for (i, slot) in headers.iter_mut().enumerate() {
        *slot = WEEKDAY_LABELS[(offset + i) % 7];
    }
    headers
}

pub fn shift_month(year: i16, month: i8, delta: i8) -> (i16, i8) {
    let total = (year as i32) * 12 + (month as i32 - 1) + (delta as i32);
    let new_year = (total.div_euclid(12)) as i16;
    let new_month = (total.rem_euclid(12) + 1) as i8;
    (new_year, new_month)
}

/// Pure calendar grid cells for `(year, month)` aligned to `week_start` (`1` = Monday, `7`/`0` = Sunday).
pub fn month_grid_cells_with_week_start(
    year: i16,
    month: i8,
    week_start: u8,
) -> Vec<Option<CivilDate>> {
    let Ok(first) = Date::new(year, month, 1) else {
        return Vec::new();
    };
    let start_offset = (week_start % 7) as usize;
    let leading = (weekday_sunday_zero(first.weekday()) + 7 - start_offset) % 7;
    let days_in_month = first.days_in_month();
    let mut cells = Vec::with_capacity(leading + days_in_month as usize);
    cells.resize(leading, None);
    for day in 1..=days_in_month {
        if let Ok(d) = CivilDate::new(year, month, day) {
            cells.push(Some(d));
        }
    }
    cells
}

/// Pure calendar grid cells starting on Sunday (`week_start = 7`).
pub fn month_grid_cells(year: i16, month: i8) -> Vec<Option<CivilDate>> {
    month_grid_cells_with_week_start(year, month, 7)
}

/// Inline iOS-style monthly calendar picker with 今天/明天 labels, quick jumps, and configurable week start.
#[component]
pub fn InlineCalendar(
    #[prop(into)] selected: Signal<CivilDate>,
    #[prop(into)] today: Signal<CivilDate>,
    #[prop(optional, into)] week_start: Option<Signal<u8>>,
    on_select: Callback<CivilDate>,
) -> impl IntoView {
    let initial = selected.get_untracked();
    let (cal_year, set_cal_year) = signal(initial.year());
    let (cal_month, set_cal_month) = signal(initial.month());
    let effective_week_start = move || week_start.map_or(1, |s| s.get());

    Effect::new(move |_| {
        let d = selected.get();
        set_cal_year.set(d.year());
        set_cal_month.set(d.month());
    });

    let select_and_focus = move |d: CivilDate| {
        set_cal_year.set(d.year());
        set_cal_month.set(d.month());
        on_select.run(d);
    };

    view! {
        <div class="inline-calendar">
            <div class="cal-header">
                <span class="cal-month-label">
                    {move || format!("{}年{}月", cal_year.get(), cal_month.get())}
                </span>
                <div class="cal-header-actions">
                    <div class="cal-quick-row">
                        <button
                            type="button"
                            class=move || {
                                if selected.get() == today.get() {
                                    "cal-quick-btn is-active"
                                } else {
                                    "cal-quick-btn"
                                }
                            }
                            on:click=move |_| select_and_focus(today.get_untracked())
                        >
                            "今天"
                        </button>
                        <button
                            type="button"
                            class=move || {
                                if today.get().tomorrow().ok() == Some(selected.get()) {
                                    "cal-quick-btn is-active"
                                } else {
                                    "cal-quick-btn"
                                }
                            }
                            on:click=move |_| {
                                if let Ok(tmr) = today.get_untracked().tomorrow() {
                                    select_and_focus(tmr);
                                }
                            }
                        >
                            "明天"
                        </button>
                    </div>
                    <div class="cal-nav">
                        <button
                            type="button"
                            class="cal-nav-btn"
                            aria-label="上个月"
                            on:click=move |_| {
                                let (y, m) = shift_month(cal_year.get(), cal_month.get(), -1);
                                set_cal_year.set(y);
                                set_cal_month.set(m);
                            }
                        >
                            "‹"
                        </button>
                        <button
                            type="button"
                            class="cal-nav-btn"
                            aria-label="下个月"
                            on:click=move |_| {
                                let (y, m) = shift_month(cal_year.get(), cal_month.get(), 1);
                                set_cal_year.set(y);
                                set_cal_month.set(m);
                            }
                        >
                            "›"
                        </button>
                    </div>
                </div>
            </div>

            <div class="cal-weekdays">
                {move || {
                    weekday_headers(effective_week_start())
                        .into_iter()
                        .map(|label| view! { <span>{label}</span> })
                        .collect_view()
                }}
            </div>

            <div class="cal-grid">
                {move || {
                    let sel = selected.get();
                    let t = today.get();
                    month_grid_cells_with_week_start(
                        cal_year.get(),
                        cal_month.get(),
                        effective_week_start(),
                    )
                    .into_iter()
                    .map(|cell| match cell {
                        None => view! { <span class="cal-cell-empty"></span> }.into_any(),
                        Some(d) => {
                            let info = day_cell(d, sel, t);
                            let aria_current = (info.relative_day == Some(RelativeDay::Today))
                                .then_some("date");
                            view! {
                                <button
                                    type="button"
                                    class=info.css_class()
                                    aria-label=info.aria_label()
                                    aria-pressed=if info.is_selected { "true" } else { "false" }
                                    aria-current=aria_current
                                    on:click=move |_| on_select.run(d)
                                >
                                    <span class="cal-day-num">{d.day().to_string()}</span>
                                    {info.relative_day.map(|rel| view! {
                                        <span class="cal-day-tag">{rel.label()}</span>
                                    })}
                                </button>
                            }
                            .into_any()
                        }
                    })
                    .collect_view()
                }}
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifts_months_across_year_boundaries() {
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 6, 1), (2026, 7));
        assert_eq!(shift_month(2026, 6, -6), (2025, 12));
    }

    #[test]
    fn builds_accurate_month_grid_cells_and_week_start_alignment() {
        // 2026-12-01 is Tuesday:
        // Sunday-first (week_start = 7) -> 2 leading empty slots (Sun, Mon)
        let sun_cells = month_grid_cells_with_week_start(2026, 12, 7);
        assert_eq!(sun_cells.len(), 2 + 31);
        assert!(sun_cells[0].is_none());
        assert!(sun_cells[1].is_none());
        assert_eq!(sun_cells[2], Some(CivilDate::new(2026, 12, 1).unwrap()));
        assert_eq!(sun_cells[32], Some(CivilDate::new(2026, 12, 31).unwrap()));
        assert_eq!(weekday_headers(7)[0], "周日");

        // Monday-first (week_start = 1) -> 1 leading empty slot (Mon)
        let mon_cells = month_grid_cells_with_week_start(2026, 12, 1);
        assert_eq!(mon_cells.len(), 1 + 31);
        assert!(mon_cells[0].is_none());
        assert_eq!(mon_cells[1], Some(CivilDate::new(2026, 12, 1).unwrap()));
        assert_eq!(weekday_headers(1)[0], "周一");
        assert_eq!(weekday_headers(1)[6], "周日");

        // Leap year Feb 2024 has 29 days
        let feb_leap = month_grid_cells(2024, 2);
        assert_eq!(feb_leap.iter().filter(|c| c.is_some()).count(), 29);
    }

    #[test]
    fn day_cell_preserves_today_when_selected_and_handles_year_and_leap_rollover() {
        let dec31 = CivilDate::new(2026, 12, 31).unwrap();
        let jan01 = CivilDate::new(2027, 1, 1).unwrap();
        let dec15 = CivilDate::new(2026, 12, 15).unwrap();

        // Selected == today: both is_selected and Today are present simultaneously
        let c_today_sel = day_cell(dec31, dec31, dec31);
        assert!(c_today_sel.is_selected);
        assert_eq!(c_today_sel.relative_day, Some(RelativeDay::Today));
        assert_eq!(c_today_sel.css_class(), "cal-day is-today is-selected");
        assert!(c_today_sel.aria_label().contains("今天"));
        assert!(c_today_sel.aria_label().contains("已选中"));

        // Tomorrow crosses year boundary into 2027-01-01
        let c_tmr = day_cell(jan01, jan01, dec31);
        assert!(c_tmr.is_selected);
        assert_eq!(c_tmr.relative_day, Some(RelativeDay::Tomorrow));
        assert_eq!(c_tmr.css_class(), "cal-day is-tomorrow is-selected");

        // Selecting another date still marks Dec 31 as today
        let c_today_unsel = day_cell(dec31, dec15, dec31);
        assert!(!c_today_unsel.is_selected);
        assert_eq!(c_today_unsel.relative_day, Some(RelativeDay::Today));

        // Leap day rollover: 2028-02-28 -> tomorrow is 2028-02-29
        let feb28 = CivilDate::new(2028, 2, 28).unwrap();
        let feb29 = CivilDate::new(2028, 2, 29).unwrap();
        let c_leap = day_cell(feb29, feb28, feb28);
        assert_eq!(c_leap.relative_day, Some(RelativeDay::Tomorrow));
    }
}
