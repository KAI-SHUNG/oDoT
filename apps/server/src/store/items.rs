use crate::domain::reminder::{LifecycleReminderEffect, lifecycle_reminder_effect};
use crate::error::AppError;
use crate::store::SqliteStore;
use crate::store::mapping::{
    expand_schedule, kind_str, rem_state_str, row_to_item, row_to_reminder, status_str, str_status,
};
use crate::store::traits::{
    BatchPatchPreparer, ItemQueryFilter, ItemRepo, NewItemRecord, PreparedReminder,
    ReminderMutation, UpdateItemRecord,
};
use async_trait::async_trait;
use protocol::{
    BatchOp, Item, ItemId, ItemStatus, MoveTarget, Reminder, ReminderId, ReminderState, Timestamp,
    Trigger, key_between,
};
use sqlx::{QueryBuilder, Row, Sqlite, Transaction};
use std::collections::HashMap;

async fn load_tags_for_item(
    tx: &mut Transaction<'_, Sqlite>,
    item_id: &str,
) -> Result<Vec<String>, AppError> {
    let tags: Vec<String> =
        sqlx::query_scalar("SELECT tag FROM item_tags WHERE item_id = ? ORDER BY tag")
            .bind(item_id)
            .fetch_all(&mut **tx)
            .await?;
    Ok(tags)
}

async fn load_reminders_for_item(
    tx: &mut Transaction<'_, Sqlite>,
    item_id: &str,
) -> Result<Vec<Reminder>, AppError> {
    let rows = sqlx::query(
        "SELECT id, trigger_type, minutes, at, fire_at, state, is_snooze \
         FROM reminders WHERE item_id = ? ORDER BY created_at ASC",
    )
    .bind(item_id)
    .fetch_all(&mut **tx)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(row_to_reminder(row)?);
    }
    Ok(out)
}

async fn get_item_tx(tx: &mut Transaction<'_, Sqlite>, id: ItemId) -> Result<Item, AppError> {
    let id_str = id.to_string();
    let row = sqlx::query("SELECT * FROM items WHERE id = ?")
        .bind(&id_str)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("条目不存在".into()))?;
    let tags = load_tags_for_item(tx, &id_str).await?;
    let reminders = load_reminders_for_item(tx, &id_str).await?;
    row_to_item(&row, tags, reminders)
}

async fn replace_tags_tx(
    tx: &mut Transaction<'_, Sqlite>,
    item_id: &str,
    tags: &[String],
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM item_tags WHERE item_id = ?")
        .bind(item_id)
        .execute(&mut **tx)
        .await?;
    for tag in tags {
        let trimmed = tag.trim();
        if !trimmed.is_empty() {
            sqlx::query("INSERT OR IGNORE INTO item_tags(item_id, tag) VALUES (?, ?)")
                .bind(item_id)
                .bind(trimmed)
                .execute(&mut **tx)
                .await?;
        }
    }
    Ok(())
}

