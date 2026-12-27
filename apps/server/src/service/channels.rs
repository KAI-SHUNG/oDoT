use crate::channel_codec::{
    decrypt_stored_channel, encrypt_channel_config, web_push_subscription_key,
};
use crate::clock::Clock;
use crate::error::AppError;
use crate::notify::{NotifyError, TestNotificationSender};
use crate::security::SecretBox;
use crate::store::traits::{ChannelRepo, NewStoredChannel};
use protocol::{
    Channel, ChannelConfig, ChannelId, ChannelTestResponse, ChannelType, NewChannel, PatchChannel,
    SessionId, validate_channel,
};
use std::sync::Arc;

pub struct ChannelService {
    channels: Arc<dyn ChannelRepo>,
    clock: Arc<dyn Clock>,
    secret_box: SecretBox,
    test_sender: Arc<dyn TestNotificationSender>,
    vapid_public_key: String,
}

impl ChannelService {
    pub fn new(
        channels: Arc<dyn ChannelRepo>,
        clock: Arc<dyn Clock>,
        secret_box: SecretBox,
        test_sender: Arc<dyn TestNotificationSender>,
        vapid_public_key: String,
    ) -> Self {
        Self {
            channels,
            clock,
            secret_box,
            test_sender,
            vapid_public_key,
        }
    }

    pub fn web_push_public_key(&self) -> String {
        self.vapid_public_key.clone()
    }

    pub async fn list_channels(&self) -> Result<Vec<Channel>, AppError> {
        let rows = self.channels.list_channels().await?;
        rows.into_iter()
            .map(|r| decrypt_stored_channel(r, &self.secret_box))
            .collect()
    }

    pub async fn get_channel(&self, id: ChannelId) -> Result<Channel, AppError> {
        let row = self.channels.get_channel(id).await?;
        decrypt_stored_channel(row, &self.secret_box)
    }

    pub async fn create_channel(
        &self,
        input: NewChannel,
        session_id: SessionId,
    ) -> Result<Channel, AppError> {
        validate_channel(&input)?;

        // Indexed, race-safe idempotent upsert for Web Push subscriptions by endpoint identity hash.
        if input.kind == ChannelType::WebPush
            && let ChannelConfig::WebPush(ref incoming_wp) = input.config
        {
            let sub_key = web_push_subscription_key(&incoming_wp.endpoint);
            if let Some(existing) = self
                .channels
                .find_web_push_channel_by_subscription_key(&sub_key)
                .await?
            {
                return self.update_existing_channel(existing.id, &input).await;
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
                    subscription_key: Some(sub_key.clone()),
                    now,
                })
                .await?
            {
                Some(stored) => return decrypt_stored_channel(stored, &self.secret_box),
                None => {
                    // Concurrent registration won the unique index race: update the winning row.
                    if let Some(winner) = self
                        .channels
                        .find_web_push_channel_by_subscription_key(&sub_key)
                        .await?
                    {
                        return self.update_existing_channel(winner.id, &input).await;
                    }
                    return Err(AppError::Internal(
                        "concurrent web_push channel registration vanished".into(),
                    ));
                }
            }
        }

        let bound_session = if input.kind == ChannelType::Desktop {
            if let Some(existing) = self
                .channels
                .find_desktop_channel_by_session(session_id)
                .await?
            {
                return decrypt_stored_channel(existing, &self.secret_box);
            }
            Some(session_id)
        } else {
            None
        };

        let now = self.clock.now();
        let id = ChannelId::new();
        let enc_cfg =
            encrypt_channel_config(&input.config, id.to_string().as_bytes(), &self.secret_box)?;
        if let Some(sid) = bound_session {
            return match self
                .channels
                .insert_channel_if_absent(&NewStoredChannel {
                    id,
                    kind: input.kind,
                    name: input.name,
                    enabled: input.enabled,
                    encrypted_config_json: enc_cfg,
                    session_id: Some(sid),
                    subscription_key: None,
                    now,
                })
                .await?
            {
                Some(stored) => decrypt_stored_channel(stored, &self.secret_box),
                None => {
                    let winner = self
                        .channels
                        .find_desktop_channel_by_session(sid)
                        .await?
                        .ok_or_else(|| {
                            AppError::Internal("concurrent desktop channel vanished".into())
                        })?;
                    decrypt_stored_channel(winner, &self.secret_box)
                }
            };
        }

