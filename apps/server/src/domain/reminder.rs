use protocol::{
    DefaultReminders, ItemKind, Schedule, Settings, Timestamp, Trigger, build_timestamp,
};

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

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{CivilDate, QuietHours, TzName};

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
        // Complete or delete an active item -> deactivate
        assert_eq!(
            lifecycle_reminder_effect(true, false, false, false),
            LifecycleReminderEffect::Deactivate
        );
        assert_eq!(
            lifecycle_reminder_effect(true, false, true, true),
            LifecycleReminderEffect::Deactivate
        );

        // Reopen (via /reopen or PATCH status=open) or restore an open item -> reactivate future
        assert_eq!(
            lifecycle_reminder_effect(false, false, true, false),
            LifecycleReminderEffect::ReactivateFuture
        );
        assert_eq!(
            lifecycle_reminder_effect(true, true, true, false),
            LifecycleReminderEffect::ReactivateFuture
        );

        // Restoring a completed item or reopening a deleted item stays inactive -> no change
        assert_eq!(
            lifecycle_reminder_effect(false, true, false, false),
            LifecycleReminderEffect::NoChange
        );
        assert_eq!(
            lifecycle_reminder_effect(false, true, true, true),
            LifecycleReminderEffect::NoChange
        );
    }
}