async fn expire_queued_deliveries_for_item_tx(
    tx: &mut Transaction<'_, Sqlite>,
    item_id: &str,
    now: Timestamp,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE deliveries SET state = 'expired', next_attempt_at = NULL, updated_at = ? \
         WHERE state = 'queued' \
           AND notification_id IN (SELECT id FROM notifications WHERE item_id = ?)",
    )
    .bind(now.as_millisecond())
    .bind(item_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn apply_lifecycle_reminder_effect_tx(
    tx: &mut Transaction<'_, Sqlite>,
    item_id: &str,
    effect: LifecycleReminderEffect,
    now: Timestamp,
) -> Result<(), AppError> {
    match effect {
        LifecycleReminderEffect::Deactivate => {
            sqlx::query(
                "UPDATE reminders SET state = 'cancelled' WHERE item_id = ? AND state = 'pending'",
            )
            .bind(item_id)
            .execute(&mut **tx)
            .await?;
            expire_queued_deliveries_for_item_tx(tx, item_id, now).await?;
        }
        LifecycleReminderEffect::ReactivateFuture => {
            sqlx::query(
                "UPDATE reminders SET state = 'pending' \
                 WHERE item_id = ? AND state = 'cancelled' AND fire_at > ?",
            )
            .bind(item_id)
            .bind(now.as_millisecond())
            .execute(&mut **tx)
            .await?;
        }
        LifecycleReminderEffect::NoChange => {}
    }
    Ok(())
}

async fn insert_prepared_reminders_tx(
    tx: &mut Transaction<'_, Sqlite>,
    item_id: &str,
    reminders: &[PreparedReminder],
    now: Timestamp,
) -> Result<(), AppError> {
    for rem in reminders {
        let (ttype, mins, at_ms) = match &rem.trigger {
            Trigger::Before { minutes } => ("before", Some(*minutes as i64), None),
            Trigger::At { at } => ("at", None, Some(at.as_millisecond())),
        };
        sqlx::query(
            "INSERT INTO reminders(id, item_id, trigger_type, minutes, at, fire_at, state, is_snooze, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?)",
        )
        .bind(rem.id.to_string())
        .bind(item_id)
        .bind(ttype)
        .bind(mins)
        .bind(at_ms)
        .bind(rem.fire_at.as_millisecond())
        .bind(rem_state_str(rem.state))
        .bind(now.as_millisecond())
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn update_item_tx(
    tx: &mut Transaction<'_, Sqlite>,
    id: ItemId,
    update: &UpdateItemRecord,
    if_match: Option<u32>,
) -> Result<Item, AppError> {
    let current = get_item_tx(tx, id).await?;
    if let Some(expected) = if_match
        && current.version != expected
    {
        return Err(AppError::VersionMismatch(Box::new(current)));
    }

    let rev = SqliteStore::next_rev_tx(tx).await?;
    let id_str = id.to_string();
    let cols = expand_schedule(update.schedule.as_ref(), &update.default_tz);

    sqlx::query(
        "UPDATE items SET kind = ?, title = ?, notes = ?, status = ?, \
         sched_type = ?, start_date = ?, end_date = ?, start_at = ?, end_at = ?, tz = ?, \
         priority = ?, completed_at = ?, updated_at = ?, version = version + 1, rev = ? \
         WHERE id = ?",
    )
    .bind(kind_str(update.kind))
    .bind(update.title.trim())
    .bind(&update.notes)
    .bind(status_str(update.status))
    .bind(&cols.sched_type)
    .bind(&cols.start_date)
    .bind(&cols.end_date)
    .bind(cols.start_at)
    .bind(cols.end_at)
    .bind(&cols.tz)
    .bind(update.priority.0 as i64)
    .bind(update.completed_at.map(|t| t.as_millisecond()))
    .bind(update.now.as_millisecond())
    .bind(rev as i64)
    .bind(&id_str)
    .execute(&mut **tx)
    .await?;

    if let Some(tags) = &update.tags {
        replace_tags_tx(tx, &id_str, tags).await?;
    }

    match &update.reminders {
        ReminderMutation::Keep => {}
        ReminderMutation::Replace(rems) => {
            sqlx::query("DELETE FROM reminders WHERE item_id = ?")
                .bind(&id_str)
                .execute(&mut **tx)
                .await?;
            insert_prepared_reminders_tx(tx, &id_str, rems, update.now).await?;
        }
        ReminderMutation::DeleteBeforeTriggers => {
            sqlx::query("DELETE FROM reminders WHERE item_id = ? AND trigger_type = 'before'")
                .bind(&id_str)
                .execute(&mut **tx)
                .await?;
        }
        ReminderMutation::UpdateStates(updates) => {
            for (rid, fire_at, state) in updates {
                sqlx::query("UPDATE reminders SET fire_at = ?, state = ? WHERE id = ?")
                    .bind(fire_at.as_millisecond())
                    .bind(rem_state_str(*state))
                    .bind(rid.to_string())
                    .execute(&mut **tx)
                    .await?;
            }
        }
    }

    let was_open = current.status == ItemStatus::Open;
    let was_deleted = current.deleted_at.is_some();
    let is_open = update.status == ItemStatus::Open;
    let is_deleted = was_deleted;
    let effect = lifecycle_reminder_effect(was_open, was_deleted, is_open, is_deleted);
    apply_lifecycle_reminder_effect_tx(tx, &id_str, effect, update.now).await?;
    // If reminders were explicitly replaced while the item is inactive (done or deleted),
    // ensure they do not remain pending.
    if (!is_open || is_deleted) && matches!(update.reminders, ReminderMutation::Replace(_)) {
        apply_lifecycle_reminder_effect_tx(
            tx,
            &id_str,
            LifecycleReminderEffect::Deactivate,
            update.now,
        )
        .await?;
    }

    get_item_tx(tx, id).await
}

struct ItemLifecycleMeta {
    status: ItemStatus,
    deleted: bool,
    version: u32,
}

async fn get_item_lifecycle_tx(
    tx: &mut Transaction<'_, Sqlite>,
    id: ItemId,
) -> Result<ItemLifecycleMeta, AppError> {
    let row = sqlx::query("SELECT status, deleted_at, version FROM items WHERE id = ?")
        .bind(id.to_string())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("条目不存在".into()))?;
    let status = str_status(row.get::<String, _>("status").as_str());
    let deleted = row.get::<Option<i64>, _>("deleted_at").is_some();
    let version = row.get::<i64, _>("version") as u32;
    Ok(ItemLifecycleMeta {
        status,
        deleted,
        version,
    })
}

async fn soft_delete_item_tx(
    tx: &mut Transaction<'_, Sqlite>,
    id: ItemId,
    if_match: Option<u32>,
    now: Timestamp,
) -> Result<u64, AppError> {
    let meta = get_item_lifecycle_tx(tx, id).await?;
    if let Some(expected) = if_match
        && meta.version != expected
    {
        let current = get_item_tx(tx, id).await?;
        return Err(AppError::VersionMismatch(Box::new(current)));
    }
    let rev = SqliteStore::next_rev_tx(tx).await?;
    let id_str = id.to_string();
    sqlx::query(
        "UPDATE items SET deleted_at = ?, updated_at = ?, version = version + 1, rev = ? WHERE id = ?",
    )
    .bind(now.as_millisecond())
    .bind(now.as_millisecond())
    .bind(rev as i64)
    .bind(&id_str)
    .execute(&mut **tx)
    .await?;
    let effect = lifecycle_reminder_effect(
        meta.status == ItemStatus::Open,
        meta.deleted,
        meta.status == ItemStatus::Open,
        true,
    );
    apply_lifecycle_reminder_effect_tx(tx, &id_str, effect, now).await?;
    Ok(rev)
}

async fn complete_item_tx(
    tx: &mut Transaction<'_, Sqlite>,
    id: ItemId,
    now: Timestamp,
) -> Result<Item, AppError> {
    let meta = get_item_lifecycle_tx(tx, id).await?;
    let rev = SqliteStore::next_rev_tx(tx).await?;
    let id_str = id.to_string();
    sqlx::query(
        "UPDATE items SET status = 'done', completed_at = ?, updated_at = ?, version = version + 1, rev = ? WHERE id = ?",
    )
    .bind(now.as_millisecond())
    .bind(now.as_millisecond())
    .bind(rev as i64)
    .bind(&id_str)
    .execute(&mut **tx)
    .await?;
    let effect =
        lifecycle_reminder_effect(meta.status == ItemStatus::Open, meta.deleted, false, meta.deleted);
    apply_lifecycle_reminder_effect_tx(tx, &id_str, effect, now).await?;
    get_item_tx(tx, id).await
}

async fn reopen_item_tx(
    tx: &mut Transaction<'_, Sqlite>,
    id: ItemId,
    now: Timestamp,
) -> Result<Item, AppError> {
    let meta = get_item_lifecycle_tx(tx, id).await?;
    let rev = SqliteStore::next_rev_tx(tx).await?;
    let id_str = id.to_string();
    sqlx::query(
        "UPDATE items SET status = 'open', completed_at = NULL, updated_at = ?, version = version + 1, rev = ? WHERE id = ?",
    )
    .bind(now.as_millisecond())
    .bind(rev as i64)
    .bind(&id_str)
    .execute(&mut **tx)
    .await?;
    let effect =
        lifecycle_reminder_effect(meta.status == ItemStatus::Open, meta.deleted, true, meta.deleted);
    apply_lifecycle_reminder_effect_tx(tx, &id_str, effect, now).await?;
    get_item_tx(tx, id).await
}

async fn restore_item_tx(
    tx: &mut Transaction<'_, Sqlite>,
    id: ItemId,
    now: Timestamp,
) -> Result<Item, AppError> {
    let meta = get_item_lifecycle_tx(tx, id).await?;
    let rev = SqliteStore::next_rev_tx(tx).await?;
    let id_str = id.to_string();
    sqlx::query(
        "UPDATE items SET deleted_at = NULL, updated_at = ?, version = version + 1, rev = ? WHERE id = ?",
    )
    .bind(now.as_millisecond())
    .bind(rev as i64)
    .bind(&id_str)
    .execute(&mut **tx)
    .await?;
    let effect = lifecycle_reminder_effect(
        meta.status == ItemStatus::Open,
        meta.deleted,
        meta.status == ItemStatus::Open,
        false,
    );
    apply_lifecycle_reminder_effect_tx(tx, &id_str, effect, now).await?;
    get_item_tx(tx, id).await
}

async fn hydrate_item_rows_tx(
    tx: &mut Transaction<'_, Sqlite>,
    rows: Vec<sqlx::sqlite::SqliteRow>,
) -> Result<Vec<Item>, AppError> {
    if rows.is_empty() {
        return Ok(vec![]);
    }

    let ids: Vec<String> = rows.iter().map(|r| r.get::<String, _>("id")).collect();

    let mut tag_qb: QueryBuilder<'_, Sqlite> =
        QueryBuilder::new("SELECT item_id, tag FROM item_tags WHERE item_id IN (");
    let mut sep = tag_qb.separated(", ");
    for id in &ids {
        sep.push_bind(id);
    }
    tag_qb.push(") ORDER BY tag");
    let tag_rows = tag_qb.build().fetch_all(&mut **tx).await?;
    let mut tags_map: HashMap<String, Vec<String>> = HashMap::new();
    for r in tag_rows {
        tags_map
            .entry(r.get("item_id"))
            .or_default()
            .push(r.get("tag"));
    }

    let mut rem_qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
        "SELECT id, item_id, trigger_type, minutes, at, fire_at, state, is_snooze \
         FROM reminders WHERE item_id IN (",
    );
    let mut sep = rem_qb.separated(", ");
    for id in &ids {
        sep.push_bind(id);
    }
    rem_qb.push(") ORDER BY created_at ASC");
    let rem_rows = rem_qb.build().fetch_all(&mut **tx).await?;
    let mut rem_map: HashMap<String, Vec<Reminder>> = HashMap::new();
    for r in &rem_rows {
        let item_id: String = r.get("item_id");
        rem_map
            .entry(item_id)
            .or_default()
            .push(row_to_reminder(r)?);
    }

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id_str: String = row.get("id");
        let tags = tags_map.remove(&id_str).unwrap_or_default();
        let rems = rem_map.remove(&id_str).unwrap_or_default();
        out.push(row_to_item(row, tags, rems)?);
    }
    Ok(out)
}

