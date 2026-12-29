use crate::format::format_hm;
use protocol::{
    CivilDate, Item, ItemKind, NewItem, NewReminder, PatchItem, Priority, Schedule, Timestamp,
    Trigger, TzName, View, build_timestamp, resolve_default_todo_slot,
    resolve_default_todo_slot_hm, validate_new_item, validate_patch_item,
};

/// Pure, UI-framework-independent form draft shared by Web and Windows clients
/// for creating or editing an `Item`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemFormDraft {
    pub title: String,
    pub notes: String,
    pub kind: ItemKind,
    pub date_enabled: bool,
    pub selected_date: CivilDate,
    /// Preserves the inclusive end date when editing an existing legacy `Schedule::DateRange`.
    pub date_range_end: Option<CivilDate>,
    pub time_enabled: bool,
    pub start_time: String,
    pub end_time: String,
    pub reminder_opt: String,
    pub priority: Priority,
    pub tags_text: String,
}

impl ItemFormDraft {
    pub fn for_new(date_enabled: bool, today: CivilDate) -> Self {
        Self {
            title: String::new(),
            notes: String::new(),
            kind: ItemKind::Todo,
            date_enabled,
            selected_date: today,
            date_range_end: None,
            time_enabled: false,
            start_time: "09:00".to_string(),
            end_time: "10:00".to_string(),
            reminder_opt: "default".to_string(),
            priority: Priority::NONE,
            tags_text: String::new(),
        }
    }

    pub fn for_new_in_view(_active_view: View, today: CivilDate) -> Self {
        Self::for_new(false, today)
    }

    pub fn from_item(item: &Item, today: CivilDate, default_tz: &TzName) -> Self {
        let is_event = item.kind == ItemKind::Event;
        let (date_enabled, selected_date, date_range_end, time_enabled, start_time, end_time) =
            match &item.schedule {
                None => (
                    is_event,
                    today,
                    None,
                    is_event,
                    "09:00".to_string(),
                    "10:00".to_string(),
                ),
                Some(Schedule::Date { date }) => (
                    true,
                    *date,
                    None,
                    is_event,
                    "09:00".to_string(),
                    "10:00".to_string(),
                ),
                Some(Schedule::DateRange { start, end }) => (
                    true,
                    *start,
                    Some(*end),
                    is_event,
                    "09:00".to_string(),
                    "10:00".to_string(),
                ),
                Some(Schedule::Datetime { at, tz }) => {
                    let z = tz.as_ref().unwrap_or(default_tz);
                    let hm = format_hm(*at, z);
                    let end_hm = if is_event {
                        hm.clone()
                    } else {
                        "10:00".to_string()
                    };
                    (true, at.to_civil_date(z), None, true, hm, end_hm)
                }
                Some(Schedule::TimeRange { start, end, tz }) => {
                    let z = tz.as_ref().unwrap_or(default_tz);
                    (
                        true,
                        start.to_civil_date(z),
                        None,
                        true,
                        format_hm(*start, z),
                        format_hm(*end, z),
                    )
                }
            };

        Self {
            title: item.title.clone(),
            notes: item.notes.clone(),
            kind: item.kind,
            date_enabled,
            selected_date,
            date_range_end,
            time_enabled,
            start_time,
            end_time,
            reminder_opt: reminder_option_from_item(item),
            priority: item.priority,
            tags_text: item.tags.join(", "),
        }
    }

    /// Switch item kind, enforcing that Events always have both date and time enabled.
    pub fn set_kind(&mut self, next: ItemKind) {
        self.kind = next;
        if next == ItemKind::Event {
            self.date_enabled = true;
            self.time_enabled = true;
            if let (Some(s), Some(e)) = (
                parse_hhmm_minutes(&self.start_time),
                parse_hhmm_minutes(&self.end_time),
            ) && s > e
            {
                self.end_time = self.start_time.clone();
            }
        }
    }

