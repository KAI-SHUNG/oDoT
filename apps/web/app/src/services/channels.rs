use crate::services::ChannelGateway;
use protocol::{
    BarkConfig, Channel, ChannelConfig, ChannelId, ChannelTestResponse, ChannelType, NewChannel,
    NotificationLevel, WebPushConfig,
};
use ui::UiError;
use std::sync::Arc;

/// If user pastes a full Bark URL like `https://api.day.app/AbCdEf123456/test`,
/// extract `(server, device_key)` automatically; otherwise keep `(default_server, trimmed_key)`.
pub fn normalize_bark_input(server: &str, raw_key: &str) -> (String, String) {
    let trimmed = raw_key.trim();
    if let Some(rest) = trimmed
        .strip_prefix("https://")
        .map(|r| ("https://", r))
        .or_else(|| trimmed.strip_prefix("http://").map(|r| ("http://", r)))
    {
        let mut parts = rest.1.split('/').filter(|s| !s.is_empty());
        if let (Some(host), Some(key)) = (parts.next(), parts.next()) {
            return (format!("{}{}", rest.0, host), key.to_string());
        }
    }
    (
        server.trim().trim_end_matches('/').to_string(),
        trimmed.trim_matches('/').to_string(),
    )
}

#[derive(Clone)]
pub struct ChannelService {
    gateway: Arc<dyn ChannelGateway>,
}

impl ChannelService {
    pub fn new(gateway: Arc<dyn ChannelGateway>) -> Self {
        Self { gateway }
    }

    pub async fn list_channels(&self) -> Result<Vec<Channel>, UiError> {
        self.gateway.list_channels().await
    }

    pub async fn create_bark_channel(
        &self,
        name: String,
        server_input: &str,
        key_input: &str,
    ) -> Result<Channel, UiError> {
        let (server, key) = normalize_bark_input(server_input, key_input);
        if key.is_empty() {
            return Err(UiError::Message("请填写 Bark Key".to_string()));
        }
        let input = NewChannel {
            kind: ChannelType::Bark,
            name,
            enabled: true,
            config: ChannelConfig::Bark(BarkConfig {
                server,
                device_key: key,
                level: NotificationLevel::TimeSensitive,
                sound: Some("minuet".to_string()),
                group: Some("oDoT".to_string()),
                icon: None,
                encryption: None,
            }),
        };
        self.gateway.create_channel(&input).await
    }

    pub async fn test_channel(&self, id: ChannelId) -> Result<ChannelTestResponse, UiError> {
        self.gateway.test_channel(id).await
    }

    pub async fn delete_channel(&self, id: ChannelId) -> Result<(), UiError> {
        self.gateway.delete_channel(id).await
    }

    pub async fn web_push_public_key(&self) -> Result<String, UiError> {
        self.gateway.web_push_public_key().await
    }

    pub async fn create_web_push_channel(
        &self,
        name: String,
        endpoint: String,
        p256dh: String,
        auth: String,
    ) -> Result<Channel, UiError> {
        let trimmed_name = name.trim();
        let name = if trimmed_name.is_empty() {
            "本机原生通知".to_string()
        } else {
            trimmed_name.to_string()
        };
        let input = NewChannel {
            kind: ChannelType::WebPush,
            name,
            enabled: true,
            config: ChannelConfig::WebPush(WebPushConfig {
                endpoint,
                p256dh,
                auth,
            }),
        };
        self.gateway.create_channel(&input).await
    }
}

pub fn endpoint_host(endpoint: &str) -> &str {
    let rest = endpoint
        .strip_prefix("https://")
        .or_else(|| endpoint.strip_prefix("http://"))
        .unwrap_or(endpoint);
    rest.split(['/', '?', '#']).next().unwrap_or(endpoint)
}

pub fn is_ios_user_agent(user_agent: &str, max_touch_points: i32) -> bool {
    user_agent.contains("iPhone")
        || user_agent.contains("iPad")
        || user_agent.contains("iPod")
        || (user_agent.contains("Macintosh") && max_touch_points > 1)
}

pub fn default_push_device_name(user_agent: &str, max_touch_points: i32) -> &'static str {
    if user_agent.contains("iPhone") {
        "我的 iPhone"
    } else if user_agent.contains("iPad")
        || (user_agent.contains("Macintosh") && max_touch_points > 1)
    {
        "我的 iPad"
    } else if user_agent.contains("Android") {
        "Android 手机"
    } else if user_agent.contains("Macintosh") {
        "Mac 浏览器"
    } else if user_agent.contains("Windows") {
        "Windows 浏览器"
    } else {
        "本机浏览器"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_full_bark_urls_and_plain_keys() {
        assert_eq!(
            normalize_bark_input("https://api.day.app", "https://api.day.app/AbCd1234/test"),
            ("https://api.day.app".to_string(), "AbCd1234".to_string())
        );
        assert_eq!(
            normalize_bark_input("https://api.day.app/", "  /MyKey999/  "),
            ("https://api.day.app".to_string(), "MyKey999".to_string())
        );
        assert_eq!(
            normalize_bark_input("https://api.day.app", "http://bark.local:8080/KeyXYZ"),
            ("http://bark.local:8080".to_string(), "KeyXYZ".to_string())
        );
    }

    #[test]
    fn extracts_endpoint_host_and_device_names() {
        assert_eq!(
            endpoint_host("https://web.push.apple.com/Q123456/abc"),
            "web.push.apple.com"
        );
        assert_eq!(
            default_push_device_name("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)", 5),
            "我的 iPhone"
        );
        assert_eq!(
            default_push_device_name("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", 5),
            "我的 iPad"
        );
        assert_eq!(
            default_push_device_name("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", 0),
            "Mac 浏览器"
        );
        assert!(is_ios_user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X)", 5));
        assert!(!is_ios_user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X)", 0));
    }
}
