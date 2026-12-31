use crate::channel_codec::{
    channel_dedup_key, decrypt_stored_channel, desktop_legacy_label_matches,
    encrypt_channel_config, normalize_channel_config, normalize_new_channel,
    web_push_subscription_key,
};
use crate::clock::Clock;
use crate::error::AppError;
use crate::notify::{NotifyError, TestNotificationSender};
use crate::security::SecretBox;
use crate::store::traits::{ChannelRepo, NewStoredChannel, SessionRepo, StoredChannel};
use protocol::{
    Channel, ChannelConfig, ChannelId, ChannelTestResponse, ChannelType, NewChannel, PatchChannel,
    SessionId, validate_channel,
};
use std::collections::HashMap;
use std::sync::Arc;

pub struct ChannelService {
    channels: Arc<dyn ChannelRepo>,
    sessions: Arc<dyn SessionRepo>,
    clock: Arc<dyn Clock>,
    secret_box: SecretBox,
    test_sender: Arc<dyn TestNotificationSender>,
    vapid_public_key: String,
}

impl ChannelService {
    pub fn new(
        channels: Arc<dyn ChannelRepo>,
        sessions: Arc<dyn SessionRepo>,
        clock: Arc<dyn Clock>,
        secret_box: SecretBox,
        test_sender: Arc<dyn TestNotificationSender>,
        vapid_public_key: String,
    ) -> Self {
        Self {
            channels,
            sessions,
            clock,
            secret_box,
            test_sender,
            vapid_public_key,
        }
    }

    pub fn web_push_public_key(&self) -> String {
        self.vapid_public_key.clone()
    }

    /// Disable desktop channels whose bound session has been revoked, expired, or invalidated
    /// by a password rotation. Powered-off computers with valid unexpired sessions are untouched.
    pub async fn prune_stale_desktop_channels(&self) -> Result<u64, AppError> {
        let epoch = self.sessions.password_epoch().await?;
        self.channels
            .disable_desktop_channels_for_invalid_sessions(self.clock.now(), epoch)
            .await
    }

    pub async fn list_channels(&self) -> Result<Vec<Channel>, AppError> {
        let _ = self.prune_stale_desktop_channels().await;
        let rows = self.channels.list_channels().await?;
        rows.into_iter()
            .map(|r| decrypt_stored_channel(r, &self.secret_box))
            .collect()
    }

    pub async fn get_channel(&self, id: ChannelId) -> Result<Channel, AppError> {
        let row = self.channels.get_channel(id).await?;
        decrypt_stored_channel(row, &self.secret_box)
    }

    /// Backfill deterministic `subscription_key` values, disable stale desktop channels whose
    /// sessions are no longer valid, and prune duplicate channels left over from legacy DBs.
    ///
    /// Runs in `service` (where `SecretBox` decryption belongs per architecture boundaries).
    /// Returns the number of duplicate rows removed.
    pub async fn reconcile_channel_identities(&self) -> Result<usize, AppError> {
        let _ = self.prune_stale_desktop_channels().await;
        let rows = self.channels.list_channels().await?;
        let mut grouped: HashMap<(ChannelType, String), Vec<StoredChannel>> = HashMap::new();

        for row in rows {
            let stored_clone = row.clone();
            let decoded = match decrypt_stored_channel(row, &self.secret_box) {
                Ok(ch) => ch,
                Err(err) => {
                    tracing::warn!(
                        channel_id = %stored_clone.id,
                        error = %err,
                        "skipping channel with undecryptable config during dedup reconciliation"
                    );
                    continue;
                }
            };
            let Some(key) = channel_dedup_key(decoded.kind, &decoded.config) else {
                continue;
            };
            grouped
                .entry((decoded.kind, key))
                .or_default()
                .push(stored_clone);
        }

        let mut removed = 0usize;
        for ((kind, key), mut group) in grouped {
            // Pick the best surviving row: enabled first, then most recently updated, then newest.
            let winner_idx = group
                .iter()
                .enumerate()
                .max_by_key(|(idx, ch)| {
                    (
                        ch.enabled,
                        ch.updated_at.as_millisecond(),
                        ch.created_at.as_millisecond(),
                        ch.subscription_key.as_deref() == Some(key.as_str()),
                        *idx,
                    )
                })
                .map(|(idx, _)| idx)
                .unwrap_or(0);
            let winner = group.swap_remove(winner_idx);

            // Delete duplicates BEFORE assigning `subscription_key` on the winner so the unique
            // index `(type, subscription_key)` never collides with an older loser row.
            for loser in group {
                if let Err(err) = self.channels.delete_channel(loser.id).await {
                    tracing::warn!(
                        channel_id = %loser.id,
                        kind = ?kind,
                        error = %err,
                        "failed to remove duplicate channel during reconciliation"
                    );
                } else {
                    removed += 1;
                }
            }

            if winner.subscription_key.as_deref() != Some(key.as_str()) {
                self.channels
                    .set_channel_subscription_key(winner.id, &key)
                    .await?;
            }
        }

        Ok(removed)
    }

