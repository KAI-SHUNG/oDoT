use crate::clock::Clock;
use crate::config::NotifyConfig;
use crate::error::AppError;
use crate::events::EventHub;
use crate::notify::{
    DeliveryContext, Notifier, NotifyError, SendOutcome, bark::BarkNotifier,
    desktop::DesktopNotifier, web_push::WebPushNotifier, webhook::WebhookNotifier,
};
use crate::security::{SecretBox, VapidKeyPair};
use crate::service::channels::decrypt_stored_channel;
use crate::store::traits::{ChannelRepo, ItemRepo, NotificationRepo, SettingsRepo};
use protocol::{
    Channel, ChannelType, ItemStatus, NotificationId, NotificationLevel, Timestamp,
};
use std::collections::HashMap;
use std::sync::Arc;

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
            notification_id: NotificationId::new(),
            item_id: None,
            title: "oDoT 测试通知".to_string(),
            body: format!("通道「{}」连接正常", channel.name),
            level: NotificationLevel::Active,
            fire_at: now,
            channel: channel.clone(),
            web_base_url: settings.web_base_url,
        };
        let notifier = self
            .notifiers
            .get(&channel.kind)
            .ok_or_else(|| NotifyError::Permanent("unsupported channel type".into()))?;
        let start = std::time::Instant::now();
        let _ = notifier.send(&ctx).await?;
        Ok(start.elapsed().as_millis() as u64)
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
            Err(_) => return,
        };

        let offline_ttl_ms = self.config.desktop_offline_ttl_hours * 3_600_000;

        for d in due {
            // Re-verify associated item is still open and not soft-deleted before dispatching
            // to any channel (protects offline catch-up, quiet-hours delay, and retry queues).
            if let Some(item_id) = d.item_id {
                let still_active = match self.items.get_item(item_id).await {
                    Ok(item) => item.status == ItemStatus::Open && item.deleted_at.is_none(),
                    Err(AppError::NotFound(_)) => false,
                    Err(e) => {
                        tracing::warn!(error = %e, %item_id, "failed to verify item before dispatch");
                        continue;
                    }
                };
                if !still_active {
                    let _ = self
                        .notifications
                        .update_delivery(&d.delivery_id, "expired", d.attempts, None, None, now)
                        .await;
                    continue;
                }
            }

            let channel = match self.channels.get_channel(d.channel_id).await {
                Ok(stored) if stored.enabled => {
                    match decrypt_stored_channel(stored, &self.secret_box) {
                        Ok(c) => c,
                        Err(e) => {
                            let _ = self
                                .notifications
                                .update_delivery(
                                    &d.delivery_id,
                                    "failed",
                                    d.attempts + 1,
                                    None,
                                    Some(&e.to_string()),
                                    now,
                                )
                                .await;
                            continue;
                        }
                    }
                }
                _ => {
                    let _ = self
                        .notifications
                        .update_delivery(&d.delivery_id, "expired", d.attempts, None, None, now)
                        .await;
                    continue;
                }
            };

            let Some(notifier) = self.notifiers.get(&channel.kind) else {
                let _ = self
                    .notifications
                    .update_delivery(
                        &d.delivery_id,
                        "failed",
                        d.attempts + 1,
                        None,
                        Some("unsupported channel"),
                        now,
                    )
                    .await;
                continue;
            };

            // Expire desktop deliveries that already exceeded the offline TTL even if the
            // desktop client has just come back online.
            if channel.kind == ChannelType::Desktop
                && now.as_millisecond() - d.fire_at.as_millisecond() > offline_ttl_ms
            {
                let _ = self
                    .notifications
                    .update_delivery(&d.delivery_id, "expired", d.attempts, None, None, now)
                    .await;
                continue;
            }

            let ctx = DeliveryContext {
                notification_id: d.notification_id,
                item_id: d.item_id,
                title: d.title,
                body: d.body,
                level: d.level,
                fire_at: d.fire_at,
                channel,
                web_base_url: settings.web_base_url.clone(),
            };

            match notifier.send(&ctx).await {
                Ok(SendOutcome::Sent) => {
                    let _ = self
                        .notifications
                        .update_delivery(&d.delivery_id, "sent", d.attempts + 1, None, None, now)
                        .await;
                }
                Ok(SendOutcome::PushedPendingAck) => {
                    let next_attempts = d.attempts + 1;
                    if next_attempts >= self.config.retry_max_attempts {
                        let _ = self
                            .notifications
                            .update_delivery(
                                &d.delivery_id,
                                "failed",
                                next_attempts,
                                None,
                                Some("desktop ack timeout"),
                                now,
                            )
                            .await;
                    } else {
                        let ack_timeout_ms =
                            (self.config.desktop_ack_timeout_secs as i64) * 1000;
                        let next =
                            Timestamp::from_millisecond(now.as_millisecond() + ack_timeout_ms).ok();
                        let _ = self
                            .notifications
                            .update_delivery(
                                &d.delivery_id,
                                "queued",
                                next_attempts,
                                next,
                                None,
                                now,
                            )
                            .await;
                    }
                }
                Ok(SendOutcome::DeferredOffline) => {
                    if now.as_millisecond() - d.fire_at.as_millisecond() > offline_ttl_ms {
                        let _ = self
                            .notifications
                            .update_delivery(&d.delivery_id, "expired", d.attempts, None, None, now)
                            .await;
                    } else {
                        let next = Timestamp::from_millisecond(now.as_millisecond() + 60_000).ok();
                        let _ = self
                            .notifications
                            .update_delivery(&d.delivery_id, "queued", d.attempts, next, None, now)
                            .await;
                    }
                }
                Err(NotifyError::SubscriptionExpired(msg)) => {
                    let _ = self
                        .notifications
                        .update_delivery(
                            &d.delivery_id,
                            "failed",
                            d.attempts + 1,
                            None,
                            Some(&msg),
                            now,
                        )
                        .await;
                    let _ = self.channels.disable_channel(d.channel_id, now).await;
                }
                Err(NotifyError::Permanent(msg)) => {
                    let _ = self
                        .notifications
                        .update_delivery(
                            &d.delivery_id,
                            "failed",
                            d.attempts + 1,
                            None,
                            Some(&msg),
                            now,
                        )
                        .await;
                }
                Err(NotifyError::Transient(msg)) => {
                    let next_attempts = d.attempts + 1;
                    if next_attempts >= self.config.retry_max_attempts {
                        let _ = self
                            .notifications
                            .update_delivery(
                                &d.delivery_id,
                                "failed",
                                next_attempts,
                                None,
                                Some(&msg),
                                now,
                            )
                            .await;
                    } else {
                        let backoff_secs =
                            self.config.retry_base_secs * 3u64.saturating_pow(d.attempts);
                        let next = Timestamp::from_millisecond(
                            now.as_millisecond() + (backoff_secs as i64) * 1000,
                        )
                        .ok();
                        let _ = self
                            .notifications
                            .update_delivery(
                                &d.delivery_id,
                                "queued",
                                next_attempts,
                                next,
                                Some(&msg),
                                now,
                            )
                            .await;
                    }
                }
            }
        }
    }
}