    /// Update the selected date from a single-day picker, clearing any preserved date range end.
    pub fn select_date(&mut self, date: CivilDate) {
        self.selected_date = date;
        self.date_range_end = None;
    }

    /// Update start time; for Events, if the new start time exceeds `end_time`,
    /// automatically jump `end_time` to match `start_time`.
    pub fn set_start_time(&mut self, next: String) {
        self.start_time = next;
        if self.kind == ItemKind::Event
            && let (Some(s), Some(e)) = (
                parse_hhmm_minutes(&self.start_time),
                parse_hhmm_minutes(&self.end_time),
            )
            && s > e
        {
            self.end_time = self.start_time.clone();
        }
    }

    /// Preview label (`09:00` / `15:00` / `20:00`) used when a Todo has date enabled without an
    /// explicit time.
    pub fn default_slot_hm(&self, now: Timestamp, tz: &TzName) -> &'static str {
        resolve_default_todo_slot_hm(self.selected_date, now, tz)
    }

    pub fn build_schedule(&self, tz: &TzName) -> Result<Option<Schedule>, String> {
        self.build_schedule_at(Timestamp::now(), tz)
    }

    pub fn build_schedule_at(
        &self,
        now: Timestamp,
        tz: &TzName,
    ) -> Result<Option<Schedule>, String> {
        if self.kind == ItemKind::Event {
            let start_ts = build_timestamp(self.selected_date, &self.start_time, tz)
                .ok_or_else(|| "请选择有效开始时间".to_string())?;
            let end_ts = build_timestamp(self.selected_date, &self.end_time, tz)
                .ok_or_else(|| "请选择有效结束时间".to_string())?;
            if end_ts < start_ts {
                return Err("结束时间不能早于开始时间".to_string());
            }
            return if end_ts == start_ts {
                Ok(Some(Schedule::Datetime {
                    at: start_ts,
                    tz: Some(tz.clone()),
                }))
            } else {
                Ok(Some(Schedule::TimeRange {
                    start: start_ts,
                    end: end_ts,
                    tz: Some(tz.clone()),
                }))
            };
        }

        if !self.date_enabled {
            return Ok(None);
        }

        if !self.time_enabled {
            let at = resolve_default_todo_slot(self.selected_date, now, tz)
                .ok_or_else(|| "无法计算默认时间".to_string())?;
            return Ok(Some(Schedule::Datetime {
                at,
                tz: Some(tz.clone()),
            }));
        }

        let start_ts = build_timestamp(self.selected_date, &self.start_time, tz)
            .ok_or_else(|| "请选择有效开始时间".to_string())?;
        Ok(Some(Schedule::Datetime {
            at: start_ts,
            tz: Some(tz.clone()),
        }))
    }

    pub fn to_reminders(&self, has_schedule: bool) -> Option<Vec<NewReminder>> {
        if !has_schedule {
            return Some(Vec::new());
        }
        match self.reminder_opt.as_str() {
            "none" => Some(Vec::new()),
            "default" => None,
            "0" | "15" | "30" | "60" | "1440" => {
                let minutes: u32 = self.reminder_opt.parse().ok()?;
                Some(vec![NewReminder {
                    id: None,
                    trigger: Trigger::Before { minutes },
                }])
            }
            _ => None,
        }
    }

    pub fn parsed_tags(&self) -> Vec<String> {
        parse_tags(&self.tags_text)
    }

    pub fn to_new_item(&self, tz: &TzName) -> Result<NewItem, String> {
        self.to_new_item_at(Timestamp::now(), tz)
    }

    pub fn to_new_item_at(&self, now: Timestamp, tz: &TzName) -> Result<NewItem, String> {
        let schedule = self.build_schedule_at(now, tz)?;
        let reminders = self.to_reminders(schedule.is_some());
        let input = NewItem {
            kind: self.kind,
            title: self.title.trim().to_string(),
            notes: self.notes.clone(),
            schedule,
            reminders,
            priority: self.priority,
            tags: self.parsed_tags(),
        };
        validate_new_item(&input).map_err(|e| e.message)?;
        Ok(input)
    }

    pub fn to_patch_item(
        &self,
        orig_kind: ItemKind,
        orig_schedule: Option<&Schedule>,
        tz: &TzName,
    ) -> Result<PatchItem, String> {
        self.to_patch_item_at(orig_kind, orig_schedule, Timestamp::now(), tz)
    }

    pub fn to_patch_item_at(
        &self,
        orig_kind: ItemKind,
        orig_schedule: Option<&Schedule>,
        now: Timestamp,
        tz: &TzName,
    ) -> Result<PatchItem, String> {
        let schedule = self.build_schedule_at(now, tz)?;
        let reminders = self.to_reminders(schedule.is_some());
        let schedule_patch = if schedule.as_ref() == orig_schedule {
            None
        } else {
            Some(schedule)
        };
        let patch = PatchItem {
            kind: (self.kind != orig_kind).then_some(self.kind),
            title: Some(self.title.trim().to_string()),
            notes: Some(self.notes.clone()),
            schedule: schedule_patch,
            reminders,
            priority: Some(self.priority),
            tags: Some(self.parsed_tags()),
            status: None,
        };
        validate_patch_item(&patch, orig_kind, orig_schedule).map_err(|e| e.message)?;
        Ok(patch)
    }
}

