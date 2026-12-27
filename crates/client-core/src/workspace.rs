use serde::{Deserialize, Serialize};

/// Persistent client runtime mode chosen on the pre-login fork screen or switched in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppMode {
    /// Initial unconfigured state (or after explicit sign-out / mode exit): show the
    /// pre-login fork screen offering both "Connect Server" and "Run Locally".
    #[default]
    Unconfigured,
    /// Standalone local mode backed by a dedicated local SQLite database and local scheduler
    /// with zero remote network traffic.
    Local,
    /// Connected to a deployed `odot-server` instance (REST + SSE + remote reminder scheduling).
    Remote,
}

/// Explicit user choice when transitioning from standalone Local mode to a deployed remote server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalMigrationMode {
    /// Upload non-deleted local items to the remote server first, then hand off scheduling.
    ImportToServer,
    /// Keep `local.db` untouched on disk and switch directly to the remote server's data.
    KeepLocalOnly,
}

/// Resolve effective startup mode for backward compatibility with legacy configs created before
/// `AppMode` existed (which have `mode = Unconfigured` and a non-empty `server_url`).
pub fn resolve_startup_mode(
    configured_mode: AppMode,
    server_url: &str,
    has_saved_token: bool,
) -> AppMode {
    match configured_mode {
        AppMode::Local => AppMode::Local,
        AppMode::Remote => AppMode::Remote,
        AppMode::Unconfigured => {
            if !server_url.trim().is_empty() && has_saved_token {
                AppMode::Remote
            } else {
                AppMode::Unconfigured
            }
        }
    }
}

/// Whether the client has an active ready workspace (either standalone Local mode or an
/// authenticated Remote session).
pub fn is_workspace_ready(mode: AppMode, remote_authenticated: bool) -> bool {
    match mode {
        AppMode::Local => true,
        AppMode::Remote => remote_authenticated,
        AppMode::Unconfigured => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_legacy_remote_config_without_breaking_fresh_pre_login_fork() {
        // Fresh install: stays Unconfigured so pre-login fork is presented.
        assert_eq!(
            resolve_startup_mode(AppMode::Unconfigured, "", false),
            AppMode::Unconfigured
        );
        // Legacy install with saved server URL + token: resumes Remote seamlessly.
        assert_eq!(
            resolve_startup_mode(AppMode::Unconfigured, "https://todo.example.com", true),
            AppMode::Remote
        );
        // Legacy server URL without token: stays Unconfigured so user sees fork/login.
        assert_eq!(
            resolve_startup_mode(AppMode::Unconfigured, "https://todo.example.com", false),
            AppMode::Unconfigured
        );
        // Explicit Local mode never tries Remote even if an old server_url string is present.
        assert_eq!(
            resolve_startup_mode(AppMode::Local, "https://todo.example.com", true),
            AppMode::Local
        );
    }

    #[test]
    fn workspace_readiness_distinguishes_local_remote_and_unconfigured() {
        assert!(!is_workspace_ready(AppMode::Unconfigured, false));
        assert!(!is_workspace_ready(AppMode::Unconfigured, true));
        assert!(is_workspace_ready(AppMode::Local, false));
        assert!(!is_workspace_ready(AppMode::Remote, false));
        assert!(is_workspace_ready(AppMode::Remote, true));
    }
}
