use clap::Parser;
use std::path::PathBuf;

#[derive(Debug, Clone, Parser)]
#[command(name = "odot-web-host", version, about = "Static file host for apps/web")]
pub struct HostConfig {
    #[arg(long, env = "ODOT_WEB_BIND", default_value = "0.0.0.0")]
    pub bind: String,

    #[arg(long, env = "ODOT_WEB_PORT", default_value_t = 8080)]
    pub port: u16,

    #[arg(long, env = "ODOT_WEB_DIST", default_value = "./dist")]
    pub dist: PathBuf,

    #[arg(long, env = "ODOT_WEB_API_BASE", default_value = "http://127.0.0.1:8081/api/v1")]
    pub api_base: String,

    /// Optional reverse proxy target for `/api/*`, e.g. `http://127.0.0.1:8081`.
    /// When set, `config.json` automatically advertises `api_base = "/api/v1"`.
    #[arg(long, env = "ODOT_WEB_API_PROXY")]
    pub api_proxy: Option<String>,

    /// Additional allowed origins for CSP `connect-src` (comma-separated).
    #[arg(long, env = "ODOT_WEB_CSP_CONNECT_EXTRA")]
    pub csp_connect_extra: Option<String>,

    #[arg(long, env = "ODOT_WEB_APP_NAME", default_value = "oDoT")]
    pub app_name: String,
}

impl HostConfig {
    pub fn effective_api_base(&self) -> String {
        if self.api_proxy.is_some() {
            "/api/v1".to_string()
        } else {
            self.api_base.clone()
        }
    }
}
