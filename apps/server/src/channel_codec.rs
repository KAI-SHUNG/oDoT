use crate::error::AppError;
use crate::security::SecretBox;
use crate::store::traits::StoredChannel;
use protocol::{Channel, ChannelConfig, ChannelType};
use sha2::{Digest, Sha256};

/// Deterministic, non-reversible identity key for a Web Push subscription endpoint.
/// Used for indexed database uniqueness without exposing raw push endpoints in indexes or logs.
pub fn web_push_subscription_key(endpoint: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(endpoint.trim().as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn encrypt_channel_config(
    cfg: &ChannelConfig,
    aad: &[u8],
    sb: &SecretBox,
) -> Result<String, AppError> {
    let mut cloned = cfg.clone();
    match &mut cloned {
        ChannelConfig::Bark(b) => {
            b.device_key = sb
                .encrypt(&b.device_key, aad)
                .map_err(AppError::Internal)?;
            if let Some(enc) = &mut b.encryption {
                enc.key = sb.encrypt(&enc.key, aad).map_err(AppError::Internal)?;
            }
        }
        ChannelConfig::Webhook(w) => {
            if let Some(sec) = &mut w.secret {
                *sec = sb.encrypt(sec, aad).map_err(AppError::Internal)?;
            }
        }
        ChannelConfig::WebPush(wp) => {
            wp.p256dh = sb.encrypt(&wp.p256dh, aad).map_err(AppError::Internal)?;
            wp.auth = sb.encrypt(&wp.auth, aad).map_err(AppError::Internal)?;
        }
        ChannelConfig::Desktop(_) => {}
    }
    serde_json::to_string(&cloned).map_err(|e| AppError::Internal(e.to_string()))
}

pub fn decrypt_stored_channel(
    stored: StoredChannel,
    sb: &SecretBox,
) -> Result<Channel, AppError> {
    let aad = stored.id.to_string();
    let mut cfg: ChannelConfig = match stored.kind {
        ChannelType::Bark => ChannelConfig::Bark(
            serde_json::from_str(&stored.encrypted_config_json)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        ChannelType::Desktop => ChannelConfig::Desktop(
            serde_json::from_str(&stored.encrypted_config_json).unwrap_or_default(),
        ),
        ChannelType::Webhook => ChannelConfig::Webhook(
            serde_json::from_str(&stored.encrypted_config_json)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        ChannelType::WebPush => ChannelConfig::WebPush(
            serde_json::from_str(&stored.encrypted_config_json)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
    };

    match &mut cfg {
        ChannelConfig::Bark(b) => {
            b.device_key = sb
                .decrypt(&b.device_key, aad.as_bytes())
                .map_err(AppError::Internal)?;
            if let Some(enc) = &mut b.encryption {
                enc.key = sb
                    .decrypt(&enc.key, aad.as_bytes())
                    .map_err(AppError::Internal)?;
            }
        }
        ChannelConfig::Webhook(w) => {
            if let Some(sec) = &mut w.secret {
                *sec = sb
                    .decrypt(sec, aad.as_bytes())
                    .map_err(AppError::Internal)?;
            }
        }
        ChannelConfig::WebPush(wp) => {
            wp.p256dh = sb
                .decrypt(&wp.p256dh, aad.as_bytes())
                .map_err(AppError::Internal)?;
            wp.auth = sb
                .decrypt(&wp.auth, aad.as_bytes())
                .map_err(AppError::Internal)?;
        }
        ChannelConfig::Desktop(_) => {}
    }

    Ok(Channel {
        id: stored.id,
        kind: stored.kind,
        name: stored.name,
        enabled: stored.enabled,
        config: cfg,
        session_id: stored.session_id,
        last_delivery: stored.last_delivery,
        created_at: stored.created_at,
    })
}