    pub async fn create_channel(
        &self,
        mut input: NewChannel,
        session_id: SessionId,
    ) -> Result<Channel, AppError> {
        normalize_new_channel(&mut input);
        validate_channel(&input)?;

        let dedup_key = channel_dedup_key(input.kind, &input.config);

        if input.kind == ChannelType::Desktop {
            return self
                .upsert_desktop_channel(&input, session_id, dedup_key)
                .await;
        }

        // Validated Bark / WebPush / Webhook channels always produce a deterministic dedup key.
        let key = dedup_key.ok_or_else(|| {
            AppError::Internal("validated non-desktop channel missing dedup key".into())
        })?;

        // 1. Primary lookup by canonical dedup key (`device_id` for upgraded WebPush, or target hash).
        if let Some(existing) = self
            .channels
            .find_channel_by_subscription_key(input.kind, &key)
            .await?
        {
            return self
                .update_existing_channel(existing.id, &input, Some(&key), None)
                .await;
        }

        // 2. Seamless WebPush upgrade: if a PWA begins sending `device_id` for an endpoint that
        // was previously registered under a legacy endpoint-only hash, upgrade that row in place
        // instead of creating a duplicate channel.
        if input.kind == ChannelType::WebPush
            && let ChannelConfig::WebPush(ref wp) = input.config
            && wp.device_id.is_some()
        {
            let legacy_ep_key = web_push_subscription_key(&wp.endpoint);
            if legacy_ep_key != key
                && let Some(existing) = self
                    .channels
                    .find_channel_by_subscription_key(ChannelType::WebPush, &legacy_ep_key)
                    .await?
            {
                return self
                    .update_existing_channel(existing.id, &input, Some(&key), None)
                    .await;
            }
        }

        let now = self.clock.now();
        let id = ChannelId::new();
        let enc_cfg =
            encrypt_channel_config(&input.config, id.to_string().as_bytes(), &self.secret_box)?;
        match self
            .channels
            .insert_channel_if_absent(&NewStoredChannel {
                id,
                kind: input.kind,
                name: input.name.clone(),
                enabled: input.enabled,
                encrypted_config_json: enc_cfg,
                session_id: None,
                subscription_key: Some(key.clone()),
                now,
            })
            .await?
        {
            Some(stored) => decrypt_stored_channel(stored, &self.secret_box),
            None => {
                // Concurrent registration won the unique index race: update the winning row.
                let winner = self
                    .channels
                    .find_channel_by_subscription_key(input.kind, &key)
                    .await?
                    .ok_or_else(|| {
                        AppError::Internal("concurrent channel registration vanished".into())
                    })?;
                self.update_existing_channel(winner.id, &input, Some(&key), None)
                    .await
            }
        }
    }

