use crate::{
    CivilDate, Item, ItemKind, ItemStatus, ReminderState, Schedule, Timestamp, TzName, View,
    build_timestamp,
};
use std::cmp::Ordering;

/// Default time slots assigned to date-only todos (`09:00`, `15:00`, `20:00`).
pub const DEFAULT_TODO_TIME_SLOTS: [&str; 3] = ["09:00", "15:00", "20:00"];

/// Pick the earliest not-yet-reached default time slot (`09:00`, `15:00`, `20:00`) for a
/// date-only todo on `date` relative to `now` in `tz`. If all slots have passed, falls back
/// to `"20:00"`.
pub fn resolve_default_todo_slot_hm(
    date: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> &'static str {
    for hm in DEFAULT_TODO_TIME_SLOTS {
        if let Some(ts) = build_timestamp(date, hm, tz)
            && ts > now
        {
            return hm;
        }
    }
    DEFAULT_TODO_TIME_SLOTS[DEFAULT_TODO_TIME_SLOTS.len() - 1]
}

/// Resolve a date-only todo's concrete timestamp using [`resolve_default_todo_slot_hm`].
pub fn resolve_default_todo_slot(
    date: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> Option<Timestamp> {
    let hm = resolve_default_todo_slot_hm(date, now, tz);
    build_timestamp(date, hm, tz)
}

/// Normalize a date-only `Todo` schedule (`Schedule::Date`) into a concrete `Schedule::Datetime`
/// using [`resolve_default_todo_slot`] so it participates in reminders and timed focus rules.
pub fn normalize_todo_date_schedule(
    kind: ItemKind,
    schedule: Option<Schedule>,
    now: Timestamp,
    tz: &TzName,
) -> Option<Schedule> {
    match (kind, schedule) {
        (ItemKind::Todo, Some(Schedule::Date { date })) => {
            match resolve_default_todo_slot(date, now, tz) {
                Some(at) => Some(Schedule::Datetime {
                    at,
                    tz: Some(tz.clone()),
                }),
                None => Some(Schedule::Date { date }),
            }
        }
        (_, other) => other,
    }
}

/// Compute the inclusive local date span `(start_date, end_date)` of an item's schedule
/// projected into the active business timezone `active_tz`.
///
/// Floating civil dates (`Date` / `DateRange`) keep their calendar day regardless of timezone,
/// whereas absolute instants (`Datetime` / `TimeRange`) project into `active_tz` (preserving the
/// schedule's own `tz` strictly as creation/editing metadata).
pub fn schedule_date_span(schedule: &Schedule, active_tz: &TzName) -> (CivilDate, CivilDate) {
    match schedule {
        Schedule::Date { date } => (*date, *date),
        Schedule::DateRange { start, end } => (*start, *end),
        Schedule::Datetime { at, .. } => {
            let d = at.to_civil_date(active_tz);
            (d, d)
        }
        Schedule::TimeRange { start, end, .. } => {
            (start.to_civil_date(active_tz), end.to_civil_date(active_tz))
        }
    }
}

/// Grace window (1 hour) after a timed todo becomes due before UI escalates from green to red.
pub const OVERDUE_ESCALATION_MS: i64 = 60 * 60 * 1000;

/// Visual urgency stage of a todo item at `(today, now)`:
/// - `None`: not overdue (or done / deleted / event)
/// - `Grace`: overdue for less than 1 hour (highlight in green)
/// - `Critical`: overdue for 1 hour or more (highlight in red)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverdueStage {
    None,
    Grace,
    Critical,
}

/// Compute the visual overdue stage of an item at `(today, now)`. Events are never overdue.
pub fn overdue_stage(item: &Item, today: CivilDate, now: Timestamp) -> OverdueStage {
    if item.kind != ItemKind::Todo || item.status != ItemStatus::Open || item.deleted_at.is_some() {
        return OverdueStage::None;
    }
    match &item.schedule {
        Some(Schedule::Date { date }) => {
            if *date < today {
                OverdueStage::Critical
            } else {
                OverdueStage::None
            }
        }
        Some(Schedule::Datetime { at, .. }) => {
            let elapsed_ms = now.as_millisecond() - at.as_millisecond();
            if elapsed_ms <= 0 {
                OverdueStage::None
            } else if elapsed_ms < OVERDUE_ESCALATION_MS {
                OverdueStage::Grace
            } else {
                OverdueStage::Critical
            }
        }
        _ => OverdueStage::None,
    }
}

