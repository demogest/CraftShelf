use crate::error::{AppError, AppResult};
use std::time::Duration;

/// SQLite `settings` table keys for Java runtime management.
pub const SETTING_JAVA_INSTALL_DIR: &str = "java_install_dir";
pub const SETTING_DEFAULT_JAVA_PATH: &str = "default_java_path";
pub const SETTING_DOWNLOAD_MIRROR: &str = "download_mirror";

/// Mirror mode identifiers (matching CraftShelf global download_mirror setting).
pub const MIRROR_BMCLAPI: &str = "bmclapi";
pub const MIRROR_OFFICIAL: &str = "official";

/// Managed runtime storage & identification constants.
pub const DEFAULT_RUNTIMES_SUBDIR: &str = "runtimes";
pub const MANAGED_DIR_PREFIX: &str = "temurin";
pub const MANAGED_JAVA_SOURCE: &str = "CraftShelf 托管";
pub const MANAGED_JAVA_MARKER: &str = ".craftshelf-managed-java";
pub const JAVA_VENDOR_ADOPTIUM: &str = "Eclipse Adoptium";
pub const TASK_INSTALL_JAVA: &str = "install-java";

/// Supported Java distribution package image types.
pub const IMAGE_TYPE_JRE: &str = "jre";
pub const IMAGE_TYPE_JDK: &str = "jdk";

/// Remote mirror endpoints & labels.
pub const HUAWEI_ADOPTIUM_BASE_URL: &str = "https://mirrors.huaweicloud.com/Adoptium";
pub const TUNA_ADOPTIUM_BASE_URL: &str = "https://mirrors.tuna.tsinghua.edu.cn/Adoptium";
pub const NJU_ADOPTIUM_BASE_URL: &str = "https://mirrors.nju.edu.cn/adoptium";
pub const SDU_ADOPTIUM_BASE_URL: &str = "https://mirrors.sdu.edu.cn/Adoptium";
pub const LZU_ADOPTIUM_BASE_URL: &str = "https://mirror.lzu.edu.cn/Adoptium";
pub const USTC_ADOPTIUM_RELEASES_BASE_URL: &str = "https://mirrors.ustc.edu.cn/adoptium/releases";
pub const ADOPTIUM_API_BASE_URL: &str = "https://api.adoptium.net/v3";
pub const SOURCE_LABEL_CHINA_MIRRORS: &str = "国内高速镜像（华为云 / 清华 / 南大等）";
pub const SOURCE_LABEL_USTC: &str = "中科大 USTC 镜像";
pub const SOURCE_LABEL_TUNA: &str = "清华 TUNA 镜像";
pub const SOURCE_LABEL_ADOPTIUM: &str = "Adoptium 官方";

/// Network & progress reporting tuning parameters.
pub const HTTP_USER_AGENT: &str = crate::core::app_config::HTTP_USER_AGENT_JAVA;
pub const METADATA_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const METADATA_REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
pub const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(45);
pub const PROGRESS_THROTTLE_MS: u64 = 150;

#[derive(Debug, Clone, Copy)]
pub struct JavaVersionSpec {
    pub major: u32,
    pub recommended: bool,
    pub mc_hint: &'static str,
    pub supports_windows_arm64: bool,
}

/// Centralized catalog of installable Java LTS major versions.
pub const SUPPORTED_JAVA_SPECS: &[JavaVersionSpec] = &[
    JavaVersionSpec {
        major: 21,
        recommended: true,
        mc_hint: "适用 MC 1.20.5 – 1.21.x+",
        supports_windows_arm64: true,
    },
    JavaVersionSpec {
        major: 17,
        recommended: true,
        mc_hint: "适用 MC 1.18 – 1.20.4",
        supports_windows_arm64: true,
    },
    JavaVersionSpec {
        major: 8,
        recommended: true,
        mc_hint: "适用 MC 1.16.5 及更早",
        supports_windows_arm64: false,
    },
    JavaVersionSpec {
        major: 11,
        recommended: false,
        mc_hint: "通用 LTS 运行环境",
        supports_windows_arm64: false,
    },
    JavaVersionSpec {
        major: 25,
        recommended: false,
        mc_hint: "最新 LTS · 适用新版 MC",
        supports_windows_arm64: true,
    },
];

pub fn find_java_version_spec(major: u32) -> Option<&'static JavaVersionSpec> {
    SUPPORTED_JAVA_SPECS.iter().find(|s| s.major == major)
}

