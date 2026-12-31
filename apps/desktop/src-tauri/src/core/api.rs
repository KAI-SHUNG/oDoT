use crate::core::error::CoreError;
use async_trait::async_trait;
use client::OdotClient;
use client::transport_native::ReqwestTransport;
use protocol::{
    AckRequest, Channel, ChannelConfig, ChannelType, DesktopConfig, DeviceInfo, DeviceKind, Item,
    ItemId, LoginRequest, LoginResponse, MoveTarget, NewChannel, NewItem, NotificationId,
    PatchItem, SessionInfo, Settings, SyncResponse,
};
use std::sync::RwLock;

/// Narrow async gateway over `/api/v1` so sync/store/command layers remain decoupled from HTTP
/// transport and are trivially unit-testable with mock implementations.
#[async_trait]
pub trait ApiClient: Send + Sync {
    fn configure(&self, server_url: String, token: Option<String>);
    fn server_url(&self) -> String;
    fn token(&self) -> Option<String>;
    fn events_stream_url(&self) -> Option<String>;

    async fn login(
        &self,
        server_url: &str,
        password: &str,
        device_name: &str,
    ) -> Result<LoginResponse, CoreError>;
    async fn session(&self) -> Result<SessionInfo, CoreError>;
    async fn logout(&self) -> Result<(), CoreError>;
    async fn get_settings(&self) -> Result<Settings, CoreError>;
    async fn register_desktop_channel(
        &self,
        device_name: &str,
        device_id: Option<&str>,
    ) -> Result<Channel, CoreError>;

    async fn sync(&self, since: u64, limit: Option<u32>) -> Result<SyncResponse, CoreError>;
    async fn get_item(&self, id: ItemId) -> Result<Item, CoreError>;
    async fn create_item(
        &self,
        input: &NewItem,
        idempotency_key: Option<&str>,
    ) -> Result<Item, CoreError>;
    async fn patch_item(
        &self,
        id: ItemId,
        patch: &PatchItem,
        if_match_version: Option<u32>,
    ) -> Result<Item, CoreError>;
    async fn complete_item(&self, id: ItemId) -> Result<Item, CoreError>;
    async fn reopen_item(&self, id: ItemId) -> Result<Item, CoreError>;
    async fn delete_item(&self, id: ItemId, if_match_version: Option<u32>) -> Result<(), CoreError>;
    async fn restore_item(&self, id: ItemId) -> Result<Item, CoreError>;
    async fn move_item(&self, id: ItemId, target: &MoveTarget) -> Result<Item, CoreError>;
    async fn ack_notification(&self, id: NotificationId, req: &AckRequest) -> Result<(), CoreError>;
    async fn snooze_notification(&self, id: NotificationId, minutes: u32) -> Result<(), CoreError>;
}

#[derive(Default)]
struct EndpointAuth {
    server_url: String,
    token: Option<String>,
}

/// Production HTTP gateway powered by `client` (`ReqwestTransport`).
/// Server URL (including custom port) and bearer token are read dynamically on every call.
pub struct HttpApiClient {
    auth: RwLock<EndpointAuth>,
    transport: ReqwestTransport,
}

impl Default for HttpApiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpApiClient {
    pub fn new() -> Self {
        Self {
            auth: RwLock::new(EndpointAuth::default()),
            transport: ReqwestTransport::default(),
        }
    }

    fn client(&self) -> Result<OdotClient<ReqwestTransport>, CoreError> {
        let guard = self.auth.read().unwrap();
        if guard.server_url.trim().is_empty() {
            return Err(CoreError::NotConfigured);
        }
        let mut client = OdotClient::new(guard.server_url.clone(), self.transport.clone());
        client.set_token(guard.token.clone());
        Ok(client)
    }
}

#[async_trait]
impl ApiClient for HttpApiClient {
    fn configure(&self, server_url: String, token: Option<String>) {
        let mut guard = self.auth.write().unwrap();
        guard.server_url = server_url;
        guard.token = token;
    }

    fn server_url(&self) -> String {
        self.auth.read().unwrap().server_url.clone()
    }

    fn token(&self) -> Option<String> {
        self.auth.read().unwrap().token.clone()
    }

