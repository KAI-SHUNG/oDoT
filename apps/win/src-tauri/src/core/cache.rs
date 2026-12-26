use crate::core::error::CoreError;
use protocol::{Item, NotificationId};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::path::Path;
use std::sync::Mutex;

const MAX_SEEN_NOTIFICATIONS: i64 = 500;

#[derive(Debug, Clone, Default)]
pub struct CachedSnapshot {
    pub items: Vec<Item>,
    pub rev: u64,
}

/// Narrow persistence trait for local offline snapshot & notification deduplication.
/// Snapshots are isolated per `server_origin` (including port) so switching servers never leaks data.
pub trait CacheStore: Send + Sync {
    fn load_snapshot(&self, server_origin: &str) -> Result<CachedSnapshot, CoreError>;
    fn save_snapshot(
        &self,
        server_origin: &str,
        items: &[Item],
        rev: u64,
    ) -> Result<(), CoreError>;
    /// Persist one or more changed items incrementally without cloning or rewriting the full store.
    /// When `rev` is `None`, preserves the existing sync cursor (or initializes it to 0 if absent).
    fn upsert_items(
        &self,
        server_origin: &str,
        items: &[Item],
        rev: Option<u64>,
    ) -> Result<(), CoreError>;
    fn clear_origin(&self, server_origin: &str) -> Result<(), CoreError>;
    fn has_seen_notification(
        &self,
        server_origin: &str,
        id: NotificationId,
    ) -> Result<bool, CoreError>;
    fn record_seen_notification(
        &self,
        server_origin: &str,
        id: NotificationId,
    ) -> Result<(), CoreError>;
}

pub struct SqliteCacheStore {
    conn: Mutex<Connection>,
}

