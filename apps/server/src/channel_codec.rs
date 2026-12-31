use crate::error::AppError;
use crate::security::SecretBox;
use crate::store::traits::StoredChannel;
use protocol::{Channel, ChannelConfig, ChannelType, NewChannel};
use sha2::{Digest, Sha256};

fn sha256_hex(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            hasher.update([0u8]);
        }
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Normalize an HTTP(S) URL for comparison and storage: trims whitespace, lowercases scheme and
/// authority (host), strips redundant trailing slashes on bare origins/paths, and preserves
/// case-sensitive path/query segments.
pub fn normalize_channel_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(scheme_end) = trimmed.find("://") else {
        return trimmed.trim_end_matches('/').to_string();
    };
    let scheme = trimmed[..scheme_end].to_ascii_lowercase();
    let rest = &trimmed[scheme_end + 3..];
    let split_idx = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest[..split_idx].to_ascii_lowercase();
    let tail = &rest[split_idx..];

    if tail.is_empty() || tail == "/" {
        format!("{scheme}://{authority}")
    } else if !tail.contains(['?', '#']) {
        let stripped = tail.trim_end_matches('/');
        if stripped.is_empty() {
            format!("{scheme}://{authority}")
        } else {
            format!("{scheme}://{authority}{stripped}")
        }
    } else {
        format!("{scheme}://{authority}{tail}")
    }
}

/// Normalize channel config fields in-place prior to validation, hashing, and encryption.
pub fn normalize_channel_config(cfg: &mut ChannelConfig) {
    match cfg {
        ChannelConfig::Bark(b) => {
            b.server = normalize_channel_url(&b.server);
            b.device_key = b.device_key.trim().trim_matches('/').to_string();
        }
        ChannelConfig::Webhook(w) => {
            w.url = normalize_channel_url(&w.url);
        }
        ChannelConfig::WebPush(wp) => {
            wp.endpoint = wp.endpoint.trim().to_string();
            wp.p256dh = wp.p256dh.trim().to_string();
            wp.auth = wp.auth.trim().to_string();
            wp.device_id = wp
                .device_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        ChannelConfig::Desktop(d) => {
            d.platform = d
                .platform
                .as_deref()
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty());
            d.device_id = d
                .device_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }
}

/// Normalize incoming channel creation payload in-place.
pub fn normalize_new_channel(input: &mut NewChannel) {
    input.name = input.name.trim().to_string();
    normalize_channel_config(&mut input.config);
}

/// Deterministic, non-reversible identity key for a Web Push subscription endpoint (legacy
/// fallback when a client does not provide a persistent `device_id`).
pub fn web_push_subscription_key(endpoint: &str) -> String {
    sha256_hex(&[endpoint.trim()])
}

/// Deterministic, non-reversible identity key for a persistent PWA/browser `device_id`.
pub fn web_push_device_key(device_id: &str) -> String {
    sha256_hex(&["web_push_device", device_id.trim()])
}

/// Deterministic, non-reversible identity key for a Bark target (`server` + `device_key`).
pub fn bark_dedup_key(server: &str, device_key: &str) -> String {
    let norm_server = normalize_channel_url(server);
    let norm_key = device_key.trim().trim_matches('/');
    sha256_hex(&["bark", &norm_server, norm_key])
}

/// Deterministic, non-reversible identity key for a Webhook target URL.
pub fn webhook_dedup_key(url: &str) -> String {
    let norm_url = normalize_channel_url(url);
    sha256_hex(&["webhook", &norm_url])
}

/// Deterministic identity key for a persistent Desktop `device_id`.
pub fn desktop_device_key(device_id: &str) -> String {
    sha256_hex(&["desktop_device", device_id.trim()])
}

/// Whether two legacy desktop channels (without `device_id`) share the same normalized device label.
/// Used solely to safely rebind *disabled* legacy rows after logout without hijacking another
/// live desktop machine that happens to share the same hostname.
pub fn desktop_legacy_label_matches(
    name_a: &str,
    platform_a: Option<&str>,
    name_b: &str,
    platform_b: Option<&str>,
) -> bool {
    name_a.trim().to_lowercase() == name_b.trim().to_lowercase()
        && platform_a.unwrap_or("").trim().to_ascii_lowercase()
            == platform_b.unwrap_or("").trim().to_ascii_lowercase()
}

/// Compute the deterministic deduplication key for any validated channel.
/// Returns `None` for legacy `Desktop` channels without `device_id` so two live machines with the
/// same default hostname never collide in the unique index.
pub fn channel_dedup_key(kind: ChannelType, cfg: &ChannelConfig) -> Option<String> {
    match (kind, cfg) {
        (ChannelType::WebPush, ChannelConfig::WebPush(wp)) => {
            if let Some(did) = wp.device_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(web_push_device_key(did))
            } else if !wp.endpoint.trim().is_empty() {
                Some(web_push_subscription_key(&wp.endpoint))
            } else {
                None
            }
        }
        (ChannelType::Bark, ChannelConfig::Bark(b))
            if !b.server.trim().is_empty() && !b.device_key.trim().trim_matches('/').is_empty() =>
        {
            Some(bark_dedup_key(&b.server, &b.device_key))
        }
        (ChannelType::Webhook, ChannelConfig::Webhook(w)) if !w.url.trim().is_empty() => {
            Some(webhook_dedup_key(&w.url))
        }
        (ChannelType::Desktop, ChannelConfig::Desktop(d)) => d
            .device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(desktop_device_key),
        _ => None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_channel_urls_and_computes_consistent_dedup_keys() {
        assert_eq!(
            normalize_channel_url("  HTTPS://API.Day.App/  "),
            "https://api.day.app"
        );
        assert_eq!(
            normalize_channel_url("https://Hook.Example.COM/Sub/Path/"),
            "https://hook.example.com/Sub/Path"
        );
        assert_eq!(
            normalize_channel_url("https://Hook.Example.COM/Push?Token=AbC"),
            "https://hook.example.com/Push?Token=AbC"
        );

        assert_eq!(
            bark_dedup_key("https://api.day.app/", " /KeyAbC123/ "),
            bark_dedup_key("HTTPS://API.DAY.APP", "KeyAbC123")
        );
        assert_ne!(
            bark_dedup_key("https://api.day.app", "KeyA"),
            bark_dedup_key("https://api.day.app", "KeyB")
        );

        assert_eq!(
            webhook_dedup_key("https://Example.COM/hook/"),
            webhook_dedup_key("https://example.com/hook")
        );
        assert_eq!(
            desktop_device_key("  dev-uuid-1 "),
            desktop_device_key("dev-uuid-1")
        );
        assert_eq!(
            web_push_device_key("  pwa-uuid-1 "),
            web_push_device_key("pwa-uuid-1")
        );
        assert!(desktop_legacy_label_matches(
            "  Work-PC ",
            Some("Windows"),
            "work-pc",
            Some("windows")
        ));
        assert!(!desktop_legacy_label_matches(
            "Work-PC",
            Some("windows"),
            "Work-PC",
            Some("linux")
        ));
    }
}