    fn events_stream_url(&self) -> Option<String> {
        let guard = self.auth.read().unwrap();
        if guard.server_url.trim().is_empty() {
            return None;
        }
        let client = OdotClient::new(guard.server_url.clone(), self.transport.clone());
        Some(client.events_stream_url())
    }

    async fn login(
        &self,
        server_url: &str,
        password: &str,
        device_name: &str,
    ) -> Result<LoginResponse, CoreError> {
        let client = OdotClient::new(server_url.to_string(), self.transport.clone());
        let req = LoginRequest {
            password: password.to_string(),
            device: DeviceInfo {
                name: device_name.to_string(),
                kind: DeviceKind::Win,
                platform: Some(std::env::consts::OS.to_string()),
            },
        };
        let resp = client.login(&req).await?;
        Ok(resp)
    }

    async fn session(&self) -> Result<SessionInfo, CoreError> {
        Ok(self.client()?.session().await?)
    }

    async fn logout(&self) -> Result<(), CoreError> {
        Ok(self.client()?.logout().await?)
    }

    async fn get_settings(&self) -> Result<Settings, CoreError> {
        Ok(self.client()?.get_settings().await?)
    }

    async fn register_desktop_channel(
        &self,
        device_name: &str,
        device_id: Option<&str>,
    ) -> Result<Channel, CoreError> {
        let input = NewChannel {
            kind: ChannelType::Desktop,
            name: device_name.to_string(),
            enabled: true,
            config: ChannelConfig::Desktop(DesktopConfig {
                platform: Some(std::env::consts::OS.to_string()),
                device_id: device_id
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            }),
        };
        Ok(self.client()?.create_channel(&input).await?)
    }

    async fn sync(&self, since: u64, limit: Option<u32>) -> Result<SyncResponse, CoreError> {
        Ok(self.client()?.sync(since, limit).await?)
    }

    async fn get_item(&self, id: ItemId) -> Result<Item, CoreError> {
        Ok(self.client()?.get_item(id).await?)
    }

    async fn create_item(
        &self,
        input: &NewItem,
        idempotency_key: Option<&str>,
    ) -> Result<Item, CoreError> {
        Ok(self.client()?.create_item(input, idempotency_key).await?)
    }

    async fn patch_item(
        &self,
        id: ItemId,
        patch: &PatchItem,
        if_match_version: Option<u32>,
    ) -> Result<Item, CoreError> {
        Ok(self.client()?.patch_item(id, patch, if_match_version).await?)
    }

    async fn complete_item(&self, id: ItemId) -> Result<Item, CoreError> {
        Ok(self.client()?.complete_item(id).await?)
    }

    async fn reopen_item(&self, id: ItemId) -> Result<Item, CoreError> {
        Ok(self.client()?.reopen_item(id).await?)
    }

    async fn delete_item(&self, id: ItemId, if_match_version: Option<u32>) -> Result<(), CoreError> {
        Ok(self.client()?.delete_item(id, if_match_version).await?)
    }

    async fn restore_item(&self, id: ItemId) -> Result<Item, CoreError> {
        Ok(self.client()?.restore_item(id).await?)
    }

    async fn move_item(&self, id: ItemId, target: &MoveTarget) -> Result<Item, CoreError> {
        Ok(self.client()?.move_item(id, target).await?)
    }

    async fn ack_notification(&self, id: NotificationId, req: &AckRequest) -> Result<(), CoreError> {
        Ok(self.client()?.ack_notification(id, req).await?)
    }

    async fn snooze_notification(&self, id: NotificationId, minutes: u32) -> Result<(), CoreError> {
        Ok(self.client()?.snooze_notification(id, minutes).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_events_url_from_configurable_origin_with_port() {
        let api = HttpApiClient::new();
        assert_eq!(api.events_stream_url(), None);

        api.configure("http://127.0.0.1:8080".into(), Some("tok".into()));
        assert_eq!(
            api.events_stream_url().as_deref(),
            Some("http://127.0.0.1:8080/api/v1/events")
        );

        api.configure("https://todo.home.arpa:8443/api/v1".into(), None);
        assert_eq!(
            api.events_stream_url().as_deref(),
            Some("https://todo.home.arpa:8443/api/v1/events")
        );
    }
}
