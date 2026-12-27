use crate::core::error::CoreError;
use serde::Deserialize;
use std::time::Duration;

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

/// Parse a semver-like tag (`v1.2.3`, `1.2.3-beta.1`) into `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, is_pre) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch, is_pre))
}

/// Returns `true` when `latest` is strictly newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some((cmaj, cmin, cpat, cpre)), Some((lmaj, lmin, lpat, lpre))) =
        (parse_semver(current), parse_semver(latest))
    else {
        return false;
    };
    match (lmaj, lmin, lpat).cmp(&(cmaj, cmin, cpat)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => cpre && !lpre,
    }
}

/// Choose the most appropriate release asset URL for the given OS (`"windows"` / `"linux"`).
pub fn pick_asset_url<'a>(os: &str, assets: &'a [(String, String)]) -> Option<&'a str> {
    let preferred_exts: &[&str] = match os {
        "windows" => &["-setup.exe", ".exe", ".msi"],
        "linux" => &[".AppImage", ".deb", ".rpm"],
        _ => &[],
    };
    for ext in preferred_exts {
        if let Some((_, url)) = assets
            .iter()
            .find(|(name, _)| name.to_ascii_lowercase().ends_with(&ext.to_ascii_lowercase()))
        {
            return Some(url.as_str());
        }
    }
    None
}

/// Query GitHub Releases (`GET /repos/{repo}/releases/latest`) and compare against current version.
pub async fn check_github_release(
    current_version: &str,
    repo: &str,
) -> Result<UpdateCheckResult, CoreError> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(format!("oDoT-Desktop/{current_version}"))
        .build()
        .map_err(|e| CoreError::Network(e.to_string()))?;

    let resp = client
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| CoreError::Network(format!("检查更新失败：{e}")))?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(UpdateCheckResult {
            current_version: current_version.to_string(),
            latest_version: current_version.to_string(),
            has_update: false,
            release_url: format!("https://github.com/{repo}/releases"),
            download_url: None,
            notes: "尚无已发布的正式版本".into(),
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

    let latest_version = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(current_version, &latest_version);
    let pairs: Vec<(String, String)> = rel
        .assets
        .into_iter()
        .map(|a| (a.name, a.browser_download_url))
        .collect();
    let download_url = pick_asset_url(std::env::consts::OS, &pairs).map(str::to_string);

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version,
        has_update,
        release_url: rel.html_url,
        download_url,
        notes: rel.body.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_including_v_prefix_and_prerelease() {
        assert!(is_newer_version("1.0.0", "v1.1.0"));
        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(is_newer_version("1.1.0-beta.1", "1.1.0"));
        assert!(!is_newer_version("1.1.0", "v1.1.0"));
        assert!(!is_newer_version("1.2.0", "v1.1.9"));
        assert!(!is_newer_version("1.1.0", "1.1.0-rc.1"));
    }

    #[test]
    fn picks_best_asset_for_windows_and_linux() {
        let assets = vec![
            ("oDoT_1.1.0_amd64.deb".into(), "https://dl/deb".into()),
            ("oDoT_1.1.0_amd64.AppImage".into(), "https://dl/appimage".into()),
            ("oDoT_1.1.0_x64-setup.exe".into(), "https://dl/setup.exe".into()),
            ("oDoT_1.1.0_x64_en-US.msi".into(), "https://dl/msi".into()),
        ];
        assert_eq!(pick_asset_url("windows", &assets), Some("https://dl/setup.exe"));
        assert_eq!(pick_asset_url("linux", &assets), Some("https://dl/appimage"));
    }
}
