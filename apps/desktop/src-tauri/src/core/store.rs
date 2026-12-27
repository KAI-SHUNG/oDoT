use client_core::{
    CalendarContext, CalendarSnapshot, HistoryEntry, HistoryStack, HistoryStepError,
};
use protocol::{
    CivilDate, Item, ItemId, Settings, Timestamp, TzName, View, filter_view, sort_items,
};
use std::collections::BTreeMap;

pub use desktop_ipc_types::{ConnStatus, StoreDelta, StoreSnapshot};

/// In-memory authoritative client store shared by the Dynamic Island and Main windows.
pub struct MemoryStore {
    items: BTreeMap<ItemId, Item>,
    rev: u64,
    conn: ConnStatus,
    calendar: CalendarContext,
    history: HistoryStack,
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self {
            items: BTreeMap::new(),
            rev: 0,
            conn: ConnStatus::LoggedOut,
            calendar: CalendarContext::new(local_tz(), 1),
            history: HistoryStack::new(),
        }
    }
}

pub fn local_tz() -> TzName {
    jiff::tz::TimeZone::system()
        .iana_name()
        .and_then(|name| TzName::new(name).ok())
        .unwrap_or_default()
}

pub fn local_today(tz: &TzName) -> CivilDate {
    Timestamp::now().to_civil_date(tz)
}

impl MemoryStore {
    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn conn(&self) -> ConnStatus {
        self.conn
    }

    pub fn set_conn(&mut self, conn: ConnStatus) {
        self.conn = conn;
    }

    pub fn tz(&self) -> &TzName {
        &self.calendar.tz
    }

    pub fn set_tz(&mut self, tz: TzName) {
        self.calendar.set_tz(tz);
    }

    pub fn apply_settings(&mut self, settings: &Settings) {
        self.calendar
            .apply_settings(settings.timezone.clone(), settings.week_start);
    }

    pub fn calibrate_clock(&mut self, server_time: Timestamp, local_now: Timestamp) {
        self.calendar.calibrate_clock(server_time, local_now);
    }

    pub fn calendar_snapshot(&self, local_now: Timestamp) -> CalendarSnapshot {
        self.calendar.snapshot(local_now)
    }

    pub fn today(&self) -> CivilDate {
        self.calendar.today(Timestamp::now())
    }

    pub fn next_refresh_delay_ms(&self, local_now: Timestamp) -> u64 {
        let all = self.all_items();
        self.calendar.next_refresh_delay_ms(local_now, &all)
    }

    pub fn get(&self, id: ItemId) -> Option<&Item> {
        self.items.get(&id)
    }

    pub fn all_items(&self) -> Vec<Item> {
        self.items.values().cloned().collect()
    }

    /// Read `(can_undo, can_redo)` without cloning the item store.
    pub fn history_flags(&self) -> (bool, bool) {
        (self.history.can_undo(), self.history.can_redo())
    }

    pub fn hydrate(&mut self, items: Vec<Item>, rev: u64) {
        self.items.clear();
        for item in items {
            self.items.insert(item.id, item);
        }
        self.rev = rev;
    }

    pub fn apply_sync(&mut self, changes: Vec<Item>, next_rev: u64) -> StoreDelta {
        let mut upserted = Vec::with_capacity(changes.len());
        for item in changes {
            let should_write = match self.items.get(&item.id) {
                Some(existing) => {
                    item.rev > existing.rev
                        || (item.rev == existing.rev && item.version >= existing.version)
                }
                None => true,
            };
            if should_write {
                upserted.push(item.clone());
                self.items.insert(item.id, item);
            }
        }
        if next_rev > self.rev {
            self.rev = next_rev;
        }
        StoreDelta {
            upserted,
            rev: self.rev,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
        }
    }

    /// Upsert a single confirmed item response WITHOUT advancing the global sync cursor (`rev`),
    /// preventing intermediate server changes from other devices from being skipped.
    /// Optionally records a history entry before building the delta so `can_undo`/`can_redo`
    /// in the returned delta are immediately up to date.
    pub fn upsert_item_with_history(
        &mut self,
        item: Item,
        history: Option<HistoryEntry>,
    ) -> StoreDelta {
        self.items.insert(item.id, item.clone());
        if let Some(entry) = history {
            self.history.record(entry);
        }
        StoreDelta {
            upserted: vec![item],
            rev: self.rev,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
        }
    }

    pub fn upsert_item(&mut self, item: Item) -> StoreDelta {
        self.upsert_item_with_history(item, None)
    }

