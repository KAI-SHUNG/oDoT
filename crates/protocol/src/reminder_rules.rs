use crate::{
    DefaultReminders, Item, ItemKind, NotificationLevel, Priority, QuietHours, Schedule, Settings,
    Timestamp, Trigger, TzName, build_timestamp, parse_hhmm,
};
use jiff::civil::{DateTime, Time};
use jiff::tz::TimeZone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleReminderEffect {
    /// Item became inactive (`Done` or soft-deleted): cancel pending reminders and expire queued deliveries.
    Deactivate,
    /// Item became active (`Open` and not deleted): restore cancelled future reminders (`fire_at > now`).
    ReactivateFuture,
    /// Active/inactive status did not change.
    NoChange,
}

/// Pure rule deciding reminder side-effects for any `(status, deleted)` lifecycle transition.
/// An item is active iff `is_open && !is_deleted`.
pub fn lifecycle_reminder_effect(
    was_open: bool,
    was_deleted: bool,
    is_open: bool,
    is_deleted: bool,
) -> LifecycleReminderEffect {
    let was_active = was_open && !was_deleted;
    let is_active = is_open && !is_deleted;
    match (was_active, is_active) {
        (true, false) => LifecycleReminderEffect::Deactivate,
        (false, true) => LifecycleReminderEffect::ReactivateFuture,
        (true, true) | (false, false) => LifecycleReminderEffect::NoChange,
    }
}

/// Compute absolute `fire_at` for a reminder trigger given the item's schedule and global settings.
pub fn compute_fire_at(
    schedule: Option<&Schedule>,
    trigger: &Trigger,
    settings: &Settings,
) -> Option<Timestamp> {
    match trigger {
        Trigger::At { at } => Some(*at),
        Trigger::Before { minutes } => {
            let base = base_timestamp(schedule?, settings)?;
            let fire_ms = base.as_millisecond() - (*minutes as i64) * 60_000;
            Timestamp::from_millisecond(fire_ms).ok()
        }
    }
}

fn base_timestamp(schedule: &Schedule, settings: &Settings) -> Option<Timestamp> {
    match schedule {
        Schedule::Datetime { at, .. } => Some(*at),
        Schedule::TimeRange { start, .. } => Some(*start),
        Schedule::Date { date } | Schedule::DateRange { start: date, .. } => {
            build_timestamp(*date, &settings.all_day_reminder_time, &settings.timezone)
                .or_else(|| build_timestamp(*date, "09:00", &settings.timezone))
        }
    }
}

pub fn default_triggers_for_item(
    kind: ItemKind,
    schedule: Option<&Schedule>,
    defaults: &DefaultReminders,
) -> Vec<Trigger> {
    match (kind, schedule) {
        (ItemKind::Todo, Some(Schedule::Datetime { .. })) => defaults.todo_datetime.clone(),
        (ItemKind::Todo, Some(Schedule::Date { .. })) => defaults.todo_date.clone(),
        (ItemKind::Event, Some(Schedule::Datetime { .. } | Schedule::TimeRange { .. })) => {
            defaults.event_timed.clone()
        }
        (ItemKind::Event, Some(Schedule::Date { .. } | Schedule::DateRange { .. })) => {
            defaults.event_all_day.clone()
        }
        _ => vec![],
    }
}

