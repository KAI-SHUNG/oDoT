use jiff::tz::TimeZone;
use protocol::{CivilDate, Schedule, Timestamp, Trigger, TzName};

/// Display context controlling whether redundant relative date prefixes are omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScheduleFormatContext {
    /// Standalone / ungrouped lists (All, Done, Trash, search): always show relative date
    /// prefix for today/tomorrow times (e.g. "今天 09:00", "明天 09:00").
    #[default]
    Standalone,
    /// Already grouped under a specific day header (Today / Tomorrow section, Island):
    /// omit redundant date prefix when item starts on that grouped day.
    GroupedDay(CivilDate),
}

/// Format a `CivilDate` relative to `today` (e.g. `今天`, `明天`, `昨天`, `12月18日`).
pub fn format_relative_date(date: CivilDate, today: CivilDate) -> String {
    if date == today {
        return "今天".to_string();
    }
    if today.tomorrow().ok() == Some(date) {
        return "明天".to_string();
    }
    if today.yesterday().ok() == Some(date) {
        return "昨天".to_string();
    }
    if date.year() == today.year() {
        format!("{}月{}日", date.month(), date.day())
    } else {
        format!("{}年{}月{}日", date.year(), date.month(), date.day())
    }
}

/// Format a `Timestamp`'s local `HH:MM` in `tz`.
pub fn format_hm(ts: Timestamp, tz: &TzName) -> String {
    let zone = tz.to_time_zone().unwrap_or_else(|_| TimeZone::UTC);
    let zoned = ts.inner().to_zoned(zone);
    format!("{:02}:{:02}", zoned.hour(), zoned.minute())
}

fn is_near_relative_day(date: CivilDate, today: CivilDate) -> bool {
    date == today || today.tomorrow().ok() == Some(date) || today.yesterday().ok() == Some(date)
}

/// Format an item's `Schedule` for list display under an explicit [`ScheduleFormatContext`].
pub fn format_schedule_in(
    schedule: &Schedule,
    today: CivilDate,
    default_tz: &TzName,
    ctx: ScheduleFormatContext,
) -> String {
    match schedule {
        Schedule::Date { date } => format_relative_date(*date, today),
        Schedule::DateRange { start, end } => {
            if is_near_relative_day(*start, today) || is_near_relative_day(*end, today) {
                format!(
                    "{}–{}",
                    format_relative_date(*start, today),
                    format_relative_date(*end, today)
                )
            } else if start.year() == end.year() && start.month() == end.month() {
                format!("{}月{}日–{}日", start.month(), start.day(), end.day())
            } else {
                format!(
                    "{}–{}",
                    format_relative_date(*start, today),
                    format_relative_date(*end, today)
                )
            }
        }
        Schedule::Datetime { at, .. } => {
            let date = at.to_civil_date(default_tz);
            let hm = format_hm(*at, default_tz);
            if matches!(ctx, ScheduleFormatContext::GroupedDay(g) if g == date) {
                hm
            } else {
                format!("{} {}", format_relative_date(date, today), hm)
            }
        }
        Schedule::TimeRange { start, end, .. } => {
            let start_date = start.to_civil_date(default_tz);
            let end_date = end.to_civil_date(default_tz);
            let s_hm = format_hm(*start, default_tz);
            let e_hm = format_hm(*end, default_tz);
            let omit_start_date =
                matches!(ctx, ScheduleFormatContext::GroupedDay(g) if g == start_date);
            if start_date == end_date {
                if omit_start_date {
                    format!("{s_hm}–{e_hm}")
                } else {
                    format!("{} {s_hm}–{e_hm}", format_relative_date(start_date, today))
                }
            } else if omit_start_date {
                format!("{s_hm}–{} {e_hm}", format_relative_date(end_date, today))
            } else {
                format!(
                    "{} {s_hm}–{} {e_hm}",
                    format_relative_date(start_date, today),
                    format_relative_date(end_date, today)
                )
            }
        }
    }
}

/// Format an item's `Schedule` for standalone / ungrouped list display.
pub fn format_schedule(schedule: &Schedule, today: CivilDate, default_tz: &TzName) -> String {
    format_schedule_in(schedule, today, default_tz, ScheduleFormatContext::Standalone)
}

