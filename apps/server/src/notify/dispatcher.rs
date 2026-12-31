use crate::channel_codec::decrypt_stored_channel;
use crate::clock::Clock;
use crate::config::NotifyConfig;
use crate::events::EventHub;
use crate::notify::{
    DeliveryContext, Notifier, NotifyError, SendOutcome, TestNotificationSender,
    bark::BarkNotifier, desktop::DesktopNotifier, web_push::WebPushNotifier,
    webhook::WebhookNotifier,
};
use crate::security::{SecretBox, VapidKeyPair};
use crate::store::traits::{
    ChannelRepo, DeliveryTransition, ItemRepo, NotificationRepo, SettingsRepo,
};
use async_trait::async_trait;
use protocol::{
    Channel, ChannelId, ChannelType, DeliveryState, ItemId, NotificationId, NotificationLevel,
    NotificationPayload, Timestamp,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryDecision {
    pub transition: DeliveryTransition,
    pub disable_channel: bool,
}

pub fn is_desktop_offline_expired(
    fire_at: Timestamp,
    now: Timestamp,
    offline_ttl_hours: i64,
) -> bool {
    let offline_ttl_ms = offline_ttl_hours * 3_600_000;
    now.as_millisecond() - fire_at.as_millisecond() > offline_ttl_ms
}

/// Pure transition table mapping a notifier send outcome to the next persisted delivery state
/// and optional channel side-effect.
pub fn decide_delivery_transition(
    result: Result<SendOutcome, NotifyError>,
    attempts: u32,
    fire_at: Timestamp,
    now: Timestamp,
    config: &NotifyConfig,
) -> DeliveryDecision {
    match result {
        Ok(SendOutcome::Sent) => DeliveryDecision {
            transition: DeliveryTransition {
                state: DeliveryState::Sent,
                attempts: attempts + 1,
                next_attempt_at: None,
                last_error: None,
            },
            disable_channel: false,
        },
        Ok(SendOutcome::PushedPendingAck) => {
            // Every desktop push (including the final attempt) receives a full ACK timeout window;
            // timeout exhaustion is detected on the subsequent tick once attempts >= retry_max_attempts.
            let ack_timeout_ms = (config.desktop_ack_timeout_secs as i64) * 1000;
            let next = Timestamp::from_millisecond(now.as_millisecond() + ack_timeout_ms).ok();
            DeliveryDecision {
                transition: DeliveryTransition {
                    state: DeliveryState::Queued,
                    attempts: attempts + 1,
                    next_attempt_at: next,
                    last_error: None,
                },
                disable_channel: false,
            }
        }
        Ok(SendOutcome::DeferredOffline) => {
            if is_desktop_offline_expired(fire_at, now, config.desktop_offline_ttl_hours) {
                DeliveryDecision {
                    transition: DeliveryTransition {
                        state: DeliveryState::Expired,
                        attempts,
                        next_attempt_at: None,
                        last_error: None,
                    },
                    disable_channel: false,
                }
            } else {
                let next = Timestamp::from_millisecond(now.as_millisecond() + 60_000).ok();
                DeliveryDecision {
                    transition: DeliveryTransition {
                        state: DeliveryState::Queued,
                        attempts,
                        next_attempt_at: next,
                        last_error: None,
                    },
                    disable_channel: false,
                }
            }
        }
        Err(NotifyError::SubscriptionExpired(msg)) => DeliveryDecision {
            transition: DeliveryTransition {
                state: DeliveryState::Failed,
                attempts: attempts + 1,
                next_attempt_at: None,
                last_error: Some(msg),
            },
            disable_channel: true,
        },
        Err(NotifyError::Permanent(msg)) => DeliveryDecision {
            transition: DeliveryTransition {
                state: DeliveryState::Failed,
                attempts: attempts + 1,
                next_attempt_at: None,
                last_error: Some(msg),
            },
            disable_channel: false,
        },
        Err(NotifyError::Transient(msg)) => {
            let next_attempts = attempts + 1;
            if next_attempts >= config.retry_max_attempts {
                DeliveryDecision {
                    transition: DeliveryTransition {
                        state: DeliveryState::Failed,
                        attempts: next_attempts,
                        next_attempt_at: None,
                        last_error: Some(msg),
                    },
                    disable_channel: false,
                }
            } else {
                let backoff_secs = config.retry_base_secs * 3u64.saturating_pow(attempts);
                let next = Timestamp::from_millisecond(
                    now.as_millisecond() + (backoff_secs as i64) * 1000,
                )
                .ok();
                DeliveryDecision {
                    transition: DeliveryTransition {
                        state: DeliveryState::Queued,
                        attempts: next_attempts,
                        next_attempt_at: next,
                        last_error: Some(msg),
                    },
                    disable_channel: false,
                }
            }
        }
    }
}

pub struct Dispatcher {
    notifications: Arc<dyn NotificationRepo>,
    items: Arc<dyn ItemRepo>,
    channels: Arc<dyn ChannelRepo>,
    settings: Arc<dyn SettingsRepo>,
    clock: Arc<dyn Clock>,
    secret_box: SecretBox,
    config: NotifyConfig,
    notifiers: HashMap<ChannelType, Arc<dyn Notifier>>,
}

impl Dispatcher {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        notifications: Arc<dyn NotificationRepo>,
        items: Arc<dyn ItemRepo>,
        channels: Arc<dyn ChannelRepo>,
        settings: Arc<dyn SettingsRepo>,
        clock: Arc<dyn Clock>,
        hub: Arc<EventHub>,
        secret_box: SecretBox,
        vapid: VapidKeyPair,
        config: NotifyConfig,
    ) -> Self {
        let mut notifiers: HashMap<ChannelType, Arc<dyn Notifier>> = HashMap::new();
        notifiers.insert(
            ChannelType::Bark,
            Arc::new(BarkNotifier::new(config.bark.timeout_secs)),
        );
        notifiers.insert(ChannelType::Desktop, Arc::new(DesktopNotifier::new(hub)));
        notifiers.insert(
            ChannelType::Webhook,
            Arc::new(WebhookNotifier::new(config.webhook.timeout_secs)),
        );
        notifiers.insert(
            ChannelType::WebPush,
            Arc::new(WebPushNotifier::new(vapid, config.web_push.clone())),
        );

        Self::with_notifiers(
            notifications,
            items,
            channels,
            settings,
            clock,
            secret_box,
            config,
            notifiers,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_notifiers(
        notifications: Arc<dyn NotificationRepo>,
        items: Arc<dyn ItemRepo>,
        channels: Arc<dyn ChannelRepo>,
        settings: Arc<dyn SettingsRepo>,
        clock: Arc<dyn Clock>,
        secret_box: SecretBox,
        config: NotifyConfig,
        notifiers: HashMap<ChannelType, Arc<dyn Notifier>>,
    ) -> Self {
        Self {
            notifications,
            items,
            channels,
            settings,
            clock,
            secret_box,
            config,
            notifiers,
        }
    }

    /// Synchronously test-send a notification to a single channel.
    pub async fn send_test(&self, channel: Channel) -> Result<u64, NotifyError> {
        let now = self.clock.now();
        let settings = self
            .settings
            .get_settings(now)
            .await
            .map_err(|e| NotifyError::Transient(e.to_string()))?;
        let ctx = DeliveryContext {
            payload: NotificationPayload::for_test(
                NotificationId::new(),
                "oDoT 测试通知".to_string(),
                format!("通道「{}」连接正常", channel.name),
                NotificationLevel::Active,
                now,
            ),
            channel: channel.clone(),
            web_base_url: settings.web_base_url,
        };
        let notifier = self
            .notifiers
            .get(&channel.kind)
            .ok_or_else(|| NotifyError::Permanent("unsupported channel type".into()))?;
        let start = std::time::Instant::now();
        match notifier.send(&ctx).await? {
            SendOutcome::DeferredOffline => {
                // Powered-off / offline desktop client is NOT an expired channel; report honestly
                // without disabling the channel.
                return Err(NotifyError::Transient(
                    "该桌面设备当前离线（未开机或未连接）".into(),
                ));
            }
            SendOutcome::Sent | SendOutcome::PushedPendingAck => {}
        }
        Ok(start.elapsed().as_millis() as u64)
    }

    async fn commit_transition(
        &self,
        delivery_id: &str,
        expected_attempts: u32,
        transition: &DeliveryTransition,
        now: Timestamp,
    ) -> bool {
        match self
            .notifications
            .compare_and_update_delivery(delivery_id, expected_attempts, transition, now)
            .await
        {
            Ok(updated) => {
                if !updated {
                    tracing::debug!(
                        delivery_id,
                        expected_attempts,
                        target_state = ?transition.state,
                        "skipped delivery writeback because delivery state changed concurrently"
                    );
                }
                updated
            }
            Err(err) => {
                tracing::error!(
                    delivery_id,
                    error = %err,
                    target_state = ?transition.state,
                    "failed to persist delivery state transition"
                );
                false
            }
        }
    }

    /// Process all currently due deliveries once.
    pub async fn process_due_once(&self) {
        let now = self.clock.now();
        let due = match self.notifications.list_due_deliveries(now, 32).await {
            Ok(d) => d,
            Err(e) => {
                tracing::error!(error = %e, "failed to list due deliveries");
                return;
            }
        };
        if due.is_empty() {
            return;
        }
        let settings = match self.settings.get_settings(now).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(error = %e, "failed to load settings before dispatch");
                return;
            }
        };

        // Batch-prefetch item active flags (narrow SELECT, no tags/reminders) and channels
        // (narrow SELECT, no `last_delivery` window join) once for the entire due batch.
        let item_ids: Vec<ItemId> = due
            .iter()
            .filter_map(|d| d.item_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let active_items = match self.items.get_item_active_states(&item_ids).await {
            Ok(map) => map,
            Err(e) => {
                tracing::warn!(error = %e, "failed to batch-check item active states before dispatch");
                return;
            }
        };

        let channel_ids: Vec<ChannelId> = due
            .iter()
            .map(|d| d.channel_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut channels_by_id = match self.channels.get_channels_for_dispatch(&channel_ids).await {
            Ok(map) => map,
            Err(e) => {
                tracing::warn!(error = %e, "failed to batch-prefetch channels before dispatch");
                return;
            }
        };

        for d in due {
            // 1. Re-verify associated item is still open and not soft-deleted.
            if let Some(item_id) = d.item_id {
                let still_active = active_items.get(&item_id).copied().unwrap_or(false);
                if !still_active {
                    self.commit_transition(
                        &d.delivery_id,
                        d.attempts,
                        &DeliveryTransition {
                            state: DeliveryState::Expired,
                            attempts: d.attempts,
                            next_attempt_at: None,
                            last_error: None,
                        },
                        now,
                    )
                    .await;
                    continue;
                }
            }

            // 2. Verify channel exists and is still enabled (re-checked after in-batch 410 disables).
            let stored = match channels_by_id.get(&d.channel_id) {
                Some(s) if s.enabled => s.clone(),
                _ => {
                    self.commit_transition(
                        &d.delivery_id,
                        d.attempts,
                        &DeliveryTransition {
                            state: DeliveryState::Expired,
                            attempts: d.attempts,
                            next_attempt_at: None,
                            last_error: None,
                        },
                        now,
                    )
                    .await;
                    continue;
                }
            };
            let encrypted_config_snapshot = stored.encrypted_config_json.clone();

            let channel = match decrypt_stored_channel(stored, &self.secret_box) {
                Ok(c) => c,
                Err(e) => {
                    self.commit_transition(
                        &d.delivery_id,
                        d.attempts,
                        &DeliveryTransition {
                            state: DeliveryState::Failed,
                            attempts: d.attempts + 1,
                            next_attempt_at: None,
                            last_error: Some(e.to_string()),
                        },
                        now,
                    )
                    .await;
                    continue;
                }
            };

            let Some(notifier) = self.notifiers.get(&channel.kind) else {
                self.commit_transition(
                    &d.delivery_id,
                    d.attempts,
                    &DeliveryTransition {
                        state: DeliveryState::Failed,
                        attempts: d.attempts + 1,
                        next_attempt_at: None,
                        last_error: Some("unsupported channel".into()),
                    },
                    now,
                )
                .await;
                continue;
            };

            // 3. Desktop pre-dispatch checks: offline TTL and final ACK-window timeout exhaustion.
            if channel.kind == ChannelType::Desktop {
                if is_desktop_offline_expired(d.fire_at, now, self.config.desktop_offline_ttl_hours)
                {
                    self.commit_transition(
                        &d.delivery_id,
                        d.attempts,
                        &DeliveryTransition {
                            state: DeliveryState::Expired,
                            attempts: d.attempts,
                            next_attempt_at: None,
                            last_error: None,
                        },
                        now,
                    )
                    .await;
                    continue;
                }
                if d.attempts >= self.config.retry_max_attempts {
                    self.commit_transition(
                        &d.delivery_id,
                        d.attempts,
                        &DeliveryTransition {
                            state: DeliveryState::Failed,
                            attempts: d.attempts,
                            next_attempt_at: None,
                            last_error: Some("desktop ack timeout".into()),
                        },
                        now,
                    )
                    .await;
                    continue;
                }
            }

            // 4. Send and conditionally write back the resulting state transition.
            let payload = match d.item_id {
                Some(item_id) => NotificationPayload::for_item(
                    d.notification_id,
                    item_id,
                    d.title,
                    d.body,
                    d.level,
                    d.fire_at,
                ),
                None => NotificationPayload::for_test(
                    d.notification_id,
                    d.title,
                    d.body,
                    d.level,
                    d.fire_at,
                ),
            };
            let ctx = DeliveryContext {
                payload,
                channel,
                web_base_url: settings.web_base_url.clone(),
            };

            let send_res = notifier.send(&ctx).await;
            let decision =
                decide_delivery_transition(send_res, d.attempts, d.fire_at, now, &self.config);
            let committed = self
                .commit_transition(&d.delivery_id, d.attempts, &decision.transition, now)
                .await;
            if committed && decision.disable_channel {
                // Only disable if the channel still holds the same encrypted subscription config
                // so an old 410 cannot disable a freshly renewed subscription.
                match self
                    .channels
                    .disable_channel_if_config_matches(
                        d.channel_id,
                        &encrypted_config_snapshot,
                        now,
                    )
                    .await
                {
                    Ok(true) => {
                        if let Some(ch) = channels_by_id.get_mut(&d.channel_id) {
                            ch.enabled = false;
                        }
                    }
                    Ok(false) => {}
                    Err(err) => {
                        tracing::warn!(error = %err, channel_id = %d.channel_id, "failed to disable expired channel");
                    }
                }
            }
        }
    }
}

#[async_trait]
impl TestNotificationSender for Dispatcher {
    async fn send_test(&self, channel: Channel) -> Result<u64, NotifyError> {
        Dispatcher::send_test(self, channel).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_table_handles_all_outcomes_and_preserves_final_desktop_ack_window() {
        let cfg = NotifyConfig::default();
        let fire: Timestamp = "2026-12-12T10:00:00+08:00".parse().unwrap();
        let now: Timestamp = "2026-12-12T10:01:00+08:00".parse().unwrap();

        // 1. Sent
        let d = decide_delivery_transition(Ok(SendOutcome::Sent), 0, fire, now, &cfg);
        assert_eq!(d.transition.state, DeliveryState::Sent);
        assert_eq!(d.transition.attempts, 1);
        assert!(!d.disable_channel);

        // 2. Final desktop push still waits for ACK window instead of failing immediately
        let d_last_ack = decide_delivery_transition(
            Ok(SendOutcome::PushedPendingAck),
            cfg.retry_max_attempts - 1,
            fire,
            now,
            &cfg,
        );
        assert_eq!(d_last_ack.transition.state, DeliveryState::Queued);
        assert_eq!(d_last_ack.transition.attempts, cfg.retry_max_attempts);
        assert!(d_last_ack.transition.next_attempt_at.is_some());

        // 3. DeferredOffline does not consume attempts while within TTL, expires past TTL
        let d_off = decide_delivery_transition(Ok(SendOutcome::DeferredOffline), 0, fire, now, &cfg);
        assert_eq!(d_off.transition.state, DeliveryState::Queued);
        assert_eq!(d_off.transition.attempts, 0);

        let late: Timestamp = "2026-12-12T23:00:00+08:00".parse().unwrap();
        let d_exp =
            decide_delivery_transition(Ok(SendOutcome::DeferredOffline), 0, fire, late, &cfg);
        assert_eq!(d_exp.transition.state, DeliveryState::Expired);

        // 4. SubscriptionExpired marks failed and requests channel disable
        let d_410 = decide_delivery_transition(
            Err(NotifyError::SubscriptionExpired("410 Gone".into())),
            0,
            fire,
            now,
            &cfg,
        );
        assert_eq!(d_410.transition.state, DeliveryState::Failed);
        assert!(d_410.disable_channel);

        // 5. Transient backs off until retry_max_attempts then fails
        let d_tr = decide_delivery_transition(
            Err(NotifyError::Transient("503".into())),
            0,
            fire,
            now,
            &cfg,
        );
        assert_eq!(d_tr.transition.state, DeliveryState::Queued);
        assert_eq!(d_tr.transition.attempts, 1);

        let d_tr_max = decide_delivery_transition(
            Err(NotifyError::Transient("503".into())),
            cfg.retry_max_attempts - 1,
            fire,
            now,
            &cfg,
        );
        assert_eq!(d_tr_max.transition.state, DeliveryState::Failed);
        assert_eq!(d_tr_max.transition.attempts, cfg.retry_max_attempts);
    }
}
