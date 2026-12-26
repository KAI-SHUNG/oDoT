use crate::config::WebPushNotifyConfig;
use crate::notify::{DeliveryContext, Notifier, NotifyError, SendOutcome};
use crate::security::VapidKeyPair;
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use protocol::{ChannelConfig, ChannelType, NotificationLevel};
use ring::{
    aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    agreement::{self, ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey},
    rand::{SecureRandom, SystemRandom},
};
use sha2::Sha256;
use std::time::Duration;

const RECORD_SIZE: u32 = 4096;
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

fn urgency_header(level: NotificationLevel) -> &'static str {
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

fn decode_base64_flexible(input: &str) -> Result<Vec<u8>, String> {
    let trimmed = input.trim().trim_end_matches('=');
    let normalized = trimmed.replace('+', "-").replace('/', "_");
    URL_SAFE_NO_PAD
        .decode(normalized)
        .map_err(|e| format!("invalid base64 key: {e}"))
}

/// Derive RFC 8291 CEK (16 bytes) and NONCE (12 bytes) from ECDH shared secret and keys.
fn derive_cek_and_nonce(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
    salt: &[u8; 16],
) -> Result<([u8; 16], [u8; 12]), String> {
    let mut key_info = Vec::with_capacity(14 + ua_public.len() + as_public.len());
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public);

    let hk_key = Hkdf::<Sha256>::new(Some(auth_secret), ecdh_secret);
    let mut ikm = [0u8; 32];
    hk_key
        .expand(&key_info, &mut ikm)
        .map_err(|e| format!("HKDF expand IKM failed: {e}"))?;

    let hk_cek = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    hk_cek
        .expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|e| format!("HKDF expand CEK failed: {e}"))?;

    let mut nonce = [0u8; 12];
    hk_cek
        .expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|e| format!("HKDF expand nonce failed: {e}"))?;

    Ok((cek, nonce))
}

/// Encrypt a Web Push payload according to RFC 8291 + RFC 8188 (`aes128gcm`).
pub fn encrypt_web_push_payload(
    ua_public_b64: &str,
    auth_b64: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let ua_public = decode_base64_flexible(ua_public_b64)?;
    if ua_public.len() != 65 || ua_public[0] != 0x04 {
        return Err(format!(
            "invalid p256dh key length {} (expected 65 uncompressed bytes)",
            ua_public.len()
        ));
    }
    let auth_secret = decode_base64_flexible(auth_b64)?;
    if auth_secret.len() != 16 {
        return Err(format!(
            "invalid auth secret length {} (expected 16 bytes)",
            auth_secret.len()
        ));
    }

    let rng = SystemRandom::new();
    let as_private = EphemeralPrivateKey::generate(&ECDH_P256, &rng)
        .map_err(|e| format!("failed to generate ephemeral ECDH key: {e}"))?;
    let as_public_key = as_private
        .compute_public_key()
        .map_err(|e| format!("failed to compute ephemeral public key: {e}"))?;
    let as_public = as_public_key.as_ref();

    let peer = UnparsedPublicKey::new(&ECDH_P256, &ua_public);
    let ecdh_secret = agreement::agree_ephemeral(as_private, &peer, |shared| shared.to_vec())
        .map_err(|_| "ECDH agreement failed: invalid subscriber p256dh key".to_string())?;

    let mut salt = [0u8; 16];
    rng.fill(&mut salt)
        .map_err(|e| format!("failed to generate random salt: {e}"))?;

    encrypt_with_materials(&ecdh_secret, &auth_secret, &ua_public, as_public, &salt, plaintext)
}

