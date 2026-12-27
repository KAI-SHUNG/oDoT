use crate::core::error::CoreError;
use client_core::{
    DEFAULT_UPDATE_CHECK_INTERVAL_SECS, ENV_NO_UPDATE_CHECK, ENV_UPDATE_MANIFEST_URL,
    InstallMethod, ReleaseManifest, UpdateComponent, UpdateDecision, UpdatePolicyConfig,
    UpgradeAction, evaluate_update, is_env_update_check_disabled, is_newer_version,
    is_safe_https_url, normalize_version, package_manager_upgrade_hint, pick_fallback_asset_url,
    should_auto_check,
};
use desktop_ipc_types::UpdateSettings;
use serde::Deserialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub use desktop_ipc_types::UpdateCheckResult;

pub const DEFAULT_GITHUB_REPO: &str = "KAI-SHUNG/oDoT";

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub fn current_install_method() -> InstallMethod {
    InstallMethod::from_env_str(option_env!("ODOT_INSTALL_METHOD"))
}

pub fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn policy_from_settings(update: &UpdateSettings) -> UpdatePolicyConfig {
    UpdatePolicyConfig {
        auto_check: update.auto_check,
        check_interval_secs: DEFAULT_UPDATE_CHECK_INTERVAL_SECS,
        ignored_version: update.ignored_version.clone(),
        last_checked_at: update.last_checked_at,
    }
}

pub fn should_run_auto_check(update: &UpdateSettings) -> bool {
    let env_raw = std::env::var(ENV_NO_UPDATE_CHECK).ok();
    let env_disabled = is_env_update_check_disabled(env_raw.as_deref());
    let policy = policy_from_settings(update);
    should_auto_check(now_epoch_secs(), &policy, env_disabled)
}

fn manifest_url_for(repo: &str) -> String {
    if let Ok(custom) = std::env::var(ENV_UPDATE_MANIFEST_URL) {
        let trimmed = custom.trim();
        if is_safe_https_url(trimmed) {
            return trimmed.to_string();
        }
    }
    format!("https://github.com/{repo}/releases/latest/download/manifest.json")
}

fn build_client(current_version: &str) -> Result<reqwest::Client, CoreError> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(format!("oDoT-Desktop/{current_version}"))
        .build()
        .map_err(|e| CoreError::Network(e.to_string()))
}

fn decision_to_result(decision: UpdateDecision, install_method: InstallMethod) -> UpdateCheckResult {
    match decision {
        UpdateDecision::UpToDate {
            current_version,
            latest_version,
        } => UpdateCheckResult {
            current_version,
            latest_version,
            has_update: false,
            release_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
            download_url: None,
            notes: String::new(),
            install_method: install_method.as_str().into(),
            upgrade_hint: None,
            ignored: false,
        },
        UpdateDecision::Ignored {
            current_version,
            latest_version,
        } => UpdateCheckResult {
            current_version,
            latest_version,
            has_update: false,
            release_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
            download_url: None,
            notes: String::new(),
            install_method: install_method.as_str().into(),
            upgrade_hint: None,
            ignored: true,
        },
        UpdateDecision::NotifyAvailable {
            current_version,
            latest_version,
            release_url,
            action,
        } => {
            let (download_url, upgrade_hint) = match action {
                UpgradeAction::OpenDownload { url, .. } => (Some(url), None),
                UpgradeAction::SelfUpdate { artifact } => (Some(artifact.url), None),
                UpgradeAction::PackageManagerHint { command, .. } => (None, Some(command)),
            };
            UpdateCheckResult {
                current_version,
                latest_version,
                has_update: true,
                release_url,
                download_url,
                notes: String::new(),
                install_method: install_method.as_str().into(),
                upgrade_hint,
                ignored: false,
            }
        }
    }
}

