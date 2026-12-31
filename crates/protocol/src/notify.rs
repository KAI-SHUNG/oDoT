use crate::{ChannelId, DeepLinkRoute, ItemId, NotificationId, SessionId, Timestamp};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ChannelType {
    Bark,
    Desktop,
    Webhook,
    WebPush,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum NotificationLevel {
    Passive,
    Active,
    #[default]
    TimeSensitive,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BarkEncryption {
    pub algorithm: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iv: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BarkConfig {
    pub server: String,
    pub device_key: String,
    #[serde(default)]
    pub level: NotificationLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encryption: Option<BarkEncryption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DesktopConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// Persistent per-installation device UUID so the same desktop machine rebinds cleanly
    /// across logouts/renames while distinct machines with the same hostname never collide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WebhookConfig {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WebPushConfig {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    /// Persistent per-PWA-installation device UUID so silent endpoint rotations or re-subscribes
    /// update the same server channel in-place instead of creating duplicates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ChannelConfig {
    Bark(BarkConfig),
    Webhook(WebhookConfig),
    WebPush(WebPushConfig),
    Desktop(DesktopConfig),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WebPushPublicKeyResponse {
    pub public_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LastDelivery {
    pub at: Timestamp,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Channel {
    pub id: ChannelId,
    #[serde(rename = "type")]
    pub kind: ChannelType,
    pub name: String,
    pub enabled: bool,
    pub config: ChannelConfig,
    pub session_id: Option<SessionId>,
    pub last_delivery: Option<LastDelivery>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewChannel {
    #[serde(rename = "type")]
    pub kind: ChannelType,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub config: ChannelConfig,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PatchChannel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<ChannelConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ChannelTestResponse {
    pub ok: bool,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DeliveryState {
    Queued,
    Sent,
    Acked,
    Failed,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Delivery {
    pub channel_id: ChannelId,
    pub state: DeliveryState,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub sent_at: Option<Timestamp>,
    pub acked_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Notification {
    pub id: NotificationId,
    pub item_id: ItemId,
    pub title: String,
    pub body: String,
    pub level: NotificationLevel,
    pub fire_at: Timestamp,
    pub created_at: Timestamp,
    #[serde(default)]
    pub deliveries: Vec<Delivery>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AckAction {
    Shown,
    Clicked,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AckRequest {
    pub channel_id: ChannelId,
    pub action: AckAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SnoozeRequest {
    pub minutes: u32,
}

/// Default snooze interval (minutes) used when a wire action specifies bare `"snooze"`.
pub const DEFAULT_SNOOZE_MINUTES: u32 = 10;

/// Target opened when the user activates a notification.
///
/// The click URL is always derived from `NotificationTarget` so `item_id` and `url` can never
/// point to different destinations.
pub type NotificationTarget = DeepLinkRoute;

/// Typed notification action with forward-compatible tolerance for unknown wire values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NotificationAction {
    Open,
    Complete,
    Snooze { minutes: u32 },
    Unknown(String),
}

impl NotificationAction {
    pub fn from_wire(raw: &str) -> Self {
        let trimmed = raw.trim();
        match trimmed {
            "open" => Self::Open,
            "complete" => Self::Complete,
            "snooze" => Self::Snooze {
                minutes: DEFAULT_SNOOZE_MINUTES,
            },
            other => {
                if let Some(mins_str) = other.strip_prefix("snooze:")
                    && let Ok(mins) = mins_str.parse::<u32>()
                {
                    return Self::Snooze {
                        minutes: mins.clamp(1, 1440),
                    };
                }
                Self::Unknown(trimmed.to_string())
            }
        }
    }

    pub fn to_wire(&self) -> String {
        match self {
            Self::Open => "open".to_string(),
            Self::Complete => "complete".to_string(),
            Self::Snooze { minutes } if *minutes == DEFAULT_SNOOZE_MINUTES => "snooze".to_string(),
            Self::Snooze { minutes } => format!("snooze:{}", (*minutes).clamp(1, 1440)),
            Self::Unknown(raw) => raw.clone(),
        }
    }
}

impl Serialize for NotificationAction {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_wire())
    }
}

impl<'de> Deserialize<'de> for NotificationAction {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_wire(&raw))
    }
}

/// Shared cross-channel presentation model for an active notification delivery.
///
/// Distinct from the persisted historical [`Notification`] record (which tracks DB deliveries):
/// `NotificationPayload` carries the content, target, available interactive actions, and whether
/// the message is a synthetic channel test notification (which targets `Home` and requires no ACK).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationPayload {
    pub notification_id: NotificationId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub level: NotificationLevel,
    pub fire_at: Timestamp,
    pub target: NotificationTarget,
    #[serde(default)]
    pub actions: Vec<NotificationAction>,
    #[serde(default)]
    pub is_test: bool,
}

/// Wire JSON format sent to Web Push subscribers (and consumed by `sw.js`).
///
/// Preserves legacy keys (`title`, `body`, `url`, `notification_id`, `item_id`, `level`) while
/// adding structured `target`, `actions`, and `is_test` for upgraded clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushNotificationWire {
    pub notification_id: NotificationId,
    pub item_id: Option<ItemId>,
    pub title: String,
    pub body: String,
    pub url: String,
    pub level: NotificationLevel,
    pub fire_at: Timestamp,
    pub target: NotificationTarget,
    pub actions: Vec<NotificationAction>,
    pub is_test: bool,
}

impl NotificationPayload {
    /// Construct a standard item reminder notification payload.
    pub fn for_item(
        notification_id: NotificationId,
        item_id: ItemId,
        title: String,
        body: String,
        level: NotificationLevel,
        fire_at: Timestamp,
    ) -> Self {
        Self {
            notification_id,
            item_id: Some(item_id),
            title,
            body,
            level,
            fire_at,
            target: NotificationTarget::Item { item_id },
            actions: vec![
                NotificationAction::Open,
                NotificationAction::Complete,
                NotificationAction::Snooze {
                    minutes: DEFAULT_SNOOZE_MINUTES,
                },
            ],
            is_test: false,
        }
    }

    /// Construct a synthetic channel test notification targeting Home with no item actions.
    pub fn for_test(
        notification_id: NotificationId,
        title: String,
        body: String,
        level: NotificationLevel,
        fire_at: Timestamp,
    ) -> Self {
        Self {
            notification_id,
            item_id: None,
            title,
            body,
            level,
            fire_at,
            target: NotificationTarget::Home,
            actions: vec![NotificationAction::Open],
            is_test: true,
        }
    }

    /// Whether the client should send a delivery acknowledgment back to the server.
    pub fn requires_ack(&self) -> bool {
        !self.is_test
    }

    /// Canonical same-origin path derived strictly from `target`.
    pub fn url(&self) -> String {
        self.target.relative_path()
    }

    /// Wire action strings for interactive notification buttons (excluding implicit banner `open`).
    pub fn button_wire_actions(&self) -> Vec<String> {
        self.actions
            .iter()
            .filter(|a| !matches!(a, NotificationAction::Open))
            .map(NotificationAction::to_wire)
            .collect()
    }

    pub fn has_complete_action(&self) -> bool {
        self.target.item_id().is_some()
            && self
                .actions
                .iter()
                .any(|a| matches!(a, NotificationAction::Complete))
    }

    pub fn snooze_action_minutes(&self) -> Option<u32> {
        if self.target.item_id().is_none() {
            return None;
        }
        self.actions.iter().find_map(|a| match a {
            NotificationAction::Snooze { minutes } => Some(*minutes),
            _ => None,
        })
    }

    /// Convert to the Web Push JSON payload consumed by `sw.js`.
    pub fn to_web_push_wire(&self) -> WebPushNotificationWire {
        WebPushNotificationWire {
            notification_id: self.notification_id,
            item_id: self.target.item_id(),
            title: self.title.clone(),
            body: self.body.clone(),
            url: self.url(),
            level: self.level,
            fire_at: self.fire_at,
            target: self.target,
            actions: self.actions.clone(),
            is_test: self.is_test,
        }
    }

    /// Dual-format decoder supporting:
    /// - Canonical `NotificationPayload` JSON
    /// - Legacy/current SSE `notification` JSON (`id`, `item_id`, `actions: Vec<String>`)
    /// - Legacy/current Web Push JSON (`notification_id`, `url`, optional `fire_at`)
    pub fn from_wire_json(json: &str) -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        struct WireNotification {
            #[serde(alias = "id")]
            notification_id: NotificationId,
            #[serde(default)]
            item_id: Option<ItemId>,
            #[serde(default)]
            title: String,
            #[serde(default)]
            body: String,
            #[serde(default)]
            level: NotificationLevel,
            #[serde(default)]
            fire_at: Option<Timestamp>,
            #[serde(default)]
            target: Option<NotificationTarget>,
            #[serde(default)]
            url: Option<String>,
            #[serde(default)]
            actions: Vec<NotificationAction>,
            #[serde(default)]
            is_test: bool,
        }

        let wire: WireNotification = serde_json::from_str(json)?;
        let target = wire
            .target
            .or_else(|| wire.item_id.map(|item_id| NotificationTarget::Item { item_id }))
            .or_else(|| wire.url.as_deref().and_then(DeepLinkRoute::parse))
            .unwrap_or(NotificationTarget::Home);
        let item_id = target.item_id();
        let mut actions = wire.actions;
        if !actions.iter().any(|a| matches!(a, NotificationAction::Open)) {
            actions.insert(0, NotificationAction::Open);
        }
        // Never allow item-mutating actions when target has no item.
        if item_id.is_none() {
            actions.retain(|a| {
                !matches!(
                    a,
                    NotificationAction::Complete | NotificationAction::Snooze { .. }
                )
            });
        }
        Ok(Self {
            notification_id: wire.notification_id,
            item_id,
            title: wire.title,
            body: wire.body,
            level: wire.level,
            fire_at: wire.fire_at.unwrap_or_else(Timestamp::now),
            target,
            actions,
            is_test: wire.is_test,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_wire_roundtrip_and_unknown_tolerance() {
        assert_eq!(NotificationAction::from_wire("open"), NotificationAction::Open);
        assert_eq!(
            NotificationAction::from_wire("complete"),
            NotificationAction::Complete
        );
        assert_eq!(
            NotificationAction::from_wire("snooze"),
            NotificationAction::Snooze { minutes: 10 }
        );
        assert_eq!(
            NotificationAction::from_wire("snooze:15"),
            NotificationAction::Snooze { minutes: 15 }
        );
        assert_eq!(
            NotificationAction::from_wire("archive_future"),
            NotificationAction::Unknown("archive_future".into())
        );

        let wire = serde_json::to_string(&vec![
            NotificationAction::Complete,
            NotificationAction::Snooze { minutes: 10 },
            NotificationAction::Snooze { minutes: 30 },
            NotificationAction::Unknown("future_v2".into()),
        ])
        .unwrap();
        assert_eq!(wire, r#"["complete","snooze","snooze:30","future_v2"]"#);

        let parsed: Vec<NotificationAction> = serde_json::from_str(&wire).unwrap();
        assert_eq!(
            parsed,
            vec![
                NotificationAction::Complete,
                NotificationAction::Snooze { minutes: 10 },
                NotificationAction::Snooze { minutes: 30 },
                NotificationAction::Unknown("future_v2".into()),
            ]
        );
    }

    #[test]
    fn test_payload_targets_home_and_hides_item_actions() {
        let nid = NotificationId::new();
        let ts: Timestamp = "2026-12-26T10:00:00+08:00".parse().unwrap();
        let payload = NotificationPayload::for_test(
            nid,
            "oDoT 测试通知".into(),
            "通道正常".into(),
            NotificationLevel::Active,
            ts,
        );
        assert_eq!(payload.target, NotificationTarget::Home);
        assert_eq!(payload.item_id, None);
        assert_eq!(payload.url(), "/");
        assert!(payload.is_test);
        assert!(!payload.requires_ack());
        assert!(!payload.has_complete_action());
        assert_eq!(payload.snooze_action_minutes(), None);
        assert!(payload.button_wire_actions().is_empty());
    }

    #[test]
    fn dual_format_decodes_legacy_sse_and_web_push_payloads() {
        let nid = NotificationId::new();
        let iid = ItemId::new();
        let ts = "2026-12-26T10:00:00+08:00";

        // Legacy SSE format (`id` + string `actions` including an unknown action)
        let sse_json = serde_json::json!({
            "id": nid,
            "item_id": iid,
            "title": "开会",
            "body": "10 分钟后开始",
            "fire_at": ts,
            "level": "time_sensitive",
            "actions": ["complete", "snooze", "unknown_future_action"]
        })
        .to_string();
        let from_sse = NotificationPayload::from_wire_json(&sse_json).unwrap();
        assert_eq!(from_sse.notification_id, nid);
        assert_eq!(from_sse.target, NotificationTarget::Item { item_id: iid });
        assert_eq!(from_sse.url(), format!("/item/{iid}"));
        assert!(from_sse.has_complete_action());
        assert_eq!(from_sse.snooze_action_minutes(), Some(10));
        assert!(from_sse
            .actions
            .contains(&NotificationAction::Unknown("unknown_future_action".into())));

        // Legacy Web Push format (`notification_id`, `url`, no `fire_at`, no `target`)
        let wp_json = serde_json::json!({
            "notification_id": nid,
            "item_id": null,
            "title": "测试",
            "body": "OK",
            "url": "/",
            "level": "active"
        })
        .to_string();
        let from_wp = NotificationPayload::from_wire_json(&wp_json).unwrap();
        assert_eq!(from_wp.notification_id, nid);
        assert_eq!(from_wp.target, NotificationTarget::Home);
        assert_eq!(from_wp.item_id, None);
        assert_eq!(from_wp.url(), "/");
    }
}
