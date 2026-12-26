use crate::storage::{SNAPSHOT_KEY, StorageScope, get_json, remove, set_json};
use client_core::{CalendarContext, HistoryStack};
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, ItemStatus, Settings, Timestamp, TzName};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use ui::ConnState;

const SNAPSHOT_MAX_ITEMS: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotPayload {
    rev: u64,
    today: CivilDate,
    items: Vec<Item>,
    /// True only when `items` represents the entire store without truncation.
    /// Older snapshots without this field default to `false` and trigger a full resync from rev 0.
    #[serde(default)]
    complete: bool,
}

fn is_newer_than(incoming: &Item, existing: &Item) -> bool {
    incoming.rev > existing.rev
        || (incoming.rev == existing.rev && incoming.version >= existing.version)
}

#[derive(Clone, Copy)]
pub struct AppStore {
    pub items: RwSignal<HashMap<ItemId, Item>>,
    /// Authoritative incremental sync cursor — advanced ONLY by complete `apply_changes` sync pages.
    pub rev: RwSignal<u64>,
    pub today: RwSignal<CivilDate>,
    pub tz: RwSignal<TzName>,
    pub calendar: RwSignal<CalendarContext>,
    pub now_tick: RwSignal<u64>,
    pub settings: RwSignal<Option<Settings>>,
    pub conn: RwSignal<ConnState>,
    pub history: RwSignal<HistoryStack>,
    persist_snapshot: RwSignal<bool>,
}

impl AppStore {
    pub fn new() -> Self {
        let cal = CalendarContext::default();
        let default_today = cal.today(Timestamp::now());
        Self {
            items: RwSignal::new(HashMap::new()),
            rev: RwSignal::new(0),
            today: RwSignal::new(default_today),
            tz: RwSignal::new(cal.tz.clone()),
            calendar: RwSignal::new(cal),
            now_tick: RwSignal::new(0),
            settings: RwSignal::new(None),
            conn: RwSignal::new(ConnState::Syncing),
            history: RwSignal::new(HistoryStack::default()),
            persist_snapshot: RwSignal::new(false),
        }
    }

    /// Re-evaluate derived `today` / `tz` from `CalendarContext` at `local_now` and bump `now_tick`
    /// so views react immediately to midnight rollover, wake-from-sleep, and overdue boundaries.
    pub fn refresh_calendar(&self, local_now: Timestamp) {
        let snap = self.calendar.get_untracked().snapshot(local_now);
        if self.today.get_untracked() != snap.today {
            self.today.set(snap.today);
        }
        if self.tz.get_untracked() != snap.tz {
            self.tz.set(snap.tz);
        }
        self.now_tick.update(|n| *n = n.wrapping_add(1));
    }

    pub fn calibrate_clock(&self, server_time: Timestamp, local_now: Timestamp) {
        self.calendar
            .update(|cal| cal.calibrate_clock(server_time, local_now));
        self.refresh_calendar(local_now);
    }

    pub fn next_refresh_delay_ms(&self, local_now: Timestamp) -> u64 {
        let items: Vec<Item> = self.items.get_untracked().into_values().collect();
        self.calendar
            .get_untracked()
            .next_refresh_delay_ms(local_now, &items)
    }

    /// Control whether offline snapshots may be persisted in `localStorage`
    /// (disabled on public devices per security policy).
    pub fn set_persist_snapshot(&self, enabled: bool) {
        self.persist_snapshot.set(enabled);
        if !enabled {
            remove(StorageScope::Local, SNAPSHOT_KEY);
        }
    }

    /// Upsert a single confirmed item response WITHOUT advancing the global `sync` cursor (`rev`),
    /// so intermediate server revisions from other devices are never skipped on the next sync.
    pub fn upsert_item(&self, item: Item) {
        self.items.update(|map| {
            map.insert(item.id, item);
        });
        self.save_snapshot();
    }

    /// Roll back a local optimistic mutation without altering the sync cursor.
    pub fn restore_item_local(&self, previous: Item) {
        self.items.update(|map| {
            map.insert(previous.id, previous);
        });
        self.save_snapshot();
    }

    /// Optimistically update an item's completion status locally, returning the previous snapshot for rollback.
    pub fn set_item_status_local(&self, id: ItemId, done: bool, now: Timestamp) -> Option<Item> {
        let mut previous = None;
        self.items.update(|map| {
            if let Some(item) = map.get_mut(&id) {
                previous = Some(item.clone());
                item.status = if done {
                    ItemStatus::Done
                } else {
                    ItemStatus::Open
                };
                item.completed_at = if done { Some(now) } else { None };
                item.updated_at = now;
            }
        });
        if previous.is_some() {
            self.save_snapshot();
        }
        previous
    }

    /// Mirror server-side soft delete locally so Trash view remains immediately consistent.
    pub fn mark_item_deleted(&self, id: ItemId, now: Timestamp) {
        self.items.update(|map| {
            if let Some(item) = map.get_mut(&id) {
                item.deleted_at = Some(now);
                item.updated_at = now;
            }
        });
        self.save_snapshot();
    }

    /// Apply a complete incremental sync page and advance the sync cursor to `next_rev`.
    /// Existing items with a strictly newer `(rev, version)` are preserved against stale pages.
    pub fn apply_changes(&self, changes: Vec<Item>, next_rev: u64) {
        self.items.update(|map| {
            for item in changes {
                let should_write = match map.get(&item.id) {
                    Some(existing) => is_newer_than(&item, existing),
                    None => true,
                };
                if should_write {
                    map.insert(item.id, item);
                }
            }
        });
        if next_rev > self.rev.get_untracked() {
            self.rev.set(next_rev);
        }
        self.save_snapshot();
    }

