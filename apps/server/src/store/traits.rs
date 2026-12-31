use crate::error::AppError;
use crate::store::idempotency::IdempotencyHit;
use async_trait::async_trait;
use protocol::{
    AckRequest, BatchOp, ChannelId, ChannelType, CivilDate, DeliveryState, Item, ItemId, ItemKind,
    ItemStatus, LastDelivery, MoveTarget, Notification, NotificationId, NotificationLevel,
    PatchItem, Priority, ReminderId, ReminderState, Schedule, SessionId, SessionInfo, SessionKind,
    Settings, Timestamp, Trigger, TzName,
};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct PreparedReminder {
    pub id: ReminderId,
    pub trigger: Trigger,
    pub fire_at: Timestamp,
    pub state: ReminderState,
}

#[derive(Debug, Clone)]
pub struct NewItemRecord {
    pub id: ItemId,
    pub kind: ItemKind,
    pub title: String,
    pub notes: String,
    pub schedule: Option<Schedule>,
    pub default_tz: TzName,
    pub priority: Priority,
    pub tags: Vec<String>,
    pub reminders: Vec<PreparedReminder>,
    pub now: Timestamp,
}

#[derive(Debug, Clone)]
pub enum ReminderMutation {
    Keep,
    Replace(Vec<PreparedReminder>),
    DeleteBeforeTriggers,
    UpdateStates(Vec<(ReminderId, Timestamp, ReminderState)>),
}

#[derive(Debug, Clone)]
pub struct UpdateItemRecord {
    pub kind: ItemKind,
    pub title: String,
    pub notes: String,
    pub status: ItemStatus,
    pub schedule: Option<Schedule>,
    pub default_tz: TzName,
    pub priority: Priority,
    pub completed_at: Option<Timestamp>,
    pub tags: Option<Vec<String>>,
    pub reminders: ReminderMutation,
    pub now: Timestamp,
}

#[derive(Debug, Clone, Default)]
pub struct ItemQueryFilter {
    pub deleted_only: bool,
    pub kind: Option<ItemKind>,
    pub tag: Option<String>,
    pub search_q: Option<String>,
    pub date_from: Option<CivilDate>,
    pub date_to: Option<CivilDate>,
}

pub type BatchPatchPreparer<'a> =
    &'a (dyn Fn(&Item, &PatchItem) -> Result<UpdateItemRecord, AppError> + Send + Sync);

#[async_trait]
pub trait ItemRepo: Send + Sync {
    async fn ping(&self) -> Result<(), AppError>;
    async fn current_rev(&self) -> Result<u64, AppError>;
    async fn get_item(&self, id: ItemId) -> Result<Item, AppError>;
    /// Batch-fetch items by ID (including tags & reminders) for reminder claim flows without N+1.
    async fn get_items_by_ids(&self, ids: &[ItemId]) -> Result<HashMap<ItemId, Item>, AppError>;
    /// Narrow batch lookup returning whether each existing item is active (`open` and not deleted)
    /// without loading tags or reminders. Missing IDs are omitted from the map.
    async fn get_item_active_states(
        &self,
        ids: &[ItemId],
    ) -> Result<HashMap<ItemId, bool>, AppError>;
    async fn query_items(&self, filter: &ItemQueryFilter) -> Result<Vec<Item>, AppError>;
    async fn list_non_deleted_items(&self) -> Result<Vec<Item>, AppError>;
    async fn insert_item(&self, rec: &NewItemRecord) -> Result<Item, AppError>;
    async fn update_item(
        &self,
        id: ItemId,
        update: &UpdateItemRecord,
        if_match: Option<u32>,
    ) -> Result<Item, AppError>;
    async fn soft_delete_item(
        &self,
        id: ItemId,
        if_match: Option<u32>,
        now: Timestamp,
    ) -> Result<u64, AppError>;
    async fn complete_item(&self, id: ItemId, now: Timestamp) -> Result<Item, AppError>;
    async fn reopen_item(&self, id: ItemId, now: Timestamp) -> Result<Item, AppError>;
    async fn restore_item(&self, id: ItemId, now: Timestamp) -> Result<Item, AppError>;
    async fn move_item(
        &self,
        id: ItemId,
        target: MoveTarget,
        now: Timestamp,
    ) -> Result<Item, AppError>;
    async fn apply_batch(
        &self,
        ops: &[BatchOp],
        now: Timestamp,
        prepare_patch: BatchPatchPreparer<'_>,
    ) -> Result<(Vec<Item>, u64), AppError>;
    async fn sync_changes(
        &self,
        since: u64,
        limit: u32,
    ) -> Result<(Vec<Item>, u64, bool), AppError>;
    async fn update_reminder_fire_times(
        &self,
        updates: &[(ReminderId, Timestamp, ReminderState)],
    ) -> Result<(), AppError>;
}