pub fn parse_tags(raw: &str) -> Vec<String> {
    raw.split([',', '，', ' '])
        .map(|s| s.trim().trim_start_matches('#'))
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn parse_hhmm_minutes(hhmm: &str) -> Option<u16> {
    let (h, m) = hhmm.trim().split_once(':')?;
    let hh: u16 = h.parse().ok()?;
    let mm: u16 = m.parse().ok()?;
    (hh < 24 && mm < 60).then_some(hh * 60 + mm)
}

pub fn reminder_option_from_item(item: &Item) -> String {
    match item.reminders.first().map(|r| &r.trigger) {
        None => "none".to_string(),
        Some(Trigger::Before { minutes: 0 }) => "0".to_string(),
        Some(Trigger::Before { minutes: 15 }) => "15".to_string(),
        Some(Trigger::Before { minutes: 30 }) => "30".to_string(),
        Some(Trigger::Before { minutes: 60 }) => "60".to_string(),
        Some(Trigger::Before { minutes: 1440 }) => "1440".to_string(),
        Some(_) => "default".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemId, ItemStatus, Reminder, ReminderId, ReminderState, SortKey, Timestamp};

    fn tz() -> TzName {
        TzName::new("Asia/Shanghai").unwrap()
    }

    #[test]
    fn creates_valid_event_and_rejects_inverted_time_range() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let mut draft = ItemFormDraft::for_new_in_view(View::Today, today);
        assert!(!draft.date_enabled, "new todo defaults to untimed");
        draft.title = "  团队同步  ".into();
        draft.set_kind(ItemKind::Event);
        assert!(draft.date_enabled && draft.time_enabled);
        draft.start_time = "14:00".into();
        draft.end_time = "13:00".into();
        draft.tags_text = "#工作， 重要, ".into();

        assert!(draft.to_new_item(&tz()).is_err());

        draft.end_time = "15:30".into();
        draft.reminder_opt = "15".into();
        let new_item = draft.to_new_item(&tz()).unwrap();
        assert_eq!(new_item.title, "团队同步");
        assert_eq!(new_item.kind, ItemKind::Event);
        assert_eq!(new_item.tags, vec!["工作", "重要"]);
        assert!(matches!(new_item.schedule, Some(Schedule::TimeRange { .. })));
        assert_eq!(new_item.reminders.unwrap().len(), 1);
    }

    #[test]
    fn event_always_forces_date_and_time_even_if_flags_cleared() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let mut draft = ItemFormDraft::for_new(false, today);
        draft.title = "评审".into();
        draft.set_kind(ItemKind::Event);
        draft.date_enabled = false;
        draft.time_enabled = false;
        let created = draft.to_new_item(&tz()).unwrap();
        assert!(matches!(created.schedule, Some(Schedule::TimeRange { .. })));
    }

    #[test]
    fn date_only_todo_resolves_to_earliest_unreached_slot_and_keeps_default_reminders() {
        let today = CivilDate::new(2026, 12, 29).unwrap();
        let now_1625: Timestamp = "2026-12-29T16:25:00+08:00".parse().unwrap();
        let mut draft = ItemFormDraft::for_new(true, today);
        draft.title = "交周报".into();
        assert!(!draft.time_enabled);
        assert_eq!(draft.default_slot_hm(now_1625, &tz()), "20:00");

        let created = draft.to_new_item_at(now_1625, &tz()).unwrap();
        assert_eq!(
            created.schedule,
            Some(Schedule::Datetime {
                at: "2026-12-29T20:00:00+08:00".parse().unwrap(),
                tz: Some(tz()),
            })
        );
        // reminder_opt == "default" -> None so backend applies default reminders
        assert_eq!(created.reminders, None);
    }

    #[test]
    fn inbox_defaults_disable_date_and_clears_reminders_when_unscheduled() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let mut inbox = ItemFormDraft::for_new_in_view(View::Inbox, today);
        assert!(!inbox.date_enabled);
        inbox.title = "买牛奶".into();
        inbox.reminder_opt = "15".into();
        let item = inbox.to_new_item(&tz()).unwrap();
        assert!(item.schedule.is_none());
        assert_eq!(item.reminders, Some(vec![]));
    }

    #[test]
    fn roundtrip_from_timed_event_omits_unchanged_schedule() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let now: Timestamp = "2026-12-18T08:00:00+08:00".parse().unwrap();
        let existing = Item {
            id: ItemId::new(),
            kind: ItemKind::Event,
            title: "团队周会".into(),
            notes: "会议室 A".into(),
            status: ItemStatus::Open,
            schedule: Some(Schedule::TimeRange {
                start: "2026-12-20T09:00:00+08:00".parse().unwrap(),
                end: "2026-12-20T10:30:00+08:00".parse().unwrap(),
                tz: Some(tz()),
            }),
            reminders: vec![Reminder {
                id: ReminderId::new(),
                trigger: Trigger::Before { minutes: 30 },
                fire_at: now,
                state: ReminderState::Pending,
                is_snooze: false,
            }],
            priority: Priority(2),
            tags: vec!["工作".into()],
            sort_key: SortKey::default(),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        };

        let mut draft = ItemFormDraft::from_item(&existing, today, &tz());
        assert_eq!(draft.reminder_opt, "30");
        assert_eq!(draft.tags_text, "工作");
        assert!(draft.date_enabled && draft.time_enabled);

        draft.title = "团队周会（延期）".into();
        let patch = draft
            .to_patch_item(existing.kind, existing.schedule.as_ref(), &tz())
            .unwrap();
        assert_eq!(patch.kind, None);
        assert_eq!(patch.schedule, None);
        assert_eq!(patch.title.as_deref(), Some("团队周会（延期）"));
    }

    #[test]
    fn event_start_time_past_end_time_jumps_end_time_and_builds_point_event() {
        let today = CivilDate::new(2026, 12, 18).unwrap();
        let mut draft = ItemFormDraft::for_new(true, today);
        draft.title = "临时会议".into();
        draft.set_kind(ItemKind::Event);
        draft.start_time = "09:00".into();
        draft.end_time = "10:00".into();

        draft.set_start_time("14:30".into());
        assert_eq!(draft.start_time, "14:30");
        assert_eq!(draft.end_time, "14:30");

        let created = draft.to_new_item(&tz()).unwrap();
        assert!(matches!(created.schedule, Some(Schedule::Datetime { .. })));

        draft.end_time = "16:00".into();
        draft.set_start_time("15:00".into());
        assert_eq!(draft.end_time, "16:00");
    }
}