    pub fn apply_settings(&self, s: Settings) {
        self.calendar
            .update(|cal| cal.apply_settings(s.timezone.clone(), s.week_start));
        self.settings.set(Some(s));
        self.refresh_calendar(Timestamp::now());
    }

    pub fn restore_snapshot(&self) {
        let Some(snap) = get_json::<SnapshotPayload>(StorageScope::Local, SNAPSHOT_KEY) else {
            return;
        };
        self.restore_snapshot_payload(snap);
    }

    fn restore_snapshot_payload(&self, snap: SnapshotPayload) {
        let mut map = HashMap::with_capacity(snap.items.len());
        for item in snap.items {
            map.insert(item.id, item);
        }
        self.items.set(map);
        // Only trust persisted cursor if snapshot was complete (untruncated); otherwise preview
        // the cached items immediately while resyncing cleanly from rev 0.
        self.rev.set(if snap.complete { snap.rev } else { 0 });
        self.refresh_calendar(Timestamp::now());
    }

    fn build_snapshot_payload(&self) -> SnapshotPayload {
        let map = self.items.get_untracked();
        let complete = map.len() <= SNAPSHOT_MAX_ITEMS;
        let items: Vec<Item> = map.into_values().take(SNAPSHOT_MAX_ITEMS).collect();
        SnapshotPayload {
            rev: if complete { self.rev.get_untracked() } else { 0 },
            today: self.today.get_untracked(),
            items,
            complete,
        }
    }

    pub fn save_snapshot(&self) {
        if !self.persist_snapshot.get_untracked() {
            return;
        }
        let payload = self.build_snapshot_payload();
        set_json(StorageScope::Local, SNAPSHOT_KEY, &payload);
    }

    pub fn clear_all(&self) {
        self.items.set(HashMap::new());
        self.rev.set(0);
        self.settings.set(None);
        self.calendar.update(|cal| cal.reset_calibration());
        self.history.update(|h| h.clear());
        remove(StorageScope::Local, SNAPSHOT_KEY);
    }

    /// Clear only the confirmed remote item mirror and sync cursor (used on 410 full resync),
    /// preserving local calendar settings and undo/redo history scope boundaries cleanly.
    pub fn clear_remote_mirror(&self) {
        self.items.set(HashMap::new());
        self.rev.set(0);
        remove(StorageScope::Local, SNAPSHOT_KEY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemKind, Priority, SortKey};

    fn make_item(id: ItemId, title: &str, rev: u64, version: u32) -> Item {
        let now: Timestamp = "2026-12-12T10:00:00+08:00".parse().unwrap();
        Item {
            id,
            kind: ItemKind::Todo,
            title: title.into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule: None,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::from("V"),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version,
            rev,
        }
    }

    #[test]
    fn single_item_upsert_does_not_advance_sync_cursor_and_stale_page_does_not_downgrade() {
        let owner = Owner::new();
        owner.with(|| {
            let store = AppStore::new();
            let a_id = ItemId::new();
            let b_id = ItemId::new();

            // Synced cleanly up to rev 100
            store.apply_changes(vec![make_item(b_id, "B v1", 100, 1)], 100);
            assert_eq!(store.rev.get_untracked(), 100);

            // Local write to B gets server rev 102 (while another device created A at rev 101)
            store.upsert_item(make_item(b_id, "B v2", 102, 2));
            assert_eq!(
                store.rev.get_untracked(),
                100,
                "single-item upsert must not advance sync cursor past unsynced rev 101"
            );

            // Sync page from 100 delivers A@101 and stale B@100 -> keeps B@102 and adds A@101
            store.apply_changes(
                vec![
                    make_item(a_id, "A from peer", 101, 1),
                    make_item(b_id, "B stale", 100, 1),
                ],
                102,
            );
            assert_eq!(store.rev.get_untracked(), 102);
            let map = store.items.get_untracked();
            assert_eq!(map.get(&a_id).unwrap().title, "A from peer");
            assert_eq!(map.get(&b_id).unwrap().title, "B v2");
            assert_eq!(map.get(&b_id).unwrap().version, 2);
        });
    }

    #[test]
    fn truncated_and_legacy_snapshots_reset_cursor_for_full_resync() {
        let owner = Owner::new();
        owner.with(|| {
            let store = AppStore::new();
            let items_500: Vec<Item> = (0..500)
                .map(|i| make_item(ItemId::new(), &format!("item-{i}"), 500, 1))
                .collect();
            store.apply_changes(items_500, 500);
            let snap_500 = store.build_snapshot_payload();
            assert!(snap_500.complete);
            assert_eq!(snap_500.rev, 500);
            assert_eq!(snap_500.items.len(), 500);

            // Add 501st item -> snapshot becomes preview-only with complete = false and rev = 0
            store.apply_changes(vec![make_item(ItemId::new(), "item-500", 501, 1)], 501);
            let snap_501 = store.build_snapshot_payload();
            assert!(!snap_501.complete);
            assert_eq!(snap_501.rev, 0);
            assert_eq!(snap_501.items.len(), 500);

            // Restoring an incomplete snapshot keeps 500 preview items but sets cursor to 0
            let restored = AppStore::new();
            restored.restore_snapshot_payload(snap_501);
            assert_eq!(restored.items.get_untracked().len(), 500);
            assert_eq!(restored.rev.get_untracked(), 0);

            // Legacy snapshot JSON without `complete` field defaults to incomplete -> cursor 0
            let legacy_json = serde_json::json!({
                "rev": 300,
                "today": "2026-12-01",
                "items": []
            });
            let legacy: SnapshotPayload = serde_json::from_value(legacy_json).unwrap();
            assert!(!legacy.complete);
            restored.restore_snapshot_payload(legacy);
            assert_eq!(restored.rev.get_untracked(), 0);
        });
    }
}
