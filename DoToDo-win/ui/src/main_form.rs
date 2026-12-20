use dotodo_protocol::{
    CivilDate, Item, ItemKind, NewItem, NewReminder, PatchItem, Priority, Schedule, Trigger,
    TzName, build_timestamp, validate_new_item, validate_patch_item,
};
use dotodo_ui::format::format_hm;

/// Pure, UI-framework-independent form draft for creating or editing an `Item` in `DoToDo-win`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainItemDraft {
    pub title: String,
    pub notes: String,
    pub kind: ItemKind,
    pub date_enabled: bool,
    pub selected_date: CivilDate,
    pub date_range_end: Option<CivilDate>,
    pub time_enabled: bool,
    pub start_time: String,
    pub end_time: String,
    pub reminder_opt: String,
    pub priority: Priority,
    pub tags_text: String,
}

impl MainItemDraft {
    pub fn for_new(today: CivilDate) -> Self {
        Self {
            title: String::new(),
            notes: String::new(),
            kind: ItemKind::Todo,
            date_enabled: true,
            selected_date: today,
            date_range_end: None,
            time_enabled: false,
            start_time: "09:00".into(),
            end_time: "10:00".into(),
            reminder_opt: "default".into(),
            priority: Priority::NONE,
            tags_text: String::new(),
        }
    }

    pub fn from_item(item: &Item, today: CivilDate, default_tz: &TzName) -> Self {
        let (date_enabled, selected_date, date_range_end, time_enabled, start_time, end_time) =
            match &item.schedule {
                None => (false, today, None, false, "09:00".into(), "10:00".into()),
                Some(Schedule::Date { date }) => {
                    (true, *date, None, false, "09:00".into(), "10:00".into())
                }
                Some(Schedule::DateRange { start, end }) => {
                    (true, *start, Some(*end), false, "09:00".into(), "10:00".into())
                }
                Some(Schedule::Datetime { at, tz }) => {
                    let z = tz.as_ref().unwrap_or(default_tz);
                    let hm = format_hm(*at, z);
                    let end_hm = if item.kind == ItemKind::Event {
                        hm.clone()
                    } else {
                        "10:00".into()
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
            reminder_opt: reminder_opt_from_item(item),
            priority: item.priority,
            tags_text: item.tags.join(", "),
        }
    }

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

    pub fn build_schedule(&self, tz: &TzName) -> Result<Option<Schedule>, String> {
        let has_date = self.date_enabled || self.kind == ItemKind::Event;
        if !has_date {
            return Ok(None);
        }
        if !self.time_enabled {
            if self.kind == ItemKind::Event
                && let Some(end) = self.date_range_end
                && end >= self.selected_date
            {
                return Ok(Some(Schedule::DateRange {
                    start: self.selected_date,
                    end,
                }));
            }
            return Ok(Some(Schedule::Date {
                date: self.selected_date,
            }));
        }
        let start_ts = build_timestamp(self.selected_date, &self.start_time, tz)
            .ok_or_else(|| "请选择有效开始时间".to_string())?;
        if self.kind == ItemKind::Event {
            let end_ts = build_timestamp(self.selected_date, &self.end_time, tz)
                .ok_or_else(|| "请选择有效结束时间".to_string())?;
            if end_ts < start_ts {
                return Err("结束时间不能早于开始时间".into());
            }
            if end_ts == start_ts {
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
            }
        } else {
            Ok(Some(Schedule::Datetime {
                at: start_ts,
                tz: Some(tz.clone()),
            }))
        }
    }

    pub fn to_new_item(&self, tz: &TzName) -> Result<NewItem, String> {
        let schedule = self.build_schedule(tz)?;
        let reminders = build_reminders(&self.reminder_opt, schedule.is_some());
        let input = NewItem {
            kind: self.kind,
            title: self.title.trim().to_string(),
            notes: self.notes.clone(),
            schedule,
            reminders,
            priority: self.priority,
            tags: parse_tags(&self.tags_text),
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
        let schedule = self.build_schedule(tz)?;
        let schedule_patch = if schedule.as_ref() == orig_schedule {
            None
        } else {
            Some(schedule.clone())
        };
        let reminders = build_reminders(&self.reminder_opt, schedule.is_some());
        let patch = PatchItem {
            kind: (self.kind != orig_kind).then_some(self.kind),
            title: Some(self.title.trim().to_string()),
            notes: Some(self.notes.clone()),
            status: None,
            schedule: schedule_patch,
            reminders,
            priority: Some(self.priority),
            tags: Some(parse_tags(&self.tags_text)),
        };
        validate_patch_item(&patch, orig_kind, orig_schedule).map_err(|e| e.message)?;
        Ok(patch)
    }
}

fn parse_hhmm_minutes(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.parse().ok()?;
    (hh < 24 && mm < 60).then_some(hh * 60 + mm)
}

fn parse_tags(raw: &str) -> Vec<String> {
    raw.split([',', '，', ' '])
        .map(|s| s.trim().trim_start_matches('#'))
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn reminder_opt_from_item(item: &Item) -> String {
    match item.reminders.first().map(|r| &r.trigger) {
        None => "none".into(),
        Some(Trigger::Before { minutes: 0 }) => "0".into(),
        Some(Trigger::Before { minutes: 15 }) => "15".into(),
        Some(Trigger::Before { minutes: 30 }) => "30".into(),
        Some(Trigger::Before { minutes: 60 }) => "60".into(),
        Some(Trigger::Before { minutes: 1440 }) => "1440".into(),
        Some(_) => "default".into(),
    }
}

fn build_reminders(opt: &str, has_schedule: bool) -> Option<Vec<NewReminder>> {
    if !has_schedule {
        return Some(Vec::new());
    }
    match opt {
        "none" => Some(Vec::new()),
        "default" => None,
        "0" | "15" | "30" | "60" | "1440" => {
            let minutes: u32 = opt.parse().ok()?;
            Some(vec![NewReminder {
                id: None,
                trigger: Trigger::Before { minutes },
            }])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_todo_and_event_schedules_and_tags() {
        let today = CivilDate::new(2026, 12, 20).unwrap();
        let tz = TzName::default();
        let mut draft = MainItemDraft::for_new(today);
        draft.title = "  项目评审  ".into();
        draft.tags_text = "#工作， 重要".into();
        draft.time_enabled = true;
        draft.start_time = "14:00".into();
        draft.reminder_opt = "15".into();

        let item = draft.to_new_item(&tz).unwrap();
        assert_eq!(item.title, "项目评审");
        assert_eq!(item.tags, vec!["工作", "重要"]);
        assert!(matches!(item.schedule, Some(Schedule::Datetime { .. })));
        assert_eq!(item.reminders.as_ref().map(|v| v.len()), Some(1));

        draft.kind = ItemKind::Event;
        draft.end_time = "13:00".into();
        assert!(draft.to_new_item(&tz).is_err());

        draft.set_start_time("15:30".into());
        assert_eq!(draft.end_time, "15:30");
    }
}