    async fn upsert_desktop_channel(
        &self,
        input: &NewChannel,
        session_id: SessionId,
        dedup_key: Option<String>,
    ) -> Result<Channel, AppError> {
        let _ = self.prune_stale_desktop_channels().await;

        // 1. Same session already owns a desktop channel -> update in place.
        if let Some(existing) = self
            .channels
            .find_desktop_channel_by_session(session_id)
            .await?
        {
            return self
                .update_existing_channel(existing.id, input, dedup_key.as_deref(), None)
                .await;
        }

        // 2. Persistent `device_id` matches this exact desktop installation -> rebind to new session.
        if let Some(ref key) = dedup_key
            && let Some(existing) = self
                .channels
                .find_channel_by_subscription_key(ChannelType::Desktop, key)
                .await?
        {
            return self
                .update_existing_channel(existing.id, input, Some(key.as_str()), Some(session_id))
                .await;
        }

        // 3. Legacy fallback (no `device_id` yet, or first login after upgrading to `device_id`):
        // ONLY rebind a *disabled* legacy desktop channel matching `(platform, name)` so a live
        // peer machine sharing the same hostname is never hijacked.
        let incoming_platform = match &input.config {
            ChannelConfig::Desktop(d) => d.platform.as_deref(),
            _ => None,
        };
        let disabled_legacy = self.channels.list_disabled_legacy_desktop_channels().await?;
        for row in disabled_legacy {
            if let Ok(decoded) = decrypt_stored_channel(row, &self.secret_box) {
                let row_platform = match &decoded.config {
                    ChannelConfig::Desktop(d) => d.platform.as_deref(),
                    _ => None,
                };
                if desktop_legacy_label_matches(
                    &decoded.name,
                    row_platform,
                    &input.name,
                    incoming_platform,
                ) {
                    return self
                        .update_existing_channel(
                            decoded.id,
                            input,
                            dedup_key.as_deref(),
                            Some(session_id),
                        )
                        .await;
                }
            }
        }

        let now = self.clock.now();
        let id = ChannelId::new();
        let enc_cfg =
            encrypt_channel_config(&input.config, id.to_string().as_bytes(), &self.secret_box)?;
        match self
            .channels
            .insert_channel_if_absent(&NewStoredChannel {
                id,
                kind: input.kind,
                name: input.name.clone(),
                enabled: input.enabled,
                encrypted_config_json: enc_cfg,
                session_id: Some(session_id),
                subscription_key: dedup_key.clone(),
                now,
            })
            .await?
        {
            Some(stored) => decrypt_stored_channel(stored, &self.secret_box),
            None => {
                if let Some(winner) = self
                    .channels
                    .find_desktop_channel_by_session(session_id)
                    .await?
                {
                    return self
                        .update_existing_channel(winner.id, input, dedup_key.as_deref(), None)
                        .await;
                }
                if let Some(ref key) = dedup_key
                    && let Some(winner) = self
                        .channels
                        .find_channel_by_subscription_key(ChannelType::Desktop, key)
                        .await?
                {
                    return self
                        .update_existing_channel(
                            winner.id,
                            input,
                            Some(key.as_str()),
                            Some(session_id),
                        )
                        .await;
                }
                Err(AppError::Internal(
                    "concurrent desktop channel registration vanished".into(),
                ))
            }
        }
    }

    async fn update_existing_channel(
        &self,
        existing_id: ChannelId,
        input: &NewChannel,
        subscription_key: Option<&str>,
        rebind_session: Option<SessionId>,
    ) -> Result<Channel, AppError> {
        let now = self.clock.now();
        let enc_cfg = encrypt_channel_config(
            &input.config,
            existing_id.to_string().as_bytes(),
            &self.secret_box,
        )?;
        let stored = self
            .channels
            .update_channel(
                existing_id,
                &input.name,
                input.enabled,
                &enc_cfg,
                subscription_key,
                rebind_session,
                now,
            )
            .await?;
        decrypt_stored_channel(stored, &self.secret_box)
    }

    pub async fn patch_channel(
        &self,
        id: ChannelId,
        patch: PatchChannel,
    ) -> Result<Channel, AppError> {
        let current = self.get_channel(id).await?;
        let new_name = patch.name.unwrap_or(current.name).trim().to_string();
        let new_enabled = patch.enabled.unwrap_or(current.enabled);
        let mut new_config = match patch.config {
            Some(incoming) => merge_channel_config(current.kind, current.config, incoming)?,
            None => current.config,
        };
        normalize_channel_config(&mut new_config);

        validate_channel(&NewChannel {
            kind: current.kind,
            name: new_name.clone(),
            enabled: new_enabled,
            config: new_config.clone(),
        })?;

        let dedup_key = channel_dedup_key(current.kind, &new_config);
        let now = self.clock.now();
        let enc_cfg =
            encrypt_channel_config(&new_config, id.to_string().as_bytes(), &self.secret_box)?;
        let stored = self
            .channels
            .update_channel(
                id,
                &new_name,
                new_enabled,
                &enc_cfg,
                dedup_key.as_deref(),
                None,
                now,
            )
            .await?;
        decrypt_stored_channel(stored, &self.secret_box)
    }

    pub async fn delete_channel(&self, id: ChannelId) -> Result<(), AppError> {
        self.channels.delete_channel(id).await
    }

