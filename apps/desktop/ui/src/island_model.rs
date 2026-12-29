use crate::keymap::MoveDir;
use protocol::{
    CivilDate, IslandFocusSummary, Item, ItemId, MoveTarget, OverdueStage, Timestamp, TzName,
    island_focus_summary, overdue_stage,
};

/// Derived read-model for the Dynamic Island (both collapsed pill and expanded immediate-action list).
///
/// Follows the immediate-action focus philosophy:
/// 1. Timed items stay hidden until their reminder or start time arrives (and while snoozed).
/// 2. Active timed items take priority and override untimed items on the pill headline.
/// 3. Untimed todos appear in manual/creation order (`sort_key`, `created_at`) without timestamps.
/// 4. When neither active timed nor untimed items exist, `headline_title` is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandViewModel {
    pub summary: IslandFocusSummary,
    pub headline_title: Option<String>,
    pub headline_overdue_stage: OverdueStage,
    pub headline_is_timed: bool,
}

impl IslandViewModel {
    pub fn from_items(all: &[Item], today: CivilDate, now: Timestamp, tz: &TzName) -> Self {
        let summary = island_focus_summary(all, today, now, tz);
        let first = summary.headline_item();
        let headline_title = first.map(|i| i.title.clone());
        let headline_overdue_stage =
            first.map_or(OverdueStage::None, |i| overdue_stage(i, today, now));
        let headline_is_timed = summary.is_headline_timed();
        Self {
            summary,
            headline_title,
            headline_overdue_stage,
            headline_is_timed,
        }
    }

    /// Flat indexed list matching arrow-key navigation order: active timed items followed by untimed todos.
    pub fn flat_items(&self) -> Vec<&Item> {
        self.summary
            .active_timed
            .iter()
            .chain(self.summary.untimed.iter())
            .collect()
    }

    /// Map a flat list index into an index inside `summary.untimed`, if the selected row is untimed.
    pub fn untimed_index(&self, flat_idx: usize) -> Option<usize> {
        flat_idx
            .checked_sub(self.summary.active_timed.len())
            .filter(|&u| u < self.summary.untimed.len())
    }
}

/// Pure reorder planner for the untimed queue: returns `(moved_id, target, new_untimed_idx)`.
pub fn plan_untimed_reorder(
    untimed: &[Item],
    idx: usize,
    dir: MoveDir,
) -> Option<(ItemId, MoveTarget, usize)> {
    let moved = untimed.get(idx)?;
    match dir {
        MoveDir::Up if idx > 0 => Some((
            moved.id,
            MoveTarget::BeforeId(untimed[idx - 1].id),
            idx - 1,
        )),
        MoveDir::Down if idx + 1 < untimed.len() => Some((
            moved.id,
            MoveTarget::AfterId(untimed[idx + 1].id),
            idx + 1,
        )),
        MoveDir::First if idx > 0 => Some((moved.id, MoveTarget::BeforeId(untimed[0].id), 0)),
        MoveDir::Last if idx + 1 < untimed.len() => Some((
            moved.id,
            MoveTarget::AfterId(untimed[untimed.len() - 1].id),
            untimed.len() - 1,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{
        ItemId, ItemKind, ItemStatus, Priority, Reminder, ReminderId, ReminderState, Schedule,
        SortKey, Trigger,
    };

    fn sample(title: &str, kind: ItemKind, schedule: Option<Schedule>, sort_key: &str) -> Item {
        let now: Timestamp = "2026-12-29T10:00:00+08:00".parse().unwrap();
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
    fn untimed_shows_when_no_timed_is_active_and_active_timed_overrides() {
        let today = CivilDate::new(2026, 12, 29).unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();

        let u1 = sample("整理桌面", ItemKind::Todo, None, "a");
        let u2 = sample("回复邮件", ItemKind::Todo, None, "b");
        let mut meeting = sample(
            "需求评审",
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

        let all = vec![u2.clone(), u1.clone(), meeting];

        // Before 14:45: meeting hidden -> untimed first wins
        let vm_before = IslandViewModel::from_items(
            &all,
            today,
            "2026-12-29T14:30:00+08:00".parse().unwrap(),
            &tz,
        );
        assert_eq!(vm_before.headline_title.as_deref(), Some("整理桌面"));
        assert!(!vm_before.headline_is_timed);
        assert_eq!(vm_before.headline_overdue_stage, OverdueStage::None);
        assert_eq!(vm_before.summary.active_timed.len(), 0);
        assert_eq!(vm_before.summary.untimed.len(), 2);
        assert_eq!(vm_before.untimed_index(0), Some(0));

        // At 14:45: meeting enters reminder window -> overrides untimed
        let vm_during = IslandViewModel::from_items(
            &all,
            today,
            "2026-12-29T14:45:00+08:00".parse().unwrap(),
            &tz,
        );
        assert_eq!(vm_during.headline_title.as_deref(), Some("需求评审"));
        assert!(vm_during.headline_is_timed);
        assert_eq!(vm_during.untimed_index(0), None);
        assert_eq!(vm_during.untimed_index(1), Some(0));

        // Reorder planner checks
        let (moved, target, next_idx) =
            plan_untimed_reorder(&vm_before.summary.untimed, 1, MoveDir::First).unwrap();
        assert_eq!(moved, u2.id);
        assert_eq!(target, MoveTarget::BeforeId(u1.id));
        assert_eq!(next_idx, 0);
        assert!(plan_untimed_reorder(&vm_before.summary.untimed, 0, MoveDir::Up).is_none());
    }
}