fn encrypt_with_materials(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
    salt: &[u8; 16],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let (cek, nonce_bytes) =
        derive_cek_and_nonce(ecdh_secret, auth_secret, ua_public, as_public, salt)?;

    // RFC 8188 single final record: plaintext || 0x02 delimiter
    let mut in_out = Vec::with_capacity(plaintext.len() + 1 + AES_128_GCM.tag_len());
    in_out.extend_from_slice(plaintext);
    in_out.push(0x02);

    let unbound =
        UnboundKey::new(&AES_128_GCM, &cek).map_err(|e| format!("AES-128-GCM key init failed: {e}"))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut in_out)
        .map_err(|e| format!("AES-128-GCM encryption failed: {e}"))?;

    // RFC 8188 header: salt(16) || rs(4 BE) || idlen(1) || keyid(65) || ciphertext+tag
    let mut body = Vec::with_capacity(16 + 4 + 1 + as_public.len() + in_out.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_public.len() as u8);
    body.extend_from_slice(as_public);
    body.extend_from_slice(&in_out);
    Ok(body)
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
        let exp = (ctx.fire_at.as_millisecond() / 1000).max(0) as u64 + VAPID_EXP_SECS;
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Ensure exp is always at least 12h from wall clock (protects delayed/test deliveries)
        let exp = exp.max(now_unix + VAPID_EXP_SECS);
        let subject = vapid_subject(ctx, &self.config.subject);
        let auth_header = self
            .vapid
            .authorization_header(&origin, &subject, exp)
            .map_err(NotifyError::Permanent)?;

        let url = match ctx.item_id {
            Some(id) => format!("/item/{id}"),
            None => "/".to_string(),
        };
        let payload = serde_json::json!({
            "title": ctx.title,
            "body": ctx.body,
            "url": url,
            "notification_id": ctx.notification_id,
            "item_id": ctx.item_id,
            "level": ctx.level,
        });
        let plaintext = serde_json::to_vec(&payload)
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
            .header("Urgency", urgency_header(ctx.level))
            .body(encrypted)
            .send()
            .await
            .map_err(|e| NotifyError::Transient(e.to_string()))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();

        if status.is_success() {
            return Ok(SendOutcome::Sent);
        }

        let code = status.as_u16();
        if code == 404 || code == 410 {
            Err(NotifyError::SubscriptionExpired(format!(
                "HTTP {status}: 推送订阅已失效，请在本机重新开启通知"
            )))
        } else if (400..500).contains(&code) && code != 429 && code != 408 {
            Err(NotifyError::Permanent(format!("HTTP {status}: {text}")))
        } else {
            Err(NotifyError::Transient(format!("HTTP {status}: {text}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc8291_appendix_a_test_vector() {
        // Official RFC 8291 Section 5 / Appendix A test vector
        let ua_public = URL_SAFE_NO_PAD
            .decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4")
            .unwrap();
        let as_public = URL_SAFE_NO_PAD
            .decode("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8")
            .unwrap();
        let ecdh_secret = URL_SAFE_NO_PAD
            .decode("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs")
            .unwrap();
        let auth_secret = URL_SAFE_NO_PAD.decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
        let salt_vec = URL_SAFE_NO_PAD.decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let salt: [u8; 16] = salt_vec.try_into().unwrap();
        let plaintext = b"When I grow up, I want to be a watermelon";

        let body = encrypt_with_materials(
            &ecdh_secret,
            &auth_secret,
            &ua_public,
            &as_public,
            &salt,
            plaintext,
        )
        .unwrap();

        // Verify CEK & Nonce match RFC 8291 Section 5 byte-for-byte
        let (cek, nonce) =
            derive_cek_and_nonce(&ecdh_secret, &auth_secret, &ua_public, &as_public, &salt)
                .unwrap();
        assert_eq!(
            URL_SAFE_NO_PAD.encode(cek),
            "oIhVW04MRdy2XN9CiKLxTg",
            "CEK must match RFC 8291 Section 5"
        );
        assert_eq!(
            URL_SAFE_NO_PAD.encode(nonce),
            "4h_95klXJ5E_qnoN",
            "NONCE must match RFC 8291 Section 5"
        );
        // Verify decrypting the produced aes128gcm body recovers exact plaintext + 0x02 delimiter
        assert_eq!(&body[0..16], &salt);
        assert_eq!(u32::from_be_bytes(body[16..20].try_into().unwrap()), 4096);
        assert_eq!(body[20], 65);
        assert_eq!(&body[21..86], as_public.as_slice());

        let mut ct = body[86..].to_vec();
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &cek).unwrap());
        let decrypted = key
            .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut ct)
            .unwrap();
        assert_eq!(decrypted, [plaintext.as_slice(), &[0x02]].concat().as_slice());
    }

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
}