/// Format a reminder `Trigger` into concise Chinese copy.
pub fn format_trigger(trigger: &Trigger, today: CivilDate, tz: &TzName) -> String {
    match trigger {
        Trigger::Before { minutes: 0 } => "准时提醒".to_string(),
        Trigger::Before { minutes } if *minutes % 1440 == 0 => {
            format!("提前 {} 天", minutes / 1440)
        }
        Trigger::Before { minutes } if *minutes % 60 == 0 => {
            format!("提前 {} 小时", minutes / 60)
        }
        Trigger::Before { minutes } => format!("提前 {minutes} 分钟"),
        Trigger::At { at } => {
            let date = at.to_civil_date(tz);
            let hm = format_hm(*at, tz);
            format!("{} {}", format_relative_date(date, today), hm)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_dates_and_ranges_across_contexts() {
        let today = CivilDate::new(2026, 12, 12).unwrap();
        let tomorrow = CivilDate::new(2026, 12, 13).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();

        assert_eq!(format_relative_date(today, today), "今天");
        assert_eq!(format_relative_date(tomorrow, today), "明天");
        assert_eq!(
            format_relative_date(CivilDate::new(2026, 12, 11).unwrap(), today),
            "昨天"
        );
        assert_eq!(
            format_relative_date(CivilDate::new(2026, 12, 18).unwrap(), today),
            "12月18日"
        );

        let dt_today = Schedule::Datetime {
            at: "2026-12-12T09:00:00+08:00".parse().unwrap(),
            tz: None,
        };
        assert_eq!(format_schedule(&dt_today, today, &tz), "今天 09:00");
        assert_eq!(
            format_schedule_in(
                &dt_today,
                today,
                &tz,
                ScheduleFormatContext::GroupedDay(today)
            ),
            "09:00"
        );

        let dt_tmr = Schedule::Datetime {
            at: "2026-12-13T09:00:00+08:00".parse().unwrap(),
            tz: None,
        };
        assert_eq!(format_schedule(&dt_tmr, today, &tz), "明天 09:00");
        assert_eq!(
            format_schedule_in(
                &dt_tmr,
                today,
                &tz,
                ScheduleFormatContext::GroupedDay(tomorrow)
            ),
            "09:00"
        );

        let range = Schedule::TimeRange {
            start: "2026-12-12T14:00:00+08:00".parse().unwrap(),
            end: "2026-12-12T15:00:00+08:00".parse().unwrap(),
            tz: None,
        };
        assert_eq!(format_schedule(&range, today, &tz), "今天 14:00–15:00");
        assert_eq!(
            format_schedule_in(
                &range,
                today,
                &tz,
                ScheduleFormatContext::GroupedDay(today)
            ),
            "14:00–15:00"
        );

        // Cross-day time range explicitly shows the end day
        let cross_day = Schedule::TimeRange {
            start: "2026-12-12T22:00:00+08:00".parse().unwrap(),
            end: "2026-12-13T02:00:00+08:00".parse().unwrap(),
            tz: None,
        };
        assert_eq!(
            format_schedule(&cross_day, today, &tz),
            "今天 22:00–明天 02:00"
        );
        assert_eq!(
            format_schedule_in(
                &cross_day,
                today,
                &tz,
                ScheduleFormatContext::GroupedDay(today)
            ),
            "22:00–明天 02:00"
        );

        // Date range touching today/tomorrow keeps relative label instead of pure digits
        let dr_today = Schedule::DateRange {
            start: today,
            end: CivilDate::new(2026, 12, 15).unwrap(),
        };
        assert_eq!(format_schedule(&dr_today, today, &tz), "今天–12月15日");

        let dr_future = Schedule::DateRange {
            start: CivilDate::new(2026, 12, 20).unwrap(),
            end: CivilDate::new(2026, 12, 22).unwrap(),
        };
        assert_eq!(format_schedule(&dr_future, today, &tz), "12月20日–22日");

        assert_eq!(
            format_trigger(&Trigger::Before { minutes: 15 }, today, &tz),
            "提前 15 分钟"
        );
        assert_eq!(
            format_trigger(&Trigger::Before { minutes: 0 }, today, &tz),
            "准时提醒"
        );

        // Timed schedule projects into active business timezone, not item creation tz
        let sh_item = Schedule::Datetime {
            at: "2026-12-26T00:30:00+08:00".parse().unwrap(),
            tz: Some(TzName::new("Asia/Shanghai").unwrap()),
        };
        let la_tz = TzName::new("America/Los_Angeles").unwrap();
        let la_today = CivilDate::new(2026, 12, 25).unwrap();
        assert_eq!(format_schedule(&sh_item, la_today, &la_tz), "今天 08:30");
    }
}