/// If `now` falls inside `quiet_hours` (and not bypassed by `Critical`), return the
/// next timestamp when quiet hours end; otherwise return `now`.
pub fn next_allowed_delivery_time(
    now: Timestamp,
    level: NotificationLevel,
    qh: &QuietHours,
    tz: &TzName,
) -> Timestamp {
    if !qh.enabled {
        return now;
    }
    if level == NotificationLevel::Critical && qh.allow_critical {
        return now;
    }

    let zone = tz.to_time_zone().unwrap_or_else(|_| TimeZone::UTC);
    let zoned = now.inner().to_zoned(zone.clone());
    let local_time = zoned.time();
    let local_date = zoned.date();

    let fallback = Time::new(9, 0, 0, 0).expect("valid fallback time");
    let start = parse_hhmm(&qh.start).unwrap_or(fallback);
    let end = parse_hhmm(&qh.end).unwrap_or(fallback);

    if start == end {
        return now;
    }

    let (in_quiet, resume_date) = if start < end {
        // Same-day window, e.g. 13:00 - 15:00
        (local_time >= start && local_time < end, local_date)
    } else {
        // Overnight window, e.g. 23:00 - 07:30
        if local_time >= start {
            (true, local_date.tomorrow().unwrap_or(local_date))
        } else if local_time < end {
            (true, local_date)
        } else {
            (false, local_date)
        }
    };

    if !in_quiet {
        return now;
    }

    let dt = DateTime::from_parts(resume_date, end);
    zone.to_ambiguous_zoned(dt)
        .compatible()
        .map(|z| Timestamp(z.timestamp()))
        .unwrap_or(now)
}

pub fn notification_level_for_item(item: &Item) -> NotificationLevel {
    if item.kind == ItemKind::Event || item.priority == Priority::HIGH {
        NotificationLevel::TimeSensitive
    } else if item.priority == Priority::LOW
        || matches!(item.schedule, Some(Schedule::Date { .. }))
    {
        NotificationLevel::Passive
    } else {
        NotificationLevel::Active
    }
}

fn format_hm(ts: Timestamp, tz: &TzName) -> String {
    let zone = tz.to_time_zone().unwrap_or_else(|_| TimeZone::UTC);
    let z = ts.inner().to_zoned(zone);
    format!("{:02}:{:02}", z.hour(), z.minute())
}

fn format_lead(minutes: u32) -> String {
    if minutes == 0 {
        "现在".to_string()
    } else if minutes % 60 == 0 {
        format!("{} 小时后", minutes / 60)
    } else {
        format!("{minutes} 分钟后")
    }
}

