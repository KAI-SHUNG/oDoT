//! Shared pure update-check policy, SemVer comparison, release manifest parsing, and
//! installation-method upgrade routing for oDoT clients (`desktop`, future `cli`/`tui`).
//!
//! Strictly pure and IO-free (no network, no filesystem, no env reads) so it compiles cleanly
//! for both native Rust targets and `wasm32-unknown-unknown`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default check interval for automatic background update checks (24 hours).
pub const DEFAULT_UPDATE_CHECK_INTERVAL_SECS: u64 = 86_400;

/// Environment variable name that disables automatic update checks across all clients.
pub const ENV_NO_UPDATE_CHECK: &str = "ODOT_NO_UPDATE_CHECK";

/// Environment variable name for overriding the static `manifest.json` URL (e.g. mirror).
pub const ENV_UPDATE_MANIFEST_URL: &str = "ODOT_UPDATE_MANIFEST_URL";

/// Compile-time / runtime environment variable naming how the binary was installed.
pub const ENV_INSTALL_METHOD: &str = "ODOT_INSTALL_METHOD";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateComponent {
    Server,
    WebHost,
    Desktop,
    Cli,
}

impl UpdateComponent {
    pub fn manifest_key(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::WebHost => "web_host",
            Self::Desktop => "desktop",
            Self::Cli => "cli",
        }
    }
}

/// How the current binary was installed, controlling whether self-update / direct download
/// or a package-manager command should be suggested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMethod {
    #[default]
    Standalone,
    AppImage,
    Deb,
    Rpm,
    Homebrew,
    Winget,
    Scoop,
    Cargo,
    Docker,
}

impl InstallMethod {
    pub fn from_env_str(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("appimage") => Self::AppImage,
            Some("deb") => Self::Deb,
            Some("rpm") => Self::Rpm,
            Some("brew") | Some("homebrew") => Self::Homebrew,
            Some("winget") => Self::Winget,
            Some("scoop") => Self::Scoop,
            Some("cargo") => Self::Cargo,
            Some("docker") => Self::Docker,
            _ => Self::Standalone,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::AppImage => "appimage",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Homebrew => "homebrew",
            Self::Winget => "winget",
            Self::Scoop => "scoop",
            Self::Cargo => "cargo",
            Self::Docker => "docker",
        }
    }

    pub fn is_package_managed(self) -> bool {
        !matches!(self, Self::Standalone | Self::AppImage)
    }
}

/// Release artifact entry inside `manifest.json`.
/// Intentionally omits `deny_unknown_fields` for forward compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseArtifact {
    pub os: String,
    pub arch: String,
    pub format: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub sha256: String,
}

/// Component release descriptor inside `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ComponentRelease {
    pub version: String,
    #[serde(default)]
    pub artifacts: Vec<ReleaseArtifact>,
}

/// Top-level `manifest.json` published alongside every GitHub Release.
/// Intentionally omits `deny_unknown_fields` for forward compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub tag: String,
    #[serde(default)]
    pub published_at: String,
    pub release_url: String,
    #[serde(default = "default_api_version")]
    pub api_version: u32,
    #[serde(default)]
    pub components: BTreeMap<String, ComponentRelease>,
}

fn default_schema_version() -> u32 {
    1
}

fn default_api_version() -> u32 {
    1
}

/// Persistent client-side throttling and suppression policy for automatic update checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePolicyConfig {
    pub auto_check: bool,
    pub check_interval_secs: u64,
    pub ignored_version: Option<String>,
    pub last_checked_at: Option<i64>,
}

impl Default for UpdatePolicyConfig {
    fn default() -> Self {
        Self {
            auto_check: true,
            check_interval_secs: DEFAULT_UPDATE_CHECK_INTERVAL_SECS,
            ignored_version: None,
            last_checked_at: None,
        }
    }
}

/// Recommended upgrade action produced by [`evaluate_update`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpgradeAction {
    /// Standalone CLI/TUI binary can download, verify SHA-256, and replace itself atomically.
    SelfUpdate { artifact: ReleaseArtifact },
    /// Desktop installer or direct download link to open in the user's browser.
    OpenDownload {
        url: String,
        release_url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact: Option<ReleaseArtifact>,
    },
    /// Package-manager or container managed install: never overwrite in place; show command hint.
    PackageManagerHint { command: String, release_url: String },
}

/// Pure decision returned after evaluating a release manifest against local state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateDecision {
    UpToDate { current_version: String, latest_version: String },
    Ignored { current_version: String, latest_version: String },
    NotifyAvailable {
        current_version: String,
        latest_version: String,
        release_url: String,
        action: UpgradeAction,
    },
}

