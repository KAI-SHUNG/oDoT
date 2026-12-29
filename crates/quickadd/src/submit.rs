use crate::{QuickParseResult, parse};
use protocol::{
    CivilDate, ItemKind, NewItem, Schedule, Timestamp, TzName, normalize_todo_date_schedule,
};
use serde::{Deserialize, Serialize};

/// Default date policy applied only when the user did not specify an explicit date/time
/// and did not cancel natural-language parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub enum DefaultDatePolicy {
    /// Leave `schedule = None` (Inbox / unscheduled).
    #[default]
    None,
    /// Assign `Schedule::Date { date: today }` (used by Dynamic Island).
    Today,
    /// Assign a specific calendar date.
    Date { date: CivilDate },
}

impl DefaultDatePolicy {
    pub fn resolve(self, today: CivilDate) -> Option<CivilDate> {
        match self {
            Self::None => None,
            Self::Today => Some(today),
            Self::Date { date } => Some(date),
        }
    }
}

/// Whether quick-add submission should use pre-parsed fields or preserve raw literal text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuickAddMode {
    Parsed(QuickParseResult),
    Raw,
}

/// Normalized quick-add submission carrying raw text plus explicit parsed-vs-raw mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAddInput {
    pub raw_text: String,
    pub mode: QuickAddMode,
}

/// Convert a [`QuickAddInput`] into a validated [`NewItem`] without re-parsing.
///
/// - When `mode` is [`QuickAddMode::Raw`] (e.g., user pressed `Esc` to cancel parsing), the raw
///   text is kept verbatim as the title with `schedule = None` (unless `default_date` is set on
///   unparsed surfaces — wait: literal raw submission keeps `schedule = None` if `Raw`? Let's
///   preserve `default_date` ONLY when explicit parsing ran or caller opts in: if `Raw`, user
///   explicitly cancelled date extraction so we keep `schedule = None` unless policy is `Date`?
///   Actually, keeping `schedule = None` on `Raw` ensures "明天 买牛奶" after Esc is saved with
///   NO date extracted, matching A4's acceptance test!).
pub fn build_quick_add_item(
    input: QuickAddInput,
    today: CivilDate,
    default_date: DefaultDatePolicy,
) -> Result<NewItem, &'static str> {
    let trimmed = input.raw_text.trim();
    if trimmed.is_empty() {
        return Err("待办内容不能为空");
    }

    let (mut item, apply_default) = match input.mode {
        QuickAddMode::Parsed(parsed) => (parsed.into_new_item(), true),
        QuickAddMode::Raw => (
            NewItem {
                kind: ItemKind::Todo,
                title: trimmed.to_string(),
                ..Default::default()
            },
            false,
        ),
    };

    if item.title.trim().is_empty() {
        return Err("待办标题不能为空");
    }

    if apply_default
        && item.schedule.is_none()
        && let Some(date) = default_date.resolve(today)
    {
        item.schedule = Some(Schedule::Date { date });
    }

    Ok(item)
}

/// Convert a [`QuickAddInput`] into a validated [`NewItem`] without re-parsing, normalizing
/// date-only `Todo` items into the earliest unreached default time slot (`09:00` / `15:00` /
/// `20:00`) relative to `now` so they participate in reminders and timed focus rules.
pub fn build_quick_add_item_at(
    input: QuickAddInput,
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
    default_date: DefaultDatePolicy,
) -> Result<NewItem, &'static str> {
    let mut item = build_quick_add_item(input, today, default_date)?;
    item.schedule = normalize_todo_date_schedule(item.kind, item.schedule, now, tz);
    Ok(item)
}

/// Single-step helper for callers that receive raw text directly (e.g., native IPC fallback).
pub fn parse_quick_add_item(
    raw: &str,
    today: CivilDate,
    tz: &TzName,
    default_date: DefaultDatePolicy,
) -> Result<NewItem, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("待办内容不能为空");
    }
    let parsed = parse(trimmed, today, tz);
    build_quick_add_item(
        QuickAddInput {
            raw_text: trimmed.to_string(),
            mode: QuickAddMode::Parsed(parsed),
        },
        today,
        default_date,
    )
}

