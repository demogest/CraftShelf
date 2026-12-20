use crate::error::{AppError, AppResult};
use semver::Version;
use std::collections::HashSet;
use std::time::Duration;

/// Default GitHub repository hosting CraftShelf release assets & signed `update-manifest.json`.
pub const DEFAULT_UPDATER_REPO: &str = "demogest/CraftShelf";

/// Official built-in Ed25519 raw 32-byte public key (44-char Base64) for verifying `update-manifest.json`.
/// Can be overridden at compile time via `CRAFTSHELF_UPDATER_PUBLIC_KEY` for community forks/self-hosted builds.
pub const DEFAULT_UPDATER_PUBLIC_KEY: &str = "OylD87wqzcA7xO+tlfc/WCOrYAnXkq5YqlMvgqYOEY0=";

const BUILTIN_UPDATER_REPO: Option<&str> = option_env!("CRAFTSHELF_UPDATER_REPO");
const BUILTIN_UPDATER_PUBLIC_KEY: Option<&str> = option_env!("CRAFTSHELF_UPDATER_PUBLIC_KEY");

/// SQLite `settings` table keys for application auto-updater preferences.
pub const SETTING_UPDATE_AUTO_CHECK: &str = "update_auto_check";
pub const SETTING_UPDATE_CHANNEL: &str = "update_channel";
pub const SETTING_UPDATE_MIRROR_MODE: &str = "update_mirror_mode";
pub const SETTING_UPDATE_CUSTOM_MIRROR_URL: &str = "update_custom_mirror_url";
pub const SETTING_UPDATE_CUSTOM_FALLBACK: &str = "update_custom_fallback";
pub const SETTING_UPDATE_IGNORED_VERSION: &str = "update_ignored_version";

/// Update release channels.
pub const UPDATE_CHANNEL_STABLE: &str = "stable";
pub const UPDATE_CHANNEL_CI: &str = "ci";

/// Rolling GitHub prerelease tag hosting CI channel builds and signed manifest.
pub const CI_RELEASE_TAG: &str = "ci-latest";

/// Mirror routing modes.
pub const MIRROR_MODE_AUTO: &str = "auto";
pub const MIRROR_MODE_OFFICIAL: &str = "official";
pub const MIRROR_MODE_CUSTOM: &str = "custom";

/// Tauri event emitted during download / verification / extraction / apply.
pub const EVENT_APP_UPDATE_PROGRESS: &str = "app-update-progress";

/// Progress event stages.
pub const STAGE_DOWNLOADING: &str = "downloading";
pub const STAGE_VERIFYING: &str = "verifying";
pub const STAGE_EXTRACTING: &str = "extracting";
pub const STAGE_APPLYING: &str = "applying";

/// Labels for non-preset sources.
pub const SOURCE_LABEL_OFFICIAL: &str = "GitHub 官方直连";
pub const SOURCE_LABEL_CUSTOM: &str = "自定义加速镜像";

/// Network timeouts, progress throttling, and safety limits.
pub const HTTP_USER_AGENT: &str = crate::core::app_config::HTTP_USER_AGENT;
pub const MANIFEST_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const MANIFEST_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
pub const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(60);
pub const PROGRESS_THROTTLE_MS: u64 = 150;
pub const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB

#[derive(Debug, Clone, Copy)]
pub struct MirrorPreset {
    pub label: &'static str,
    pub template: &'static str,
}

/// Built-in GitHub acceleration mirrors tried in order in `auto` mode before falling back to GitHub official.
pub const BUILTIN_MIRROR_PRESETS: &[MirrorPreset] = &[
    MirrorPreset {
        label: "内置镜像 (gh-proxy.org)",
        template: "https://gh-proxy.org/",
    },
    MirrorPreset {
        label: "内置镜像 (ghfast.top)",
        template: "https://ghfast.top/",
    },
];

/// Effective GitHub `owner/repo` used for release manifests and assets.
pub fn updater_repo() -> &'static str {
    BUILTIN_UPDATER_REPO
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_UPDATER_REPO)
}

