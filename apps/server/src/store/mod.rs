pub mod channels;
pub mod idempotency;
pub mod items;
pub mod mapping;
pub mod notifications;
pub mod sessions;
pub mod settings;
pub mod traits;

pub use traits::*;

use crate::error::AppError;
use sqlx::{
    Sqlite, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

#[derive(Clone)]
pub struct SqliteStore {
    pub pool: SqlitePool,
}

impl SqliteStore {
    pub async fn connect_file(path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::Internal(e.to_string()))?;
        }
        let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
        Self::connect_url(&url).await
    }

    pub async fn connect_memory() -> Result<Self, AppError> {
        Self::connect_url("sqlite::memory:").await
    }

    async fn connect_url(url: &str) -> Result<Self, AppError> {
        let opts = SqliteConnectOptions::from_str(url)
            .map_err(|e| AppError::Internal(e.to_string()))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));

        let max_conns = if url == "sqlite::memory:" { 1 } else { 8 };
        let pool = SqlitePoolOptions::new()
            .max_connections(max_conns)
            .connect_with(opts)
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;

        Ok(Self { pool })
    }

    pub async fn migrate(&self) -> Result<(), AppError> {
        const INIT_SQL: &str = include_str!("../../migrations/0001_init.sql");
        const FTS_SQL: &str = include_str!("../../migrations/0002_fts.sql");
        const WEB_PUSH_SQL: &str = include_str!("../../migrations/0003_web_push.sql");
        sqlx::raw_sql(INIT_SQL)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Internal(format!("migration 0001 failed: {e}")))?;
        sqlx::raw_sql(FTS_SQL)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Internal(format!("migration 0002 failed: {e}")))?;

        let channels_ddl: Option<String> = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'channels'",
        )
        .fetch_optional(&self.pool)
        .await?;

        if let Some(ddl) = channels_ddl
            && !ddl.contains("web_push")
        {
            let mut conn = self.pool.acquire().await?;
            sqlx::query("PRAGMA foreign_keys = OFF")
                .execute(&mut *conn)
                .await?;
            let migrate_res: Result<(), sqlx::Error> = async {
                sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
                if let Err(e) = sqlx::raw_sql(WEB_PUSH_SQL).execute(&mut *conn).await {
                    let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                    return Err(e);
                }
                sqlx::query("COMMIT").execute(&mut *conn).await?;
                Ok(())
            }
            .await;
            let _ = sqlx::query("PRAGMA foreign_keys = ON")
                .execute(&mut *conn)
                .await;
            migrate_res
                .map_err(|e| AppError::Internal(format!("migration 0003 failed: {e}")))?;
        }

        // Migration 0004: add `channels.subscription_key` (idempotent) + backfill existing
        // `web_push` rows + create unique partial index without touching channel IDs or FKs.
        const WEB_PUSH_IDENTITY_SQL: &str =
            include_str!("../../migrations/0004_web_push_identity.sql");
        let existing_cols: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('channels')")
                .fetch_all(&self.pool)
                .await?;
        if !existing_cols.iter().any(|c| c == "subscription_key") {
            sqlx::query("ALTER TABLE channels ADD COLUMN subscription_key TEXT")
                .execute(&self.pool)
                .await
                .map_err(|e| AppError::Internal(format!("migration 0004 add column failed: {e}")))?;
        }

        let unkeyed_rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, config FROM channels \
             WHERE type = 'web_push' AND subscription_key IS NULL \
             ORDER BY updated_at DESC, created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        if !unkeyed_rows.is_empty() {
            let mut seen_keys: std::collections::HashSet<String> = sqlx::query_scalar(
                "SELECT subscription_key FROM channels \
                 WHERE type = 'web_push' AND subscription_key IS NOT NULL",
            )
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .collect();

            for (id, config_json) in unkeyed_rows {
                let endpoint = serde_json::from_str::<serde_json::Value>(&config_json)
                    .ok()
                    .and_then(|v| v.get("endpoint")?.as_str().map(str::to_string));
                let Some(ep) = endpoint.filter(|s| !s.trim().is_empty()) else {
                    continue;
                };
                let key = crate::channel_codec::web_push_subscription_key(&ep);
                if seen_keys.insert(key.clone()) {
                    sqlx::query("UPDATE channels SET subscription_key = ? WHERE id = ?")
                        .bind(&key)
                        .bind(&id)
                        .execute(&self.pool)
                        .await?;
                } else {
                    // Older duplicate from pre-0004 DB: disable without breaking deliveries FKs.
                    sqlx::query("UPDATE channels SET enabled = 0, subscription_key = NULL WHERE id = ?")
                        .bind(&id)
                        .execute(&self.pool)
                        .await?;
                }
            }
        }

        sqlx::raw_sql(WEB_PUSH_IDENTITY_SQL)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Internal(format!("migration 0004 index failed: {e}")))?;

        const CHANNEL_DEDUP_SQL: &str = include_str!("../../migrations/0005_channel_dedup.sql");
        sqlx::raw_sql(CHANNEL_DEDUP_SQL)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Internal(format!("migration 0005 index failed: {e}")))?;

        Ok(())
    }

    pub async fn get_kv_i64(&self, key: &str) -> Result<i64, AppError> {
        let val: String = sqlx::query_scalar("SELECT value FROM kv WHERE key = ?")
            .bind(key)
            .fetch_one(&self.pool)
            .await?;
        val.parse::<i64>()
            .map_err(|e| AppError::Internal(format!("invalid kv int {key}: {e}")))
    }

    pub async fn min_available_rev(&self) -> Result<u64, AppError> {
        Ok(self.get_kv_i64("min_available_rev").await?.max(0) as u64)
    }

    pub async fn bump_password_epoch(&self) -> Result<i64, AppError> {
        let next: String = sqlx::query_scalar(
            "UPDATE kv SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) \
             WHERE key = 'password_epoch' RETURNING value",
        )
        .fetch_one(&self.pool)
        .await?;
        next.parse::<i64>()
            .map_err(|e| AppError::Internal(e.to_string()))
    }

    pub(crate) async fn next_rev_tx(tx: &mut Transaction<'_, Sqlite>) -> Result<u64, AppError> {
        let next: String = sqlx::query_scalar(
            "UPDATE kv SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) \
             WHERE key = 'current_rev' RETURNING value",
        )
        .fetch_one(&mut **tx)
        .await?;
        let n: u64 = next
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid rev: {e}")))?;
        Ok(n)
    }
}