/// Parse a semver-like tag (`v1.2.3`, `1.2.3-beta.1`) into `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, is_pre) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let core = core.split_once('+').map_or(core, |(c, _)| c);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_pre))
}

/// Normalize a version string by trimming whitespace and a leading `v`/`V`.
pub fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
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

/// Interpret `ODOT_NO_UPDATE_CHECK` environment variable values (`1`, `true`, `yes`, `on`).
pub fn is_env_update_check_disabled(raw: Option<&str>) -> bool {
    matches!(
        raw.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// Decide whether an automatic background check should fire at `now_epoch_secs`.
pub fn should_auto_check(
    now_epoch_secs: i64,
    policy: &UpdatePolicyConfig,
    env_disabled: bool,
) -> bool {
    if env_disabled || !policy.auto_check {
        return false;
    }
    let Some(last) = policy.last_checked_at else {
        return true;
    };
    if now_epoch_secs < last {
        // System clock jumped backwards; avoid pinning checks indefinitely.
        return true;
    }
    (now_epoch_secs - last) as u64 >= policy.check_interval_secs
}

/// Validate that a remote manifest or download URL uses HTTPS (preventing plaintext downgrade).
pub fn is_safe_https_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://") && trimmed.len() > "https://".len()
}

/// Normalize Rust `std::env::consts::ARCH` / common names to manifest arch tags.
pub fn normalize_arch(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => "aarch64",
        _ => "x86_64",
    }
}

/// Normalize Rust `std::env::consts::OS` to manifest OS tags.
pub fn normalize_os(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "windows" => "windows",
        "macos" | "darwin" => "macos",
        _ => "linux",
    }
}

/// Preferred artifact formats for a given `(component, os, install_method)`.
pub fn preferred_formats(
    component: UpdateComponent,
    os: &str,
    install_method: InstallMethod,
) -> &'static [&'static str] {
    match component {
        UpdateComponent::Desktop => match (normalize_os(os), install_method) {
            ("windows", _) => &["nsis", "msi"],
            ("linux", InstallMethod::Deb) => &["deb", "appimage", "rpm"],
            ("linux", InstallMethod::Rpm) => &["rpm", "appimage", "deb"],
            ("linux", _) => &["appimage", "deb", "rpm"],
            ("macos", _) => &["dmg"],
            _ => &[],
        },
        UpdateComponent::Cli => match normalize_os(os) {
            "windows" => &["zip", "tar.gz"],
            _ => &["tar.gz", "zip"],
        },
        UpdateComponent::Server | UpdateComponent::WebHost => &["tar.gz", "zip"],
    }
}

/// Select the best matching artifact from `manifest` for `(component, os, arch, install_method)`.
pub fn select_artifact(
    manifest: &ReleaseManifest,
    component: UpdateComponent,
    os: &str,
    arch: &str,
    install_method: InstallMethod,
) -> Option<ReleaseArtifact> {
    let comp = manifest.components.get(component.manifest_key())?;
    let target_os = normalize_os(os);
    let target_arch = normalize_arch(arch);
    let formats = preferred_formats(component, target_os, install_method);

    for fmt in formats {
        if let Some(found) = comp.artifacts.iter().find(|a| {
            a.os.eq_ignore_ascii_case(target_os)
                && a.arch.eq_ignore_ascii_case(target_arch)
                && a.format.eq_ignore_ascii_case(fmt)
                && is_safe_https_url(&a.url)
        }) {
            return Some(found.clone());
        }
    }
    comp.artifacts
        .iter()
        .find(|a| {
            a.os.eq_ignore_ascii_case(target_os)
                && a.arch.eq_ignore_ascii_case(target_arch)
                && is_safe_https_url(&a.url)
        })
        .cloned()
}

/// Human-friendly upgrade command hint when the binary is managed by an external package manager.
pub fn package_manager_upgrade_hint(
    component: UpdateComponent,
    install_method: InstallMethod,
) -> Option<String> {
    let pkg = match component {
        UpdateComponent::Desktop => "odot",
        UpdateComponent::Cli => "odot-cli",
        UpdateComponent::Server => "odot-server",
        UpdateComponent::WebHost => "odot-web-host",
    };
    match install_method {
        InstallMethod::Deb => Some(format!("下载新版 .deb 后执行 sudo apt install ./oDoT_*.deb")),
        InstallMethod::Rpm => Some(format!("下载新版 .rpm 后执行 sudo dnf upgrade ./oDoT-*.rpm")),
        InstallMethod::Homebrew => Some(format!("brew upgrade {pkg}")),
        InstallMethod::Winget => Some("winget upgrade KAI-SHUNG.oDoT".into()),
        InstallMethod::Scoop => Some(format!("scoop update {pkg}")),
        InstallMethod::Cargo => Some(format!("cargo install {pkg} --locked")),
        InstallMethod::Docker => Some("docker compose pull && docker compose up -d".into()),
        InstallMethod::Standalone | InstallMethod::AppImage => None,
    }
}

