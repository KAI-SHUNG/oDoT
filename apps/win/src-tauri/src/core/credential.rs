use crate::core::error::CoreError;
use std::collections::HashMap;
use std::sync::Mutex;

const KEYRING_SERVICE: &str = "DoToDo";

/// Narrow abstraction over OS secret storage (Windows Credential Manager in production,
/// in-memory store in unit tests). Tokens are keyed by canonical server origin (including port).
pub trait CredentialStore: Send + Sync {
    fn get_token(&self, server_origin: &str) -> Result<Option<String>, CoreError>;
    fn set_token(&self, server_origin: &str, token: &str) -> Result<(), CoreError>;
    fn delete_token(&self, server_origin: &str) -> Result<(), CoreError>;
}

/// Production Windows Credential Manager implementation via `keyring`.
#[derive(Debug, Default)]
pub struct KeyringCredentialStore;

impl KeyringCredentialStore {
    fn entry(server_origin: &str) -> Result<keyring::Entry, CoreError> {
        keyring::Entry::new(KEYRING_SERVICE, server_origin)
            .map_err(|e| CoreError::Credential(e.to_string()))
    }
}

impl CredentialStore for KeyringCredentialStore {
    fn get_token(&self, server_origin: &str) -> Result<Option<String>, CoreError> {
        if server_origin.trim().is_empty() {
            return Ok(None);
        }
        let entry = Self::entry(server_origin)?;
        match entry.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CoreError::Credential(e.to_string())),
        }
    }

    fn set_token(&self, server_origin: &str, token: &str) -> Result<(), CoreError> {
        let entry = Self::entry(server_origin)?;
        entry
            .set_password(token)
            .map_err(|e| CoreError::Credential(e.to_string()))
    }

    fn delete_token(&self, server_origin: &str) -> Result<(), CoreError> {
        if server_origin.trim().is_empty() {
            return Ok(());
        }
        let entry = Self::entry(server_origin)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(CoreError::Credential(e.to_string())),
        }
    }
}

/// Deterministic in-memory credential store for unit tests.
#[derive(Debug, Default)]
pub struct MemoryCredentialStore {
    tokens: Mutex<HashMap<String, String>>,
}

impl CredentialStore for MemoryCredentialStore {
    fn get_token(&self, server_origin: &str) -> Result<Option<String>, CoreError> {
        Ok(self.tokens.lock().unwrap().get(server_origin).cloned())
    }

    fn set_token(&self, server_origin: &str, token: &str) -> Result<(), CoreError> {
        self.tokens
            .lock()
            .unwrap()
            .insert(server_origin.to_string(), token.to_string());
        Ok(())
    }

    fn delete_token(&self, server_origin: &str) -> Result<(), CoreError> {
        self.tokens.lock().unwrap().remove(server_origin);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_credential_store_isolates_origins_by_host_and_port() {
        let store = MemoryCredentialStore::default();
        store.set_token("http://127.0.0.1:8080", "tok_a").unwrap();
        store.set_token("http://127.0.0.1:9090", "tok_b").unwrap();

        assert_eq!(
            store.get_token("http://127.0.0.1:8080").unwrap().as_deref(),
            Some("tok_a")
        );
        assert_eq!(
            store.get_token("http://127.0.0.1:9090").unwrap().as_deref(),
            Some("tok_b")
        );

        store.delete_token("http://127.0.0.1:8080").unwrap();
        assert_eq!(store.get_token("http://127.0.0.1:8080").unwrap(), None);
        assert_eq!(
            store.get_token("http://127.0.0.1:9090").unwrap().as_deref(),
            Some("tok_b")
        );
    }
}