pub fn build_notification_text(
    item: &Item,
    trigger: &Trigger,
    is_snooze: bool,
    delayed: bool,
    tz: &TzName,
) -> (String, String) {
    let title = item.title.clone();
    let base_body = match (&item.kind, &item.schedule, trigger) {
        (
            ItemKind::Event,
            Some(Schedule::TimeRange { start, end, tz: stz }),
            Trigger::Before { minutes },
        ) => {
            let z = stz.as_ref().unwrap_or(tz);
            let range = format!("{}–{}", format_hm(*start, z), format_hm(*end, z));
            if *minutes == 0 {
                format!("{range} · 现在开始")
            } else {
                format!("{range} · {}开始", format_lead(*minutes))
            }
        }
        (
            ItemKind::Event,
            Some(Schedule::Datetime { at, tz: stz }),
            Trigger::Before { minutes },
        ) => {
            let z = stz.as_ref().unwrap_or(tz);
            let hm = format_hm(*at, z);
            if *minutes == 0 {
                format!("{hm} · 现在开始")
            } else {
                format!("{hm} · {}开始", format_lead(*minutes))
            }
        }
        (
            ItemKind::Todo,
            Some(Schedule::Datetime { at, tz: stz }),
            Trigger::Before { minutes },
        ) => {
            let z = stz.as_ref().unwrap_or(tz);
            let hm = format_hm(*at, z);
            if *minutes == 0 {
                format!("{hm} 截止")
            } else {
                format!("{hm} 截止 · 还有 {minutes} 分钟")
            }
        }
        (ItemKind::Todo, Some(Schedule::Date { .. }), _) => "今天截止".to_string(),
        (ItemKind::Event, Some(Schedule::Date { .. } | Schedule::DateRange { .. }), _) => {
            "全天日程".to_string()
        }
        _ => "定时提醒".to_string(),
    };

    let mut body = if is_snooze {
        format!("稍后提醒 · {base_body}")
    } else {
        base_body
    };
    if delayed {
        body.push_str("（延迟送达）");
    }

    let note_snippet: String = item
        .notes
        .replace(['\r', '\n'], " ")
        .trim()
        .chars()
        .take(60)
        .collect();
    if !note_snippet.is_empty() {
        body.push('\n');
        body.push_str(&note_snippet);
    }

    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CivilDate, ItemId, ItemStatus, SortKey};

    fn test_settings() -> Settings {
        Settings {
            timezone: TzName::new("Asia/Shanghai").unwrap(),
            week_start: 1,
            all_day_reminder_time: "09:00".into(),
            default_reminders: DefaultReminders::default(),
            quiet_hours: QuietHours::default(),
            web_base_url: None,
            updated_at: Timestamp::now(),
        }
    }

    #[test]
    fn computes_fire_at_for_date_and_time_range() {
        let s = test_settings();
        let date_sched = Schedule::Date {
            date: CivilDate::new(2026, 12, 18).unwrap(),
        };
        let fire = compute_fire_at(Some(&date_sched), &Trigger::Before { minutes: 0 }, &s).unwrap();
        assert_eq!(fire, "2026-12-18T09:00:00+08:00".parse().unwrap());

        let tr = Schedule::TimeRange {
            start: "2026-12-20T14:00:00+08:00".parse().unwrap(),
            end: "2026-12-20T15:00:00+08:00".parse().unwrap(),
            tz: None,
        };
        let fire2 = compute_fire_at(Some(&tr), &Trigger::Before { minutes: 60 }, &s).unwrap();
        assert_eq!(fire2, "2026-12-20T13:00:00+08:00".parse().unwrap());
    }

    #[test]
    fn lifecycle_reminder_effect_covers_complete_reopen_delete_restore() {
        assert_eq!(
            lifecycle_reminder_effect(true, false, false, false),
            LifecycleReminderEffect::Deactivate
        );
        assert_eq!(
            lifecycle_reminder_effect(true, false, true, true),
            LifecycleReminderEffect::Deactivate
        );
        assert_eq!(
            lifecycle_reminder_effect(false, false, true, false),
            LifecycleReminderEffect::ReactivateFuture
        );
        assert_eq!(
            lifecycle_reminder_effect(true, true, true, false),
            LifecycleReminderEffect::ReactivateFuture
        );
        assert_eq!(
            lifecycle_reminder_effect(false, true, false, false),
            LifecycleReminderEffect::NoChange
        );
        assert_eq!(
            lifecycle_reminder_effect(false, true, true, true),
            LifecycleReminderEffect::NoChange
        );
    }

    #[test]
    fn overnight_quiet_hours_defers_until_end() {
        let qh = QuietHours {
            enabled: true,
            start: "23:00".into(),
            end: "07:30".into(),
            allow_critical: true,
        };
        let tz = TzName::new("Asia/Shanghai").unwrap();

        let late: Timestamp = "2026-12-12T23:30:00+08:00".parse().unwrap();
        assert_eq!(
            next_allowed_delivery_time(late, NotificationLevel::Active, &qh, &tz),
            "2026-12-13T07:30:00+08:00".parse().unwrap()
        );
        assert_eq!(
            next_allowed_delivery_time(late, NotificationLevel::Critical, &qh, &tz),
            late
        );
    }

    #[test]
    fn builds_notification_text_for_timed_event_and_snooze() {
        let now: Timestamp = "2026-12-20T13:50:00+08:00".parse().unwrap();
        let item = Item {
            id: ItemId::new(),
            kind: ItemKind::Event,
            title: "项目评审".into(),
            notes: "带上季度预算表".into(),
            status: ItemStatus::Open,
            schedule: Some(Schedule::Datetime {
                at: "2026-12-20T14:00:00+08:00".parse().unwrap(),
                tz: None,
            }),
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        };
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let (title, body) =
            build_notification_text(&item, &Trigger::Before { minutes: 10 }, true, false, &tz);
        assert_eq!(title, "项目评审");
        assert!(body.contains("稍后提醒 · 14:00 · 10 分钟后开始"));
        assert!(body.contains("带上季度预算表"));
    }
}
