use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use std::fs;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone)]
pub struct VapidKeyPair {
    key_pair: Arc<EcdsaKeyPair>,
    public_key_b64: String,
    rng: SystemRandom,
}

impl VapidKeyPair {
    pub fn generate() -> Self {
        let rng = SystemRandom::new();
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .expect("generate P-256 VAPID key");
        Self::from_pkcs8(doc.as_ref()).expect("parse generated PKCS#8 VAPID key")
    }

    pub fn from_pkcs8(pkcs8_bytes: &[u8]) -> Result<Self, String> {
        let rng = SystemRandom::new();
        let key_pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8_bytes, &rng)
                .map_err(|e| format!("invalid VAPID PKCS#8 key: {e}"))?;
        let pub_bytes = key_pair.public_key().as_ref();
        if pub_bytes.len() != 65 || pub_bytes[0] != 0x04 {
            return Err(format!(
                "unexpected VAPID public key length {} (expected 65 uncompressed bytes)",
                pub_bytes.len()
            ));
        }
        let public_key_b64 = URL_SAFE_NO_PAD.encode(pub_bytes);
        Ok(Self {
            key_pair: Arc::new(key_pair),
            public_key_b64,
            rng,
        })
    }

    /// Load VAPID keypair from `ODOT_VAPID_PRIVATE_KEY` (base64url PKCS#8 DER) or `path`,
    /// or generate and persist a fresh P-256 keypair at `path` (0600 on Unix).
    pub fn load_or_create(path: &Path) -> Result<Self, std::io::Error> {
        if let Ok(env_key) = std::env::var("ODOT_VAPID_PRIVATE_KEY")
            && !env_key.trim().is_empty()
        {
            let trimmed = env_key.trim().trim_end_matches('=');
            let normalized = trimmed.replace('+', "-").replace('/', "_");
            let bytes = URL_SAFE_NO_PAD
                .decode(normalized)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            return Self::from_pkcs8(&bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e));
        }

        if path.exists() {
            let bytes = fs::read(path)?;
            return Self::from_pkcs8(&bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e));
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let rng = SystemRandom::new();
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|e| std::io::Error::other(format!("failed to generate VAPID key: {e}")))?;
        fs::write(path, doc.as_ref())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
        Self::from_pkcs8(doc.as_ref())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Base64url-encoded (no padding) 65-byte uncompressed P-256 public key (`applicationServerKey`).
    pub fn public_key_base64url(&self) -> &str {
        &self.public_key_b64
    }

    /// Build RFC 8292 `Authorization: vapid t=<jwt>, k=<pub>` header value.
    pub fn authorization_header(
        &self,
        audience: &str,
        subject: &str,
        exp_unix_secs: u64,
    ) -> Result<String, String> {
        let jwt = self.sign_jwt(audience, subject, exp_unix_secs)?;
        Ok(format!("vapid t={jwt}, k={}", self.public_key_b64))
    }

    pub fn sign_jwt(
        &self,
        audience: &str,
        subject: &str,
        exp_unix_secs: u64,
    ) -> Result<String, String> {
        let header = URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
        let claims_json = serde_json::json!({
            "aud": audience,
            "exp": exp_unix_secs,
            "sub": subject,
        })
        .to_string();
        let claims = URL_SAFE_NO_PAD.encode(claims_json.as_bytes());
        let signing_input = format!("{header}.{claims}");
        let sig = self
            .key_pair
            .sign(&self.rng, signing_input.as_bytes())
            .map_err(|e| format!("failed to sign VAPID JWT: {e}"))?;
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.as_ref());
        Ok(format!("{signing_input}.{sig_b64}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};

    #[test]
    fn generates_and_verifies_es256_vapid_jwt() {
        let vapid = VapidKeyPair::generate();
        let pub_raw = URL_SAFE_NO_PAD.decode(vapid.public_key_base64url()).unwrap();
        assert_eq!(pub_raw.len(), 65);
        assert_eq!(pub_raw[0], 0x04);

        let jwt = vapid
            .sign_jwt("https://web.push.apple.com", "mailto:notifications@odot.app", 1_900_000_000)
            .unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);

        let sig = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert_eq!(sig.len(), 64);

        let signing_input = format!("{}.{}", parts[0], parts[1]);
        let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &pub_raw);
        verifier.verify(signing_input.as_bytes(), &sig).unwrap();
    }

    #[test]
    fn persists_and_reloads_same_public_key() {
        let dir = std::env::temp_dir().join(format!("odot-vapid-test-{}", uuid::Uuid::now_v7()));
        let key_path = dir.join("vapid.key");
        let first = VapidKeyPair::load_or_create(&key_path).unwrap();
        let second = VapidKeyPair::load_or_create(&key_path).unwrap();
        assert_eq!(first.public_key_base64url(), second.public_key_base64url());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
