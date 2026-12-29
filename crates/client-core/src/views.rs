use protocol::{
    CivilDate, Item, ItemStatus, Timestamp, TzName, is_event_ended, today_active_items,
    tomorrow_active_items, untimed_open_items,
};

/// Single-pass derived data for the Home view shared by Web and Windows Main Window.
///
/// Sorts `untimed_items`, `today_items`, and `tomorrow_items` while counting
/// `done_count`, `open_count`, and `trash_count` in one linear scan without cloning/sorting
/// the entire item collection extra times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeViewData {
    pub untimed_items: Vec<Item>,
    pub today_items: Vec<Item>,
    pub tomorrow_items: Vec<Item>,
    pub done_count: usize,
    pub open_count: usize,
    pub trash_count: usize,
}

pub fn compute_home_view_data(
    all: &[Item],
    today: CivilDate,
    now: Timestamp,
    tz: &TzName,
) -> HomeViewData {
    let untimed_items = untimed_open_items(all);
    let today_items = today_active_items(all, today, now, tz);
    let tomorrow_items = tomorrow_active_items(all, today, now, tz);

    let mut done_count = 0usize;
    let mut open_count = 0usize;
    let mut trash_count = 0usize;

    for item in all {
        if item.deleted_at.is_some() {
            trash_count += 1;
        } else if item.status == ItemStatus::Done || is_event_ended(item, today, now) {
            done_count += 1;
        } else {
            open_count += 1;
        }
    }

    HomeViewData {
        untimed_items,
        today_items,
        tomorrow_items,
        done_count,
        open_count,
        trash_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{
        ItemId, ItemKind, Priority, Schedule, SortKey, all_open_items, done_items_desc,
        trash_items_desc,
    };

    fn item(kind: ItemKind, status: ItemStatus, schedule: Option<Schedule>, deleted: bool) -> Item {
        let now: Timestamp = "2026-12-26T12:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind,
            title: "item".into(),
            notes: String::new(),
            status,
            schedule,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at: (status == ItemStatus::Done).then_some(now),
            deleted_at: deleted.then_some(now),
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        }
    }

    #[test]
    fn home_view_data_counts_match_canonical_protocol_views() {
        let today = CivilDate::new(2026, 12, 26).unwrap();
        let tomorrow = today.tomorrow().unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();
        let now: Timestamp = "2026-12-26T12:00:00+08:00".parse().unwrap();

        let all = vec![
            item(
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: today }),
                false,
            ),
            item(
                ItemKind::Todo,
                ItemStatus::Open,
                Some(Schedule::Date { date: tomorrow }),
                false,
            ),
            item(ItemKind::Todo, ItemStatus::Open, None, false),
            item(ItemKind::Todo, ItemStatus::Done, None, false),
            item(
                ItemKind::Event,
                ItemStatus::Open,
                Some(Schedule::TimeRange {
                    start: "2026-12-26T09:00:00+08:00".parse().unwrap(),
                    end: "2026-12-26T10:00:00+08:00".parse().unwrap(),
                    tz: Some(tz.clone()),
                }),
                false,
            ),
            item(ItemKind::Todo, ItemStatus::Open, None, true),
        ];

        let data = compute_home_view_data(&all, today, now, &tz);
        assert_eq!(data.untimed_items.len(), 1);
        assert_eq!(data.today_items.len(), 1);
        assert_eq!(data.tomorrow_items.len(), 1);
        assert_eq!(data.done_count, done_items_desc(&all, today, now, &tz).len());
        assert_eq!(data.open_count, all_open_items(&all, today, now, &tz).len());
        assert_eq!(data.trash_count, trash_items_desc(&all).len());
    }
}
