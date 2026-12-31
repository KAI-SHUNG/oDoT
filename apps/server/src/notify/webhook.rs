use crate::notify::{DeliveryContext, Notifier, NotifyError, SendOutcome};
use async_trait::async_trait;
use protocol::{ChannelConfig, ChannelType};
use std::time::Duration;

pub struct WebhookNotifier {
    client: reqwest::Client,
}

impl WebhookNotifier {
    pub fn new(timeout_secs: u64) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client");
        Self { client }
    }
}

#[async_trait]
impl Notifier for WebhookNotifier {
    fn channel_type(&self) -> ChannelType {
        ChannelType::Webhook
    }

    async fn send(&self, ctx: &DeliveryContext) -> Result<SendOutcome, NotifyError> {
        let ChannelConfig::Webhook(cfg) = &ctx.channel.config else {
            return Err(NotifyError::Permanent("channel config is not webhook".into()));
        };

        let payload = serde_json::json!({
            "notification_id": ctx.payload.notification_id,
            "item_id": ctx.payload.item_id,
            "title": ctx.payload.title,
            "body": ctx.payload.body,
            "level": ctx.payload.level,
            "fire_at": ctx.payload.fire_at,
            "target": ctx.payload.target,
            "url": ctx.payload.url(),
            "is_test": ctx.payload.is_test,
        });

        let resp = self
            .client
            .post(&cfg.url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotifyError::Transient(e.to_string()))?;

        if resp.status().is_success() {
            Ok(SendOutcome::Sent)
        } else if resp.status().as_u16() == 410 {
            Err(NotifyError::SubscriptionExpired(
                "HTTP 410 Gone: Webhook 目标已失效".into(),
            ))
        } else if resp.status().is_client_error() && resp.status().as_u16() != 429 {
            Err(NotifyError::Permanent(format!("HTTP {}", resp.status())))
        } else {
            Err(NotifyError::Transient(format!("HTTP {}", resp.status())))
        }
    }
}