async fn hydrate_item_rows(
    pool: &sqlx::SqlitePool,
    rows: Vec<sqlx::sqlite::SqliteRow>,
) -> Result<Vec<Item>, AppError> {
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let mut tx = pool.begin().await?;
    let out = hydrate_item_rows_tx(&mut tx, rows).await?;
    tx.commit().await?;
    Ok(out)
}

fn escape_fts5_phrase(raw: &str) -> String {
    format!("\"{}\"", raw.replace('"', "\"\""))
}

#[async_trait]
impl ItemRepo for SqliteStore {
    async fn ping(&self) -> Result<(), AppError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    async fn current_rev(&self) -> Result<u64, AppError> {
        Ok(self.get_kv_i64("current_rev").await?.max(0) as u64)
    }

    async fn get_item(&self, id: ItemId) -> Result<Item, AppError> {
        let mut tx = self.pool.begin().await?;
        let item = get_item_tx(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    async fn get_items_by_ids(&self, ids: &[ItemId]) -> Result<HashMap<ItemId, Item>, AppError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut tx = self.pool.begin().await?;
        let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT * FROM items WHERE id IN (");
        let mut sep = qb.separated(", ");
        for id in ids {
            sep.push_bind(id.to_string());
        }
        qb.push(")");
        let rows = qb.build().fetch_all(&mut *tx).await?;
        let hydrated = hydrate_item_rows_tx(&mut tx, rows).await?;
        tx.commit().await?;
        Ok(hydrated.into_iter().map(|it| (it.id, it)).collect())
    }

    async fn get_item_active_states(
        &self,
        ids: &[ItemId],
    ) -> Result<HashMap<ItemId, bool>, AppError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut qb: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT id, status, deleted_at FROM items WHERE id IN (");
        let mut sep = qb.separated(", ");
        for id in ids {
            sep.push_bind(id.to_string());
        }
        qb.push(")");
        let rows = qb.build().fetch_all(&self.pool).await?;
        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            let id_str: String = row.get("id");
            let id: ItemId = id_str
                .parse()
                .map_err(|e| AppError::Internal(format!("invalid item id: {e}")))?;
            let status = str_status(row.get::<String, _>("status").as_str());
            let deleted = row.get::<Option<i64>, _>("deleted_at").is_some();
            out.insert(id, status == ItemStatus::Open && !deleted);
        }
        Ok(out)
    }

    async fn query_items(&self, filter: &ItemQueryFilter) -> Result<Vec<Item>, AppError> {
        let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT i.* FROM items i WHERE ");
        if filter.deleted_only {
            qb.push("i.deleted_at IS NOT NULL");
        } else {
            qb.push("i.deleted_at IS NULL");
        }

        if let Some(kind) = filter.kind {
            qb.push(" AND i.kind = ").push_bind(kind_str(kind));
        }

        if let Some(tag) = &filter.tag {
            qb.push(" AND EXISTS (SELECT 1 FROM item_tags t WHERE t.item_id = i.id AND t.tag = ")
                .push_bind(tag.as_str())
                .push(")");
        }

        if let (Some(from), Some(to)) = (filter.date_from, filter.date_to) {
            qb.push(" AND i.start_date IS NOT NULL AND i.start_date <= ")
                .push_bind(to.to_string())
                .push(" AND i.end_date >= ")
                .push_bind(from.to_string());
        }

        if let Some(q) = filter.search_q.as_deref().map(str::trim)
            && !q.is_empty()
        {
            // FTS5 trigram tokenizer matches substrings >= 3 chars; fall back to LIKE for 1–2 char queries.
            if q.chars().count() >= 3 {
                qb.push(" AND i.rowid IN (SELECT rowid FROM items_fts WHERE items_fts MATCH ")
                    .push_bind(escape_fts5_phrase(q))
                    .push(")");
            } else {
                let pattern = format!("%{}%", q.to_lowercase());
                qb.push(" AND (LOWER(i.title) LIKE ")
                    .push_bind(pattern.clone())
                    .push(" OR LOWER(i.notes) LIKE ")
                    .push_bind(pattern)
                    .push(")");
            }
        }

        qb.push(" ORDER BY i.sort_key ASC");
        let rows = qb.build().fetch_all(&self.pool).await?;
        hydrate_item_rows(&self.pool, rows).await
    }

    async fn list_non_deleted_items(&self) -> Result<Vec<Item>, AppError> {
        let rows = sqlx::query("SELECT * FROM items WHERE deleted_at IS NULL ORDER BY sort_key ASC")
            .fetch_all(&self.pool)
            .await?;
        hydrate_item_rows(&self.pool, rows).await
    }

    async fn insert_item(&self, rec: &NewItemRecord) -> Result<Item, AppError> {
        let mut tx = self.pool.begin().await?;
        let rev = Self::next_rev_tx(&mut tx).await?;
        let last_key: Option<String> =
            sqlx::query_scalar("SELECT sort_key FROM items ORDER BY sort_key DESC LIMIT 1")
                .fetch_optional(&mut *tx)
                .await?;
        let sort_key = key_between(last_key.as_deref(), None);

        let id_str = rec.id.to_string();
        let cols = expand_schedule(rec.schedule.as_ref(), &rec.default_tz);

        sqlx::query(
            "INSERT INTO items(id, kind, title, notes, status, sched_type, start_date, end_date, start_at, end_at, tz, priority, sort_key, created_at, updated_at, version, rev) \
             VALUES (?, ?, ?, ?, 'open', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?)",
        )
        .bind(&id_str)
        .bind(kind_str(rec.kind))
        .bind(rec.title.trim())
        .bind(&rec.notes)
        .bind(&cols.sched_type)
        .bind(&cols.start_date)
        .bind(&cols.end_date)
        .bind(cols.start_at)
        .bind(cols.end_at)
        .bind(&cols.tz)
        .bind(rec.priority.0 as i64)
        .bind(sort_key.as_str())
        .bind(rec.now.as_millisecond())
        .bind(rec.now.as_millisecond())
        .bind(rev as i64)
        .execute(&mut *tx)
        .await?;

        replace_tags_tx(&mut tx, &id_str, &rec.tags).await?;
        insert_prepared_reminders_tx(&mut tx, &id_str, &rec.reminders, rec.now).await?;

        let item = get_item_tx(&mut tx, rec.id).await?;
        tx.commit().await?;
        Ok(item)
    }

    async fn update_item(
        &self,
        id: ItemId,
        update: &UpdateItemRecord,
        if_match: Option<u32>,
    ) -> Result<Item, AppError> {
        let mut tx = self.pool.begin().await?;
        let item = update_item_tx(&mut tx, id, update, if_match).await?;
        tx.commit().await?;
        Ok(item)
    }

    async fn soft_delete_item(
        &self,
        id: ItemId,
        if_match: Option<u32>,
        now: Timestamp,
    ) -> Result<u64, AppError> {
        let mut tx = self.pool.begin().await?;
        let rev = soft_delete_item_tx(&mut tx, id, if_match, now).await?;
        tx.commit().await?;
        Ok(rev)
    }

    async fn complete_item(&self, id: ItemId, now: Timestamp) -> Result<Item, AppError> {
        let mut tx = self.pool.begin().await?;
        let item = complete_item_tx(&mut tx, id, now).await?;
        tx.commit().await?;
        Ok(item)
    }

    async fn reopen_item(&self, id: ItemId, now: Timestamp) -> Result<Item, AppError> {
        let mut tx = self.pool.begin().await?;
        let item = reopen_item_tx(&mut tx, id, now).await?;
        tx.commit().await?;
        Ok(item)
    }

    async fn restore_item(&self, id: ItemId, now: Timestamp) -> Result<Item, AppError> {
        let mut tx = self.pool.begin().await?;
        let item = restore_item_tx(&mut tx, id, now).await?;
        tx.commit().await?;
        Ok(item)
    }

    async fn move_item(
        &self,
        id: ItemId,
        target: MoveTarget,
        now: Timestamp,
    ) -> Result<Item, AppError> {
        let mut tx = self.pool.begin().await?;
        let _ = get_item_tx(&mut tx, id).await?;
        let id_str = id.to_string();
        let new_key = match target {
            MoveTarget::AfterId(anchor_id) => {
                if anchor_id == id {
                    return Err(AppError::BadRequest("不能相对于自身移动".into()));
                }
                let anchor_key: String =
                    sqlx::query_scalar("SELECT sort_key FROM items WHERE id = ?")
                        .bind(anchor_id.to_string())
                        .fetch_optional(&mut *tx)
                        .await?
                        .ok_or_else(|| AppError::NotFound("目标条目不存在".into()))?;
                let next_key: Option<String> = sqlx::query_scalar(
                    "SELECT sort_key FROM items WHERE sort_key > ? AND id != ? ORDER BY sort_key ASC LIMIT 1",
                )
                .bind(&anchor_key)
                .bind(&id_str)
                .fetch_optional(&mut *tx)
                .await?;
                key_between(Some(&anchor_key), next_key.as_deref())
            }
            MoveTarget::BeforeId(anchor_id) => {
                if anchor_id == id {
                    return Err(AppError::BadRequest("不能相对于自身移动".into()));
                }
                let anchor_key: String =
                    sqlx::query_scalar("SELECT sort_key FROM items WHERE id = ?")
                        .bind(anchor_id.to_string())
                        .fetch_optional(&mut *tx)
                        .await?
                        .ok_or_else(|| AppError::NotFound("目标条目不存在".into()))?;
                let prev_key: Option<String> = sqlx::query_scalar(
                    "SELECT sort_key FROM items WHERE sort_key < ? AND id != ? ORDER BY sort_key DESC LIMIT 1",
                )
                .bind(&anchor_key)
                .bind(&id_str)
                .fetch_optional(&mut *tx)
                .await?;
                key_between(prev_key.as_deref(), Some(&anchor_key))
            }
        };

        let rev = Self::next_rev_tx(&mut tx).await?;
        sqlx::query(
            "UPDATE items SET sort_key = ?, updated_at = ?, version = version + 1, rev = ? WHERE id = ?",
        )
        .bind(new_key.as_str())
        .bind(now.as_millisecond())
        .bind(rev as i64)
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?;
        let item = get_item_tx(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    async fn apply_batch(
        &self,
        ops: &[BatchOp],
        now: Timestamp,
        prepare_patch: BatchPatchPreparer<'_>,
    ) -> Result<(Vec<Item>, u64), AppError> {
        let mut tx = self.pool.begin().await?;
        let mut items = Vec::with_capacity(ops.len());

        for op in ops {
            match op {
                BatchOp::Complete { id } => {
                    items.push(complete_item_tx(&mut tx, *id, now).await?);
                }
                BatchOp::Reopen { id } => {
                    items.push(reopen_item_tx(&mut tx, *id, now).await?);
                }
                BatchOp::Delete { id } => {
                    let _ = soft_delete_item_tx(&mut tx, *id, None, now).await?;
                    items.push(get_item_tx(&mut tx, *id).await?);
                }
                BatchOp::Restore { id } => {
                    items.push(restore_item_tx(&mut tx, *id, now).await?);
                }
                BatchOp::Patch { id, patch } => {
                    let latest = get_item_tx(&mut tx, *id).await?;
                    let update = prepare_patch(&latest, patch)?;
                    items.push(update_item_tx(&mut tx, *id, &update, Some(latest.version)).await?);
                }
            }
        }

        let rev_str: String =
            sqlx::query_scalar("SELECT value FROM kv WHERE key = 'current_rev'")
                .fetch_one(&mut *tx)
                .await?;
        let rev: u64 = rev_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid rev: {e}")))?;
        tx.commit().await?;
        Ok((items, rev))
    }

    async fn sync_changes(
        &self,
        since: u64,
        limit: u32,
    ) -> Result<(Vec<Item>, u64, bool), AppError> {
        // Read min_available_rev, snapshot upper bound, items, tags, and reminders in a single
        // consistent SQLite snapshot transaction so concurrent writes cannot advance `next_rev`
        // past items omitted from this page.
        let mut tx = self.pool.begin().await?;

        let min_rev_str: String =
            sqlx::query_scalar("SELECT value FROM kv WHERE key = 'min_available_rev'")
                .fetch_one(&mut *tx)
                .await?;
        let min_rev = min_rev_str
            .parse::<i64>()
            .map_err(|e| AppError::Internal(format!("invalid min_available_rev: {e}")))?
            .max(0) as u64;
        if since > 0 && since < min_rev {
            return Err(AppError::ResyncRequired);
        }

        let snapshot_rev_str: String =
            sqlx::query_scalar("SELECT value FROM kv WHERE key = 'current_rev'")
                .fetch_one(&mut *tx)
                .await?;
        let snapshot_rev = snapshot_rev_str
            .parse::<i64>()
            .map_err(|e| AppError::Internal(format!("invalid current_rev: {e}")))?
            .max(0) as u64;

        let limit = limit.clamp(1, 500) as i64;
        let rows = sqlx::query(
            "SELECT * FROM items WHERE rev > ? AND rev <= ? ORDER BY rev ASC LIMIT ?",
        )
        .bind(since as i64)
        .bind(snapshot_rev as i64)
        .bind(limit + 1)
        .fetch_all(&mut *tx)
        .await?;

        let has_more = rows.len() as i64 > limit;
        let take_rows = rows.into_iter().take(limit as usize).collect();
        let items = hydrate_item_rows_tx(&mut tx, take_rows).await?;
        tx.commit().await?;

        let max_rev = items.iter().map(|i| i.rev).max().unwrap_or(since);
        let next_rev = if has_more {
            max_rev
        } else {
            snapshot_rev.max(max_rev)
        };
        Ok((items, next_rev, has_more))
    }

    async fn update_reminder_fire_times(
        &self,
        updates: &[(ReminderId, Timestamp, ReminderState)],
    ) -> Result<(), AppError> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for (rid, fire_at, state) in updates {
            sqlx::query("UPDATE reminders SET fire_at = ?, state = ? WHERE id = ?")
                .bind(fire_at.as_millisecond())
                .bind(rem_state_str(*state))
                .bind(rid.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
