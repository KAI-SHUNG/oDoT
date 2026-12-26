use crate::events::EventHub;
use crate::notify::{DeliveryContext, Notifier, NotifyError, SendOutcome};
use async_trait::async_trait;
use protocol::{ChannelType, NotificationTarget, SseEvent};
use std::sync::Arc;

pub struct DesktopNotifier {
    hub: Arc<EventHub>,
}

impl DesktopNotifier {
    pub fn new(hub: Arc<EventHub>) -> Self {
        Self { hub }
    }
}

#[async_trait]
impl Notifier for DesktopNotifier {
    fn channel_type(&self) -> ChannelType {
        ChannelType::Desktop
    }

    async fn send(&self, ctx: &DeliveryContext) -> Result<SendOutcome, NotifyError> {
        let Some(session_id) = ctx.channel.session_id else {
            return Err(NotifyError::Permanent("desktop channel has no bound session".into()));
        };

        if !self.hub.is_session_online(session_id) {
            return Ok(SendOutcome::DeferredOffline);
        }

        match ctx.payload.target {
            NotificationTarget::Item { item_id } if !ctx.payload.is_test => {
                self.hub.publish_to(
                    session_id,
                    SseEvent::Notification {
                        id: ctx.payload.notification_id,
                        item_id,
                        title: ctx.payload.title.clone(),
                        body: ctx.payload.body.clone(),
                        fire_at: ctx.payload.fire_at,
                        level: ctx.payload.level,
                        actions: ctx.payload.button_wire_actions(),
                    },
                );
                Ok(SendOutcome::PushedPendingAck)
            }
            _ => {
                // Synthetic test notifications target Home without fabricating a random ItemId.
                // Emitted on a dedicated SSE event so older clients ignore it safely.
                self.hub.publish_to(
                    session_id,
                    SseEvent::TestNotification {
                        id: ctx.payload.notification_id,
                        title: ctx.payload.title.clone(),
                        body: ctx.payload.body.clone(),
                        fire_at: ctx.payload.fire_at,
                        level: ctx.payload.level,
                    },
                );
                Ok(SendOutcome::Sent)
            }
        }
    }
}
