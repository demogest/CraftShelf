mod client;
mod digest;
mod download;
mod install;
mod search;
mod targets;
mod versions;

pub(super) const MODRINTH_API: &str = "https://api.modrinth.com/v2";
pub(super) const CURSEFORGE_API: &str = "https://api.curseforge.com/v1";

pub use client::{
    detect_windows_system_proxy, diagnose_curseforge_key_format, sanitize_curseforge_key,
    verify_curseforge_api_key,
};
pub use download::cleanup_stale_tmp_modpacks;
pub use search::{
    curseforge_cdn_fallback, curseforge_class_id, curseforge_loader_type, parse_curseforge_mod,
    parse_modrinth_hit, search_market,
};
pub use targets::list_version_saves;
pub use versions::{detect_market_incompatibilities, get_project_versions};

pub(crate) use client::{
    build_client, bypass_proxy, checked_response, market_redirects, network_error, proxy_for,
    proxy_settings, scheduled_client, validate_url,
};
pub(crate) use digest::LegacyDigest;
pub(crate) use download::{
    download_market_modpack, resolve_trusted_repair_download, TrustedRepairDownload,
};
// Keep the return type nameable even when callers rely on type inference.
#[allow(unused_imports)]
pub(crate) use install::StagedInstall;
pub(crate) use install::{install_market_item, stage_single, sync_active};
pub(crate) use search::search_with_client;
pub(crate) use targets::{
    valid_dir, validate_filename, validate_install, validate_modpack_filename, validate_target,
};
pub(super) use versions::parse_modrinth_versions;
pub(crate) use versions::{get_curseforge_versions, get_modrinth_versions, pinned_version};

#[cfg(test)]
mod link_install_tests;
#[cfg(test)]
mod reliability_tests;
#[cfg(test)]
mod tests;