/// Effective Base64-encoded 32-byte Ed25519 public key used to verify signed update manifests.
pub fn updater_public_key() -> &'static str {
    BUILTIN_UPDATER_PUBLIC_KEY
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_UPDATER_PUBLIC_KEY)
}

pub fn manifest_rel_path() -> &'static str {
    "releases/latest/download/update-manifest.json"
}

pub fn ci_manifest_rel_path() -> &'static str {
    "releases/download/ci-latest/update-manifest.json"
}

pub fn manifest_rel_path_for_channel(channel: &str) -> &'static str {
    if channel.trim().eq_ignore_ascii_case(UPDATE_CHANNEL_CI) {
        ci_manifest_rel_path()
    } else {
        manifest_rel_path()
    }
}

pub fn canonical_manifest_url(repo: &str) -> String {
    canonical_manifest_url_for_channel(repo, UPDATE_CHANNEL_STABLE)
}

pub fn canonical_manifest_url_for_channel(repo: &str, channel: &str) -> String {
    let clean_repo = repo.trim().trim_matches('/');
    format!(
        "https://github.com/{clean_repo}/{}",
        manifest_rel_path_for_channel(channel)
    )
}

pub fn validate_update_channel(channel: &str) -> AppResult<&'static str> {
    match channel.trim().to_ascii_lowercase().as_str() {
        UPDATE_CHANNEL_STABLE => Ok(UPDATE_CHANNEL_STABLE),
        UPDATE_CHANNEL_CI => Ok(UPDATE_CHANNEL_CI),
        other => Err(AppError::InvalidInput(format!(
            "不支持的更新渠道: {other}（仅支持 stable / ci）"
        ))),
    }
}

pub fn asset_rel_path(tag: &str, filename: &str) -> String {
    let clean_tag = tag.trim().trim_matches('/');
    let clean_file = filename.trim().trim_start_matches('/');
    format!("releases/download/{clean_tag}/{clean_file}")
}

pub fn canonical_asset_url(repo: &str, tag: &str, filename: &str) -> String {
    let clean_repo = repo.trim().trim_matches('/');
    format!(
        "https://github.com/{clean_repo}/{}",
        asset_rel_path(tag, filename)
    )
}

pub fn validate_mirror_mode(mode: &str) -> AppResult<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        MIRROR_MODE_AUTO => Ok(MIRROR_MODE_AUTO),
        MIRROR_MODE_OFFICIAL => Ok(MIRROR_MODE_OFFICIAL),
        MIRROR_MODE_CUSTOM => Ok(MIRROR_MODE_CUSTOM),
        other => Err(AppError::InvalidInput(format!(
            "不支持的更新镜像模式: {other}（仅支持 auto / official / custom）"
        ))),
    }
}