/// Single-step helper that also resolves date-only todos into the earliest unreached default
/// time slot (`09:00` / `15:00` / `20:00`) relative to `now`.
pub fn parse_quick_add_item_at(
    raw: &str,
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
    default_date: DefaultDatePolicy,
) -> Result<NewItem, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("待办内容不能为空");
    }
    let parsed = parse(trimmed, today, tz);
    build_quick_add_item_at(
        QuickAddInput {
            raw_text: trimmed.to_string(),
            mode: QuickAddMode::Parsed(parsed),
        },
        today,
        now,
        tz,
        default_date,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_date_policy_supports_none_today_and_explicit_date_without_overriding_user_date() {
        let today = CivilDate::new(2026, 12, 19).unwrap();
        let tomorrow = CivilDate::new(2026, 12, 20).unwrap();
        let custom = CivilDate::new(2026, 12, 25).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();

        // Island policy: unscheduled defaults to today
        let item_today =
            parse_quick_add_item("交周报", today, &tz, DefaultDatePolicy::Today).unwrap();
        assert_eq!(item_today.title, "交周报");
        assert_eq!(item_today.schedule, Some(Schedule::Date { date: today }));

        // User explicit date wins over DefaultDatePolicy::Today
        let item_tomorrow =
            parse_quick_add_item("明天 买牛奶", today, &tz, DefaultDatePolicy::Today).unwrap();
        assert_eq!(item_tomorrow.title, "买牛奶");
        assert_eq!(
            item_tomorrow.schedule,
            Some(Schedule::Date { date: tomorrow })
        );

        // Main / Inbox policy: None leaves unscheduled
        let item_none =
            parse_quick_add_item("交周报", today, &tz, DefaultDatePolicy::None).unwrap();
        assert_eq!(item_none.schedule, None);

        // Explicit Date policy
        let item_custom = parse_quick_add_item(
            "准备礼物",
            today,
            &tz,
            DefaultDatePolicy::Date { date: custom },
        )
        .unwrap();
        assert_eq!(item_custom.schedule, Some(Schedule::Date { date: custom }));

        // Blank text rejected
        assert!(parse_quick_add_item("   ", today, &tz, DefaultDatePolicy::Today).is_err());
    }

    #[test]
    fn raw_mode_preserves_literal_text_and_does_not_extract_or_inject_date() {
        let today = CivilDate::new(2026, 12, 19).unwrap();
        let item = build_quick_add_item(
            QuickAddInput {
                raw_text: "明天 买牛奶".into(),
                mode: QuickAddMode::Raw,
            },
            today,
            DefaultDatePolicy::Today,
        )
        .unwrap();
        assert_eq!(item.title, "明天 买牛奶");
        assert_eq!(item.schedule, None);
    }

    #[test]
    fn parse_quick_add_item_at_assigns_earliest_unreached_slot_and_keeps_untimed_none() {
        let today = CivilDate::new(2026, 12, 29).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let now_1030: Timestamp = "2026-12-29T10:30:00+08:00".parse().unwrap();

        // Untimed input stays schedule = None under DefaultDatePolicy::None
        let untimed =
            parse_quick_add_item_at("买牛奶", today, now_1030, &tz, DefaultDatePolicy::None)
                .unwrap();
        assert_eq!(untimed.title, "买牛奶");
        assert_eq!(untimed.schedule, None);

        // Date-only "今天" at 10:30 -> resolves to 15:00
        let today_todo =
            parse_quick_add_item_at("今天 交周报", today, now_1030, &tz, DefaultDatePolicy::None)
                .unwrap();
        assert_eq!(today_todo.title, "交周报");
        assert_eq!(
            today_todo.schedule,
            Some(Schedule::Datetime {
                at: "2026-12-29T15:00:00+08:00".parse().unwrap(),
                tz: Some(tz.clone()),
            })
        );

        // Date-only "明天" -> resolves to 09:00
        let tmr_todo =
            parse_quick_add_item_at("明天 取快递", today, now_1030, &tz, DefaultDatePolicy::None)
                .unwrap();
        assert_eq!(tmr_todo.title, "取快递");
        assert_eq!(
            tmr_todo.schedule,
            Some(Schedule::Datetime {
                at: "2026-12-30T09:00:00+08:00".parse().unwrap(),
                tz: Some(tz),
            })
        );
    }
}
