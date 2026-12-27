use crate::push::{
    PushSupport, current_browser_subscription, request_permission_and_subscribe,
    unsubscribe_browser_push,
};
use crate::services::channels::{ChannelService, DisablePushOutcome, evaluate_disable_push};
use protocol::{Channel, ChannelConfig, ChannelId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VapidKeyState {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalPushStatus {
    Probing,
    NotSecureContext,
    IosNeedsHomeScreen,
    Unsupported,
    Denied,
    ProbeFailed(String),
    ReadyToEnable {
        key_state: VapidKeyState,
    },
    /// Browser already holds a PushSubscription, but the server has no matching channel yet
    /// (e.g., previous server registration failed); retry only re-registers with the server.
    PendingServerRegistration {
        endpoint: String,
        key_state: VapidKeyState,
    },
    Enabled {
        channel: Channel,
    },
    /// Server channel is disabled without a delivery failure reason.
    Disabled {
        channel: Channel,
    },
    /// Server channel was auto-disabled due to a failed/expired upstream subscription.
    Expired {
        channel: Channel,
        reason: Option<String>,
    },
}

/// Find the remote `WebPush` channel matching this browser's current push endpoint, if any.
pub fn find_matching_web_push_channel(
    support: Option<&PushSupport>,
    channels: &[Channel],
) -> Option<Channel> {
    let Some(PushSupport::Ready {
        endpoint: Some(ep),
    }) = support
    else {
        return None;
    };
    channels
        .iter()
        .find(|ch| matches!(&ch.config, ChannelConfig::WebPush(wp) if wp.endpoint == *ep))
        .cloned()
}

/// Pure status derivation combining browser probe state, matched remote channel, and VAPID key
/// prefetch state so UI cards cleanly distinguish unsubscribed, pending registration, enabled,
/// disabled, expired, and probe errors.
pub fn derive_local_push_status(
    support: Option<&PushSupport>,
    matched_channel: Option<Channel>,
    channels_loading: bool,
    key_state: VapidKeyState,
) -> LocalPushStatus {
    let Some(sup) = support else {
        return LocalPushStatus::Probing;
    };
    match sup {
        PushSupport::NotSecureContext => LocalPushStatus::NotSecureContext,
        PushSupport::IosNeedsHomeScreen => LocalPushStatus::IosNeedsHomeScreen,
        PushSupport::Unsupported => LocalPushStatus::Unsupported,
        PushSupport::Denied => LocalPushStatus::Denied,
        PushSupport::ProbeFailed(err) => LocalPushStatus::ProbeFailed(err.clone()),
        PushSupport::Ready { endpoint } => {
            if let Some(ch) = matched_channel {
                if ch.enabled {
                    LocalPushStatus::Enabled { channel: ch }
                } else if let Some(ld) = ch.last_delivery.as_ref().filter(|d| !d.ok) {
                    let reason = ld.error.clone();
                    LocalPushStatus::Expired {
                        channel: ch,
                        reason,
                    }
                } else {
                    LocalPushStatus::Disabled { channel: ch }
                }
            } else if let Some(ep) = endpoint {
                if channels_loading {
                    LocalPushStatus::Probing
                } else {
                    LocalPushStatus::PendingServerRegistration {
                        endpoint: ep.clone(),
                        key_state,
                    }
                }
            } else {
                LocalPushStatus::ReadyToEnable { key_state }
            }
        }
    }
}

/// Orchestrates local browser PushSubscription and remote server channel registration/cleanup.
#[derive(Clone)]
pub struct PushSubscriptionService {
    channels: ChannelService,
}

impl PushSubscriptionService {
    pub fn new(channels: ChannelService) -> Self {
        Self { channels }
    }

    /// Enable Web Push on this device or complete pending server registration if the browser
    /// already holds a matching PushSubscription. Requires a pre-fetched `vapid_public_key` so
    /// iOS Safari user-gesture activation is never lost waiting on a network round-trip.
    pub async fn enable_or_register(
        &self,
        device_name: String,
        vapid_public_key: &str,
        prefer_existing_sub: bool,
    ) -> Result<Channel, String> {
        let sub = if prefer_existing_sub
            && let Ok(Some(existing)) = current_browser_subscription(vapid_public_key).await
        {
            existing
        } else {
            request_permission_and_subscribe(vapid_public_key).await?
        };

        self.channels
            .create_web_push_channel(device_name, sub.endpoint, sub.p256dh, sub.auth)
            .await
            .map_err(|err| format!("本机已订阅，但服务端登记失败（{err}），可点击重试仅补登记"))
    }

    /// Unsubscribe the local browser and remove the matching remote channel, reporting partial
    /// failures honestly via [`evaluate_disable_push`].
    pub async fn disable(&self, matched_channel_id: Option<ChannelId>) -> (DisablePushOutcome, String) {
        let local_res = unsubscribe_browser_push().await.map(|_| ());
        let server_res = match matched_channel_id {
            Some(cid) => Some(
                self.channels
                    .delete_channel(cid)
                    .await
                    .map_err(|e| e.to_string()),
            ),
            None => None,
        };
        evaluate_disable_push(local_res, server_res)
    }

    /// Delete any channel from the channel list; if it matches THIS device's active Web Push
    /// subscription, reuse the full dual-side disable flow so no orphaned local subscription remains.
    pub async fn delete_channel_syncing_local(
        &self,
        id: ChannelId,
        matched_local_id: Option<ChannelId>,
    ) -> Result<String, String> {
        if matched_local_id == Some(id) {
            let (outcome, msg) = self.disable(Some(id)).await;
            return match outcome {
                DisablePushOutcome::Disabled => Ok(msg),
                _ => Err(msg),
            };
        }
        self.channels
            .delete_channel(id)
            .await
            .map(|()| "已删除通知通道".to_string())
            .map_err(|e| format!("删除失败：{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ChannelType, LastDelivery, Timestamp, WebPushConfig};

    fn web_push_channel(enabled: bool, last_delivery: Option<LastDelivery>) -> Channel {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        Channel {
            id: ChannelId::new(),
            kind: ChannelType::WebPush,
            name: "我的 iPhone".into(),
            enabled,
            config: ChannelConfig::WebPush(WebPushConfig {
                endpoint: "https://web.push.apple.com/sub-1".into(),
                p256dh: "k".into(),
                auth: "a".into(),
            }),
            session_id: None,
            created_at: now,
            last_delivery,
        }
    }

    #[test]
    fn distinguishes_probe_failed_pending_registration_disabled_and_expired() {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();

        // 1. Probe error is distinct from Unsupported/Ready
        let s_err = derive_local_push_status(
            Some(&PushSupport::ProbeFailed("sw error".into())),
            None,
            false,
            VapidKeyState::Ready,
        );
        assert_eq!(s_err, LocalPushStatus::ProbeFailed("sw error".into()));

        // 2. Local endpoint present, channels finished loading, no server match -> PendingServerRegistration
        let ready_ep = PushSupport::Ready {
            endpoint: Some("https://web.push.apple.com/sub-1".into()),
        };
        let s_pending =
            derive_local_push_status(Some(&ready_ep), None, false, VapidKeyState::Ready);
        assert!(matches!(
            s_pending,
            LocalPushStatus::PendingServerRegistration { .. }
        ));

        // While channels are still loading, do NOT jump to PendingServerRegistration prematurely
        let s_loading =
            derive_local_push_status(Some(&ready_ep), None, true, VapidKeyState::Ready);
        assert_eq!(s_loading, LocalPushStatus::Probing);

        // 3. enabled=false without failure reason -> Disabled (NOT Expired)
        let disabled_ch = web_push_channel(false, None);
        let s_disabled = derive_local_push_status(
            Some(&ready_ep),
            Some(disabled_ch),
            false,
            VapidKeyState::Ready,
        );
        assert!(matches!(s_disabled, LocalPushStatus::Disabled { .. }));

        // 4. enabled=false with failed last_delivery -> Expired with reason
        let expired_ch = web_push_channel(
            false,
            Some(LastDelivery {
                at: now,
                ok: false,
                error: Some("HTTP 410 Gone".into()),
            }),
        );
        let s_expired = derive_local_push_status(
            Some(&ready_ep),
            Some(expired_ch),
            false,
            VapidKeyState::Ready,
        );
        assert!(matches!(
            s_expired,
            LocalPushStatus::Expired {
                reason: Some(ref r),
                ..
            } if r == "HTTP 410 Gone"
        ));

        // 5. Ready without endpoint preserves key_state (Loading / Ready / Failed)
        let ready_none = PushSupport::Ready { endpoint: None };
        assert_eq!(
            derive_local_push_status(Some(&ready_none), None, false, VapidKeyState::Loading),
            LocalPushStatus::ReadyToEnable {
                key_state: VapidKeyState::Loading
            }
        );
    }
}
