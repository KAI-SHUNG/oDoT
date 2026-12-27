pub mod crypto;

pub use crypto::encrypt_web_push_payload;

use crate::config::WebPushNotifyConfig;
use crate::notify::{DeliveryContext, Notifier, NotifyError, SendOutcome};
use crate::security::VapidKeyPair;
use async_trait::async_trait;
use protocol::{ChannelConfig, ChannelType, NotificationLevel};
use std::time::Duration;

const VAPID_EXP_SECS: u64 = 12 * 3600;

pub struct WebPushNotifier {
    client: reqwest::Client,
    vapid: VapidKeyPair,
    config: WebPushNotifyConfig,
}

impl WebPushNotifier {
    pub fn new(vapid: VapidKeyPair, config: WebPushNotifyConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.timeout_secs))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client");
        Self {
            client,
            vapid,
            config,
        }
    }
}

pub fn urgency_header(level: NotificationLevel) -> &'static str {
    match level {
        NotificationLevel::Passive => "low",
        NotificationLevel::Active => "normal",
        NotificationLevel::TimeSensitive | NotificationLevel::Critical => "high",
    }
}

pub fn extract_origin(url: &str) -> Result<String, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "invalid push endpoint URL: missing scheme".to_string())?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "https" && scheme_lower != "http" {
        return Err("invalid push endpoint URL scheme".to_string());
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("invalid push endpoint URL: missing host".to_string());
    }
    let authority = match scheme_lower.as_str() {
        "https" => authority.strip_suffix(":443").unwrap_or(authority),
        "http" => authority.strip_suffix(":80").unwrap_or(authority),
        _ => authority,
    };
    Ok(format!("{scheme_lower}://{authority}"))
}

/// Pure HTTP status classifier for Web Push gateways: distinguishes expired subscriptions
/// (404/410), transient/rate-limit errors (408/429/5xx), and permanent client errors (other 4xx).
pub fn classify_push_response(status_code: u16, body: &str) -> Result<SendOutcome, NotifyError> {
    if (200..300).contains(&status_code) {
        return Ok(SendOutcome::Sent);
    }
    if status_code == 404 || status_code == 410 {
        Err(NotifyError::SubscriptionExpired(format!(
            "HTTP {status_code}: 推送订阅已失效，请在本机重新开启通知"
        )))
    } else if (400..500).contains(&status_code) && status_code != 429 && status_code != 408 {
        Err(NotifyError::Permanent(format!("HTTP {status_code}: {body}")))
    } else {
        Err(NotifyError::Transient(format!("HTTP {status_code}: {body}")))
    }
}

fn vapid_subject(ctx: &DeliveryContext, default_subject: &str) -> String {
    if let Some(base) = &ctx.web_base_url {
        let trimmed = base.trim().trim_end_matches('/');
        if trimmed.starts_with("https://") {
            return trimmed.to_string();
        }
    }
    default_subject.to_string()
}

#[async_trait]
impl Notifier for WebPushNotifier {
    fn channel_type(&self) -> ChannelType {
        ChannelType::WebPush
    }

    async fn send(&self, ctx: &DeliveryContext) -> Result<SendOutcome, NotifyError> {
        let ChannelConfig::WebPush(cfg) = &ctx.channel.config else {
            return Err(NotifyError::Permanent(
                "channel config is not web_push".into(),
            ));
        };

        let origin = extract_origin(&cfg.endpoint).map_err(NotifyError::Permanent)?;
        let exp = (ctx.payload.fire_at.as_millisecond() / 1000).max(0) as u64 + VAPID_EXP_SECS;
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let exp = exp.max(now_unix + VAPID_EXP_SECS);
        let subject = vapid_subject(ctx, &self.config.subject);
        let auth_header = self
            .vapid
            .authorization_header(&origin, &subject, exp)
            .map_err(NotifyError::Permanent)?;

        let wire_payload = ctx.payload.to_web_push_wire();
        let plaintext = serde_json::to_vec(&wire_payload)
            .map_err(|e| NotifyError::Permanent(format!("serialize push payload: {e}")))?;

        let encrypted = encrypt_web_push_payload(&cfg.p256dh, &cfg.auth, &plaintext)
            .map_err(NotifyError::Permanent)?;

        let resp = self
            .client
            .post(&cfg.endpoint)
            .header("Authorization", auth_header)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", self.config.ttl_secs.to_string())
            .header("Urgency", urgency_header(ctx.payload.level))
            .body(encrypted)
            .send()
            .await
            .map_err(|e| NotifyError::Transient(e.to_string()))?;

        let code = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        classify_push_response(code, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_origin_and_strips_default_ports() {
        assert_eq!(
            extract_origin("https://web.push.apple.com/Q12345").unwrap(),
            "https://web.push.apple.com"
        );
        assert_eq!(
            extract_origin("https://web.push.apple.com:443/Q12345").unwrap(),
            "https://web.push.apple.com"
        );
        assert_eq!(
            extract_origin("http://127.0.0.1:8089/push/abc").unwrap(),
            "http://127.0.0.1:8089"
        );
    }

    #[test]
    fn classifies_gateway_http_statuses_without_network() {
        assert_eq!(classify_push_response(201, "").unwrap(), SendOutcome::Sent);
        assert!(matches!(
            classify_push_response(404, "not found"),
            Err(NotifyError::SubscriptionExpired(_))
        ));
        assert!(matches!(
            classify_push_response(410, "gone"),
            Err(NotifyError::SubscriptionExpired(_))
        ));
        assert!(matches!(
            classify_push_response(429, "slow down"),
            Err(NotifyError::Transient(_))
        ));
        assert!(matches!(
            classify_push_response(408, "timeout"),
            Err(NotifyError::Transient(_))
        ));
        assert!(matches!(
            classify_push_response(503, "unavailable"),
            Err(NotifyError::Transient(_))
        ));
        assert!(matches!(
            classify_push_response(401, "bad vapid"),
            Err(NotifyError::Permanent(_))
        ));
    }
}