        let stored = self
            .channels
            .insert_channel(&NewStoredChannel {
                id,
                kind: input.kind,
                name: input.name,
                enabled: input.enabled,
                encrypted_config_json: enc_cfg,
                session_id: None,
                subscription_key: None,
                now,
            })
            .await?;
        decrypt_stored_channel(stored, &self.secret_box)
    }

    async fn update_existing_channel(
        &self,
        existing_id: ChannelId,
        input: &NewChannel,
    ) -> Result<Channel, AppError> {
        let now = self.clock.now();
        let enc_cfg = encrypt_channel_config(
            &input.config,
            existing_id.to_string().as_bytes(),
            &self.secret_box,
        )?;
        let stored = self
            .channels
            .update_channel(existing_id, &input.name, input.enabled, &enc_cfg, now)
            .await?;
        decrypt_stored_channel(stored, &self.secret_box)
    }

    pub async fn patch_channel(
        &self,
        id: ChannelId,
        patch: PatchChannel,
    ) -> Result<Channel, AppError> {
        let current = self.get_channel(id).await?;
        let new_name = patch.name.unwrap_or(current.name);
        let new_enabled = patch.enabled.unwrap_or(current.enabled);
        let new_config = match patch.config {
            Some(incoming) => merge_channel_config(current.kind, current.config, incoming)?,
            None => current.config,
        };

        validate_channel(&NewChannel {
            kind: current.kind,
            name: new_name.clone(),
            enabled: new_enabled,
            config: new_config.clone(),
        })?;

        let now = self.clock.now();
        let enc_cfg =
            encrypt_channel_config(&new_config, id.to_string().as_bytes(), &self.secret_box)?;
        let stored = self
            .channels
            .update_channel(id, &new_name, new_enabled, &enc_cfg, now)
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
            Ok(ChannelConfig::WebPush(inc))
        }
        (ChannelType::Desktop, ChannelConfig::Desktop(_), ChannelConfig::Desktop(inc)) => {
            Ok(ChannelConfig::Desktop(inc))
        }
        _ => Err(AppError::BadRequest("不允许修改已有通道的类型".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use crate::store::traits::StoredChannel;
    use async_trait::async_trait;
    use protocol::{BarkConfig, NotificationLevel, Timestamp, WebPushConfig, WebhookConfig};
    use std::collections::HashMap;
    use std::sync::Mutex;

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
        sub_keys: Mutex<HashMap<String, ChannelId>>,
        cas_disabled: Mutex<Vec<(ChannelId, String)>>,
    }

    #[async_trait]
    impl ChannelRepo for InMemoryChannelRepo {
        async fn list_channels(&self) -> Result<Vec<StoredChannel>, AppError> {
            Ok(self.by_id.lock().unwrap().values().cloned().collect())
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
            _session_id: SessionId,
        ) -> Result<Option<StoredChannel>, AppError> {
            Ok(None)
        }
        async fn find_web_push_channel_by_subscription_key(
            &self,
            subscription_key: &str,
        ) -> Result<Option<StoredChannel>, AppError> {
            let id = self.sub_keys.lock().unwrap().get(subscription_key).copied();
            Ok(id.and_then(|cid| self.by_id.lock().unwrap().get(&cid).cloned()))
        }
        async fn insert_channel(&self, rec: &NewStoredChannel) -> Result<StoredChannel, AppError> {
            let ch = StoredChannel {
                id: rec.id,
                kind: rec.kind,
                name: rec.name.clone(),
                enabled: rec.enabled,
                encrypted_config_json: rec.encrypted_config_json.clone(),
                session_id: rec.session_id,
                last_delivery: None,
                created_at: rec.now,
            };
            self.by_id.lock().unwrap().insert(rec.id, ch.clone());
            if let Some(k) = &rec.subscription_key {
                self.sub_keys.lock().unwrap().insert(k.clone(), rec.id);
            }
            Ok(ch)
        }
        async fn insert_channel_if_absent(
            &self,
            rec: &NewStoredChannel,
        ) -> Result<Option<StoredChannel>, AppError> {
            if let Some(k) = &rec.subscription_key
                && self.sub_keys.lock().unwrap().contains_key(k)
            {
                return Ok(None);
            }
            self.insert_channel(rec).await.map(Some)
        }
        async fn update_channel(
            &self,
            id: ChannelId,
            name: &str,
            enabled: bool,
            encrypted_config_json: &str,
            _now: Timestamp,
        ) -> Result<StoredChannel, AppError> {
            let mut guard = self.by_id.lock().unwrap();
            let ch = guard
                .get_mut(&id)
                .ok_or_else(|| AppError::NotFound("通道不存在".into()))?;
            ch.name = name.to_string();
            ch.enabled = enabled;
            ch.encrypted_config_json = encrypted_config_json.to_string();
            Ok(ch.clone())
        }
        async fn delete_channel(&self, id: ChannelId) -> Result<(), AppError> {
            self.by_id.lock().unwrap().remove(&id);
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
            _session_id: SessionId,
            _now: Timestamp,
        ) -> Result<(), AppError> {
            Ok(())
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
}
