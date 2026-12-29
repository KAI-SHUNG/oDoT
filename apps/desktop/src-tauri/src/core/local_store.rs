use crate::core::error::CoreError;
use crate::core::store::local_tz;
use protocol::{
    DefaultReminders, Item, ItemId, ItemKind, ItemStatus, LifecycleReminderEffect, MoveTarget,
    NewItem, NewReminder, NotificationId, NotificationPayload, PatchItem, QuietHours, Reminder,
    ReminderId, ReminderState, Settings, SortKey, Timestamp, Trigger, build_notification_text,
    compute_fire_at, default_triggers_for_item, key_between, lifecycle_reminder_effect,
    next_allowed_delivery_time, normalize_todo_date_schedule, notification_level_for_item,
    validate_new_item, validate_patch_item,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

const LOCAL_BACKUP_SCHEMA_VERSION: u32 = 1;
/// Catch-up grace window for local reminders fired while the computer was asleep (24 hours).
const LOCAL_MISSED_GRACE_MS: i64 = 24 * 60 * 60 * 1000;
/// Delay threshold after which a catch-up local notification appends "(延迟送达)".
const LOCAL_DELAYED_TAG_MS: i64 = 2 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalBackupBundle {
    pub schema_version: u32,
    pub exported_at: Timestamp,
    pub settings: Settings,
    pub items: Vec<Item>,
}

/// Narrow repository trait for standalone local desktop storage (`local.db`), completely
/// isolated from the remote mirror (`cache.db`).
pub trait LocalStore: Send + Sync {
    fn list_all_items(&self) -> Result<Vec<Item>, CoreError>;
    fn count_non_deleted_items(&self) -> Result<usize, CoreError>;
    fn current_rev(&self) -> Result<u64, CoreError>;
    fn get_settings(&self) -> Result<Settings, CoreError>;
    fn get_item(&self, id: ItemId) -> Result<Option<Item>, CoreError>;
    fn create_item(&self, input: &NewItem) -> Result<Item, CoreError>;
    fn patch_item(
        &self,
        id: ItemId,
        patch: &PatchItem,
        expected_version: Option<u32>,
    ) -> Result<Item, CoreError>;
    fn set_completed(&self, id: ItemId, completed: bool) -> Result<Item, CoreError>;
    fn delete_item(&self, id: ItemId, expected_version: Option<u32>) -> Result<Item, CoreError>;
    fn restore_item(&self, id: ItemId) -> Result<Item, CoreError>;
    fn move_item(&self, id: ItemId, target: &MoveTarget) -> Result<Item, CoreError>;
    fn next_pending_fire_at(&self) -> Result<Option<Timestamp>, CoreError>;
    fn claim_due_reminders(&self, now: Timestamp) -> Result<Vec<NotificationPayload>, CoreError>;
    fn snooze_notification(
        &self,
        nid: NotificationId,
        minutes: u32,
        now: Timestamp,
    ) -> Result<bool, CoreError>;
    fn export_backup_json(&self) -> Result<String, CoreError>;
    fn import_backup_json(&self, raw: &str) -> Result<usize, CoreError>;
}

pub struct SqliteLocalStore {
    conn: Mutex<Connection>,
}

impl SqliteLocalStore {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| CoreError::Storage(e.to_string()))?;
        }
        let conn = Connection::open(path).map_err(|e| CoreError::Storage(e.to_string()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, CoreError> {
        let conn = Connection::open_in_memory().map_err(|e| CoreError::Storage(e.to_string()))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, CoreError> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            CREATE TABLE IF NOT EXISTS local_meta (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS local_items (
                id         TEXT PRIMARY KEY,
                item_json  TEXT NOT NULL,
                sort_key   TEXT NOT NULL,
                deleted    INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS local_notifications (
                notification_id TEXT PRIMARY KEY,
                item_id         TEXT NOT NULL,
                reminder_id     TEXT NOT NULL,
                fire_at_ms      INTEGER NOT NULL,
                created_at_ms   INTEGER NOT NULL
            );
            ",
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn default_local_settings() -> Settings {
        Settings {
            timezone: local_tz(),
            week_start: 1,
            all_day_reminder_time: "09:00".into(),
            default_reminders: DefaultReminders::default(),
            quiet_hours: QuietHours::default(),
            web_base_url: None,
            updated_at: Timestamp::now(),
        }
    }

    fn load_settings_tx(tx: &Transaction<'_>) -> Result<Settings, CoreError> {
        let raw: Option<String> = tx
            .query_row(
                "SELECT value FROM local_meta WHERE key = 'settings_json'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        match raw {
            Some(s) => serde_json::from_str(&s).map_err(|e| CoreError::Storage(e.to_string())),
            None => Ok(Self::default_local_settings()),
        }
    }

    fn next_rev_tx(tx: &Transaction<'_>) -> Result<u64, CoreError> {
        let cur: u64 = tx
            .query_row("SELECT value FROM local_meta WHERE key = 'rev'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let next = cur + 1;
        tx.execute(
            "INSERT INTO local_meta (key, value) VALUES ('rev', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![next.to_string()],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(next)
    }

    fn load_item_tx(tx: &Transaction<'_>, id: ItemId) -> Result<Option<Item>, CoreError> {
        let raw: Option<String> = tx
            .query_row(
                "SELECT item_json FROM local_items WHERE id = ?1",
                params![id.to_string()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        match raw {
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| CoreError::Storage(e.to_string())),
            None => Ok(None),
        }
    }

    fn save_item_tx(tx: &Transaction<'_>, item: &Item) -> Result<(), CoreError> {
        let json = serde_json::to_string(item).map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO local_items (id, item_json, sort_key, deleted, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
               item_json = excluded.item_json,
               sort_key = excluded.sort_key,
               deleted = excluded.deleted,
               updated_at = excluded.updated_at",
            params![
                item.id.to_string(),
                json,
                item.sort_key.as_str(),
                if item.deleted_at.is_some() { 1i64 } else { 0i64 },
                item.updated_at.as_millisecond(),
            ],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    fn last_sort_key_tx(tx: &Transaction<'_>) -> Result<Option<String>, CoreError> {
        tx.query_row(
            "SELECT sort_key FROM local_items ORDER BY sort_key DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| CoreError::Storage(e.to_string()))
    }

    fn build_reminders(
        kind: protocol::ItemKind,
        schedule: Option<&protocol::Schedule>,
        explicit: Option<&[NewReminder]>,
        settings: &Settings,
    ) -> Vec<Reminder> {
        let triggers: Vec<(Option<ReminderId>, Trigger)> = match explicit {
            Some(list) => list.iter().map(|r| (r.id, r.trigger.clone())).collect(),
            None => default_triggers_for_item(kind, schedule, &settings.default_reminders)
                .into_iter()
                .map(|t| (None, t))
                .collect(),
        };

        triggers
            .into_iter()
            .filter_map(|(id, trigger)| {
                let fire_at = compute_fire_at(schedule, &trigger, settings)?;
                Some(Reminder {
                    id: id.unwrap_or_else(ReminderId::new),
                    trigger,
                    fire_at,
                    state: ReminderState::Pending,
                    is_snooze: false,
                })
            })
            .collect()
    }

    fn apply_lifecycle_reminders(item: &mut Item, effect: LifecycleReminderEffect, now: Timestamp) {
        match effect {
            LifecycleReminderEffect::Deactivate => {
                for r in &mut item.reminders {
                    if r.state == ReminderState::Pending {
                        r.state = ReminderState::Cancelled;
                    }
                }
            }
            LifecycleReminderEffect::ReactivateFuture => {
                for r in &mut item.reminders {
                    if r.state == ReminderState::Cancelled
                        && r.fire_at.as_millisecond() > now.as_millisecond()
                    {
                        r.state = ReminderState::Pending;
                    }
                }
            }
            LifecycleReminderEffect::NoChange => {}
        }
    }

    fn check_version(item: &Item, expected: Option<u32>) -> Result<(), CoreError> {
        if let Some(v) = expected
            && item.version != v
        {
            return Err(CoreError::VersionMismatch(Box::new(item.clone())));
        }
        Ok(())
    }
}

impl LocalStore for SqliteLocalStore {
    fn list_all_items(&self) -> Result<Vec<Item>, CoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT item_json FROM local_items ORDER BY sort_key ASC")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row.map_err(|e| CoreError::Storage(e.to_string()))?;
            let item: Item =
                serde_json::from_str(&raw).map_err(|e| CoreError::Storage(e.to_string()))?;
            out.push(item);
        }
        Ok(out)
    }

    fn count_non_deleted_items(&self) -> Result<usize, CoreError> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM local_items WHERE deleted = 0",
                [],
                |r| r.get(0),
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(count.max(0) as usize)
    }

    fn current_rev(&self) -> Result<u64, CoreError> {
        let conn = self.conn.lock().unwrap();
        let rev: u64 = conn
            .query_row("SELECT value FROM local_meta WHERE key = 'rev'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        Ok(rev)
    }

    fn get_settings(&self) -> Result<Settings, CoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let settings = Self::load_settings_tx(&tx)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(settings)
    }

    fn get_item(&self, id: ItemId) -> Result<Option<Item>, CoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let item = Self::load_item_tx(&tx, id)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(item)
    }

    fn create_item(&self, input: &NewItem) -> Result<Item, CoreError> {
        validate_new_item(input).map_err(|e| CoreError::Validation(e.to_string()))?;
        let now = Timestamp::now();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let settings = Self::load_settings_tx(&tx)?;
        let rev = Self::next_rev_tx(&tx)?;
        let last_key = Self::last_sort_key_tx(&tx)?;
        let sort_key = key_between(last_key.as_deref(), None);

        let schedule = normalize_todo_date_schedule(
            input.kind,
            input.schedule.clone(),
            now,
            &settings.timezone,
        );
        let reminders = Self::build_reminders(
            input.kind,
            schedule.as_ref(),
            input.reminders.as_deref(),
            &settings,
        );

        let item = Item {
            id: ItemId::new(),
            kind: input.kind,
            title: input.title.trim().to_string(),
            notes: input.notes.clone(),
            status: ItemStatus::Open,
            schedule,
            reminders,
            priority: input.priority,
            tags: input.tags.clone(),
            sort_key,
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev,
        };
        Self::save_item_tx(&tx, &item)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(item)
    }

    fn patch_item(
        &self,
        id: ItemId,
        patch: &PatchItem,
        expected_version: Option<u32>,
    ) -> Result<Item, CoreError> {
        let now = Timestamp::now();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut item = Self::load_item_tx(&tx, id)?.ok_or(CoreError::NotFound)?;
        validate_patch_item(patch, item.kind, item.schedule.as_ref())
            .map_err(|e| CoreError::Validation(e.to_string()))?;
        Self::check_version(&item, expected_version)?;
        let settings = Self::load_settings_tx(&tx)?;

        let was_open = item.status == ItemStatus::Open;
        let was_deleted = item.deleted_at.is_some();

        if let Some(kind) = patch.kind {
            item.kind = kind;
        }
        if let Some(title) = &patch.title {
            item.title = title.trim().to_string();
        }
        if let Some(notes) = &patch.notes {
            item.notes = notes.clone();
        }
        let schedule_changed = if let Some(sched_opt) = &patch.schedule {
            item.schedule = normalize_todo_date_schedule(
                item.kind,
                sched_opt.clone(),
                now,
                &settings.timezone,
            );
            true
        } else if patch.kind == Some(ItemKind::Todo) {
            let normalized = normalize_todo_date_schedule(
                item.kind,
                item.schedule.clone(),
                now,
                &settings.timezone,
            );
            let changed = normalized != item.schedule;
            item.schedule = normalized;
            changed
        } else {
            false
        };
        if let Some(priority) = patch.priority {
            item.priority = priority;
        }
        if let Some(tags) = &patch.tags {
            item.tags = tags.clone();
        }
        if let Some(status) = patch.status {
            item.status = status;
            item.completed_at = if status == ItemStatus::Done {
                item.completed_at.or(Some(now))
            } else {
                None
            };
        }

        if let Some(explicit_reminders) = &patch.reminders {
            item.reminders = Self::build_reminders(
                item.kind,
                item.schedule.as_ref(),
                Some(explicit_reminders.as_slice()),
                &settings,
            );
        } else if schedule_changed {
            // Recompute fire_at for existing pending/cancelled reminders against the new schedule.
            let mut recomputed = Vec::with_capacity(item.reminders.len());
            for mut r in item.reminders.drain(..) {
                if let Some(fire_at) =
                    compute_fire_at(item.schedule.as_ref(), &r.trigger, &settings)
                {
                    r.fire_at = fire_at;
                    recomputed.push(r);
                }
            }
            item.reminders = recomputed;
        }

        let is_open = item.status == ItemStatus::Open;
        let is_deleted = item.deleted_at.is_some();
        let effect = lifecycle_reminder_effect(was_open, was_deleted, is_open, is_deleted);
        Self::apply_lifecycle_reminders(&mut item, effect, now);

        item.version += 1;
        item.rev = Self::next_rev_tx(&tx)?;
        item.updated_at = now;
        Self::save_item_tx(&tx, &item)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(item)
    }

    fn set_completed(&self, id: ItemId, completed: bool) -> Result<Item, CoreError> {
        let now = Timestamp::now();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut item = Self::load_item_tx(&tx, id)?.ok_or(CoreError::NotFound)?;

        let was_open = item.status == ItemStatus::Open;
        let was_deleted = item.deleted_at.is_some();
        item.status = if completed {
            ItemStatus::Done
        } else {
            ItemStatus::Open
        };
        item.completed_at = if completed { Some(now) } else { None };
        let effect =
            lifecycle_reminder_effect(was_open, was_deleted, !completed, item.deleted_at.is_some());
        Self::apply_lifecycle_reminders(&mut item, effect, now);

        item.version += 1;
        item.rev = Self::next_rev_tx(&tx)?;
        item.updated_at = now;
        Self::save_item_tx(&tx, &item)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(item)
    }

    fn delete_item(&self, id: ItemId, expected_version: Option<u32>) -> Result<Item, CoreError> {
        let now = Timestamp::now();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut item = Self::load_item_tx(&tx, id)?.ok_or(CoreError::NotFound)?;
        Self::check_version(&item, expected_version)?;

        let was_open = item.status == ItemStatus::Open;
        let was_deleted = item.deleted_at.is_some();
        item.deleted_at = Some(now);
        let effect = lifecycle_reminder_effect(was_open, was_deleted, was_open, true);
        Self::apply_lifecycle_reminders(&mut item, effect, now);

        item.version += 1;
        item.rev = Self::next_rev_tx(&tx)?;
        item.updated_at = now;
        Self::save_item_tx(&tx, &item)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(item)
    }

    fn restore_item(&self, id: ItemId) -> Result<Item, CoreError> {
        let now = Timestamp::now();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut item = Self::load_item_tx(&tx, id)?.ok_or(CoreError::NotFound)?;

        let was_open = item.status == ItemStatus::Open;
        let was_deleted = item.deleted_at.is_some();
        item.deleted_at = None;
        let effect = lifecycle_reminder_effect(was_open, was_deleted, was_open, false);
        Self::apply_lifecycle_reminders(&mut item, effect, now);

        item.version += 1;
        item.rev = Self::next_rev_tx(&tx)?;
        item.updated_at = now;
        Self::save_item_tx(&tx, &item)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(item)
    }

    fn move_item(&self, id: ItemId, target: &MoveTarget) -> Result<Item, CoreError> {
        let now = Timestamp::now();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut item = Self::load_item_tx(&tx, id)?.ok_or(CoreError::NotFound)?;

        let new_key: SortKey = match target {
            MoveTarget::AfterId(anchor_id) => {
                if id == *anchor_id {
                    return Err(CoreError::Validation("不能相对于自身移动".into()));
                }
                let anchor = Self::load_item_tx(&tx, *anchor_id)?.ok_or(CoreError::NotFound)?;
                let next_key: Option<String> = tx
                    .query_row(
                        "SELECT sort_key FROM local_items WHERE sort_key > ?1 AND id != ?2 ORDER BY sort_key ASC LIMIT 1",
                        params![anchor.sort_key.as_str(), id.to_string()],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| CoreError::Storage(e.to_string()))?;
                key_between(Some(anchor.sort_key.as_str()), next_key.as_deref())
            }
            MoveTarget::BeforeId(anchor_id) => {
                if id == *anchor_id {
                    return Err(CoreError::Validation("不能相对于自身移动".into()));
                }
                let anchor = Self::load_item_tx(&tx, *anchor_id)?.ok_or(CoreError::NotFound)?;
                let prev_key: Option<String> = tx
                    .query_row(
                        "SELECT sort_key FROM local_items WHERE sort_key < ?1 AND id != ?2 ORDER BY sort_key DESC LIMIT 1",
                        params![anchor.sort_key.as_str(), id.to_string()],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| CoreError::Storage(e.to_string()))?;
                key_between(prev_key.as_deref(), Some(anchor.sort_key.as_str()))
            }
        };

        item.sort_key = new_key;
        item.version += 1;
        item.rev = Self::next_rev_tx(&tx)?;
        item.updated_at = now;
        Self::save_item_tx(&tx, &item)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(item)
    }

    fn next_pending_fire_at(&self) -> Result<Option<Timestamp>, CoreError> {
        let items = self.list_all_items()?;
        let mut earliest: Option<Timestamp> = None;
        for item in items {
            if item.status != ItemStatus::Open || item.deleted_at.is_some() {
                continue;
            }
            for r in item.reminders {
                if r.state == ReminderState::Pending {
                    earliest = match earliest {
                        Some(cur) if cur.as_millisecond() <= r.fire_at.as_millisecond() => {
                            Some(cur)
                        }
                        _ => Some(r.fire_at),
                    };
                }
            }
        }
        Ok(earliest)
    }

    fn claim_due_reminders(&self, now: Timestamp) -> Result<Vec<NotificationPayload>, CoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let settings = Self::load_settings_tx(&tx)?;

        let all_items = {
            let mut stmt = tx
                .prepare("SELECT item_json FROM local_items WHERE deleted = 0")
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            let mut out = Vec::new();
            for row in rows {
                let raw = row.map_err(|e| CoreError::Storage(e.to_string()))?;
                let item: Item =
                    serde_json::from_str(&raw).map_err(|e| CoreError::Storage(e.to_string()))?;
                out.push(item);
            }
            out
        };

        let mut payloads = Vec::new();
        for mut item in all_items {
            if item.status != ItemStatus::Open || item.deleted_at.is_some() {
                continue;
            }
            let level = notification_level_for_item(&item);
            let allowed_at =
                next_allowed_delivery_time(now, level, &settings.quiet_hours, &settings.timezone);
            let deferred_by_quiet = allowed_at.as_millisecond() > now.as_millisecond();

            let mut item_dirty = false;
            let snapshot_item = item.clone();
            for r in &mut item.reminders {
                if r.state != ReminderState::Pending {
                    continue;
                }
                if r.fire_at.as_millisecond() > now.as_millisecond() {
                    continue;
                }
                let lag_ms = now.as_millisecond() - r.fire_at.as_millisecond();
                if lag_ms > LOCAL_MISSED_GRACE_MS {
                    r.state = ReminderState::Missed;
                    item_dirty = true;
                    continue;
                }
                if deferred_by_quiet {
                    // Defer delivery until quiet hours end without dropping the reminder.
                    r.fire_at = allowed_at;
                    item_dirty = true;
                    continue;
                }

                r.state = ReminderState::Fired;
                item_dirty = true;

                let delayed = lag_ms >= LOCAL_DELAYED_TAG_MS;
                let is_snooze = r.is_snooze;
                let (title, body) = build_notification_text(
                    &snapshot_item,
                    &r.trigger,
                    is_snooze,
                    delayed,
                    &settings.timezone,
                );
                let nid = NotificationId::new();
                tx.execute(
                    "INSERT INTO local_notifications (notification_id, item_id, reminder_id, fire_at_ms, created_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        nid.to_string(),
                        item.id.to_string(),
                        r.id.to_string(),
                        r.fire_at.as_millisecond(),
                        now.as_millisecond(),
                    ],
                )
                .map_err(|e| CoreError::Storage(e.to_string()))?;

                payloads.push(NotificationPayload::for_item(
                    nid,
                    item.id,
                    title,
                    body,
                    level,
                    r.fire_at,
                ));
            }

            if item_dirty {
                item.updated_at = now;
                Self::save_item_tx(&tx, &item)?;
            }
        }

        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(payloads)
    }

    fn snooze_notification(
        &self,
        nid: NotificationId,
        minutes: u32,
        now: Timestamp,
    ) -> Result<bool, CoreError> {
        let clamped = minutes.clamp(1, 1440);
        let fire_at = Timestamp::from_millisecond(now.as_millisecond() + (clamped as i64) * 60_000)
            .map_err(|e| CoreError::Validation(e.to_string()))?;

        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let item_id_str: Option<String> = tx
            .query_row(
                "SELECT item_id FROM local_notifications WHERE notification_id = ?1",
                params![nid.to_string()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let Some(item_id_str) = item_id_str else {
            tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
            return Ok(false);
        };
        let item_id: ItemId = item_id_str
            .parse()
            .map_err(|_| CoreError::Storage("corrupt item_id in local_notifications".into()))?;
        let Some(mut item) = Self::load_item_tx(&tx, item_id)? else {
            tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
            return Ok(false);
        };
        if item.status != ItemStatus::Open || item.deleted_at.is_some() {
            tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
            return Ok(false);
        }

        item.reminders.push(Reminder {
            id: ReminderId::new(),
            trigger: Trigger::At { at: fire_at },
            fire_at,
            state: ReminderState::Pending,
            is_snooze: true,
        });
        item.version += 1;
        item.rev = Self::next_rev_tx(&tx)?;
        item.updated_at = now;
        Self::save_item_tx(&tx, &item)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(true)
    }

    fn export_backup_json(&self) -> Result<String, CoreError> {
        let bundle = LocalBackupBundle {
            schema_version: LOCAL_BACKUP_SCHEMA_VERSION,
            exported_at: Timestamp::now(),
            settings: self.get_settings()?,
            items: self.list_all_items()?,
        };
        serde_json::to_string_pretty(&bundle).map_err(|e| CoreError::Storage(e.to_string()))
    }

    fn import_backup_json(&self, raw: &str) -> Result<usize, CoreError> {
        let bundle: LocalBackupBundle = serde_json::from_str(raw)
            .map_err(|e| CoreError::Validation(format!("备份文件格式无效：{e}")))?;
        if bundle.schema_version != LOCAL_BACKUP_SCHEMA_VERSION {
            return Err(CoreError::Validation(format!(
                "不支持的备份版本：v{}",
                bundle.schema_version
            )));
        }

        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let settings_json = serde_json::to_string(&bundle.settings)
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO local_meta (key, value) VALUES ('settings_json', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![settings_json],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        let mut count = 0usize;
        for item in &bundle.items {
            Self::save_item_tx(&tx, item)?;
            count += 1;
        }
        let _ = Self::next_rev_tx(&tx)?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemKind, Priority, Schedule};

    #[test]
    fn local_store_crud_reminders_lifecycle_and_backup_roundtrip() {
        let store = SqliteLocalStore::open_in_memory().unwrap();
        let due: Timestamp = "2026-12-20T14:00:00+08:00".parse().unwrap();

        let created = store
            .create_item(&NewItem {
                kind: ItemKind::Todo,
                title: "本地独立待办".into(),
                notes: "测试备注".into(),
                schedule: Some(Schedule::Datetime { at: due, tz: None }),
                reminders: Some(vec![NewReminder {
                    id: None,
                    trigger: Trigger::Before { minutes: 10 },
                }]),
                priority: Priority::HIGH,
                tags: vec!["local".into()],
            })
            .unwrap();
        assert_eq!(created.reminders.len(), 1);
        assert_eq!(
            created.reminders[0].fire_at,
            "2026-12-20T13:50:00+08:00".parse().unwrap()
        );
        assert_eq!(store.count_non_deleted_items().unwrap(), 1);

        // Complete cancels pending reminder; reopen restores future pending reminder.
        let done = store.set_completed(created.id, true).unwrap();
        assert_eq!(done.status, ItemStatus::Done);
        assert_eq!(done.reminders[0].state, ReminderState::Cancelled);

        // Reopen with a far-future reminder restores Pending.
        let future_due: Timestamp = "2099-12-20T14:00:00+08:00".parse().unwrap();
        let patched = store
            .patch_item(
                created.id,
                &PatchItem {
                    schedule: Some(Some(Schedule::Datetime {
                        at: future_due,
                        tz: None,
                    })),
                    ..Default::default()
                },
                Some(done.version),
            )
            .unwrap();
        let reopened = store.set_completed(patched.id, false).unwrap();
        assert_eq!(reopened.status, ItemStatus::Open);
        assert_eq!(reopened.reminders[0].state, ReminderState::Pending);

        // Export & import into a fresh store preserves everything atomically.
        let backup = store.export_backup_json().unwrap();
        let restored_store = SqliteLocalStore::open_in_memory().unwrap();
        let n = restored_store.import_backup_json(&backup).unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            restored_store.get_item(created.id).unwrap().unwrap().title,
            "本地独立待办"
        );
    }

    #[test]
    fn claims_due_reminders_once_and_supports_local_snooze() {
        let store = SqliteLocalStore::open_in_memory().unwrap();
        let due: Timestamp = "2026-12-20T14:00:00+08:00".parse().unwrap();
        let created = store
            .create_item(&NewItem {
                kind: ItemKind::Event,
                title: "本地日程提醒".into(),
                schedule: Some(Schedule::Datetime { at: due, tz: None }),
                reminders: Some(vec![NewReminder {
                    id: None,
                    trigger: Trigger::Before { minutes: 10 },
                }]),
                ..Default::default()
            })
            .unwrap();

        let before: Timestamp = "2026-12-20T13:49:00+08:00".parse().unwrap();
        assert!(store.claim_due_reminders(before).unwrap().is_empty());

        let exact: Timestamp = "2026-12-20T13:50:00+08:00".parse().unwrap();
        let fired = store.claim_due_reminders(exact).unwrap();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].title, "本地日程提醒");
        // Idempotent: second claim at same time yields nothing.
        assert!(store.claim_due_reminders(exact).unwrap().is_empty());

        // Snooze 10 minutes schedules a new pending At reminder.
        assert!(
            store
                .snooze_notification(fired[0].notification_id, 10, exact)
                .unwrap()
        );
        let snooze_due: Timestamp = "2026-12-20T14:00:00+08:00".parse().unwrap();
        let snoozed_fired = store.claim_due_reminders(snooze_due).unwrap();
        assert_eq!(snoozed_fired.len(), 1);
        assert!(snoozed_fired[0].body.contains("稍后提醒"));
        assert_eq!(
            store.get_item(created.id).unwrap().unwrap().reminders.len(),
            2
        );
    }
}
