mod args;
mod auth;
mod forge_installer;
mod forge_progress;
mod forge_workspace;
mod launch;
mod process;
mod profile;
mod resources;
mod rules;
mod versions;

#[cfg(test)]
mod tests;

pub use args::{
    build_jvm_and_game_args, build_jvm_and_game_args_with_auth, repair_orphaned_jpms_args,
};
pub use auth::{offline_player_uuid, LaunchAuthContext};
pub use process::{RunningGameEntry, RunningGameRegistry};
pub use profile::{load_launch_profile, save_launch_profile};
pub use rules::{
    current_os_name, maven_name_to_rel_path, merge_version_docs, rules_allow_current_os,
};
pub use versions::RepairVersionAssetsResult;

pub(crate) use auth::{ensure_injector, ensure_yggdrasil_session};
pub(crate) use forge_installer::{detect_missing_forge_processor, run_forge_installer_headless};
pub(crate) use forge_progress::ForgeInstallerProgressTracker;
pub(crate) use launch::launch_game;
pub(crate) use profile::pick_best_java;
pub(crate) use resources::prepare_resources;
pub(crate) use versions::{repair_version_assets, validate_metadata_paths};
