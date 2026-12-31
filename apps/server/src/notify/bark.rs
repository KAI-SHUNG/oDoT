use crate::notify::{DeliveryContext, Notifier, NotifyError, SendOutcome};
use async_trait::async_trait;
use protocol::{ChannelConfig, ChannelType, NotificationLevel};
use std::time::Duration;

pub struct BarkNotifier {
    client: reqwest::Client,
}

impl BarkNotifier {
    pub fn new(timeout_secs: u64) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client");
        Self { client }
    }
}

fn is_bark_device_key_expired(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("failed to get device token")
        || lower.contains("cannot find")
        || lower.contains("device token")
        || lower.contains("device_key")
        || lower.contains("device key")
}

/// Pure classifier for Bark HTTP responses distinguishing dead/uninstalled device keys
/// (`SubscriptionExpired`), permanent client errors, and transient upstream failures.
pub fn classify_bark_response(status_code: u16, text: &str) -> Result<SendOutcome, NotifyError> {
    if (200..300).contains(&status_code) {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(text)
            && let Some(code) = json.get("code").and_then(|v| v.as_i64())
            && (code == 400 || code == 404)
        {
            if code == 404 || is_bark_device_key_expired(text) {
                return Err(NotifyError::SubscriptionExpired(format!(
                    "Bark Key 已失效（{code}），请重新配置"
                )));
            }
            return Err(NotifyError::Permanent(format!("bark {code}: {text}")));
        }
        return Ok(SendOutcome::Sent);
    }

    if status_code == 404 || status_code == 410 || (status_code == 400 && is_bark_device_key_expired(text))
    {
        Err(NotifyError::SubscriptionExpired(format!(
            "Bark Key 已失效（HTTP {status_code}），请重新配置"
        )))
    } else if status_code == 400 {
        Err(NotifyError::Permanent(format!("HTTP {status_code}: {text}")))
    } else {
        Err(NotifyError::Transient(format!("HTTP {status_code}: {text}")))
    }
}

#[async_trait]
impl Notifier for BarkNotifier {
    fn channel_type(&self) -> ChannelType {
        ChannelType::Bark
    }

    async fn send(&self, ctx: &DeliveryContext) -> Result<SendOutcome, NotifyError> {
        let ChannelConfig::Bark(cfg) = &ctx.channel.config else {
            return Err(NotifyError::Permanent("channel config is not bark".into()));
        };

        let server = cfg.server.trim_end_matches('/');
        let url = format!("{server}/push");

        let mut payload = serde_json::json!({
            "device_key": cfg.device_key,
            "title": ctx.payload.title,
            "body": ctx.payload.body,
            "level": bark_level(ctx.payload.level),
            "isArchive": "1",
        });

        if let Some(group) = &cfg.group {
            payload["group"] = serde_json::json!(group);
        } else {
            payload["group"] = serde_json::json!("oDoT");
        }
        if let Some(sound) = &cfg.sound {
            payload["sound"] = serde_json::json!(sound);
        }
        if let Some(icon) = &cfg.icon {
            payload["icon"] = serde_json::json!(icon);
        }
        if let Some(link) = ctx
            .web_base_url
            .as_deref()
            .and_then(|base| ctx.payload.target.absolute_url(base))
        {
            payload["url"] = serde_json::json!(link);
        }

        let resp = self
            .client
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotifyError::Transient(e.to_string()))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        classify_bark_response(status.as_u16(), &text)
    }
}

fn bark_level(level: NotificationLevel) -> &'static str {
    match level {
        NotificationLevel::Passive => "passive",
        NotificationLevel::Active => "active",
        NotificationLevel::TimeSensitive => "timeSensitive",
        NotificationLevel::Critical => "critical",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_dead_bark_device_token_as_subscription_expired() {
        assert_eq!(
            classify_bark_response(200, r#"{"code":200,"message":"success"}"#).unwrap(),
            SendOutcome::Sent
        );
        assert!(matches!(
            classify_bark_response(
                200,
                r#"{"code":400,"message":"failed to get device token: key not found"}"#
            ),
            Err(NotifyError::SubscriptionExpired(_))
        ));
        assert!(matches!(
            classify_bark_response(404, "not found"),
            Err(NotifyError::SubscriptionExpired(_))
        ));
        assert!(matches!(
            classify_bark_response(400, "bad payload format"),
            Err(NotifyError::Permanent(_))
        ));
        assert!(matches!(
            classify_bark_response(503, "busy"),
            Err(NotifyError::Transient(_))
        ));
    }
}
