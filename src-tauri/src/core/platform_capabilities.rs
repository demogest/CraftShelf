use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::env::consts::{ARCH, OS};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformCapabilities {
    pub os: String,
    pub arch: String,
    pub support_tier: String,
    pub app_updater_supported: bool,
    pub app_updater_reason: Option<String>,
    pub java_auto_install_supported: bool,
    pub java_auto_install_reason: Option<String>,
    pub protocol_handler_supported: bool,
    pub mrpack_association_supported: bool,
    pub credential_backend: String,
}

pub fn current_platform_capabilities() -> PlatformCapabilities {
    platform_capabilities_for(OS, ARCH)
}

pub fn platform_capabilities_for(os: &str, arch: &str) -> PlatformCapabilities {
    let windows_x64 = (os, arch) == ("windows", "x86_64");
    let associations = matches!(os, "windows" | "linux");
    PlatformCapabilities {
        os: os.into(),
        arch: arch.into(),
        support_tier: match (os, arch) {
            ("windows", "x86_64") => "official",
            ("linux", "x86_64") => "preview",
            ("macos", "aarch64") => "verified_build",
            _ => "unsupported",
        }
        .into(),
        app_updater_supported: windows_x64,
        app_updater_reason: (!windows_x64)
            .then(|| "应用自动更新目前仅支持 Windows x64，请手动更新。".into()),
        java_auto_install_supported: windows_x64,
        java_auto_install_reason: (!windows_x64)
            .then(|| "Java 自动安装目前仅支持 Windows x64，请手动配置 Java。".into()),
        protocol_handler_supported: associations,
        mrpack_association_supported: associations,
        credential_backend: match os {
            "windows" => "windows_dpapi",
            "macos" => "macos_keychain",
            "linux" => "linux_secret_service",
            _ => "unsupported",
        }
        .into(),
    }
}

pub fn ensure_app_updater_supported() -> AppResult<()> {
    ensure_app_updater_supported_for(OS, ARCH)
}

pub fn ensure_java_auto_install_supported() -> AppResult<()> {
    ensure_java_auto_install_supported_for(OS, ARCH)
}

pub fn ensure_app_updater_supported_for(os: &str, arch: &str) -> AppResult<()> {
    match platform_capabilities_for(os, arch).app_updater_reason {
        Some(reason) => Err(AppError::UnsupportedPlatform(reason)),
        None => Ok(()),
    }
}

pub fn ensure_java_auto_install_supported_for(os: &str, arch: &str) -> AppResult<()> {
    match platform_capabilities_for(os, arch).java_auto_install_reason {
        Some(reason) => Err(AppError::UnsupportedPlatform(reason)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_matrix_matches_both_guards() {
        for (os, arch, tier, backend, associations) in [
            ("windows", "x86_64", "official", "windows_dpapi", true),
            ("linux", "x86_64", "preview", "linux_secret_service", true),
            (
                "macos",
                "aarch64",
                "verified_build",
                "macos_keychain",
                false,
            ),
            ("windows", "aarch64", "unsupported", "windows_dpapi", true),
            ("freebsd", "x86_64", "unsupported", "unsupported", false),
        ] {
            let caps = platform_capabilities_for(os, arch);
            assert_eq!(caps.support_tier, tier);
            assert_eq!(caps.credential_backend, backend);
            assert_eq!(caps.protocol_handler_supported, associations);
            assert_eq!(caps.mrpack_association_supported, associations);
            let allowed = tier == "official";
            assert_eq!(caps.app_updater_supported, allowed);
            assert_eq!(caps.java_auto_install_supported, allowed);
            for (result, reason) in [
                (
                    ensure_app_updater_supported_for(os, arch),
                    caps.app_updater_reason,
                ),
                (
                    ensure_java_auto_install_supported_for(os, arch),
                    caps.java_auto_install_reason,
                ),
            ] {
                if allowed {
                    result.unwrap();
                    assert!(reason.is_none());
                } else {
                    let error = result.unwrap_err();
                    assert!(matches!(error, AppError::UnsupportedPlatform(_)));
                    assert_eq!(error.to_dto().code, "UNSUPPORTED_PLATFORM");
                    assert_eq!(error.to_string(), reason.unwrap());
                }
            }
        }
    }

    #[test]
    fn current_platform_uses_rust_target_names_and_camel_case() {
        let caps = current_platform_capabilities();
        assert_eq!(caps, platform_capabilities_for(OS, ARCH));
        assert_eq!(
            ensure_app_updater_supported().is_ok(),
            caps.app_updater_supported
        );
        assert_eq!(
            ensure_java_auto_install_supported().is_ok(),
            caps.java_auto_install_supported
        );
        let json = serde_json::to_value(&caps).unwrap();
        assert_eq!(json["supportTier"], caps.support_tier);
        assert_eq!(
            json["javaAutoInstallSupported"],
            caps.java_auto_install_supported
        );
    }
}
