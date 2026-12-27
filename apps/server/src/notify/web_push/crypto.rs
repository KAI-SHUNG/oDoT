use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use ring::{
    aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    agreement::{self, ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey},
    rand::{SecureRandom, SystemRandom},
};
use sha2::Sha256;

const RECORD_SIZE: u32 = 4096;

fn decode_base64_flexible(input: &str) -> Result<Vec<u8>, String> {
    let trimmed = input.trim().trim_end_matches('=');
    let normalized = trimmed.replace('+', "-").replace('/', "_");
    URL_SAFE_NO_PAD
        .decode(normalized)
        .map_err(|e| format!("invalid base64 key: {e}"))
}

/// Derive RFC 8291 CEK (16 bytes) and NONCE (12 bytes) from ECDH shared secret and keys.
pub(crate) fn derive_cek_and_nonce(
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

    encrypt_with_materials(
        &ecdh_secret,
        &auth_secret,
        &ua_public,
        as_public,
        &salt,
        plaintext,
    )
}

pub(crate) fn encrypt_with_materials(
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

    let unbound = UnboundKey::new(&AES_128_GCM, &cek)
        .map_err(|e| format!("AES-128-GCM key init failed: {e}"))?;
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
        assert_eq!(&body[0..16], &salt);
        assert_eq!(u32::from_be_bytes(body[16..20].try_into().unwrap()), 4096);
        assert_eq!(body[20], 65);
        assert_eq!(&body[21..86], as_public.as_slice());

        let mut ct = body[86..].to_vec();
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &cek).unwrap());
        let decrypted = key
            .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut ct)
            .unwrap();
        assert_eq!(
            decrypted,
            [plaintext.as_slice(), &[0x02]].concat().as_slice()
        );
    }
}