    pub async fn test_channel(&self, id: ChannelId) -> Result<ChannelTestResponse, AppError> {
        let stored = self.channels.get_channel(id).await?;
        let encrypted_config_snapshot = stored.encrypted_config_json.clone();
        let ch = decrypt_stored_channel(stored, &self.secret_box)?;
        match self.test_sender.send_test(ch).await {
            Ok(latency_ms) => Ok(ChannelTestResponse {
                ok: true,
                latency_ms,
            }),
            Err(NotifyError::SubscriptionExpired(msg)) => {
                // Only disable if the stored subscription config still matches the tested version,
                // preventing an old 410 test response from disabling a freshly renewed subscription.
                let _ = self
                    .channels
                    .disable_channel_if_config_matches(
                        id,
                        &encrypted_config_snapshot,
                        self.clock.now(),
                    )
                    .await;
                Err(AppError::UpstreamFailed(msg))
            }
            Err(NotifyError::Permanent(msg) | NotifyError::Transient(msg)) => {
                Err(AppError::UpstreamFailed(msg))
            }
        }
    }
}

fn is_redacted_or_empty(val: &str) -> bool {
    let trimmed = val.trim();
    trimmed.is_empty() || trimmed == "****" || trimmed.contains('…')
}

fn merge_channel_config(
    expected_kind: ChannelType,
    current: ChannelConfig,
    incoming: ChannelConfig,
) -> Result<ChannelConfig, AppError> {
    match (expected_kind, current, incoming) {
        (ChannelType::Bark, ChannelConfig::Bark(cur), ChannelConfig::Bark(mut inc)) => {
            if is_redacted_or_empty(&inc.device_key) {
                inc.device_key = cur.device_key;
            }
            if let Some(inc_enc) = &mut inc.encryption
                && is_redacted_or_empty(&inc_enc.key)
                && let Some(cur_enc) = &cur.encryption
            {
                inc_enc.key = cur_enc.key.clone();
            }
            Ok(ChannelConfig::Bark(inc))
        }
        (ChannelType::Webhook, ChannelConfig::Webhook(cur), ChannelConfig::Webhook(mut inc)) => {
            match &mut inc.secret {
                Some(sec) if is_redacted_or_empty(sec) => inc.secret = cur.secret,
                None => inc.secret = cur.secret,
                Some(_) => {}
            }
            Ok(ChannelConfig::Webhook(inc))
        }
        (ChannelType::WebPush, ChannelConfig::WebPush(cur), ChannelConfig::WebPush(mut inc)) => {
            if is_redacted_or_empty(&inc.p256dh) {
                inc.p256dh = cur.p256dh;
            }
            if is_redacted_or_empty(&inc.auth) {
                inc.auth = cur.auth;
            }
            if inc.device_id.is_none() {
                inc.device_id = cur.device_id;
            }
            Ok(ChannelConfig::WebPush(inc))
        }
        (ChannelType::Desktop, ChannelConfig::Desktop(cur), ChannelConfig::Desktop(mut inc)) => {
            if inc.device_id.is_none() {
                inc.device_id = cur.device_id;
            }
            Ok(ChannelConfig::Desktop(inc))
        }
        _ => Err(AppError::BadRequest("不允许修改已有通道的类型".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use crate::store::traits::{NewSessionRecord, StoredChannel, StoredSessionRecord};
    use async_trait::async_trait;
    use protocol::{
        BarkConfig, DesktopConfig, NotificationLevel, SessionInfo, Timestamp, WebPushConfig,
        WebhookConfig,
    };
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct StubSessionRepo;

    #[async_trait]
    impl SessionRepo for StubSessionRepo {
        async fn insert_session(&self, _: &NewSessionRecord) -> Result<SessionInfo, AppError> {
            unreachable!()
        }
        async fn find_session_by_token_hash(
            &self,
            _: &[u8],
        ) -> Result<Option<StoredSessionRecord>, AppError> {
            Ok(None)
        }
        async fn touch_session(&self, _: SessionId, _: Timestamp, _: Timestamp) -> Result<(), AppError> {
            Ok(())
        }
        async fn list_sessions(&self, _: SessionId) -> Result<Vec<SessionInfo>, AppError> {
            Ok(vec![])
        }
        async fn rename_session(
            &self,
            _: SessionId,
            _: &str,
            _: SessionId,
        ) -> Result<SessionInfo, AppError> {
            unreachable!()
        }
        async fn revoke_session(&self, _: SessionId, _: Timestamp) -> Result<(), AppError> {
            Ok(())
        }
        async fn password_epoch(&self) -> Result<i64, AppError> {
            Ok(1)
        }
        async fn bump_password_epoch(&self) -> Result<i64, AppError> {
            Ok(2)
        }
    }

    struct FakeTestSender {
        outcome: Mutex<Result<u64, NotifyError>>,
    }

    #[async_trait]
    impl TestNotificationSender for FakeTestSender {
        async fn send_test(&self, _channel: Channel) -> Result<u64, NotifyError> {
            self.outcome.lock().unwrap().clone()
        }
    }

    #[derive(Default)]
    struct InMemoryChannelRepo {
        by_id: Mutex<HashMap<ChannelId, StoredChannel>>,
        sub_keys: Mutex<HashMap<(ChannelType, String), ChannelId>>,
        cas_disabled: Mutex<Vec<(ChannelId, String)>>,
    }

    #[async_trait]
    impl ChannelRepo for InMemoryChannelRepo {
        async fn list_channels(&self) -> Result<Vec<StoredChannel>, AppError> {
            let mut list: Vec<StoredChannel> = self.by_id.lock().unwrap().values().cloned().collect();
            list.sort_by_key(|c| c.created_at.as_millisecond());
            Ok(list)
        }
        async fn get_channel(&self, id: ChannelId) -> Result<StoredChannel, AppError> {
            self.by_id
                .lock()
                .unwrap()
                .get(&id)
                .cloned()
                .ok_or_else(|| AppError::NotFound("通道不存在".into()))
        }
        async fn get_channels_for_dispatch(
            &self,
            ids: &[ChannelId],
        ) -> Result<HashMap<ChannelId, StoredChannel>, AppError> {
            let guard = self.by_id.lock().unwrap();
            Ok(ids
                .iter()
                .filter_map(|id| guard.get(id).cloned().map(|c| (*id, c)))
                .collect())
        }
        async fn find_desktop_channel_by_session(
            &self,
            session_id: SessionId,
        ) -> Result<Option<StoredChannel>, AppError> {
            Ok(self
                .by_id
                .lock()
                .unwrap()
                .values()
                .find(|c| c.kind == ChannelType::Desktop && c.session_id == Some(session_id))
                .cloned())
        }
        async fn list_disabled_legacy_desktop_channels(&self) -> Result<Vec<StoredChannel>, AppError> {
            let mut list: Vec<StoredChannel> = self
                .by_id
                .lock()
                .unwrap()
                .values()
                .filter(|c| {
                    c.kind == ChannelType::Desktop && !c.enabled && c.subscription_key.is_none()
                })
                .cloned()
                .collect();
            list.sort_by_key(|c| std::cmp::Reverse(c.updated_at.as_millisecond()));
            Ok(list)
        }
        async fn find_channel_by_subscription_key(
            &self,
            kind: ChannelType,
            subscription_key: &str,
        ) -> Result<Option<StoredChannel>, AppError> {
            let id = self
                .sub_keys
                .lock()
                .unwrap()
                .get(&(kind, subscription_key.to_string()))
                .copied();
            Ok(id.and_then(|cid| self.by_id.lock().unwrap().get(&cid).cloned()))
        }
        async fn insert_channel_if_absent(
            &self,
            rec: &NewStoredChannel,
        ) -> Result<Option<StoredChannel>, AppError> {
            if let Some(k) = &rec.subscription_key
                && self
                    .sub_keys
                    .lock()
                    .unwrap()
                    .contains_key(&(rec.kind, k.clone()))
            {
                return Ok(None);
            }
            let ch = StoredChannel {
                id: rec.id,
                kind: rec.kind,
                name: rec.name.clone(),
                enabled: rec.enabled,
                encrypted_config_json: rec.encrypted_config_json.clone(),
                session_id: rec.session_id,
                subscription_key: rec.subscription_key.clone(),
                last_delivery: None,
                created_at: rec.now,
                updated_at: rec.now,
            };
            self.by_id.lock().unwrap().insert(rec.id, ch.clone());
            if let Some(k) = &rec.subscription_key {
                self.sub_keys
                    .lock()
                    .unwrap()
                    .insert((rec.kind, k.clone()), rec.id);
            }
            Ok(Some(ch))
        }
        async fn update_channel(
            &self,
            id: ChannelId,
            name: &str,
            enabled: bool,
            encrypted_config_json: &str,
            subscription_key: Option<&str>,
            rebind_session: Option<SessionId>,
            now: Timestamp,
        ) -> Result<StoredChannel, AppError> {
            let mut guard = self.by_id.lock().unwrap();
            let ch = guard
                .get_mut(&id)
                .ok_or_else(|| AppError::NotFound("通道不存在".into()))?;
            let mut keys = self.sub_keys.lock().unwrap();
            if let Some(old_k) = &ch.subscription_key {
                keys.remove(&(ch.kind, old_k.clone()));
            }
            if let Some(new_k) = subscription_key {
                if let Some(&other) = keys.get(&(ch.kind, new_k.to_string()))
                    && other != id
                {
                    return Err(AppError::BadRequest("已存在相同目标的通知通道".into()));
                }
                keys.insert((ch.kind, new_k.to_string()), id);
            }
            ch.name = name.to_string();
            ch.enabled = enabled;
            ch.encrypted_config_json = encrypted_config_json.to_string();
            ch.subscription_key = subscription_key.map(str::to_string);
            if let Some(sid) = rebind_session {
                ch.session_id = Some(sid);
            }
            ch.updated_at = now;
            Ok(ch.clone())
        }
        async fn set_channel_subscription_key(
            &self,
            id: ChannelId,
            subscription_key: &str,
        ) -> Result<(), AppError> {
            let mut guard = self.by_id.lock().unwrap();
            if let Some(ch) = guard.get_mut(&id) {
                ch.subscription_key = Some(subscription_key.to_string());
                self.sub_keys
                    .lock()
                    .unwrap()
                    .insert((ch.kind, subscription_key.to_string()), id);
            }
            Ok(())
        }
        async fn delete_channel(&self, id: ChannelId) -> Result<(), AppError> {
            if let Some(removed) = self.by_id.lock().unwrap().remove(&id)
                && let Some(k) = removed.subscription_key
            {
                self.sub_keys.lock().unwrap().remove(&(removed.kind, k));
            }
            Ok(())
        }
        async fn disable_channel(&self, _id: ChannelId, _now: Timestamp) -> Result<(), AppError> {
            Ok(())
        }
        async fn disable_channel_if_config_matches(
            &self,
            id: ChannelId,
            expected_encrypted_config: &str,
            _now: Timestamp,
        ) -> Result<bool, AppError> {
            let mut guard = self.by_id.lock().unwrap();
            if let Some(ch) = guard.get_mut(&id)
                && ch.encrypted_config_json == expected_encrypted_config
            {
                ch.enabled = false;
                self.cas_disabled
                    .lock()
                    .unwrap()
                    .push((id, expected_encrypted_config.to_string()));
                return Ok(true);
            }
            Ok(false)
        }
        async fn disable_desktop_channels_for_session(
            &self,
            session_id: SessionId,
            _now: Timestamp,
        ) -> Result<(), AppError> {
            for ch in self.by_id.lock().unwrap().values_mut() {
                if ch.kind == ChannelType::Desktop && ch.session_id == Some(session_id) {
                    ch.enabled = false;
                }
            }
            Ok(())
        }
        async fn disable_desktop_channels_for_invalid_sessions(
            &self,
            _now: Timestamp,
            _epoch: i64,
        ) -> Result<u64, AppError> {
            Ok(0)
        }
        async fn list_enabled_channel_ids(&self) -> Result<Vec<ChannelId>, AppError> {
            Ok(vec![])
        }
    }

    #[test]
    fn merge_channel_config_preserves_redacted_secrets() {
        let cur = ChannelConfig::Bark(BarkConfig {
            server: "https://api.day.app".into(),
            device_key: "real-secret-device-key".into(),
            level: NotificationLevel::Active,
            sound: None,
            group: None,
            icon: None,
            encryption: None,
        });
        let inc = ChannelConfig::Bark(BarkConfig {
            server: "https://api.day.app".into(),
            device_key: "real…-key".into(),
            level: NotificationLevel::TimeSensitive,
            sound: Some("minuet".into()),
            group: Some("oDoT".into()),
            icon: None,
            encryption: None,
        });
        let merged = merge_channel_config(ChannelType::Bark, cur, inc).unwrap();
        let ChannelConfig::Bark(b) = merged else {
            panic!("expected bark");
        };
        assert_eq!(b.device_key, "real-secret-device-key");
        assert_eq!(b.level, NotificationLevel::TimeSensitive);

        let bad = merge_channel_config(
            ChannelType::Bark,
            ChannelConfig::Bark(BarkConfig {
                server: "https://api.day.app".into(),
                device_key: "k".into(),
                level: NotificationLevel::Active,
                sound: None,
                group: None,
                icon: None,
                encryption: None,
            }),
            ChannelConfig::Webhook(WebhookConfig {
                url: "https://example.com/hook".into(),
                secret: None,
            }),
        );
        assert!(bad.is_err());
    }

    #[tokio::test]
    async fn test_channel_uses_injected_sender_and_config_matched_disable_on_410() {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        let repo = Arc::new(InMemoryChannelRepo::default());
        let sender = Arc::new(FakeTestSender {
            outcome: Mutex::new(Err(NotifyError::SubscriptionExpired("HTTP 410".into()))),
        });
        let svc = ChannelService::new(
            repo.clone(),
            Arc::new(StubSessionRepo),
            Arc::new(MockClock::new(now)),
            SecretBox::from_bytes([7u8; 32]),
            sender,
            "pub".into(),
        );

        let ch = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::WebPush,
                    name: "iPhone".into(),
                    enabled: true,
                    config: ChannelConfig::WebPush(WebPushConfig {
                        endpoint: "https://web.push.apple.com/sub-abc".into(),
                        p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
                        auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
                        device_id: Some("pwa-dev-1".into()),
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();

        let err = svc.test_channel(ch.id).await.unwrap_err();
        assert!(matches!(err, AppError::UpstreamFailed(_)));
        assert_eq!(repo.cas_disabled.lock().unwrap().len(), 1);
        assert!(!repo.get_channel(ch.id).await.unwrap().enabled);
    }

    #[tokio::test]
    async fn deduplicates_bark_webhook_webpush_device_id_and_desktop_safely() {
        let now: Timestamp = "2026-12-31T10:00:00+08:00".parse().unwrap();
        let repo = Arc::new(InMemoryChannelRepo::default());
        let sender = Arc::new(FakeTestSender {
            outcome: Mutex::new(Ok(12)),
        });
        let sb = SecretBox::from_bytes([9u8; 32]);
        let svc = ChannelService::new(
            repo.clone(),
            Arc::new(StubSessionRepo),
            Arc::new(MockClock::new(now)),
            sb.clone(),
            sender,
            "pub".into(),
        );

        // 1. Bark upsert normalizes server & device_key and keeps a single channel.
        let b1 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Bark,
                    name: "iPhone 1".into(),
                    enabled: true,
                    config: ChannelConfig::Bark(BarkConfig {
                        server: "HTTPS://API.DAY.APP/".into(),
                        device_key: " /MyKey123/ ".into(),
                        level: NotificationLevel::Active,
                        sound: None,
                        group: None,
                        icon: None,
                        encryption: None,
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();
        let b2 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Bark,
                    name: "iPhone 主力机".into(),
                    enabled: true,
                    config: ChannelConfig::Bark(BarkConfig {
                        server: "https://api.day.app".into(),
                        device_key: "MyKey123".into(),
                        level: NotificationLevel::TimeSensitive,
                        sound: Some("minuet".into()),
                        group: None,
                        icon: None,
                        encryption: None,
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();
        assert_eq!(b1.id, b2.id);
        assert_eq!(b2.name, "iPhone 主力机");

        // 2. Webhook upsert deduplicates identical normalized URLs.
        let w1 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Webhook,
                    name: "Hook A".into(),
                    enabled: true,
                    config: ChannelConfig::Webhook(WebhookConfig {
                        url: "https://Hooks.Example.com/notify/".into(),
                        secret: None,
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();
        let w2 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Webhook,
                    name: "Hook B".into(),
                    enabled: true,
                    config: ChannelConfig::Webhook(WebhookConfig {
                        url: "https://hooks.example.com/notify".into(),
                        secret: Some("sec".into()),
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();
        assert_eq!(w1.id, w2.id);
        assert_eq!(w2.name, "Hook B");

        // 3. WebPush: legacy endpoint upgrades in-place when PWA starts sending `device_id`,
        // and subsequent endpoint rotation under the same `device_id` updates the same row.
        let wp_legacy = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::WebPush,
                    name: "我的 iPhone".into(),
                    enabled: true,
                    config: ChannelConfig::WebPush(WebPushConfig {
                        endpoint: "https://web.push.apple.com/ep-1".into(),
                        p256dh: "k1".into(),
                        auth: "a1".into(),
                        device_id: None,
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();
        let wp_upgraded = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::WebPush,
                    name: "我的 iPhone".into(),
                    enabled: true,
                    config: ChannelConfig::WebPush(WebPushConfig {
                        endpoint: "https://web.push.apple.com/ep-1".into(),
                        p256dh: "k1".into(),
                        auth: "a1".into(),
                        device_id: Some("pwa-uuid-42".into()),
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();
        assert_eq!(wp_legacy.id, wp_upgraded.id);
        let wp_rotated = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::WebPush,
                    name: "iPhone 16".into(),
                    enabled: true,
                    config: ChannelConfig::WebPush(WebPushConfig {
                        endpoint: "https://web.push.apple.com/ep-2-rotated".into(),
                        p256dh: "k2".into(),
                        auth: "a2".into(),
                        device_id: Some("pwa-uuid-42".into()),
                    }),
                },
                SessionId::new(),
            )
            .await
            .unwrap();
        assert_eq!(wp_legacy.id, wp_rotated.id);
        assert_eq!(wp_rotated.name, "iPhone 16");

        // 4. Desktop with `device_id`: rebinds across sessions even when renamed; two distinct
        // machines with the same hostname but different `device_id` never hijack each other.
        let s1 = SessionId::new();
        let s2 = SessionId::new();
        let s3 = SessionId::new();
        let d_pc1 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Desktop,
                    name: "Windows-PC".into(),
                    enabled: true,
                    config: ChannelConfig::Desktop(DesktopConfig {
                        platform: Some("windows".into()),
                        device_id: Some("pc-1".into()),
                    }),
                },
                s1,
            )
            .await
            .unwrap();
        let d_pc1_relogin = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Desktop,
                    name: "My-Workstation".into(),
                    enabled: true,
                    config: ChannelConfig::Desktop(DesktopConfig {
                        platform: Some("windows".into()),
                        device_id: Some("pc-1".into()),
                    }),
                },
                s2,
            )
            .await
            .unwrap();
        assert_eq!(d_pc1.id, d_pc1_relogin.id);
        assert_eq!(d_pc1_relogin.session_id, Some(s2));

        let d_pc2 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Desktop,
                    name: "My-Workstation".into(),
                    enabled: true,
                    config: ChannelConfig::Desktop(DesktopConfig {
                        platform: Some("windows".into()),
                        device_id: Some("pc-2".into()),
                    }),
                },
                s3,
            )
            .await
            .unwrap();
        assert_ne!(d_pc1.id, d_pc2.id, "distinct device_id must never hijack live peer");

        // 5. Legacy desktop without `device_id`: never hijacks an online peer with same name,
        // but DOES rebind once that legacy row is disabled.
        let ls1 = SessionId::new();
        let ls2 = SessionId::new();
        let ls3 = SessionId::new();
        let ld1 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Desktop,
                    name: "Legacy-PC".into(),
                    enabled: true,
                    config: ChannelConfig::Desktop(DesktopConfig {
                        platform: Some("windows".into()),
                        device_id: None,
                    }),
                },
                ls1,
            )
            .await
            .unwrap();
        let ld2 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Desktop,
                    name: "Legacy-PC".into(),
                    enabled: true,
                    config: ChannelConfig::Desktop(DesktopConfig {
                        platform: Some("windows".into()),
                        device_id: None,
                    }),
                },
                ls2,
            )
            .await
            .unwrap();
        assert_ne!(ld1.id, ld2.id, "active legacy desktop channel must not be hijacked");

        repo.disable_desktop_channels_for_session(ls1, now)
            .await
            .unwrap();
        let ld3 = svc
            .create_channel(
                NewChannel {
                    kind: ChannelType::Desktop,
                    name: "Legacy-PC".into(),
                    enabled: true,
                    config: ChannelConfig::Desktop(DesktopConfig {
                        platform: Some("windows".into()),
                        device_id: None,
                    }),
                },
                ls3,
            )
            .await
            .unwrap();
        assert_eq!(ld3.id, ld1.id, "disabled legacy desktop row must be reused on re-login");

        // 6. Legacy unkeyed duplicate Bark rows are pruned by `reconcile_channel_identities`.
        let legacy_id = ChannelId::new();
        let legacy_cfg = encrypt_channel_config(
            &ChannelConfig::Bark(BarkConfig {
                server: "https://api.day.app".into(),
                device_key: "MyKey123".into(),
                level: NotificationLevel::Active,
                sound: None,
                group: None,
                icon: None,
                encryption: None,
            }),
            legacy_id.to_string().as_bytes(),
            &sb,
        )
        .unwrap();
        repo.insert_channel_if_absent(&NewStoredChannel {
            id: legacy_id,
            kind: ChannelType::Bark,
            name: "Legacy Dup".into(),
            enabled: false,
            encrypted_config_json: legacy_cfg,
            session_id: None,
            subscription_key: None,
            now,
        })
        .await
        .unwrap();
        let before = svc.list_channels().await.unwrap().len();
        let removed = svc.reconcile_channel_identities().await.unwrap();
        assert_eq!(removed, 1);
        assert_eq!(svc.list_channels().await.unwrap().len(), before - 1);
    }
}
