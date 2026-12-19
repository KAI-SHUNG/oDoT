use dotodo_protocol::{
    CivilDate, Item, NewItem, Schedule, Timestamp, TodayTomorrowSummary, TzName, is_overdue,
    today_tomorrow_summary,
};

/// Derived read-model for the Dynamic Island (both collapsed pill and expanded Today/Tomorrow list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandViewModel {
    pub summary: TodayTomorrowSummary,
    pub headline_title: Option<String>,
    pub headline_overdue: bool,
}

impl IslandViewModel {
    pub fn from_items(all: &[Item], today: CivilDate, now: Timestamp, tz: &TzName) -> Self {
        let summary = today_tomorrow_summary(all, today, now, tz);
        let first = summary.today.first().or_else(|| summary.tomorrow.first());
        let headline_title = first.map(|i| i.title.clone());
        let headline_overdue = first.is_some_and(|i| is_overdue(i, today, now));
        Self {
            summary,
            headline_title,
            headline_overdue,
        }
    }

    /// Flat indexed list matching arrow-key navigation order: Today items followed by Tomorrow items.
    pub fn flat_items(&self) -> Vec<&Item> {
        self.summary
            .today
            .iter()
            .chain(self.summary.tomorrow.iter())
            .collect()
    }
}

/// Parse quick-add input inside the Dynamic Island.
/// Items without an explicit date/time default to `today` so they immediately appear in the island.
pub fn parse_island_input(raw: &str, today: CivilDate, tz: &TzName) -> Option<NewItem> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut item = dotodo_quickadd::parse(trimmed, today, tz).into_new_item();
    if item.title.trim().is_empty() {
        return None;
    }
    if item.schedule.is_none() {
        item.schedule = Some(Schedule::Date { date: today });
    }
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotodo_protocol::{ItemId, ItemKind, ItemStatus, Priority, SortKey};

    fn sample(title: &str, schedule: Option<Schedule>) -> Item {
        let now: Timestamp = "2026-12-19T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind: ItemKind::Todo,
            title: title.into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule,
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
        }
    }

    #[test]
    fn builds_today_tomorrow_view_model_and_flags_overdue_headline() {
        let today = CivilDate::new(2026, 12, 19).unwrap();
        let yesterday = CivilDate::new(2026, 12, 18).unwrap();
        let tomorrow = CivilDate::new(2026, 12, 20).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let now: Timestamp = "2026-12-19T10:00:00+08:00".parse().unwrap();

        let all = vec![
            sample("明天取件", Some(Schedule::Date { date: tomorrow })),
            sample("逾期报销", Some(Schedule::Date { date: yesterday })),
            sample("今天开会", Some(Schedule::Date { date: today })),
            sample("无日期不进岛", None),
        ];
        let vm = IslandViewModel::from_items(&all, today, now, &tz);
        assert_eq!(vm.headline_title.as_deref(), Some("逾期报销"));
        assert!(vm.headline_overdue);
        assert_eq!(vm.summary.today.len(), 2);
        assert_eq!(vm.summary.tomorrow.len(), 1);
        assert_eq!(vm.flat_items().len(), 3);
    }

    #[test]
    fn island_quick_add_defaults_unscheduled_items_to_today() {
        let today = CivilDate::new(2026, 12, 19).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let parsed = parse_island_input("交周报", today, &tz).unwrap();
        assert_eq!(parsed.title, "交周报");
        assert_eq!(parsed.schedule, Some(Schedule::Date { date: today }));

        let tomorrow_parsed = parse_island_input("明天 买牛奶", today, &tz).unwrap();
        assert_eq!(tomorrow_parsed.title, "买牛奶");
        assert_eq!(
            tomorrow_parsed.schedule,
            Some(Schedule::Date {
                date: CivilDate::new(2026, 12, 20).unwrap()
            })
        );
        assert!(parse_island_input("   ", today, &tz).is_none());
    }
}
