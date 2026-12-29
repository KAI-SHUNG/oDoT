use client_core::{
    HistoryDirection, HistoryEntry, HistoryStack, HistoryStepError, ItemAction, ItemFieldDiff,
    MAX_HISTORY_ENTRIES, compute_before_move_target,
};
use protocol::{
    CivilDate, Item, ItemId, ItemKind, ItemStatus, MoveTarget, Priority, Reminder, ReminderId,
    ReminderState, Schedule, SortKey, Timestamp, Trigger,
};

fn sample_item(title: &str) -> Item {
    let now: Timestamp = "2026-12-26T10:00:00+08:00".parse().unwrap();
    Item {
        id: ItemId::new(),
        kind: ItemKind::Todo,
        title: title.into(),
        notes: "initial notes".into(),
        status: ItemStatus::Open,
        schedule: Some(Schedule::Date {
            date: CivilDate::new(2026, 12, 26).unwrap(),
        }),
        reminders: vec![Reminder {
            id: ReminderId::new(),
            trigger: Trigger::Before { minutes: 10 },
            fire_at: now,
            state: ReminderState::Pending,
            is_snooze: false,
        }],
        priority: Priority::LOW,
        tags: vec!["work".into()],
        sort_key: SortKey::from("V"),
        completed_at: None,
        deleted_at: None,
        created_at: now,
        updated_at: now,
        version: 1,
        rev: 1,
    }
}

#[test]
fn edit_diff_restores_reminders_and_3state_schedule_and_preserves_remote_unrelated_fields() {
    let before = sample_item("原标题");
    let mut after = before.clone();
    after.title = "新标题".into();
    after.schedule = None; // cleared schedule
    after.reminders = vec![]; // cleared reminders
    after.version = 2;

    let entry = HistoryEntry::from_edit(&before, &after).expect("diff should be non-empty");

    // Another device edited `notes` (an UNRELATED field) to version 3
    let mut remote = after.clone();
    remote.notes = "remote device updated notes".into();
    remote.version = 3;

    let undo_action = entry
        .plan_action(HistoryDirection::Undo, Some(&remote))
        .expect("unrelated remote edit must not conflict");

    match undo_action {
        ItemAction::Edit {
            id,
            patch,
            base_version,
        } => {
            assert_eq!(id, before.id);
            assert_eq!(base_version, Some(3));
            assert_eq!(patch.title.as_deref(), Some("原标题"));
            assert_eq!(patch.notes, None, "must not clobber unrelated remote notes");
            assert_eq!(patch.status, None, "edit patch must never overwrite status");
            assert_eq!(patch.schedule, Some(before.schedule.clone()));
            assert_eq!(patch.reminders.as_ref().map(Vec::len), Some(1));
        }
        other => panic!("expected Edit action, got {other:?}"),
    }

    // Now simulate another device editing the SAME field (`title`) -> must report conflict
    let mut remote_conflict = after.clone();
    remote_conflict.title = "其他设备改了标题".into();
    remote_conflict.version = 4;
    assert_eq!(
        entry.plan_action(HistoryDirection::Undo, Some(&remote_conflict)),
        Err(HistoryStepError::Conflict { item_id: before.id })
    );
}

#[test]
fn peek_before_pop_preserves_stack_on_failure_and_blocks_concurrent_double_click() {
    let mut stack = HistoryStack::new();
    let item = sample_item("交周报");
    stack.record(HistoryEntry::from_create(&item));
    stack.record(
        HistoryEntry::from_completion(item.id, item.title.clone(), false, true).unwrap(),
    );
    assert_eq!(
        HistoryEntry::from_completion(item.id, item.title.clone(), true, true),
        None,
        "no-op completion must not record history"
    );

    // Begin undo -> stack is busy; second concurrent begin_undo fails with Busy
    let entry = stack.begin_undo().unwrap().unwrap();
    assert!(stack.is_busy());
    assert!(!stack.can_undo());
    assert_eq!(stack.begin_undo(), Err(HistoryStepError::Busy));
    assert_eq!(stack.begin_redo(), Err(HistoryStepError::Busy));

    // Network error -> finish_undo(false) keeps entry on undo stack for retry
    stack.finish_undo(false);
    assert!(!stack.is_busy());
    assert!(stack.can_undo());
    assert!(!stack.can_redo());

    // Retry succeeds -> moves entry to redo stack
    let retry = stack.begin_undo().unwrap().unwrap();
    assert_eq!(retry, entry);
    stack.finish_undo(true);
    assert!(stack.can_redo());
    assert_eq!(stack.undo_len(), 1);
    assert_eq!(stack.redo_len(), 1);

    // Failed redo keeps entry on redo stack; second redo succeeds
    let redo_entry = stack.begin_redo().unwrap().unwrap();
    assert_eq!(redo_entry, entry);
    stack.finish_redo(false);
    assert!(stack.can_redo());
    assert_eq!(stack.redo_len(), 1);

    assert_eq!(stack.begin_redo().unwrap(), Some(entry));
    stack.finish_redo(true);
    assert!(!stack.can_redo());
    assert_eq!(stack.undo_len(), 2);

    // New mutation clears redo branch
    assert!(stack.begin_undo().unwrap().is_some());
    stack.finish_undo(true);
    assert!(stack.can_redo());
    stack.record(HistoryEntry::from_delete(&item));
    assert!(!stack.can_redo());
}

#[test]
fn enforces_capacity_and_handles_move_anchor_and_empty_diff() {
    let item = sample_item("A");
    assert_eq!(ItemFieldDiff::from_items(&item, &item), None);

    let move_no_before = HistoryEntry::Move {
        id: item.id,
        title: item.title.clone(),
        before_target: None,
        after_target: MoveTarget::BeforeId(ItemId::new()),
    };
    assert_eq!(
        move_no_before.plan_action(HistoryDirection::Undo, Some(&item)),
        Err(HistoryStepError::MoveAnchorUnavailable)
    );

    let mut stack = HistoryStack::new();
    for i in 0..(MAX_HISTORY_ENTRIES + 25) {
        stack.record(HistoryEntry::Create {
            id: ItemId::new(),
            title: format!("T{i}"),
            version: 1,
        });
    }
    assert_eq!(stack.undo_len(), MAX_HISTORY_ENTRIES);

    let a = ItemId::new();
    let b = ItemId::new();
    let c = ItemId::new();
    let order = [a, b, c];
    assert_eq!(compute_before_move_target(&order, a), Some(MoveTarget::BeforeId(b)));
    assert_eq!(compute_before_move_target(&order, b), Some(MoveTarget::BeforeId(c)));
    assert_eq!(compute_before_move_target(&order, c), Some(MoveTarget::AfterId(b)));
    assert_eq!(compute_before_move_target(&[a], a), None);

    let entry = HistoryEntry::from_move(c, "C".into(), &order, MoveTarget::BeforeId(a));
    assert_eq!(
        entry.plan_action(HistoryDirection::Undo, None),
        Ok(ItemAction::Move {
            id: c,
            target: MoveTarget::AfterId(b),
        })
    );
    assert_eq!(
        entry.plan_action(HistoryDirection::Redo, None),
        Ok(ItemAction::Move {
            id: c,
            target: MoveTarget::BeforeId(a),
        })
    );
}