/// Pick the best fallback asset URL from a raw `(filename, url)` list (GitHub Releases REST API).
pub fn pick_fallback_asset_url<'a>(
    os: &str,
    install_method: InstallMethod,
    assets: &'a [(String, String)],
) -> Option<&'a str> {
    let preferred_exts: &[&str] = match (normalize_os(os), install_method) {
        ("windows", _) => &["-setup.exe", ".exe", ".msi"],
        ("linux", InstallMethod::Deb) => &[".deb", ".AppImage", ".rpm"],
        ("linux", InstallMethod::Rpm) => &[".rpm", ".AppImage", ".deb"],
        ("linux", _) => &[".AppImage", ".deb", ".rpm"],
        ("macos", _) => &[".dmg"],
        _ => &[],
    };
    for ext in preferred_exts {
        if let Some((_, url)) = assets.iter().find(|(name, url)| {
            name.to_ascii_lowercase()
                .ends_with(&ext.to_ascii_lowercase())
                && is_safe_https_url(url)
        }) {
            return Some(url.as_str());
        }
    }
    None
}

/// Evaluate a parsed [`ReleaseManifest`] against current version, platform, and user policy.
///
/// Pass `respect_ignored = true` for automatic background checks, and `false` for explicit
/// user-initiated manual checks so clicking "Check for updates" always shows the latest version.
pub fn evaluate_update(
    current_version: &str,
    manifest: &ReleaseManifest,
    component: UpdateComponent,
    install_method: InstallMethod,
    os: &str,
    arch: &str,
    policy: &UpdatePolicyConfig,
    respect_ignored: bool,
) -> UpdateDecision {
    let current = normalize_version(current_version);
    let latest_raw = manifest
        .components
        .get(component.manifest_key())
        .map(|c| c.version.as_str())
        .filter(|v| !v.trim().is_empty())
        .unwrap_or(manifest.tag.as_str());
    let latest = normalize_version(latest_raw);

    if !is_newer_version(&current, &latest) {
        return UpdateDecision::UpToDate {
            current_version: current,
            latest_version: latest,
        };
    }

    if respect_ignored
        && policy
            .ignored_version
            .as_deref()
            .map(normalize_version)
            .as_deref()
            == Some(latest.as_str())
    {
        return UpdateDecision::Ignored {
            current_version: current,
            latest_version: latest,
        };
    }

    let release_url = manifest.release_url.clone();
    let artifact = select_artifact(manifest, component, os, arch, install_method);

    let action = if let Some(command) = package_manager_upgrade_hint(component, install_method) {
        UpgradeAction::PackageManagerHint {
            command,
            release_url: release_url.clone(),
        }
    } else if component == UpdateComponent::Cli {
        match artifact {
            Some(art) => UpgradeAction::SelfUpdate { artifact: art },
            None => UpgradeAction::OpenDownload {
                url: release_url.clone(),
                release_url: release_url.clone(),
                artifact: None,
            },
        }
    } else {
        let dl_url = artifact
            .as_ref()
            .map(|a| a.url.clone())
            .unwrap_or_else(|| release_url.clone());
        UpgradeAction::OpenDownload {
            url: dl_url,
            release_url: release_url.clone(),
            artifact,
        }
    };

    UpdateDecision::NotifyAvailable {
        current_version: current,
        latest_version: latest,
        release_url,
        action,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> ReleaseManifest {
        let json = r#"{
            "schema_version": 1,
            "tag": "v1.1.0",
            "published_at": "2027-01-01T00:00:00Z",
            "release_url": "https://github.com/KAI-SHUNG/oDoT/releases/tag/v1.1.0",
            "api_version": 1,
            "future_field": true,
            "components": {
                "desktop": {
                    "version": "1.1.0",
                    "artifacts": [
                        { "os": "windows", "arch": "x86_64", "format": "nsis", "name": "oDoT_1.1.0_x64-setup.exe", "url": "https://dl/setup.exe", "sha256": "abc" },
                        { "os": "linux", "arch": "x86_64", "format": "appimage", "name": "oDoT_1.1.0_amd64.AppImage", "url": "https://dl/appimage", "sha256": "def" },
                        { "os": "linux", "arch": "x86_64", "format": "deb", "name": "oDoT_1.1.0_amd64.deb", "url": "https://dl/deb", "sha256": "ghi" }
                    ]
                },
                "cli": {
                    "version": "1.1.0",
                    "artifacts": [
                        { "os": "linux", "arch": "x86_64", "format": "tar.gz", "name": "odot-cli-linux-x86_64.tar.gz", "url": "https://dl/cli.tar.gz", "sha256": "123" }
                    ]
                }
            }
        }"#;
        serde_json::from_str(json).expect("valid manifest with forward-compatible unknown fields")
    }

    #[test]
    fn compares_semver_tags_including_prerelease_and_build_meta() {
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.0", "1.1.0+build.5"));
        assert!(is_newer_version("1.1.0-rc.1", "v1.1.0"));
        assert!(!is_newer_version("1.1.0", "v1.1.0"));
        assert!(!is_newer_version("1.2.0", "1.1.9"));
        assert!(!is_newer_version("1.1.0", "1.1.0-rc.1"));
        assert!(!is_newer_version("invalid", "1.1.0"));
    }

    #[test]
    fn enforces_24h_throttle_opt_out_and_env_override() {
        let mut policy = UpdatePolicyConfig::default();
        assert!(should_auto_check(100_000, &policy, false));
        assert!(!should_auto_check(100_000, &policy, true));

        policy.last_checked_at = Some(100_000);
        assert!(!should_auto_check(100_000 + 3600, &policy, false));
        assert!(should_auto_check(100_000 + 86_400, &policy, false));

        policy.auto_check = false;
        assert!(!should_auto_check(100_000 + 999_999, &policy, false));

        assert!(is_env_update_check_disabled(Some("1")));
        assert!(is_env_update_check_disabled(Some("TRUE")));
        assert!(!is_env_update_check_disabled(Some("0")));
        assert!(!is_env_update_check_disabled(None));
    }

    #[test]
    fn evaluates_desktop_and_cli_respecting_ignored_version_and_install_method() {
        let manifest = sample_manifest();
        let mut policy = UpdatePolicyConfig::default();

        // Windows desktop gets NSIS direct download
        let d1 = evaluate_update(
            "1.0.0",
            &manifest,
            UpdateComponent::Desktop,
            InstallMethod::Standalone,
            "windows",
            "x86_64",
            &policy,
            true,
        );
        match d1 {
            UpdateDecision::NotifyAvailable {
                latest_version,
                action: UpgradeAction::OpenDownload { url, .. },
                ..
            } => {
                assert_eq!(latest_version, "1.1.0");
                assert_eq!(url, "https://dl/setup.exe");
            }
            other => panic!("expected OpenDownload, got {other:?}"),
        }

        // Ignored version suppressed on auto-check, but still shown on manual check
        policy.ignored_version = Some("v1.1.0".into());
        let d_auto = evaluate_update(
            "1.0.0",
            &manifest,
            UpdateComponent::Desktop,
            InstallMethod::Standalone,
            "windows",
            "x86_64",
            &policy,
            true,
        );
        assert!(matches!(d_auto, UpdateDecision::Ignored { .. }));

        let d_manual = evaluate_update(
            "1.0.0",
            &manifest,
            UpdateComponent::Desktop,
            InstallMethod::Standalone,
            "windows",
            "x86_64",
            &policy,
            false,
        );
        assert!(matches!(d_manual, UpdateDecision::NotifyAvailable { .. }));

        // Standalone CLI routes to SelfUpdate; Homebrew CLI routes to PackageManagerHint
        let d_cli = evaluate_update(
            "1.0.0",
            &manifest,
            UpdateComponent::Cli,
            InstallMethod::Standalone,
            "linux",
            "x86_64",
            &UpdatePolicyConfig::default(),
            true,
        );
        assert!(matches!(
            d_cli,
            UpdateDecision::NotifyAvailable {
                action: UpgradeAction::SelfUpdate { .. },
                ..
            }
        ));

        let d_brew = evaluate_update(
            "1.0.0",
            &manifest,
            UpdateComponent::Cli,
            InstallMethod::Homebrew,
            "linux",
            "x86_64",
            &UpdatePolicyConfig::default(),
            true,
        );
        assert!(matches!(
            d_brew,
            UpdateDecision::NotifyAvailable {
                action: UpgradeAction::PackageManagerHint { .. },
                ..
            }
        ));
    }

    #[test]
    fn rejects_insecure_http_artifact_urls() {
        assert!(is_safe_https_url("https://github.com/KAI-SHUNG/oDoT"));
        assert!(!is_safe_https_url("http://evil.example/payload.exe"));
        assert!(!is_safe_https_url(""));
    }
}
