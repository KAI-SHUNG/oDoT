use dotodo_client::ClientError;
use dotodo_protocol::Item;
use serde::Serialize;
use thiserror::Error;

/// Internal application error (never leaked raw to WebView; converted to `IpcError`).
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("尚未配置服务器地址")]
    NotConfigured,
    #[error("登录已过期，请重新登录")]
    Unauthorized,
    #[error("请求过于频繁，请 {0} 秒后重试")]
    RateLimited(u64),
    #[error("条目已在其他设备更新，请刷新后重试")]
    VersionMismatch(Box<Item>),
    #[error("参数校验失败：{0}")]
    Validation(String),
    #[error("快捷键冲突：{0}")]
    HotkeyConflict(String),
    #[error("网络请求失败：{0}")]
    Network(String),
    #[error("服务端返回错误：{0}")]
    Api(String),
    #[error("本地存储错误：{0}")]
    Storage(String),
    #[error("凭据管理器错误：{0}")]
    Credential(String),
}

impl From<ClientError> for CoreError {
    fn from(err: ClientError) -> Self {
        match err {
            ClientError::Unauthorized => Self::Unauthorized,
            ClientError::RateLimited(secs) => Self::RateLimited(secs),
            ClientError::VersionMismatch(item) => Self::VersionMismatch(item),
            ClientError::Api(env) => Self::Api(env.error.message),
            ClientError::Network(msg) => Self::Network(msg),
            ClientError::Decode(msg) => Self::Network(format!("响应解析失败：{msg}")),
        }
    }
}

impl From<crate::settings::SettingsError> for CoreError {
    fn from(err: crate::settings::SettingsError) -> Self {
        match err {
            crate::settings::SettingsError::InvalidUrl(msg) => Self::Validation(msg),
            other => Self::Storage(other.to_string()),
        }
    }
}

/// Safe, structured error payload returned across the Tauri IPC boundary.
#[derive(Debug, Clone, Serialize)]
pub struct IpcError {
    pub code: &'static str,
    pub message: String,
}

impl From<CoreError> for IpcError {
    fn from(err: CoreError) -> Self {
        let code = match &err {
            CoreError::NotConfigured => "not_configured",
            CoreError::Unauthorized => "unauthorized",
            CoreError::RateLimited(_) => "rate_limited",
            CoreError::VersionMismatch(_) => "version_mismatch",
            CoreError::Validation(_) => "validation_error",
            CoreError::HotkeyConflict(_) => "hotkey_conflict",
            CoreError::Network(_) => "network_error",
            CoreError::Api(_) => "api_error",
            CoreError::Storage(_) => "storage_error",
            CoreError::Credential(_) => "credential_error",
        };
        Self {
            code,
            message: err.to_string(),
        }
    }
}
