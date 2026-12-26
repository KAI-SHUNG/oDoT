use client::ClientError;
use protocol::Item;
use serde::Serialize;
use thiserror::Error;

/// Internal application error (never leaked raw to WebView; converted to `IpcError`).
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("尚未配置服务器地址")]
    NotConfigured,
    #[error("登录已过期，请重新登录")]
    Unauthorized,
    #[error("事项不存在或已删除")]
    NotFound,
    #[error("本地同步游标已过期，需要全量重建")]
    ResyncRequired,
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
            ClientError::NotFound => Self::NotFound,
            ClientError::ResyncRequired => Self::ResyncRequired,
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

/// Safe, structured error payload returned across the Tauri IPC boundary, preserving
/// conflict items (`412`) and rate-limit advice (`429`).
#[derive(Debug, Clone, Serialize)]
pub struct IpcError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_item: Option<Box<Item>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_secs: Option<u64>,
}

impl From<CoreError> for IpcError {
    fn from(err: CoreError) -> Self {
        let message = err.to_string();
        let (code, current_item, retry_after_secs) = match err {
            CoreError::NotConfigured => ("not_configured", None, None),
            CoreError::Unauthorized => ("unauthorized", None, None),
            CoreError::NotFound => ("not_found", None, None),
            CoreError::ResyncRequired => ("resync_required", None, None),
            CoreError::RateLimited(secs) => ("rate_limited", None, Some(secs)),
            CoreError::VersionMismatch(item) => ("version_mismatch", Some(item), None),
            CoreError::Validation(_) => ("validation_error", None, None),
            CoreError::HotkeyConflict(_) => ("hotkey_conflict", None, None),
            CoreError::Network(_) => ("network_error", None, None),
            CoreError::Api(_) => ("api_error", None, None),
            CoreError::Storage(_) => ("storage_error", None, None),
            CoreError::Credential(_) => ("credential_error", None, None),
        };
        Self {
            code,
            message,
            current_item,
            retry_after_secs,
        }
    }
}