/// Whether a todo item is overdue at `(today, now)`. Events are never overdue.
pub fn is_overdue(item: &Item, today: CivilDate, now: Timestamp) -> bool {
    overdue_stage(item, today, now) != OverdueStage::None
}

/// Filter items according to a preset view (`today`, `upcoming`, `inbox`, `all`, `done`, `trash`).
pub fn filter_view<'a>(
    items: &'a [Item],
    view: View,
    today: CivilDate,
    tz: &TzName,
    upcoming_days: u32,
) -> Vec<&'a Item> {
    let upcoming_days = upcoming_days.clamp(1, 60) as i64;
    let tomorrow = today.tomorrow().unwrap_or(today);
    let upcoming_end = today
        .checked_add_days(upcoming_days)
        .unwrap_or(tomorrow);

    items
        .iter()
        .filter(|item| match view {
            View::Trash => item.deleted_at.is_some(),
            View::Done => item.deleted_at.is_none() && item.status == ItemStatus::Done,
            View::All => item.deleted_at.is_none(),
            View::Inbox => {
                item.deleted_at.is_none()
                    && item.status == ItemStatus::Open
                    && item.kind == ItemKind::Todo
                    && item.schedule.is_none()
            }
            View::Today => {
                if item.deleted_at.is_some() {
                    return false;
                }
                if item.status == ItemStatus::Done {
                    return item
                        .completed_at
                        .map(|t| t.to_civil_date(tz) == today)
                        .unwrap_or(false);
                }
                let Some(schedule) = &item.schedule else {
                    return false;
                };
                let (start, end) = schedule_date_span(schedule, tz);
                match item.kind {
                    ItemKind::Todo => start <= today,
                    ItemKind::Event => start <= today && end >= today,
                }
            }
            View::Upcoming => {
                if item.deleted_at.is_some() || item.status != ItemStatus::Open {
                    return false;
                }
                let Some(schedule) = &item.schedule else {
                    return false;
                };
                let (start, end) = schedule_date_span(schedule, tz);
                start <= upcoming_end && end >= tomorrow
            }
        })
        .collect()
}

fn schedule_start_time(schedule: &Schedule) -> Option<Timestamp> {
    match schedule {
        Schedule::Datetime { at, .. } => Some(*at),
        Schedule::TimeRange { start, .. } => Some(*start),
        Schedule::Date { .. } | Schedule::DateRange { .. } => None,
    }
}

/// Sort items in-place according to the view's canonical ordering.
pub fn sort_items(items: &mut [Item], view: View, today: CivilDate, now: Timestamp, tz: &TzName) {
    items.sort_by(|a, b| compare_items(a, b, view, today, now, tz));
}