/// Validate and normalize a user-supplied custom mirror URL / template.
///
/// Allowed schemes:
/// - `https://...` (any valid host)
/// - `http://localhost...` or `http://127.0.0.1...` (for local development / testing)
///
/// Supported formats:
/// - Prefix mode: `https://gh-proxy.org/` (normalized to end with `/` unless query string is present)
/// - Template mode: `https://mirror.example.com/{path}` or `https://mirror.example.com/proxy?url={url}`
pub fn normalize_and_validate_custom_mirror(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("自定义镜像地址不能为空".into()));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::InvalidInput(
            "自定义镜像地址不能包含空格或控制字符".into(),
        ));
    }

    // Validate placeholder syntax: only `{url}` and `{path}` are supported, and never in scheme/authority.
    let without_known = trimmed.replace("{url}", "").replace("{path}", "");
    if without_known.contains('{') || without_known.contains('}') {
        return Err(AppError::InvalidInput(
            "自定义镜像模板仅支持 {url} 与 {path} 占位符".into(),
        ));
    }

    let Some(scheme_sep) = trimmed.find("://") else {
        return Err(AppError::InvalidInput(
            "自定义镜像地址必须包含协议头（如 https://）".into(),
        ));
    };
    let after_scheme = &trimmed[scheme_sep + 3..];
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    if authority.contains('{') || authority.contains('}') {
        return Err(AppError::InvalidInput(
            "自定义镜像的域名部分不能包含占位符".into(),
        ));
    }

    let probe_str = trimmed
        .replace("{url}", "placeholder_url")
        .replace("{path}", "placeholder_path");
    let parsed = reqwest::Url::parse(&probe_str)
        .map_err(|e| AppError::InvalidInput(format!("自定义镜像 URL 格式无效: {e}")))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::InvalidInput(
            "出于安全考虑，自定义镜像地址不允许包含用户名或密码凭据".into(),
        ));
    }
    if parsed.fragment().is_some() {
        return Err(AppError::InvalidInput(
            "自定义镜像地址不能包含 # 片段标识".into(),
        ));
    }

    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| AppError::InvalidInput("自定义镜像地址缺少有效主机名".into()))?;

    match parsed.scheme() {
        "https" => {}
        "http" => {
            if !host.eq_ignore_ascii_case("localhost") && host != "127.0.0.1" {
                return Err(AppError::InvalidInput(
                    "自定义镜像必须使用 https://（仅本地调试允许 http://localhost 或 http://127.0.0.1）".into(),
                ));
            }
        }
        other => {
            return Err(AppError::InvalidInput(format!(
                "不支持的自定义镜像协议: {other}（仅允许 https://）"
            )));
        }
    }

    let has_placeholder = trimmed.contains("{url}") || trimmed.contains("{path}");
    let normalized = if !has_placeholder
        && !trimmed.contains('?')
        && !trimmed.ends_with('/')
    {
        format!("{trimmed}/")
    } else {
        trimmed.to_string()
    };

    Ok(normalized)
}

/// Rewrite a canonical GitHub Release URL with a mirror prefix or `{url}` / `{path}` template.
pub fn rewrite_url_with_mirror(
    canonical_url: &str,
    rel_path: &str,
    mirror_template: &str,
) -> String {
    let rel_clean = rel_path.trim_start_matches('/');
    if mirror_template.contains("{url}") || mirror_template.contains("{path}") {
        return mirror_template
            .replace("{url}", canonical_url)
            .replace("{path}", rel_clean);
    }

    if mirror_template.ends_with('/')
        || mirror_template.ends_with('=')
        || mirror_template.ends_with('?')
    {
        format!("{mirror_template}{canonical_url}")
    } else {
        format!("{mirror_template}/{canonical_url}")
    }
}

pub fn format_custom_source_label(normalized_mirror: &str) -> String {
    let probe = normalized_mirror
        .replace("{url}", "placeholder")
        .replace("{path}", "placeholder");
    if let Ok(url) = reqwest::Url::parse(&probe) {
        if let Some(host) = url.host_str() {
            if let Some(port) = url.port() {
                return format!("{SOURCE_LABEL_CUSTOM} ({host}:{port})");
            }
            return format!("{SOURCE_LABEL_CUSTOM} ({host})");
        }
    }
    SOURCE_LABEL_CUSTOM.to_string()
}

/// Build an ordered, deduplicated list of `(source_label, request_url)` candidates according to mirror mode.
pub fn build_candidate_urls(
    mode: &str,
    custom_url: Option<&str>,
    custom_fallback: bool,
    canonical_url: &str,
    rel_path: &str,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_unique = |label: String, url: String| {
        if seen.insert(url.clone()) {
            out.push((label, url));
        }
    };

    let normalized_mode = mode.trim().to_ascii_lowercase();
    match normalized_mode.as_str() {
        MIRROR_MODE_OFFICIAL => {
            push_unique(SOURCE_LABEL_OFFICIAL.to_string(), canonical_url.to_string());
        }
        MIRROR_MODE_CUSTOM => {
            if let Some(raw) = custom_url {
                if let Ok(normalized) = normalize_and_validate_custom_mirror(raw) {
                    let rewritten = rewrite_url_with_mirror(canonical_url, rel_path, &normalized);
                    push_unique(format_custom_source_label(&normalized), rewritten);
                }
            }
            if custom_fallback {
                for preset in BUILTIN_MIRROR_PRESETS {
                    let rewritten =
                        rewrite_url_with_mirror(canonical_url, rel_path, preset.template);
                    push_unique(preset.label.to_string(), rewritten);
                }
                push_unique(SOURCE_LABEL_OFFICIAL.to_string(), canonical_url.to_string());
            }
        }
        _ => {
            for preset in BUILTIN_MIRROR_PRESETS {
                let rewritten = rewrite_url_with_mirror(canonical_url, rel_path, preset.template);
                push_unique(preset.label.to_string(), rewritten);
            }
            push_unique(SOURCE_LABEL_OFFICIAL.to_string(), canonical_url.to_string());
        }
    }

    out
}