/// Check for desktop updates using static `manifest.json` first (zero GitHub REST API rate limit),
/// transparently falling back to the GitHub Releases REST API when `manifest.json` is absent
/// (e.g. against `v1.0.0`).
pub async fn check_for_update(
    current_version: &str,
    repo: &str,
    policy: &UpdatePolicyConfig,
    respect_ignored: bool,
) -> Result<UpdateCheckResult, CoreError> {
    let client = build_client(current_version)?;
    let install_method = current_install_method();

    // 1. Prefer static `manifest.json` (CDN-backed, no 60/hr API rate limit).
    let manifest_url = manifest_url_for(repo);
    if let Ok(resp) = client.get(&manifest_url).send().await
        && resp.status().is_success()
        && let Ok(manifest) = resp.json::<ReleaseManifest>().await
    {
        let decision = evaluate_update(
            current_version,
            &manifest,
            UpdateComponent::Desktop,
            install_method,
            std::env::consts::OS,
            std::env::consts::ARCH,
            policy,
            respect_ignored,
        );
        return Ok(decision_to_result(decision, install_method));
    }

    // 2. Fallback to GitHub Releases REST API (handles releases predating `manifest.json`).
    check_github_release_api(&client, current_version, repo, policy, install_method, respect_ignored)
        .await
}

async fn check_github_release_api(
    client: &reqwest::Client,
    current_version: &str,
    repo: &str,
    policy: &UpdatePolicyConfig,
    install_method: InstallMethod,
    respect_ignored: bool,
) -> Result<UpdateCheckResult, CoreError> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = client
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| CoreError::Network(format!("检查更新失败：{e}")))?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        let cur = normalize_version(current_version);
        return Ok(UpdateCheckResult {
            current_version: cur.clone(),
            latest_version: cur,
            has_update: false,
            release_url: format!("https://github.com/{repo}/releases"),
            download_url: None,
            notes: "尚无已发布的正式版本".into(),
            install_method: install_method.as_str().into(),
            upgrade_hint: None,
            ignored: false,
        });
    }

    if !resp.status().is_success() {
        return Err(CoreError::Network(format!(
            "更新服务返回 HTTP {}",
            resp.status().as_u16()
        )));
    }

    let rel: GithubRelease = resp
        .json()
        .await
        .map_err(|e| CoreError::Network(format!("解析更新响应失败：{e}")))?;

    let current = normalize_version(current_version);
    let latest = normalize_version(&rel.tag_name);
    let newer = is_newer_version(&current, &latest);
    let is_ignored = newer
        && respect_ignored
        && policy
            .ignored_version
            .as_deref()
            .map(normalize_version)
            .as_deref()
            == Some(latest.as_str());

    let pairs: Vec<(String, String)> = rel
        .assets
        .into_iter()
        .map(|a| (a.name, a.browser_download_url))
        .collect();
    let download_url = pick_fallback_asset_url(std::env::consts::OS, install_method, &pairs)
        .map(str::to_string);
    let upgrade_hint = package_manager_upgrade_hint(UpdateComponent::Desktop, install_method);

    Ok(UpdateCheckResult {
        current_version: current,
        latest_version: latest,
        has_update: newer && !is_ignored,
        release_url: rel.html_url,
        download_url,
        notes: rel.body.unwrap_or_default(),
        install_method: install_method.as_str().into(),
        upgrade_hint,
        ignored: is_ignored,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_asset_picker_matches_os_and_install_method() {
        let assets = vec![
            ("oDoT_1.1.0_amd64.deb".into(), "https://dl/deb".into()),
            ("oDoT_1.1.0_amd64.AppImage".into(), "https://dl/appimage".into()),
            ("oDoT_1.1.0_x64-setup.exe".into(), "https://dl/setup.exe".into()),
            ("oDoT_1.1.0_x64_en-US.msi".into(), "https://dl/msi".into()),
        ];
        assert_eq!(
            pick_fallback_asset_url("windows", InstallMethod::Standalone, &assets),
            Some("https://dl/setup.exe")
        );
        assert_eq!(
            pick_fallback_asset_url("linux", InstallMethod::Standalone, &assets),
            Some("https://dl/appimage")
        );
        assert_eq!(
            pick_fallback_asset_url("linux", InstallMethod::Deb, &assets),
            Some("https://dl/deb")
        );
    }
}
