pub mod bark;
pub mod desktop;
pub mod dispatcher;
pub mod web_push;
pub mod webhook;

use async_trait::async_trait;
use protocol::{Channel, ChannelType, NotificationPayload};

#[derive(Debug, Clone)]
pub struct DeliveryContext {
    pub payload: NotificationPayload,
    pub channel: Channel,
    pub web_base_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    Sent,
    PushedPendingAck,
    DeferredOffline,
}

#[derive(Debug, Clone)]
pub enum NotifyError {
    Transient(String),
    Permanent(String),
    SubscriptionExpired(String),
}

#[async_trait]
pub trait Notifier: Send + Sync {
    fn channel_type(&self) -> ChannelType;
    async fn send(&self, ctx: &DeliveryContext) -> Result<SendOutcome, NotifyError>;
}

/// Narrow interface for synchronous channel test-sends, decoupling `service::channels` from
/// the concrete `Dispatcher` implementation.
#[async_trait]
pub trait TestNotificationSender: Send + Sync {
    async fn send_test(&self, channel: Channel) -> Result<u64, NotifyError>;
}