pub fn compare_items(
    a: &Item,
    b: &Item,
    view: View,
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> Ordering {
    match view {
        View::Done => b
            .completed_at
            .cmp(&a.completed_at)
            .then_with(|| a.sort_key.cmp(&b.sort_key)),
        View::Trash => b
            .deleted_at
            .cmp(&a.deleted_at)
            .then_with(|| a.sort_key.cmp(&b.sort_key)),
        View::Inbox => a.sort_key.cmp(&b.sort_key),
        View::Today => {
            // Done items at bottom; among open items: overdue -> timed -> all-day -> sort_key.
            let rank = |item: &Item| -> u8 {
                if item.status == ItemStatus::Done {
                    return 4;
                }
                if is_overdue(item, today, now) {
                    return 0;
                }
                match item.schedule.as_ref().and_then(schedule_start_time) {
                    Some(_) => 1,
                    None => 2,
                }
            };
            rank(a)
                .cmp(&rank(b))
                .then_with(|| {
                    let ta = a.schedule.as_ref().and_then(schedule_start_time);
                    let tb = b.schedule.as_ref().and_then(schedule_start_time);
                    ta.cmp(&tb)
                })
                .then_with(|| a.sort_key.cmp(&b.sort_key))
        }
        View::Upcoming | View::All => {
            let key = |item: &Item| -> (u8, Option<CivilDate>, Option<Timestamp>) {
                match &item.schedule {
                    Some(s) => {
                        let (start_date, _) = schedule_date_span(s, tz);
                        (0, Some(start_date), schedule_start_time(s))
                    }
                    None => (1, None, None),
                }
            };
            key(a)
                .cmp(&key(b))
                .then_with(|| a.sort_key.cmp(&b.sort_key))
        }
    }
}

/// Whether a scheduled event has already ended by `(today, now)`.
pub fn is_event_ended(item: &Item, today: CivilDate, now: Timestamp) -> bool {
    if item.kind != ItemKind::Event {
        return false;
    }
    match &item.schedule {
        Some(Schedule::TimeRange { end, .. }) => *end <= now,
        Some(Schedule::Datetime { at, .. }) => *at <= now,
        Some(Schedule::Date { date }) => *date < today,
        Some(Schedule::DateRange { end, .. }) => *end < today,
        None => false,
    }
}

fn ended_event_time(item: &Item, tz: &TzName) -> Option<Timestamp> {
    match &item.schedule {
        Some(Schedule::TimeRange { end, .. }) => Some(*end),
        Some(Schedule::Datetime { at, .. }) => Some(*at),
        Some(Schedule::Date { date }) => build_timestamp(*date, "23:59", tz),
        Some(Schedule::DateRange { end, .. }) => build_timestamp(*end, "23:59", tz),
        None => None,
    }
}

fn compare_chronological(a: &Item, b: &Item, tz: &TzName) -> Ordering {
    let key = |item: &Item| -> (u8, Option<CivilDate>, bool, Option<Timestamp>) {
        match &item.schedule {
            Some(s) => {
                let (start_date, _) = schedule_date_span(s, tz);
                let start_time = schedule_start_time(s);
                (0, Some(start_date), start_time.is_none(), start_time)
            }
            None => (1, None, true, None),
        }
    };
    key(a)
        .cmp(&key(b))
        .then_with(|| a.sort_key.cmp(&b.sort_key))
        .then_with(|| a.created_at.cmp(&b.created_at))
}

/// Active (unfinished) items for Today's section:
/// - Excludes deleted and completed items.
/// - Excludes events that have already ended.
/// - Includes overdue todos, today's todos, and active today events sorted chronologically.
pub fn today_active_items(
    all: &[Item],
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> Vec<Item> {
    let mut result: Vec<Item> = all
        .iter()
        .filter(|item| {
            if item.deleted_at.is_some() || item.status != ItemStatus::Open {
                return false;
            }
            let Some(schedule) = &item.schedule else {
                return false;
            };
            let (start, end) = schedule_date_span(schedule, tz);
            match item.kind {
                ItemKind::Todo => start <= today,
                ItemKind::Event => {
                    start <= today && end >= today && !is_event_ended(item, today, now)
                }
            }
        })
        .cloned()
        .collect();
    result.sort_by(|a, b| compare_chronological(a, b, tz));
    result
}

/// Active (unfinished) items whose local date span covers tomorrow.
/// - Excludes deleted and completed items, plus events that have already ended.
/// - Multi-day items overlapping tomorrow are included.
pub fn tomorrow_active_items(
    all: &[Item],
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> Vec<Item> {
    let Ok(tomorrow) = today.tomorrow() else {
        return Vec::new();
    };
    let mut result: Vec<Item> = all
        .iter()
        .filter(|item| {
            if item.deleted_at.is_some() || item.status != ItemStatus::Open {
                return false;
            }
            if item.kind == ItemKind::Event && is_event_ended(item, today, now) {
                return false;
            }
            let Some(schedule) = &item.schedule else {
                return false;
            };
            let (start, end) = schedule_date_span(schedule, tz);
            start <= tomorrow && end >= tomorrow
        })
        .cloned()
        .collect();
    result.sort_by(|a, b| compare_chronological(a, b, tz));
    result
}

/// Every unfinished item across all dates, sorted chronologically.
/// Completed tasks, deleted items, and ended events are excluded.
pub fn all_open_items(all: &[Item], today: CivilDate, now: Timestamp, tz: &TzName) -> Vec<Item> {
    let mut result: Vec<Item> = all
        .iter()
        .filter(|item| {
            item.deleted_at.is_none()
                && item.status == ItemStatus::Open
                && !is_event_ended(item, today, now)
        })
        .cloned()
        .collect();
    result.sort_by(|a, b| compare_chronological(a, b, tz));
    result
}

/// All completed items and ended events (non-deleted), sorted reverse chronologically.
pub fn done_items_desc(
    all: &[Item],
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> Vec<Item> {
    let mut result: Vec<Item> = all
        .iter()
        .filter(|item| {
            item.deleted_at.is_none()
                && (item.status == ItemStatus::Done || is_event_ended(item, today, now))
        })
        .cloned()
        .collect();
    result.sort_by(|a, b| {
        let ta = a
            .completed_at
            .or_else(|| ended_event_time(a, tz))
            .unwrap_or(a.updated_at);
        let tb = b
            .completed_at
            .or_else(|| ended_event_time(b, tz))
            .unwrap_or(b.updated_at);
        tb.cmp(&ta)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.sort_key.cmp(&b.sort_key))
    });
    result
}

/// Soft-deleted items for the Trash view, sorted by deletion time descending.
pub fn trash_items_desc(all: &[Item]) -> Vec<Item> {
    let mut result: Vec<Item> = all
        .iter()
        .filter(|item| item.deleted_at.is_some())
        .cloned()
        .collect();
    result.sort_by(|a, b| {
        b.deleted_at
            .cmp(&a.deleted_at)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    result
}

/// Summary of Today + Tomorrow items for compact surfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodayTomorrowSummary {
    pub today: Vec<Item>,
    pub tomorrow: Vec<Item>,
    pub overdue_count: usize,
    pub total_count: usize,
}

/// Compute Today and Tomorrow active lists together with counts.
pub fn today_tomorrow_summary(
    all: &[Item],
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> TodayTomorrowSummary {
    let today_list = today_active_items(all, today, now, tz);
    let tomorrow_list = tomorrow_active_items(all, today, now, tz);
    let overdue_count = today_list
        .iter()
        .filter(|item| is_overdue(item, today, now))
        .count();
    let total_count = today_list.len() + tomorrow_list.len();
    TodayTomorrowSummary {
        today: today_list,
        tomorrow: tomorrow_list,
        overdue_count,
        total_count,
    }
}

/// Unfinished, non-deleted untimed todos (`schedule == None`), sorted by manual `sort_key`
/// (which defaults to creation order) and then `created_at`.
pub fn untimed_open_items(all: &[Item]) -> Vec<Item> {
    let mut result: Vec<Item> = all
        .iter()
        .filter(|item| {
            item.deleted_at.is_none()
                && item.status == ItemStatus::Open
                && item.kind == ItemKind::Todo
                && item.schedule.is_none()
        })
        .cloned()
        .collect();
    result.sort_by(|a, b| {
        a.sort_key
            .cmp(&b.sort_key)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    result
}

/// Whether an item currently has a pending user-requested snooze hiding it until `fire_at`.
pub fn is_item_snoozed(item: &Item, now: Timestamp) -> bool {
    item.reminders
        .iter()
        .any(|r| r.is_snooze && r.state == ReminderState::Pending && r.fire_at > now)
}

/// Earliest instant at which a timed item should enter the floating focus surface:
/// `min(earliest non-cancelled non-snooze reminder fire_at, schedule start/due timestamp)`.
/// Returns `None` for untimed items (`schedule == None`).
pub fn timed_activation_time(item: &Item, tz: &TzName) -> Option<Timestamp> {
    let schedule = item.schedule.as_ref()?;
    let schedule_start = match schedule {
        Schedule::Datetime { at, .. } => Some(*at),
        Schedule::TimeRange { start, .. } => Some(*start),
        Schedule::Date { date } | Schedule::DateRange { start: date, .. } => {
            build_timestamp(*date, DEFAULT_TODO_TIME_SLOTS[0], tz)
        }
    };
    let earliest_reminder = item
        .reminders
        .iter()
        .filter(|r| !r.is_snooze && r.state != ReminderState::Cancelled)
        .map(|r| r.fire_at)
        .min();
    match (schedule_start, earliest_reminder) {
        (Some(s), Some(r)) => Some(s.min(r)),
        (Some(s), None) => Some(s),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

/// Whether a timed item has entered its active window and should be surfaced on the floating island.
pub fn is_timed_active(item: &Item, today: CivilDate, now: Timestamp, tz: &TzName) -> bool {
    if item.deleted_at.is_some() || item.status != ItemStatus::Open || item.schedule.is_none() {
        return false;
    }
    if is_event_ended(item, today, now) || is_item_snoozed(item, now) {
        return false;
    }
    timed_activation_time(item, tz).is_some_and(|t| now >= t)
}

/// Active timed items currently eligible to appear on the floating surface.
///
/// Ordering: overdue / already-started items first, then items in their pre-start reminder
/// window; within each tier sorted chronologically.
pub fn active_timed_items(
    all: &[Item],
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> Vec<Item> {
    let mut result: Vec<Item> = all
        .iter()
        .filter(|item| is_timed_active(item, today, now, tz))
        .cloned()
        .collect();
    result.sort_by(|a, b| {
        let tier = |item: &Item| -> u8 {
            if is_overdue(item, today, now) {
                return 0;
            }
            let started = item
                .schedule
                .as_ref()
                .and_then(schedule_start_time)
                .is_some_and(|start| now >= start);
            if started { 0 } else { 1 }
        };
        tier(a)
            .cmp(&tier(b))
            .then_with(|| compare_chronological(a, b, tz))
    });
    result
}

/// Focused read-model for the floating Dynamic Island:
/// - `active_timed`: timed items that have reached their reminder/start window and are not snoozed.
/// - `untimed`: untimed todos in manual/creation order (`sort_key`, `created_at`).
///
/// Headline priority: first `active_timed` overrides `untimed`; otherwise first `untimed`;
/// if both are empty, `headline_item()` returns `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandFocusSummary {
    pub active_timed: Vec<Item>,
    pub untimed: Vec<Item>,
    pub overdue_count: usize,
    pub total_count: usize,
}

impl IslandFocusSummary {
    pub fn headline_item(&self) -> Option<&Item> {
        self.active_timed.first().or_else(|| self.untimed.first())
    }

    pub fn is_headline_timed(&self) -> bool {
        !self.active_timed.is_empty()
    }
}

/// Compute the immediate-action focus summary for the Dynamic Island.
pub fn island_focus_summary(
    all: &[Item],
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> IslandFocusSummary {
    let active_timed = active_timed_items(all, today, now, tz);
    let untimed = untimed_open_items(all);
    let overdue_count = active_timed
        .iter()
        .filter(|item| is_overdue(item, today, now))
        .count();
    let total_count = active_timed.len() + untimed.len();
    IslandFocusSummary {
        active_timed,
        untimed,
        overdue_count,
        total_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ItemId, Priority, SortKey};

    fn make_item(title: &str, kind: ItemKind, schedule: Option<Schedule>, sort_key: &str) -> Item {
        let now: Timestamp = "2026-12-12T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind,
            title: title.into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::from(sort_key),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        }
    }

    #[test]
    fn filter_and_sort_today_view() {
        let today = CivilDate::new(2026, 12, 12).unwrap();
        let now: Timestamp = "2026-12-12T10:00:00+08:00".parse().unwrap();
        let tz = TzName::default();

        let overdue = make_item(
            "逾期",
            ItemKind::Todo,
            Some(Schedule::Date {
                date: CivilDate::new(2026, 12, 11).unwrap(),
            }),
            "b",
        );
        let timed = make_item(
            "会议",
            ItemKind::Event,
            Some(Schedule::Datetime {
                at: "2026-12-12T14:00:00+08:00".parse().unwrap(),
                tz: None,
            }),
            "c",
        );
        let allday = make_item(
            "今天待办",
            ItemKind::Todo,
            Some(Schedule::Date { date: today }),
            "a",
        );
        let inbox = make_item("收件箱", ItemKind::Todo, None, "d");

        let all = vec![allday, inbox, timed, overdue];
        let mut today_items: Vec<Item> = filter_view(&all, View::Today, today, &tz, 7)
            .into_iter()
            .cloned()
            .collect();
        sort_items(&mut today_items, View::Today, today, now, &tz);

        let titles: Vec<&str> = today_items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["逾期", "会议", "今天待办"]);
    }

    fn make_full_item(
        title: &str,
        kind: ItemKind,
        status: ItemStatus,
        schedule: Option<Schedule>,
        completed_at: Option<Timestamp>,
        deleted_at: Option<Timestamp>,
    ) -> Item {
        let now: Timestamp = "2026-12-18T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind,
            title: title.into(),
            notes: String::new(),
            status,
            schedule,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at,
            deleted_at,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        }
    }

    #[test]
    fn hides_ended_events_and_sorts_today_chronologically() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let yesterday = CivilDate::new(2026, 12, 17).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let now: Timestamp = "2026-12-18T12:00:00+08:00".parse().unwrap();

        let all = vec![
            make_full_item(
                "晚餐约会",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-18T18:30:00+08:00".parse().unwrap(),
                    end: "2026-12-18T20:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
            make_full_item(
                "取快递",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: today }),
                None,
                None,
            ),
            make_full_item(
                "晨会（已结束）",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-18T09:00:00+08:00".parse().unwrap(),
                    end: "2026-12-18T10:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
            make_full_item(
                "已完成事项",
                ItemKind::Todo,
                ItemStatus::Done,
                Some(Schedule::Date { date: today }),
                Some(now),
                None,
            ),
            make_full_item(
                "提交周报",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Datetime {
                    at: "2026-12-18T14:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
            make_full_item(
                "昨天遗留",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: yesterday }),
                None,
                None,
            ),
            make_full_item(
                "午间评审（进行中）",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-18T11:30:00+08:00".parse().unwrap(),
                    end: "2026-12-18T12:30:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
        ];

        let active = today_active_items(&all, today, now, &tz);
        let titles: Vec<&str> = active.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["昨天遗留", "午间评审（进行中）", "提交周报", "晚餐约会", "取快递"]
        );
    }

    #[test]
    fn includes_ended_events_and_sorts_done_in_reverse_chronological_order() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let now: Timestamp = "2026-12-18T16:00:00+08:00".parse().unwrap();

        let t1: Timestamp = "2026-12-18T08:00:00+08:00".parse().unwrap();
        let t2_start: Timestamp = "2026-12-18T10:00:00+08:00".parse().unwrap();
        let t2_end: Timestamp = "2026-12-18T11:30:00+08:00".parse().unwrap();
        let t3: Timestamp = "2026-12-18T15:00:00+08:00".parse().unwrap();

        let all = vec![
            make_full_item("最早完成待办", ItemKind::Todo, ItemStatus::Done, None, Some(t1), None),
            make_full_item("已删除完成", ItemKind::Todo, ItemStatus::Done, None, Some(t3), Some(t3)),
            make_full_item(
                "已结束日程",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: t2_start,
                    end: t2_end,
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
            make_full_item(
                "未结束日程",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-18T17:00:00+08:00".parse().unwrap(),
                    end: "2026-12-18T18:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
            make_full_item("最新完成待办", ItemKind::Todo, ItemStatus::Done, None, Some(t3), None),
            make_full_item("未完成待办", ItemKind::Todo, ItemStatus::Open, None, None, None),
        ];

        let done = done_items_desc(&all, today, now, &tz);
        let titles: Vec<&str> = done.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["最新完成待办", "已结束日程", "最早完成待办"]);
    }

    #[test]
    fn tomorrow_and_today_tomorrow_summary_match_rules() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let tomorrow = CivilDate::new(2026, 12, 19).unwrap();
        let yesterday = CivilDate::new(2026, 12, 17).unwrap();
        let day_after = CivilDate::new(2026, 12, 20).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let now: Timestamp = "2026-12-18T12:00:00+08:00".parse().unwrap();

        let all = vec![
            make_full_item(
                "跨天日程",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::DateRange {
                    start: today,
                    end: tomorrow,
                }),
                None,
                None,
            ),
            make_full_item(
                "明天上午日程",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-19T09:00:00+08:00".parse().unwrap(),
                    end: "2026-12-19T10:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
            make_full_item(
                "明天全天",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: tomorrow }),
                None,
                None,
            ),
            make_full_item(
                "今天到期",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: today }),
                None,
                None,
            ),
            make_full_item(
                "昨天逾期",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: yesterday }),
                None,
                None,
            ),
            make_full_item(
                "后天",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: day_after }),
                None,
                None,
            ),
            make_full_item(
                "明天已完成",
                ItemKind::Todo,
                ItemStatus::Done,
                Some(Schedule::Date { date: tomorrow }),
                Some(now),
                None,
            ),
            make_full_item(
                "明天已删除",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: tomorrow }),
                None,
                Some(now),
            ),
            make_full_item("无日期", ItemKind::Todo, ItemStatus::Open, None, None, None),
        ];

        let summary = today_tomorrow_summary(&all, today, now, &tz);
        let tomorrow_titles: Vec<&str> = summary.tomorrow.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(tomorrow_titles, vec!["跨天日程", "明天上午日程", "明天全天"]);
        assert_eq!(summary.overdue_count, 1);
        assert_eq!(summary.today.len(), 3); // 昨天逾期, 跨天日程, 今天到期
        assert_eq!(summary.total_count, 6);
    }

    #[test]
    fn all_open_and_trash_items_match_rules() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let yesterday = CivilDate::new(2026, 12, 17).unwrap();
        let day_after = CivilDate::new(2026, 12, 20).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let now: Timestamp = "2026-12-18T12:00:00+08:00".parse().unwrap();

        let all = vec![
            make_full_item(
                "逾期",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: yesterday }),
                None,
                None,
            ),
            make_full_item(
                "未结束日程",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-18T14:00:00+08:00".parse().unwrap(),
                    end: "2026-12-18T15:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
            make_full_item(
                "未来",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: day_after }),
                None,
                None,
            ),
            make_full_item("无日期", ItemKind::Todo, ItemStatus::Open, None, None, None),
            make_full_item(
                "已完成",
                ItemKind::Todo,
                ItemStatus::Done,
                Some(Schedule::Date { date: today }),
                Some(now),
                None,
            ),
            make_full_item(
                "已删除",
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: today }),
                None,
                Some(now),
            ),
            make_full_item(
                "已结束日程",
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-18T09:00:00+08:00".parse().unwrap(),
                    end: "2026-12-18T10:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                None,
                None,
            ),
        ];

        let active = all_open_items(&all, today, now, &tz);
        let titles: Vec<&str> = active.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["逾期", "未结束日程", "未来", "无日期"]);

        let trashed = trash_items_desc(&all);
        assert_eq!(trashed.len(), 1);
        assert_eq!(trashed[0].title, "已删除");
    }

    #[test]
    fn default_todo_slot_picks_earliest_unreached_or_caps_at_2000() {
        let today = CivilDate::new(2026, 12, 29).unwrap();
        let tomorrow = CivilDate::new(2026, 12, 30).unwrap();
        let yesterday = CivilDate::new(2026, 12, 28).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();

        let t0830: Timestamp = "2026-12-29T08:30:00+08:00".parse().unwrap();
        let t0900: Timestamp = "2026-12-29T09:00:00+08:00".parse().unwrap();
        let t1459: Timestamp = "2026-12-29T14:59:00+08:00".parse().unwrap();
        let t1500: Timestamp = "2026-12-29T15:00:00+08:00".parse().unwrap();
        let t2000: Timestamp = "2026-12-29T20:00:00+08:00".parse().unwrap();
        let t2230: Timestamp = "2026-12-29T22:30:00+08:00".parse().unwrap();

        assert_eq!(resolve_default_todo_slot_hm(today, t0830, &tz), "09:00");
        assert_eq!(resolve_default_todo_slot_hm(today, t0900, &tz), "15:00");
        assert_eq!(resolve_default_todo_slot_hm(today, t1459, &tz), "15:00");
        assert_eq!(resolve_default_todo_slot_hm(today, t1500, &tz), "20:00");
        assert_eq!(resolve_default_todo_slot_hm(today, t2000, &tz), "20:00");
        assert_eq!(resolve_default_todo_slot_hm(today, t2230, &tz), "20:00");
        assert_eq!(resolve_default_todo_slot_hm(tomorrow, t2230, &tz), "09:00");
        assert_eq!(resolve_default_todo_slot_hm(yesterday, t0830, &tz), "20:00");

        let normalized = normalize_todo_date_schedule(
            ItemKind::Todo,
            Some(Schedule::Date { date: today }),
            t1500,
            &tz,
        );
        assert_eq!(
            normalized,
            Some(Schedule::Datetime {
                at: "2026-12-29T20:00:00+08:00".parse().unwrap(),
                tz: Some(tz),
            })
        );
    }

    #[test]
    fn island_focus_prioritizes_active_timed_over_untimed_and_hides_future_or_snoozed() {
        use crate::{Reminder, ReminderId, Trigger};

        let today = CivilDate::new(2026, 12, 29).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();

        let untimed_1 = make_item("无时间第一条", ItemKind::Todo, None, "a");
        let untimed_2 = make_item("无时间第二条", ItemKind::Todo, None, "b");

        let mut meeting = make_item(
            "下午评审",
            ItemKind::Event,
            Some(Schedule::TimeRange {
                start: "2026-12-29T15:00:00+08:00".parse().unwrap(),
                end: "2026-12-29T16:00:00+08:00".parse().unwrap(),
                tz: Some(tz.clone()),
            }),
            "c",
        );
        meeting.reminders.push(Reminder {
            id: ReminderId::new(),
            trigger: Trigger::Before { minutes: 15 },
            fire_at: "2026-12-29T14:45:00+08:00".parse().unwrap(),
            state: ReminderState::Pending,
            is_snooze: false,
        });

        let future_todo = make_item(
            "晚间任务",
            ItemKind::Todo,
            Some(Schedule::Datetime {
                at: "2026-12-29T20:00:00+08:00".parse().unwrap(),
                tz: Some(tz.clone()),
            }),
            "d",
        );

        let all = vec![untimed_2.clone(), untimed_1.clone(), meeting.clone(), future_todo.clone()];

        // 14:30: neither timed item has entered its activation window -> untimed first wins.
        let at_1430: Timestamp = "2026-12-29T14:30:00+08:00".parse().unwrap();
        let s1 = island_focus_summary(&all, today, at_1430, &tz);
        assert!(s1.active_timed.is_empty());
        assert_eq!(s1.headline_item().map(|i| i.title.as_str()), Some("无时间第一条"));
        assert!(!s1.is_headline_timed());
        assert_eq!(s1.total_count, 2);

        // 14:45: meeting enters reminder window -> overrides untimed.
        let at_1445: Timestamp = "2026-12-29T14:45:00+08:00".parse().unwrap();
        let s2 = island_focus_summary(&all, today, at_1445, &tz);
        assert_eq!(s2.active_timed.len(), 1);
        assert_eq!(s2.headline_item().map(|i| i.title.as_str()), Some("下午评审"));
        assert!(s2.is_headline_timed());
        assert_eq!(s2.total_count, 3);

        // 14:46: user snoozes meeting until 14:56 -> meeting hidden, falls back to untimed first.
        let mut snoozed_meeting = meeting.clone();
        snoozed_meeting.reminders[0].state = ReminderState::Fired;
        snoozed_meeting.reminders.push(Reminder {
            id: ReminderId::new(),
            trigger: Trigger::At {
                at: "2026-12-29T14:56:00+08:00".parse().unwrap(),
            },
            fire_at: "2026-12-29T14:56:00+08:00".parse().unwrap(),
            state: ReminderState::Pending,
            is_snooze: true,
        });
        let all_snoozed = vec![untimed_2.clone(), untimed_1.clone(), snoozed_meeting.clone(), future_todo.clone()];
        let at_1446: Timestamp = "2026-12-29T14:46:00+08:00".parse().unwrap();
        let s3 = island_focus_summary(&all_snoozed, today, at_1446, &tz);
        assert!(s3.active_timed.is_empty());
        assert_eq!(s3.headline_item().map(|i| i.title.as_str()), Some("无时间第一条"));

        // 14:56: snooze expires -> meeting resurfaces immediately!
        let at_1456: Timestamp = "2026-12-29T14:56:00+08:00".parse().unwrap();
        let s4 = island_focus_summary(&all_snoozed, today, at_1456, &tz);
        assert_eq!(s4.headline_item().map(|i| i.title.as_str()), Some("下午评审"));

        // 16:00: meeting ended -> falls back to untimed first.
        let at_1600: Timestamp = "2026-12-29T16:00:00+08:00".parse().unwrap();
        let s5 = island_focus_summary(&all_snoozed, today, at_1600, &tz);
        assert!(s5.active_timed.is_empty());
        assert_eq!(s5.headline_item().map(|i| i.title.as_str()), Some("无时间第一条"));

        // Empty list -> headline_item is None.
        let empty = island_focus_summary(&[future_todo], today, at_1430, &tz);
        assert!(empty.headline_item().is_none());
        assert_eq!(empty.total_count, 0);
    }

    #[test]
    fn overdue_stage_transitions_from_grace_green_to_critical_red_after_one_hour() {
        let today = CivilDate::new(2026, 12, 29).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let due: Timestamp = "2026-12-29T15:00:00+08:00".parse().unwrap();
        let todo = make_item(
            "交周报",
            ItemKind::Todo,
            Some(Schedule::Datetime {
                at: due,
                tz: Some(tz),
            }),
            "a",
        );

        assert_eq!(overdue_stage(&todo, today, due), OverdueStage::None);
        assert_eq!(
            overdue_stage(&todo, today, "2026-12-29T15:00:01+08:00".parse().unwrap()),
            OverdueStage::Grace
        );
        assert_eq!(
            overdue_stage(&todo, today, "2026-12-29T15:59:59+08:00".parse().unwrap()),
            OverdueStage::Grace
        );
        assert_eq!(
            overdue_stage(&todo, today, "2026-12-29T16:00:00+08:00".parse().unwrap()),
            OverdueStage::Critical
        );
        assert!(is_overdue(
            &todo,
            today,
            "2026-12-29T15:30:00+08:00".parse().unwrap()
        ));
    }
}