impl SqliteCacheStore {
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
            CREATE TABLE IF NOT EXISTS snapshots (
                server_origin TEXT PRIMARY KEY,
                rev           INTEGER NOT NULL,
                items_json    TEXT NOT NULL,
                updated_at    INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS snapshot_meta (
                server_origin TEXT PRIMARY KEY,
                rev           INTEGER NOT NULL,
                updated_at    INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS snapshot_items (
                server_origin TEXT NOT NULL,
                item_id       TEXT NOT NULL,
                item_json     TEXT NOT NULL,
                PRIMARY KEY (server_origin, item_id)
            );
            CREATE TABLE IF NOT EXISTS seen_notifications (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                id  TEXT NOT NULL UNIQUE
            );
            CREATE TABLE IF NOT EXISTS seen_notifications_scoped (
                seq           INTEGER PRIMARY KEY AUTOINCREMENT,
                server_origin TEXT NOT NULL,
                id            TEXT NOT NULL,
                UNIQUE(server_origin, id)
            );
            ",
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn now_unix_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    /// Transparently migrate a legacy blob row in `snapshots` into `snapshot_meta` +
    /// `snapshot_items` inside an active transaction so incremental upserts never lose old items.
    fn migrate_legacy_origin_if_needed(
        tx: &Transaction<'_>,
        server_origin: &str,
    ) -> Result<(), CoreError> {
        let has_meta: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM snapshot_meta WHERE server_origin = ?1",
                params![server_origin],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        if has_meta.is_some() {
            return Ok(());
        }

        let legacy: Option<(i64, String, i64)> = tx
            .query_row(
                "SELECT rev, items_json, updated_at FROM snapshots WHERE server_origin = ?1",
                params![server_origin],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let Some((rev, json, updated_at)) = legacy else {
            return Ok(());
        };
        let items: Vec<Item> =
            serde_json::from_str(&json).map_err(|e| CoreError::Storage(e.to_string()))?;

        tx.execute(
            "INSERT INTO snapshot_meta (server_origin, rev, updated_at) VALUES (?1, ?2, ?3)",
            params![server_origin, rev.max(0), updated_at],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR REPLACE INTO snapshot_items (server_origin, item_id, item_json)
                     VALUES (?1, ?2, ?3)",
                )
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            for item in &items {
                let item_json =
                    serde_json::to_string(item).map_err(|e| CoreError::Storage(e.to_string()))?;
                stmt.execute(params![server_origin, item.id.to_string(), item_json])
                    .map_err(|e| CoreError::Storage(e.to_string()))?;
            }
        }

        tx.execute(
            "DELETE FROM snapshots WHERE server_origin = ?1",
            params![server_origin],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }
}

impl CacheStore for SqliteCacheStore {
    fn load_snapshot(&self, server_origin: &str) -> Result<CachedSnapshot, CoreError> {
        if server_origin.trim().is_empty() {
            return Ok(CachedSnapshot::default());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Self::migrate_legacy_origin_if_needed(&tx, server_origin)?;

        let rev_opt: Option<i64> = tx
            .query_row(
                "SELECT rev FROM snapshot_meta WHERE server_origin = ?1",
                params![server_origin],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let Some(rev) = rev_opt else {
            tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
            return Ok(CachedSnapshot::default());
        };

        let items = {
            let mut stmt = tx
                .prepare("SELECT item_json FROM snapshot_items WHERE server_origin = ?1")
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map(params![server_origin], |r| r.get::<_, String>(0))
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

        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(CachedSnapshot {
            items,
            rev: rev.max(0) as u64,
        })
    }

    fn save_snapshot(
        &self,
        server_origin: &str,
        items: &[Item],
        rev: u64,
    ) -> Result<(), CoreError> {
        if server_origin.trim().is_empty() {
            return Ok(());
        }
        let now = Self::now_unix_secs();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        tx.execute(
            "DELETE FROM snapshots WHERE server_origin = ?1",
            params![server_origin],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM snapshot_items WHERE server_origin = ?1",
            params![server_origin],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO snapshot_meta (server_origin, rev, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(server_origin) DO UPDATE SET
               rev = excluded.rev,
               updated_at = excluded.updated_at",
            params![server_origin, rev as i64, now],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO snapshot_items (server_origin, item_id, item_json)
                     VALUES (?1, ?2, ?3)",
                )
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            for item in items {
                let json =
                    serde_json::to_string(item).map_err(|e| CoreError::Storage(e.to_string()))?;
                stmt.execute(params![server_origin, item.id.to_string(), json])
                    .map_err(|e| CoreError::Storage(e.to_string()))?;
            }
        }

        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    fn upsert_items(
        &self,
        server_origin: &str,
        items: &[Item],
        rev: Option<u64>,
    ) -> Result<(), CoreError> {
        if server_origin.trim().is_empty() {
            return Ok(());
        }
        let now = Self::now_unix_secs();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Self::migrate_legacy_origin_if_needed(&tx, server_origin)?;

        match rev {
            Some(new_rev) => {
                tx.execute(
                    "INSERT INTO snapshot_meta (server_origin, rev, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(server_origin) DO UPDATE SET
                       rev = MAX(snapshot_meta.rev, excluded.rev),
                       updated_at = excluded.updated_at",
                    params![server_origin, new_rev as i64, now],
                )
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            }
            None => {
                tx.execute(
                    "INSERT INTO snapshot_meta (server_origin, rev, updated_at)
                     VALUES (?1, 0, ?2)
                     ON CONFLICT(server_origin) DO UPDATE SET
                       updated_at = excluded.updated_at",
                    params![server_origin, now],
                )
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            }
        }

        if !items.is_empty() {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO snapshot_items (server_origin, item_id, item_json)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(server_origin, item_id) DO UPDATE SET
                       item_json = excluded.item_json",
                )
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            for item in items {
                let json =
                    serde_json::to_string(item).map_err(|e| CoreError::Storage(e.to_string()))?;
                stmt.execute(params![server_origin, item.id.to_string(), json])
                    .map_err(|e| CoreError::Storage(e.to_string()))?;
            }
        }

        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    fn clear_origin(&self, server_origin: &str) -> Result<(), CoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM snapshots WHERE server_origin = ?1",
            params![server_origin],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM snapshot_meta WHERE server_origin = ?1",
            params![server_origin],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM snapshot_items WHERE server_origin = ?1",
            params![server_origin],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM seen_notifications_scoped WHERE server_origin = ?1",
            params![server_origin],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    fn has_seen_notification(
        &self,
        server_origin: &str,
        id: NotificationId,
    ) -> Result<bool, CoreError> {
        let conn = self.conn.lock().unwrap();
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM seen_notifications_scoped WHERE server_origin = ?1 AND id = ?2",
                params![server_origin, id.to_string()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(exists.is_some())
    }

    fn record_seen_notification(
        &self,
        server_origin: &str,
        id: NotificationId,
    ) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO seen_notifications_scoped (server_origin, id) VALUES (?1, ?2)",
            params![server_origin, id.to_string()],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        conn.execute(
            "DELETE FROM seen_notifications_scoped
             WHERE server_origin = ?1
               AND seq NOT IN (
                 SELECT seq FROM seen_notifications_scoped
                 WHERE server_origin = ?1
                 ORDER BY seq DESC LIMIT ?2
             )",
            params![server_origin, MAX_SEEN_NOTIFICATIONS],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemId, ItemKind, ItemStatus, Priority, SortKey, Timestamp};

    fn sample_item(title: &str) -> Item {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind: ItemKind::Todo,
            title: title.into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule: None,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 3,
        }
    }

    #[test]
    fn isolates_snapshots_by_origin_and_deduplicates_notifications() {
        let cache = SqliteCacheStore::open_in_memory().unwrap();
        let a = vec![sample_item("A1")];
        let b = vec![sample_item("B1"), sample_item("B2")];

        cache.save_snapshot("http://127.0.0.1:8080", &a, 10).unwrap();
        cache.save_snapshot("http://127.0.0.1:9090", &b, 20).unwrap();

        let snap_a = cache.load_snapshot("http://127.0.0.1:8080").unwrap();
        assert_eq!(snap_a.rev, 10);
        assert_eq!(snap_a.items.len(), 1);
        assert_eq!(snap_a.items[0].title, "A1");

        let snap_b = cache.load_snapshot("http://127.0.0.1:9090").unwrap();
        assert_eq!(snap_b.rev, 20);
        assert_eq!(snap_b.items.len(), 2);

        cache.clear_origin("http://127.0.0.1:8080").unwrap();
        assert_eq!(cache.load_snapshot("http://127.0.0.1:8080").unwrap().rev, 0);

        let nid = NotificationId::new();
        assert!(!cache.has_seen_notification("http://127.0.0.1:9090", nid).unwrap());
        cache.record_seen_notification("http://127.0.0.1:9090", nid).unwrap();
        assert!(cache.has_seen_notification("http://127.0.0.1:9090", nid).unwrap());
        // Isolated by origin: another library does not inherit seen records
        assert!(!cache.has_seen_notification("http://127.0.0.1:8080", nid).unwrap());
    }

    #[test]
    fn upsert_items_persists_per_row_and_preserves_cursor_when_rev_is_none() {
        let cache = SqliteCacheStore::open_in_memory().unwrap();
        let origin = "http://127.0.0.1:8080";
        let mut a = sample_item("A1");
        let b = sample_item("B1");
        cache.save_snapshot(origin, &[a.clone(), b.clone()], 42).unwrap();

        // Single-item edit preserves rev=42 and untouched item B1.
        a.title = "A1 edited".into();
        a.version = 2;
        a.rev = 45;
        cache.upsert_items(origin, std::slice::from_ref(&a), None).unwrap();

        let snap = cache.load_snapshot(origin).unwrap();
        assert_eq!(snap.rev, 42);
        assert_eq!(snap.items.len(), 2);
        assert_eq!(
            snap.items.iter().find(|i| i.id == a.id).unwrap().title,
            "A1 edited"
        );
        assert_eq!(
            snap.items.iter().find(|i| i.id == b.id).unwrap().title,
            "B1"
        );

        // Incremental sync page advances rev and adds C1.
        let c = sample_item("C1");
        cache
            .upsert_items(origin, std::slice::from_ref(&c), Some(46))
            .unwrap();
        let snap2 = cache.load_snapshot(origin).unwrap();
        assert_eq!(snap2.rev, 46);
        assert_eq!(snap2.items.len(), 3);
    }

    #[test]
    fn migrates_legacy_blob_snapshot_transparently_on_upsert_and_load() {
        let cache = SqliteCacheStore::open_in_memory().unwrap();
        let origin = "http://legacy.local:8080";
        let old_item = sample_item("Legacy item");
        let json = serde_json::to_string(&vec![old_item.clone()]).unwrap();
        {
            let conn = cache.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO snapshots (server_origin, rev, items_json, updated_at) VALUES (?1, ?2, ?3, ?4)",
                params![origin, 15i64, json, 1000i64],
            )
            .unwrap();
        }

        // Calling upsert_items before load_snapshot migrates legacy rows first so old_item is kept.
        let new_item = sample_item("New item");
        cache
            .upsert_items(origin, std::slice::from_ref(&new_item), None)
            .unwrap();

        let snap = cache.load_snapshot(origin).unwrap();
        assert_eq!(snap.rev, 15);
        assert_eq!(snap.items.len(), 2);
        assert!(snap.items.iter().any(|i| i.id == old_item.id));
        assert!(snap.items.iter().any(|i| i.id == new_item.id));
    }
}
