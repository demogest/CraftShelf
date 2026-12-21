//! Version catalogs, installation, and add-on management.

mod addons;
mod archive;
mod catalog;
mod install;
mod installer_download;
mod loaders;
mod mirror;
mod patches;
mod transfers;
mod verify;

#[cfg(test)]
mod installer_regressions;

pub use addons::remove_addon_from_version;
pub use catalog::{fetch_remote_addons, fetch_remote_mc_versions};
pub use mirror::rewrite_url_for_mirror;
pub use patches::{
    backup_version_json, merge_loader_profile_into_version, patch_version_doc_optifine,
    remove_addon_from_version_doc,
};

pub(crate) use addons::attach_addon_cancellable;
pub(crate) use archive::{
    bundled_artifacts, processor_outputs, validate_downloaded_installer,
    validate_installer_matches_target,
};
pub(crate) use catalog::{fetch_addon_catalog, fetch_mc_versions, fetch_single_addon_options};
pub(crate) use install::install_new_version;
pub(crate) use installer_download::download_verified_installer;
pub(crate) use mirror::{
    installer_urls, official_installer_url, ordered_urls, urls_for, with_download_proxy,
};
pub(crate) use patches::{has_loader, write_version_json};
pub(crate) use transfers::{
    download, fetch_json_cancellable, DownloadContext, StagingDir, TempFile,
};
pub(crate) use verify::{valid_hash, verified, verified_cached};

// Preserve the crate API for helpers currently used only in their defining module or tests.
#[allow(unused_imports)]
pub(crate) use self::{
    archive::loader_version,
    installer_download::{
        fetch_official_installer_checksum, installer_redirect_action, parse_maven_checksum,
        validate_installer_final_url, validate_installer_url, InstallerChecksum,
    },
    verify::{valid_sha256, verified_cached_with_options},
};