/// Parse a SemVer 2.0.0 version string (allowing an optional leading `v` / `V`).
pub fn parse_semver_version(raw: &str) -> AppResult<Version> {
    let cleaned = raw
        .trim()
        .trim_start_matches(['v', 'V']);
    Version::parse(cleaned)
        .map_err(|e| AppError::InvalidInput(format!("无效的版本号格式 ({raw}): {e}")))
}

/// Compare `current` and `remote` using strict SemVer 2.0.0 ordering (`0.2.0-rc.1 < 0.2.0`).
pub fn is_remote_version_newer(current: &str, remote: &str) -> AppResult<bool> {
    let cur = parse_semver_version(current)?;
    let rem = parse_semver_version(remote)?;
    Ok(rem > cur)
}

/// Normalize a Git commit SHA (7..=40 lowercase ASCII hex chars).
pub fn normalize_commit_sha(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 7 || trimmed.len() > 40 {
        return None;
    }
    if !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Extract a CI commit SHA from a version string such as `0.5.1-ci.38.g7818988`.
pub fn extract_commit_sha_from_version(raw_version: &str) -> Option<String> {
    let parsed = parse_semver_version(raw_version).ok()?;
    let mut parts = parsed.pre.as_str().split('.');
    if !parts.next().is_some_and(|p| p.eq_ignore_ascii_case("ci")) {
        return None;
    }
    for part in parts {
        if let Some(rest) = part.strip_prefix(['g', 'G']) {
            if let Some(sha) = normalize_commit_sha(rest) {
                return Some(sha);
            }
        }
    }
    None
}

/// Resolve the effective normalized commit SHA from explicit metadata or CI SemVer prerelease suffix.
pub fn effective_commit_sha(explicit_commit: Option<&str>, version: &str) -> Option<String> {
    explicit_commit
        .and_then(normalize_commit_sha)
        .or_else(|| extract_commit_sha_from_version(version))
}

/// Return true if two valid commit SHAs refer to the same Git commit (supporting short/full SHA prefix match).
pub fn commits_match(a: &str, b: &str) -> bool {
    let (Some(na), Some(nb)) = (normalize_commit_sha(a), normalize_commit_sha(b)) else {
        return false;
    };
    na.starts_with(&nb) || nb.starts_with(&na)
}

/// Determine whether a remote build is genuinely newer than the currently running build.
///
/// Validates both versions as SemVer 2.0.0, and suppresses spurious updates when both builds
/// resolve to the exact same Git commit SHA (e.g. stable `0.5.0` vs CI `0.5.1-ci.38.g7818988` at `7818988`).
pub fn is_remote_build_newer(
    current_version: &str,
    current_commit: Option<&str>,
    remote_version: &str,
    remote_commit: Option<&str>,
) -> AppResult<bool> {
    if !is_remote_version_newer(current_version, remote_version)? {
        return Ok(false);
    }
    if let (Some(cur_sha), Some(rem_sha)) = (
        effective_commit_sha(current_commit, current_version),
        effective_commit_sha(remote_commit, remote_version),
    ) {
        if commits_match(&cur_sha, &rem_sha) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison_cases() {
        assert!(is_remote_version_newer("0.1.0", "0.2.0").unwrap());
        assert!(is_remote_version_newer("v0.1.0", "v0.1.1").unwrap());
        assert!(is_remote_version_newer("0.2.0-rc.1", "0.2.0").unwrap());
        assert!(is_remote_version_newer("0.2.0-alpha.1", "0.2.0-beta.1").unwrap());
        // CI rolling prerelease ordering: 0.3.1 < 0.3.2-ci.1.g... < 0.3.2-ci.10.g... < 0.3.2
        assert!(is_remote_version_newer("0.3.1", "0.3.2-ci.1.g8c15813").unwrap());
        assert!(is_remote_version_newer("0.3.2-ci.2.g8c15813", "0.3.2-ci.10.gabcdef1").unwrap());
        assert!(is_remote_version_newer("0.3.2-ci.99.gabcdef1", "0.3.2").unwrap());
        assert!(!is_remote_version_newer("0.3.2-ci.2.g8c15813", "0.3.1").unwrap());
        assert!(!is_remote_version_newer("0.2.0", "0.2.0").unwrap());
        assert!(!is_remote_version_newer("0.2.0", "0.2.0-rc.1").unwrap());
        assert!(!is_remote_version_newer("0.3.0", "0.2.9").unwrap());
        assert!(is_remote_version_newer("0.1.0", "invalid-ver").is_err());
        assert!(is_remote_version_newer("bad", "0.2.0").is_err());
    }

    #[test]
    fn test_commit_aware_build_comparison() {
        assert_eq!(
            extract_commit_sha_from_version("0.5.1-ci.38.g7818988").as_deref(),
            Some("7818988")
        );
        assert_eq!(extract_commit_sha_from_version("0.5.0"), None);
        assert!(commits_match(
            "7818988",
            "781898893407e2042bc70290e3bc3eaeeff693fd"
        ));
        assert!(!commits_match("7818988", "da550b2"));
        assert!(!commits_match("78189", "7818988")); // too short

        // Same commit across stable and CI build -> NOT newer
        assert!(
            !is_remote_build_newer(
                "0.5.0",
                Some("7818988"),
                "0.5.1-ci.38.g7818988",
                Some("7818988")
            )
            .unwrap()
        );
        // Same commit with full SHA vs short SHA extracted from version -> NOT newer
        assert!(
            !is_remote_build_newer(
                "0.5.0",
                Some("781898893407e2042bc70290e3bc3eaeeff693fd"),
                "0.5.1-ci.38.g7818988",
                None
            )
            .unwrap()
        );
        // Same commit across two CI builds (re-run / bumped seq) -> NOT newer
        assert!(
            !is_remote_build_newer(
                "0.5.1-ci.1.g7818988",
                None,
                "0.5.1-ci.2.g7818988",
                Some("7818988")
            )
            .unwrap()
        );
        // Different commits where remote CI is ahead -> IS newer
        assert!(
            is_remote_build_newer(
                "0.5.0",
                Some("7818988"),
                "0.5.1-ci.1.gda550b2",
                Some("da550b2")
            )
            .unwrap()
        );
        // CI preview upgrading to official stable release at a newer release-bump commit -> IS newer
        assert!(
            is_remote_build_newer(
                "0.5.1-ci.1.gda550b2",
                Some("da550b2"),
                "0.5.1",
                Some("9999999")
            )
            .unwrap()
        );
    }

    #[test]
    fn test_custom_mirror_validation_and_normalization() {
        assert_eq!(
            normalize_and_validate_custom_mirror("https://gh-proxy.org").unwrap(),
            "https://gh-proxy.org/"
        );
        assert_eq!(
            normalize_and_validate_custom_mirror("https://mirror.example.com/{path}").unwrap(),
            "https://mirror.example.com/{path}"
        );
        assert_eq!(
            normalize_and_validate_custom_mirror("https://mirror.example.com/get?u={url}")
                .unwrap(),
            "https://mirror.example.com/get?u={url}"
        );
        assert_eq!(
            normalize_and_validate_custom_mirror("http://127.0.0.1:8787/{path}").unwrap(),
            "http://127.0.0.1:8787/{path}"
        );
        assert_eq!(
            normalize_and_validate_custom_mirror("http://localhost:8080").unwrap(),
            "http://localhost:8080/"
        );

        // Reject insecure HTTP for non-localhost
        assert!(normalize_and_validate_custom_mirror("http://mirror.example.com/").is_err());
        // Reject non-HTTP(S) schemes
        assert!(normalize_and_validate_custom_mirror("ftp://mirror.example.com/").is_err());
        assert!(normalize_and_validate_custom_mirror("file:///C:/evil").is_err());
        // Reject embedded credentials
        assert!(
            normalize_and_validate_custom_mirror("https://user:pass@mirror.example.com/").is_err()
        );
        // Reject whitespace / control characters / unknown placeholders / placeholder in host
        assert!(normalize_and_validate_custom_mirror("https://mirror.example.com/ a").is_err());
        assert!(normalize_and_validate_custom_mirror("https://mirror.example.com/{bad}").is_err());
        assert!(normalize_and_validate_custom_mirror("https://{path}/foo").is_err());
        assert!(normalize_and_validate_custom_mirror("   ").is_err());
    }

    #[test]
    fn test_mirror_rewriting_and_candidate_fallback() {
        let canonical = canonical_manifest_url("demogest/CraftShelf");
        let rel = manifest_rel_path();

        assert_eq!(
            canonical,
            "https://github.com/demogest/CraftShelf/releases/latest/download/update-manifest.json"
        );
        assert_eq!(
            rewrite_url_with_mirror(&canonical, rel, "https://gh-proxy.org/"),
            format!("https://gh-proxy.org/{canonical}")
        );
        assert_eq!(
            rewrite_url_with_mirror(&canonical, rel, "https://mirror.example.com/{path}"),
            "https://mirror.example.com/releases/latest/download/update-manifest.json"
        );
        assert_eq!(
            rewrite_url_with_mirror(&canonical, rel, "https://mirror.example.com/dl?target={url}"),
            format!("https://mirror.example.com/dl?target={canonical}")
        );

        // Auto mode: built-in presets then official
        let auto = build_candidate_urls(MIRROR_MODE_AUTO, None, true, &canonical, rel);
        assert_eq!(auto.len(), BUILTIN_MIRROR_PRESETS.len() + 1);
        assert_eq!(auto.last().unwrap().0, SOURCE_LABEL_OFFICIAL);
        assert_eq!(auto.last().unwrap().1, canonical);

        // Official mode: only official
        let official = build_candidate_urls(MIRROR_MODE_OFFICIAL, None, true, &canonical, rel);
        assert_eq!(official.len(), 1);
        assert_eq!(official[0].1, canonical);

        // Custom mode without fallback: only custom
        let custom_only = build_candidate_urls(
            MIRROR_MODE_CUSTOM,
            Some("https://mirror.example.com/{path}"),
            false,
            &canonical,
            rel,
        );
        assert_eq!(custom_only.len(), 1);
        assert_eq!(
            custom_only[0].1,
            "https://mirror.example.com/releases/latest/download/update-manifest.json"
        );

        // Custom mode with fallback & deduplication when custom matches a preset
        let custom_dedup = build_candidate_urls(
            MIRROR_MODE_CUSTOM,
            Some("https://gh-proxy.org"),
            true,
            &canonical,
            rel,
        );
        assert_eq!(custom_dedup.len(), BUILTIN_MIRROR_PRESETS.len() + 1);
        assert!(custom_dedup[0].0.contains("自定义加速镜像"));
        assert_eq!(custom_dedup.last().unwrap().1, canonical);
        assert_eq!(
            canonical_manifest_url_for_channel("demogest/CraftShelf", UPDATE_CHANNEL_CI),
            "https://github.com/demogest/CraftShelf/releases/download/ci-latest/update-manifest.json"
        );
        assert_eq!(validate_update_channel("stable").unwrap(), "stable");
        assert_eq!(validate_update_channel("CI").unwrap(), "ci");
        assert!(validate_update_channel("nightly").is_err());
    }
}