    pub fn snapshot(&self, view: Option<View>) -> StoreSnapshot {
        let cal = self.calendar.snapshot(Timestamp::now());
        let today = cal.today;
        let now = cal.now;
        let all = self.all_items();
        let items = match view {
            Some(v) => {
                let mut filtered: Vec<Item> = filter_view(&all, v, today, &cal.tz, 7)
                    .into_iter()
                    .cloned()
                    .collect();
                sort_items(&mut filtered, v, today, now, &cal.tz);
                filtered
            }
            None => all,
        };
        StoreSnapshot {
            items,
            rev: self.rev,
            today,
            tz: cal.tz,
            week_start: cal.week_start,
            conn: self.conn,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
        }
    }

    pub fn push_history(&mut self, entry: HistoryEntry) {
        self.history.record(entry);
    }

    pub fn begin_undo(&mut self) -> Result<Option<HistoryEntry>, HistoryStepError> {
        self.history.begin_undo()
    }

    pub fn finish_undo(&mut self, succeeded: bool) {
        self.history.finish_undo(succeeded);
    }

    pub fn begin_redo(&mut self) -> Result<Option<HistoryEntry>, HistoryStepError> {
        self.history.begin_redo()
    }

    pub fn finish_redo(&mut self, succeeded: bool) {
        self.history.finish_redo(succeeded);
    }

    pub fn clear_on_logout(&mut self) {
        self.items.clear();
        self.rev = 0;
        self.conn = ConnStatus::LoggedOut;
        self.calendar.reset_calibration();
        self.history.clear();
    }

    /// Clear only the confirmed remote item mirror and sync cursor (used on 410 full resync),
    /// preserving calendar settings and history boundaries.
    pub fn clear_remote_mirror(&mut self) {
        self.items.clear();
        self.rev = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemKind, ItemStatus, Priority, Schedule, SortKey};

    fn make_item(title: &str, rev: u64, schedule: Option<Schedule>) -> Item {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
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
            rev,
        }
    }

    #[test]
    fn sync_upserts_advances_rev_and_clears_on_logout() {
        let mut store = MemoryStore::default();
        store.set_conn(ConnStatus::Online);
        let item = make_item("写周报", 5, None);
        let delta = store.apply_sync(vec![item.clone()], 5);
        assert_eq!(delta.rev, 5);
        assert_eq!(delta.upserted.len(), 1);
        assert!(!delta.can_undo);
        assert!(!delta.can_redo);
        assert_eq!(store.get(item.id).unwrap().title, "写周报");

        store.clear_on_logout();
        assert_eq!(store.rev(), 0);
        assert_eq!(store.conn(), ConnStatus::LoggedOut);
        assert!(store.all_items().is_empty());
    }

    #[test]
    fn upsert_item_with_history_carries_updated_history_flags_without_advancing_rev() {
        let mut store = MemoryStore::default();
        let item = make_item("新增任务", 10, None);
        let delta =
            store.upsert_item_with_history(item.clone(), Some(HistoryEntry::from_create(&item)));
        assert_eq!(delta.rev, 0);
        assert!(delta.can_undo);
        assert!(!delta.can_redo);
        assert_eq!(store.history_flags(), (true, false));
    }

    #[test]
    fn upsert_item_does_not_skip_unsynced_revs_and_sync_preserves_newer_item() {
        let mut store = MemoryStore::default();
        let mut item_b = make_item("B v1", 100, None);
        store.apply_sync(vec![item_b.clone()], 100);
        assert_eq!(store.rev(), 100);

        // Local write produces B at rev 102 while another device created A at rev 101
        let mut item_b_v2 = item_b.clone();
        item_b_v2.title = "B v2".into();
        item_b_v2.version = 2;
        item_b_v2.rev = 102;
        store.upsert_item(item_b_v2);
        assert_eq!(store.rev(), 100, "upsert_item must not advance sync cursor");

        // Incremental sync from 100 returns A@101 and stale B@100
        let item_a = make_item("A peer", 101, None);
        item_b.title = "B stale".into();
        let delta = store.apply_sync(vec![item_a.clone(), item_b], 102);
        assert_eq!(delta.rev, 102);
        assert_eq!(store.rev(), 102);
        assert_eq!(store.get(item_a.id).unwrap().title, "A peer");
        assert_eq!(store.get(item_b_v2_id(&store, item_a.id)).unwrap().title, "B v2");
    }

    fn item_b_v2_id(store: &MemoryStore, other: ItemId) -> ItemId {
        store
            .all_items()
            .into_iter()
            .find(|i| i.id != other)
            .unwrap()
            .id
    }
}
