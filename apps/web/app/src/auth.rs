use crate::storage::{AUTH_KEY, DEVICE_ID_KEY, StorageScope, get_json, remove, set_json};
use protocol::{ChannelId, SessionId, Timestamp};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCredential {
    pub token: String,
    pub session_id: SessionId,
    pub expires_at: Option<Timestamp>,
    pub api_base: String,
    #[serde(default)]
    pub public_device: bool,
}

/// Load stored credential if present and matching `api_base`.
pub fn load_credential(api_base: &str) -> Option<StoredCredential> {
    let cred: StoredCredential = get_json(StorageScope::Session, AUTH_KEY)
        .or_else(|| get_json(StorageScope::Local, AUTH_KEY))?;
    if cred.api_base == api_base {
        Some(cred)
    } else {
        clear_credential();
        None
    }
}

pub fn save_credential(cred: &StoredCredential) {
    clear_credential();
    let scope = if cred.public_device {
        StorageScope::Session
    } else {
        StorageScope::Local
    };
    set_json(scope, AUTH_KEY, cred);
}

pub fn clear_credential() {
    remove(StorageScope::Local, AUTH_KEY);
    remove(StorageScope::Session, AUTH_KEY);
}

/// Persistent per-browser/PWA installation device UUID used to deduplicate Web Push channels
/// across silent push endpoint rotations and logout/re-login cycles.
/// Public-device sessions keep it in `sessionStorage` so shared machines leave no trace.
pub fn get_or_create_device_id() -> String {
    let public_device = get_json::<StoredCredential>(StorageScope::Session, AUTH_KEY)
        .is_some_and(|c| c.public_device);
    let scope = if public_device {
        StorageScope::Session
    } else {
        StorageScope::Local
    };
    if let Some(existing) = get_json::<String>(scope, DEVICE_ID_KEY) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let id = ChannelId::new().to_string();
    set_json(scope, DEVICE_ID_KEY, &id);
    id
}