#[derive(Debug, Clone)]
pub struct StoredSessionRecord {
    pub id: SessionId,
    pub kind: SessionKind,
    pub name: String,
    pub created_at: Timestamp,
    pub last_seen_at: Timestamp,
    pub expires_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub password_epoch: i64,
}

impl StoredSessionRecord {
    pub fn to_info(&self, current: bool) -> SessionInfo {
        SessionInfo {
            id: self.id,
            name: self.name.clone(),
            kind: self.kind,
            created_at: self.created_at,
            last_seen_at: self.last_seen_at,
            expires_at: self.expires_at,
            current,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewSessionRecord {
    pub id: SessionId,
    pub token_hash: Vec<u8>,
    pub kind: SessionKind,
    pub name: String,
    pub platform: Option<String>,
    pub ip: Option<String>,
    pub created_at: Timestamp,
    pub expires_at: Option<Timestamp>,
    pub password_epoch: i64,
    pub current: bool,
}

#[async_trait]
pub trait SessionRepo: Send + Sync {
    async fn insert_session(&self, rec: &NewSessionRecord) -> Result<SessionInfo, AppError>;
    async fn find_session_by_token_hash(
        &self,
        token_hash: &[u8],
    ) -> Result<Option<StoredSessionRecord>, AppError>;
    async fn touch_session(
        &self,
        id: SessionId,
        last_seen_at: Timestamp,
        expires_at: Timestamp,
    ) -> Result<(), AppError>;
    async fn list_sessions(&self, current_id: SessionId) -> Result<Vec<SessionInfo>, AppError>;
    async fn rename_session(
        &self,
        id: SessionId,
        name: &str,
        current_id: SessionId,
    ) -> Result<SessionInfo, AppError>;
    async fn revoke_session(&self, id: SessionId, now: Timestamp) -> Result<(), AppError>;
    async fn password_epoch(&self) -> Result<i64, AppError>;
    async fn bump_password_epoch(&self) -> Result<i64, AppError>;
}

#[derive(Debug, Clone)]
pub struct StoredChannel {
    pub id: ChannelId,
    pub kind: ChannelType,
    pub name: String,
    pub enabled: bool,
    pub encrypted_config_json: String,
    pub session_id: Option<SessionId>,
    pub subscription_key: Option<String>,
    pub last_delivery: Option<LastDelivery>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct NewStoredChannel {
    pub id: ChannelId,
    pub kind: ChannelType,
    pub name: String,
    pub enabled: bool,
    pub encrypted_config_json: String,
    pub session_id: Option<SessionId>,
    pub subscription_key: Option<String>,
    pub now: Timestamp,
}

#[async_trait]
pub trait ChannelRepo: Send + Sync {
    async fn list_channels(&self) -> Result<Vec<StoredChannel>, AppError>;
    async fn get_channel(&self, id: ChannelId) -> Result<StoredChannel, AppError>;
    /// Narrow batch lookup for dispatch: loads only channel metadata & encrypted config without
    /// joining `last_delivery` across the `deliveries` table.
    async fn get_channels_for_dispatch(
        &self,
        ids: &[ChannelId],
    ) -> Result<HashMap<ChannelId, StoredChannel>, AppError>;
    async fn find_desktop_channel_by_session(
        &self,
        session_id: SessionId,
    ) -> Result<Option<StoredChannel>, AppError>;
    async fn list_disabled_legacy_desktop_channels(&self) -> Result<Vec<StoredChannel>, AppError>;
    async fn find_channel_by_subscription_key(
        &self,
        kind: ChannelType,
        subscription_key: &str,
    ) -> Result<Option<StoredChannel>, AppError>;
    /// Insert channel, returning `Ok(None)` when a unique subscription/session constraint
    /// is already satisfied by a concurrent writer.
    async fn insert_channel_if_absent(
        &self,
        rec: &NewStoredChannel,
    ) -> Result<Option<StoredChannel>, AppError>;
    /// Update channel metadata/config/key, optionally rebinding `session_id` (for desktop reuse).
    #[allow(clippy::too_many_arguments)]
    async fn update_channel(
        &self,
        id: ChannelId,
        name: &str,
        enabled: bool,
        encrypted_config_json: &str,
        subscription_key: Option<&str>,
        rebind_session: Option<SessionId>,
        now: Timestamp,
    ) -> Result<StoredChannel, AppError>;
    async fn set_channel_subscription_key(
        &self,
        id: ChannelId,
        subscription_key: &str,
    ) -> Result<(), AppError>;
    async fn delete_channel(&self, id: ChannelId) -> Result<(), AppError>;
    async fn disable_channel(&self, id: ChannelId, now: Timestamp) -> Result<(), AppError>;
    async fn disable_channel_if_config_matches(
        &self,
        id: ChannelId,
        expected_encrypted_config: &str,
        now: Timestamp,
    ) -> Result<bool, AppError>;
    async fn disable_desktop_channels_for_session(
        &self,
        session_id: SessionId,
        now: Timestamp,
    ) -> Result<(), AppError>;
    /// Disable desktop channels whose bound session is missing, revoked, expired, or behind
    /// `current_password_epoch`. Powered-off machines with valid sessions are never touched.
    async fn disable_desktop_channels_for_invalid_sessions(
        &self,
        now: Timestamp,
        current_password_epoch: i64,
    ) -> Result<u64, AppError>;
    async fn list_enabled_channel_ids(&self) -> Result<Vec<ChannelId>, AppError>;
}

#[derive(Debug, Clone)]
pub struct PendingReminderRow {
    pub id: ReminderId,
    pub item_id: ItemId,
    pub trigger: Trigger,
    pub fire_at: Timestamp,
    pub is_snooze: bool,
}

#[derive(Debug, Clone)]
pub struct ClaimedNotification {
    pub notification_id: NotificationId,
    pub item_id: ItemId,
    pub reminder_id: ReminderId,
    pub title: String,
    pub body: String,
    pub level: NotificationLevel,
    pub fire_at: Timestamp,
    pub next_attempt_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct DueDelivery {
    pub delivery_id: String,
    pub notification_id: NotificationId,
    pub item_id: Option<ItemId>,
    pub channel_id: ChannelId,
    pub title: String,
    pub body: String,
    pub level: NotificationLevel,
    pub fire_at: Timestamp,
    pub attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryTransition {
    pub state: DeliveryState,
    pub attempts: u32,
    pub next_attempt_at: Option<Timestamp>,
    pub last_error: Option<String>,
}

#[async_trait]
pub trait NotificationRepo: Send + Sync {
    async fn list_due_pending_reminders(
        &self,
        now: Timestamp,
        limit: u32,
    ) -> Result<Vec<PendingReminderRow>, AppError>;
    async fn set_reminder_state(
        &self,
        reminder_id: ReminderId,
        state: ReminderState,
    ) -> Result<(), AppError>;
    async fn claim_reminder_and_enqueue(
        &self,
        claim: &ClaimedNotification,
        channel_ids: &[ChannelId],
        now: Timestamp,
    ) -> Result<bool, AppError>;
    async fn next_pending_reminder_fire_at(&self) -> Result<Option<Timestamp>, AppError>;
    async fn next_due_delivery_at(&self) -> Result<Option<Timestamp>, AppError>;
    async fn collapse_queued_deliveries_for_channel(
        &self,
        channel_id: ChannelId,
        now: Timestamp,
    ) -> Result<u64, AppError>;
    async fn wake_queued_deliveries_for_channel(
        &self,
        channel_id: ChannelId,
        now: Timestamp,
    ) -> Result<u64, AppError>;
    async fn list_due_deliveries(
        &self,
        now: Timestamp,
        limit: u32,
    ) -> Result<Vec<DueDelivery>, AppError>;
    /// Conditionally update a queued delivery only if it is still `queued` with `expected_attempts`.
    /// Returns `Ok(true)` if updated, `Ok(false)` if another transition (e.g. `acked` or `expired`) won.
    async fn compare_and_update_delivery(
        &self,
        delivery_id: &str,
        expected_attempts: u32,
        transition: &DeliveryTransition,
        now: Timestamp,
    ) -> Result<bool, AppError>;
    async fn list_notifications(&self, limit: u32) -> Result<Vec<Notification>, AppError>;
    async fn ack_notification(
        &self,
        id: NotificationId,
        req: &AckRequest,
        now: Timestamp,
    ) -> Result<(), AppError>;
    async fn snooze_notification(
        &self,
        id: NotificationId,
        fire_at: Timestamp,
        now: Timestamp,
    ) -> Result<(ItemId, u64), AppError>;
    async fn schedule_followup_reminder(
        &self,
        item_id: ItemId,
        fire_at: Timestamp,
        now: Timestamp,
    ) -> Result<(), AppError>;
}

#[async_trait]
pub trait SettingsRepo: Send + Sync {
    async fn get_settings(&self, now: Timestamp) -> Result<Settings, AppError>;
    async fn save_settings(&self, settings: &Settings) -> Result<(), AppError>;
}

#[async_trait]
pub trait IdempotencyRepo: Send + Sync {
    async fn check_idempotency(
        &self,
        session_id: SessionId,
        key: &str,
        req_hash: &[u8],
        now: Timestamp,
    ) -> Result<IdempotencyHit, AppError>;
    async fn save_idempotency(
        &self,
        session_id: SessionId,
        key: &str,
        req_hash: &[u8],
        status: u16,
        body: &str,
        now: Timestamp,
    ) -> Result<(), AppError>;
}