pub fn validate_major_version(major: u32) -> AppResult<u32> {
    if find_java_version_spec(major).is_some() {
        Ok(major)
    } else {
        let supported: Vec<String> = SUPPORTED_JAVA_SPECS
            .iter()
            .map(|s| s.major.to_string())
            .collect();
        Err(AppError::InvalidInput(format!(
            "不支持的 Java 主版本：{major}（支持：{}）",
            supported.join(" / ")
        )))
    }
}

/// Maps any required Java major version (e.g. MC 1.17's Java 16) to the nearest installable LTS version.
pub fn resolve_installable_java_major(major: u32) -> u32 {
    if major <= 8 {
        8
    } else if major <= 11 {
        11
    } else if major <= 17 {
        17
    } else if major <= 21 {
        21
    } else {
        25
    }
}

pub fn validate_image_type(image_type: &str) -> AppResult<&'static str> {
    match image_type.trim().to_ascii_lowercase().as_str() {
        "" | IMAGE_TYPE_JRE => Ok(IMAGE_TYPE_JRE),
        IMAGE_TYPE_JDK => Ok(IMAGE_TYPE_JDK),
        other => Err(AppError::InvalidInput(format!(
            "不支持的 Java 包类型：{other}（仅支持 jre 或 jdk）"
        ))),
    }
}

pub fn mc_hint_for_java(major: u32) -> &'static str {
    find_java_version_spec(major)
        .map(|s| s.mc_hint)
        .unwrap_or("通用 Java 运行环境")
}

pub fn managed_subdir_name(major: u32, image_type: &str, arch: &str) -> String {
    format!("{MANAGED_DIR_PREFIX}-{major}-{image_type}-{arch}")
}

pub fn tuna_windows_dir_url(major: u32, image_type: &str, arch: &str) -> String {
    format!("{TUNA_ADOPTIUM_BASE_URL}/{major}/{image_type}/{arch}/windows/")
}

pub fn ustc_releases_dir_url(major: u32) -> String {
    format!("{USTC_ADOPTIUM_RELEASES_BASE_URL}/temurin{major}-binaries/LatestRelease/")
}

pub fn domestic_zip_urls_for_release(
    major: u32,
    image_type: &str,
    arch: &str,
    file_name: &str,
) -> Vec<String> {
    let path = format!("{major}/{image_type}/{arch}/windows/{file_name}");
    vec![
        format!("{HUAWEI_ADOPTIUM_BASE_URL}/{path}"),
        format!("{TUNA_ADOPTIUM_BASE_URL}/{path}"),
        format!("{NJU_ADOPTIUM_BASE_URL}/{path}"),
        format!("{SDU_ADOPTIUM_BASE_URL}/{path}"),
        format!("{LZU_ADOPTIUM_BASE_URL}/{path}"),
        format!("{}{file_name}", ustc_releases_dir_url(major)),
    ]
}

pub fn trusted_java_download_host(host: &str) -> bool {
    matches!(
        host,
        "mirrors.huaweicloud.com"
            | "mirrors.tuna.tsinghua.edu.cn"
            | "mirrors.nju.edu.cn"
            | "mirrors.sdu.edu.cn"
            | "mirror.lzu.edu.cn"
            | "mirrors.ustc.edu.cn"
            | "github.com"
            | "api.adoptium.net"
    )
}

pub fn adoptium_latest_assets_url(major: u32, image_type: &str, arch: &str) -> String {
    format!(
        "{ADOPTIUM_API_BASE_URL}/assets/latest/{major}/hotspot?os=windows&architecture={arch}&image_type={image_type}&vendor=eclipse"
    )
}

/// Returns candidate download architectures for a host arch and Java major version.
/// On Windows ARM64, versions without native ARM64 builds (e.g. Java 8/11) fall back cleanly to x64.
pub fn candidate_arches_for_host(host_arch: &str, major: u32) -> Vec<&'static str> {
    let lower = host_arch.to_ascii_lowercase();
    if lower.contains("aarch64") || lower.contains("arm64") {
        let supports_arm64 = find_java_version_spec(major)
            .map(|s| s.supports_windows_arm64)
            .unwrap_or(false);
        if supports_arm64 {
            vec!["aarch64", "x64"]
        } else {
            vec!["x64"]
        }
    } else if lower.contains("64") || lower.contains("amd64") || lower.contains("x86_64") {
        vec!["x64"]
    } else {
        vec!["x32", "x64"]
    }
}

pub fn normalize_adoptium_arch_label(api_arch: &str) -> &'static str {
    match api_arch.to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => "arm64",
        "x32" | "x86" => "x86",
        _ => "x64",
    }
}
