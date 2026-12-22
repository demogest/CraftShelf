use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModLoader {
    Fabric,
    Neoforge,
    Forge,
    Quilt,
    ForgeLegacy,
    #[serde(other)]
    Unknown,
}

impl ModLoader {
    pub fn as_str(&self) -> &'static str {
        match self {
            ModLoader::Fabric => "fabric",
            ModLoader::Neoforge => "neoforge",
            ModLoader::Forge => "forge",
            ModLoader::Quilt => "quilt",
            ModLoader::ForgeLegacy => "forge-legacy",
            ModLoader::Unknown => "unknown",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "fabric" => ModLoader::Fabric,
            "neoforge" => ModLoader::Neoforge,
            "forge" => ModLoader::Forge,
            "quilt" => ModLoader::Quilt,
            "forge-legacy" => ModLoader::ForgeLegacy,
            _ => ModLoader::Unknown,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModDependency {
    pub mod_id: String,
    pub version_range: String,
    pub mandatory: bool,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModInfo {
    pub hash: String,
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub loader: ModLoader,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_loaders: Vec<ModLoader>,
    pub mc_version: Option<String>,
    pub license: Option<String>,
    pub homepage: Option<String>,
    pub sources: Option<String>,
    pub file_size: u64,
    pub default_file_name: String,
    pub has_icon: bool,
    pub dependencies: Vec<ModDependency>,
    pub imported_at: String,
    pub preset_count: usize,
    pub preset_names: Vec<String>,
}

impl ModInfo {
    pub fn all_loaders(&self) -> Vec<ModLoader> {
        let mut out = Vec::new();
        if self.loader != ModLoader::Unknown {
            out.push(self.loader.clone());
        }
        for l in &self.supported_loaders {
            if *l != ModLoader::Unknown && !out.contains(l) {
                out.push(l.clone());
            }
        }
        out
    }

    pub fn supports_loader(&self, target: &str) -> bool {
        let target = target.trim().to_ascii_lowercase();
        if matches!(target.as_str(), "" | "mixed" | "all") {
            return true;
        }
        self.all_loaders().iter().any(|l| l.as_str() == target)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetModItem {
    pub preset_id: String,
    pub mod_hash: String,
    pub file_name: String,
    pub enabled: bool,
    pub added_at: String,
    pub mod_info: ModInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub mc_version: String,
    pub loader: String,
    pub accent_color: String,
    pub created_at: String,
    pub updated_at: String,
    pub total_mods: usize,
    pub enabled_mods: usize,
    pub total_size: u64,
    pub target_mods_dir: Option<String>,
    pub is_active_in_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetIssue {
    pub severity: String,
    pub kind: String,
    pub message: String,
    pub mod_hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetDetail {
    pub preset: PresetSummary,
    pub mods: Vec<PresetModItem>,
    pub issues: Vec<PresetIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub game_mods_dir: Option<String>,
    pub active_preset_id: Option<String>,
    pub disabled_mode: String,
    pub theme: String,
    pub data_dir: String,
    pub active_game_root_id: Option<String>,
    pub default_java_path: Option<String>,
    pub java_install_dir: Option<String>,
    pub download_mirror: String,
    pub has_curseforge_api_key: bool,
    pub onboarding_completed: bool,
    #[serde(default)]
    pub protocol_prompt_dismissed: bool,
    pub app_version: String,
    pub build_channel: String,
    pub build_commit: Option<String>,
    pub install_kind: String,
    pub update_auto_check: bool,
    pub update_channel: String,
    pub update_mirror_mode: String,
    pub update_custom_mirror_url: Option<String>,
    pub update_custom_fallback: bool,
    pub update_ignored_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePresetInput {
    pub name: String,
    pub description: String,
    pub mc_version: String,
    pub loader: String,
    pub accent_color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePresetInput {
    pub id: String,
    pub name: String,
    pub description: String,
    pub mc_version: String,
    pub loader: String,
    pub accent_color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePresetCommandInput {
    #[serde(flatten)]
    pub base: CreatePresetInput,
    #[serde(default)]
    pub target_mods_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePresetCommandInput {
    #[serde(flatten)]
    pub base: UpdatePresetInput,
    /// Omitted leaves the binding unchanged, null or blank clears it, a path sets it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_nullable_string"
    )]
    pub target_mods_dir: Option<Option<String>>,
}

fn deserialize_optional_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(Some(value.and_then(|s| {
        let path = s.trim();
        (!path.is_empty()).then(|| path.to_owned())
    })))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFileItem {
    pub file_name: String,
    pub mod_name: String,
    pub mod_hash: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPreview {
    pub preset_id: String,
    pub preset_name: String,
    pub game_mods_dir: String,
    pub to_add: Vec<SyncFileItem>,
    pub to_remove: Vec<String>,
    pub to_keep: Vec<String>,
    pub untracked_files: Vec<String>,
    pub is_in_sync: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub preset_id: String,
    pub added: usize,
    pub removed: usize,
    pub kept: usize,
    pub protected_untracked: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDirResult {
    pub preset_id: Option<String>,
    pub imported_new: usize,
    pub reused_existing: usize,
    pub total_found: usize,
    pub failed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportResult {
    pub imported_new: usize,
    pub reused_existing: usize,
    pub added_to_preset: usize,
    pub failed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareManifestMod {
    pub hash: String,
    pub file_name: String,
    pub enabled: bool,
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub loader: ModLoader,
    pub file_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareManifest {
    pub schema_version: u32,
    pub app_name: String,
    pub exported_at: String,
    pub name: String,
    pub description: String,
    pub mc_version: String,
    pub loader: String,
    pub accent_color: String,
    pub include_disabled: bool,
    pub mods: Vec<ShareManifestMod>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub zip_path: String,
    pub name: String,
    pub description: String,
    pub mc_version: String,
    pub loader: String,
    pub accent_color: String,
    pub exported_at: String,
    pub total_mods: usize,
    pub enabled_mods: usize,
    pub new_to_library: usize,
    pub already_in_library: usize,
    pub total_size: u64,
    pub mods: Vec<ShareManifestMod>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub preset: PresetSummary,
    pub imported_new: usize,
    pub reused_existing: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub output_path: String,
    pub mod_count: usize,
    pub total_bytes: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedMcDir {
    pub label: String,
    pub path: String,
    pub jar_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GcResult {
    pub removed_mods: usize,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancellable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub task: String,
    pub current: usize,
    pub total: usize,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ProgressEvent {
    pub fn new(
        task: impl Into<String>,
        current: usize,
        total: usize,
        label: impl Into<String>,
    ) -> Self {
        Self {
            task: task.into(),
            task_id: None,
            cancellable: None,
            status: None,
            current,
            total,
            label: label.into(),
            stage: None,
            detail: None,
        }
    }

    pub fn with_task_id(mut self, task_id: impl Into<String>) -> Self {
        self.task_id = Some(task_id.into());
        self
    }

    pub fn with_cancellable(mut self, cancellable: bool) -> Self {
        self.cancellable = Some(cancellable);
        self
    }

    pub fn with_status(mut self, status: impl Into<String>) -> Self {
        self.status = Some(status.into());
        self
    }

    pub fn with_stage(mut self, stage: impl Into<String>) -> Self {
        self.stage = Some(stage.into());
        self
    }

    pub fn with_detail(mut self, detail: Option<String>) -> Self {
        self.detail = detail;
        self
    }
}

// ============================================================
// Environment & Game Version Management Models
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaRuntime {
    pub path: String,
    pub major_version: u32,
    pub full_version: String,
    pub vendor: String,
    pub arch: String,
    pub is_jdk: bool,
    pub source: String,
    pub valid: bool,
    pub managed_id: Option<String>,
    pub install_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagedJavaRecord {
    pub id: String,
    pub major_version: u32,
    pub full_version: String,
    pub image_type: String,
    pub arch: String,
    pub vendor: String,
    pub install_dir: String,
    pub java_exe_path: String,
    pub installed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteJavaRelease {
    pub major_version: u32,
    pub full_version: String,
    pub image_type: String,
    pub arch: String,
    pub vendor: String,
    pub file_name: String,
    pub download_url: String,
    pub fallback_urls: Vec<String>,
    pub sha256: String,
    pub file_size: Option<u64>,
    pub source_label: String,
    pub mc_hint: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallJavaRequest {
    pub major_version: u32,
    #[serde(default)]
    pub image_type: String,
    pub install_root_dir: Option<String>,
    #[serde(default)]
    pub save_as_default_dir: bool,
    #[serde(default)]
    pub set_as_default_java: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallJavaResult {
    pub runtime: JavaRuntime,
    pub install_dir: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemEnvSummary {
    pub total_memory_mb: u64,
    pub available_memory_mb: u64,
    pub recommended_min_mb: u64,
    pub recommended_max_mb: u64,
    pub cpu_cores: usize,
    pub os_arch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaCompatCheck {
    pub required_major: u32,
    pub recommended_major: u32,
    pub status: String, // "ok" | "warning" | "missing"
    pub matched_java_path: Option<String>,
    pub matched_java_version: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRoot {
    pub id: String,
    pub name: String,
    pub path: String,
    pub launcher_type: String, // "pcl2" | "hmcl" | "official" | "prism" | "modrinth" | "custom"
    pub version_count: usize,
    pub auto_detected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VersionAddon {
    pub kind: String, // "forge" | "neoforge" | "fabric" | "quilt" | "optifine" | "liteloader"
    pub version: String,
    pub install_mode: String, // "version_json" | "mod_jar"
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledVersion {
    pub id: String,
    pub root_path: String,
    pub version_dir: String,
    pub mods_dir: String,
    pub is_isolated: bool,
    pub mc_version: String,
    pub version_type: String,
    pub main_class: Option<String>,
    pub addons: Vec<VersionAddon>,
    pub mod_count: usize,
    pub shader_count: usize,
    pub resourcepack_count: usize,
    pub save_count: usize,
    pub total_size: u64,
    pub last_modified: Option<String>,
    pub java_compat: JavaCompatCheck,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteMcVersion {
    pub id: String,
    pub version_type: String, // "release" | "snapshot" | "old_beta" | "old_alpha"
    pub release_time: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAddonOption {
    pub kind: String,
    pub version: String,
    pub mc_version: String,
    pub raw_id: String,
    pub download_url: Option<String>,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAddonsBundle {
    pub mc_version: String,
    pub fabric: Vec<RemoteAddonOption>,
    pub neoforge: Vec<RemoteAddonOption>,
    pub forge: Vec<RemoteAddonOption>,
    pub quilt: Vec<RemoteAddonOption>,
    pub optifine: Vec<RemoteAddonOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallVersionRequest {
    pub root_path: String,
    pub version_name: String,
    pub mc_version: String,
    pub loader_kind: Option<String>, // "fabric" | "neoforge" | "forge" | "quilt"
    pub loader_version: Option<String>,
    pub optifine_version: Option<String>,
    pub isolated: bool,
    pub create_preset: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallVersionResult {
    pub version_id: String,
    pub version_dir: String,
    pub mods_dir: String,
    pub created_preset_id: Option<String>,
    pub notes: Vec<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachAddonRequest {
    pub root_path: String,
    pub version_id: String,
    pub addon_kind: String, // "fabric" | "quilt" | "forge" | "neoforge" | "optifine"
    pub addon_version: Option<String>,
    pub install_mode: Option<String>, // "auto" | "version_json" | "mod_jar"
    pub local_installer_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonOpResult {
    pub version_id: String,
    pub addon_kind: String,
    pub message: String,
}

// ============================================================
// Marketplace (Modrinth + CurseForge) & Update Models
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketSearchRequest {
    pub query: String,
    pub source: String,       // "all" | "modrinth" | "curseforge"
    pub project_type: String, // "mod" | "shader" | "resourcepack"
    pub mc_version: Option<String>,
    pub loader: Option<String>,
    pub sort_by: String, // "relevance" | "downloads" | "updated" | "follows"
    pub page: usize,
    pub page_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketProject {
    pub source: String, // "modrinth" | "curseforge"
    pub id: String,
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub follows: u64,
    pub updated_at: String,
    pub categories: Vec<String>,
    pub loaders: Vec<String>,
    pub game_versions: Vec<String>,
    pub project_type: String,
    pub page_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketSearchResult {
    pub items: Vec<MarketProject>,
    pub total_hits: usize,
    pub expanded_query: Option<String>,
    pub curseforge_enabled: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketDependency {
    pub source: String,
    pub project_id: String,
    pub version_id: Option<String>,
    pub name: String,
    pub icon_url: Option<String>,
    pub dependency_type: String, // "required" | "optional" | "incompatible"
    pub already_installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketVersionFile {
    pub source: String,
    pub project_id: String,
    pub version_id: String,
    pub name: String,
    pub version_number: String,
    pub release_type: String, // "release" | "beta" | "alpha"
    pub file_name: String,
    pub download_url: Option<String>,
    pub file_size: u64,
    pub sha512: Option<String>,
    pub date_published: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub dependencies: Vec<MarketDependency>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedDependencyItem {
    pub source: String, // "modrinth" | "curseforge" | "library"
    pub project_id: String,
    pub slug: String,
    pub name: String,
    pub icon_url: Option<String>,
    pub dependency_type: String, // "required" | "optional"
    pub status: String,          // "installed" | "in_library" | "missing" | "unavailable"
    pub depth: u32,
    pub required_by: String,
    pub matched_version_id: Option<String>,
    pub matched_version_number: Option<String>,
    pub matched_file_name: Option<String>,
    pub matched_download_url: Option<String>,
    pub matched_file_size: u64,
    pub local_mod_hash: Option<String>,
    pub page_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveDependenciesRequest {
    pub source: String,
    pub project_id: String,
    pub project_name: String,
    pub version_id: String,
    pub mc_version: Option<String>,
    pub loader: Option<String>,
    pub target_kind: String,
    pub target_preset_id: Option<String>,
    pub target_mods_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyPlan {
    pub items: Vec<ResolvedDependencyItem>,
    pub total_required: usize,
    pub already_installed: usize,
    pub reusable_from_library: usize,
    pub to_download: usize,
    pub unavailable: usize,
    pub download_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolHandlerStatus {
    pub scheme: String,
    pub state: String,
    pub current_command: Option<String>,
    pub owner_label: Option<String>,
    pub has_backup: bool,
    pub backup_owner_label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedExternalLink {
    pub raw_url: String,
    pub source: String,
    pub project: Option<MarketProject>,
    pub pinned_version: Option<MarketVersionFile>,
    pub pinned_version_id: Option<String>,
    pub supported: bool,
    pub unsupported_reason: Option<String>,
    pub needs_curseforge_key: bool,
    pub supports_mod_mode: bool,
    pub supports_datapack_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldSaveInfo {
    pub folder_name: String,
    pub path: String,
    pub has_level_dat: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadMarketModpackRequest {
    pub source: String,
    pub project_id: String,
    pub version_id: String,
    pub file_name: String,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallMarketItemRequest {
    pub source: String,
    pub project_id: String,
    pub project_type: String, // "mod" | "shader" | "resourcepack" | "datapack"
    pub version_id: String,
    pub file_name: String,
    pub download_url: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    pub target_kind: String, // "preset" | "version" | "library"
    pub target_preset_id: Option<String>,
    pub target_version_dir: Option<String>,
    #[serde(default)]
    pub target_save_name: Option<String>,
    pub target_mods_dir: Option<String>,
    pub auto_sync_preset: bool,
    pub install_dependencies: bool,
    pub selected_dependencies: Option<Vec<ResolvedDependencyItem>>,
    pub mc_version: Option<String>,
    pub loader: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallMarketItemResult {
    pub installed_files: Vec<String>,
    pub dependencies_installed: usize,
    pub reused_from_library: usize,
    pub skipped_existing: usize,
    pub auto_discovered_from_jar: Vec<String>,
    pub unresolved_dependencies: Vec<String>,
    pub synced_to_game: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdateItem {
    pub mod_hash: String,
    pub mod_name: String,
    pub current_version: String,
    pub latest_version: String,
    pub latest_version_id: String,
    pub latest_file_name: String,
    pub download_url: String,
    pub file_size: u64,
    pub project_id: String,
    pub changelog_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdateItem {
    pub old_mod_hash: String,
    pub file_name: String,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdatesResult {
    pub updated_count: usize,
    pub failed_items: Vec<String>,
    pub elapsed_ms: u64,
}

// ============================================================
// Portable / Custom Data Dir & Game Launcher Models
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateDataDirResult {
    pub old_data_dir: String,
    pub new_data_dir: String,
    pub copied_files: usize,
    pub is_portable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchProfileConfig {
    pub player_name: String,
    pub max_memory_mb: u32,
    pub min_memory_mb: u32,
    pub java_path: Option<String>,
    pub window_width: u32,
    pub window_height: u32,
    pub extra_jvm_args: String,
    #[serde(default)]
    pub pre_launch_health_check: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchGameRequest {
    pub root_path: String,
    pub version_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    pub player_name: Option<String>,
    pub max_memory_mb: Option<u32>,
    pub java_path: Option<String>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub extra_jvm_args: Option<String>,
    pub sync_preset_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningGameInfo {
    pub instance_id: String,
    pub version_id: String,
    pub root_path: String,
    pub pid: u32,
    pub player_name: String,
    pub account_type: String,
    pub java_path: String,
    pub game_dir: String,
    pub started_at: String,
}

// ============================================================
// Account & Microsoft Official Authentication Models
// ============================================================

/// Internal database record for an account. Intentionally NOT `Serialize` so encrypted
/// tokens can never accidentally be returned to the frontend.
#[derive(Debug, Clone)]
pub struct AccountRecord {
    pub id: String,
    pub account_type: String, // "microsoft" | "offline" | "yggdrasil"
    pub auth_server_url: Option<String>,
    pub auth_server_name: Option<String>,
    pub client_token_enc: Option<String>,
    pub prefetched_meta_b64: Option<String>,
    pub username: String,
    pub uuid: String, // Canonical hyphenated UUID
    pub xuid: Option<String>,
    pub ms_refresh_token_enc: Option<String>,
    pub mc_access_token_enc: Option<String>,
    pub mc_token_expires_at: Option<String>,
    pub skin_url: Option<String>,
    pub has_avatar: bool,
    pub created_at: String,
    pub updated_at: String,
    pub last_used_at: Option<String>,
}

/// Safe account projection exposed to the React frontend (never contains secrets/tokens).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub account_type: String, // "microsoft" | "offline" | "yggdrasil"
    pub username: String,
    pub uuid: String,
    pub xuid: Option<String>,
    pub has_avatar: bool,
    pub is_active: bool,
    pub token_status: String, // "valid" | "needs_refresh" | "relogin_required" | "offline"
    pub mc_token_expires_at: Option<String>,
    pub last_used_at: Option<String>,
    pub created_at: String,
}

/// Flat IPC projection that extends the existing Microsoft/offline summary.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAccount {
    #[serde(flatten)]
    pub summary: AccountSummary,
    pub auth_server_url: Option<String>,
    pub auth_server_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MsAuthConfigStatus {
    pub enabled: bool,
    pub has_builtin_client_id: bool,
    pub custom_client_id: Option<String>,
    pub effective_configured: bool,
    pub source: String,         // "builtin" | "custom" | "none"
    pub reason: Option<String>, // "disabled" | "missing" | "invalid"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCodeStartInfo {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MsAuthStageEvent {
    pub stage: String, // "polling" | "xbl" | "xsts" | "minecraft" | "profile" | "done"
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameLogEvent {
    pub instance_id: String,
    pub version_id: String,
    pub stream: String, // "stdout" | "stderr" | "system"
    pub line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameExitEvent {
    pub instance_id: String,
    pub version_id: String,
    pub exit_code: Option<i32>,
    pub crashed: bool,
    pub message: String,
}

// ============================================================
// App Auto-Updater Models
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsInput {
    pub auto_check: bool,
    #[serde(default)]
    pub channel: Option<String>,
    pub mirror_mode: String,
    pub custom_mirror_url: Option<String>,
    pub custom_fallback: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogItem {
    pub scope: Option<String>,
    pub summary: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogSection {
    pub kind: String,
    pub title: String,
    pub items: Vec<ChangelogItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub has_update: bool,
    pub current_version: String,
    pub latest_version: String,
    pub tag: String,
    pub channel: String,
    pub commit: Option<String>,
    pub pub_date: String,
    pub release_url: String,
    pub notes: String,
    pub changelog_sections: Vec<ChangelogSection>,
    pub install_kind: String,
    pub asset_filename: String,
    pub asset_size: u64,
    pub asset_sha256: String,
    pub source_label: String,
    pub is_ignored: bool,
    pub is_dev_build: bool,
    pub signature_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateProgressEvent {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub source_label: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorTestResult {
    pub ok: bool,
    pub source_label: String,
    pub latency_ms: u64,
    pub latest_version: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyAppUpdateResult {
    pub started_external_updater: bool,
    pub install_kind: String,
    pub message: String,
}

// ============================================================
// Multi-Launcher & Universal Modpack Import / Export Models
// ============================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModpackFormat {
    Craftshelf,
    Mrpack,
    Curseforge,
    Mcbbs,
    Multimc,
    Hmcl,
    GenericZip,
}

impl ModpackFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            ModpackFormat::Craftshelf => "craftshelf",
            ModpackFormat::Mrpack => "mrpack",
            ModpackFormat::Curseforge => "curseforge",
            ModpackFormat::Mcbbs => "mcbbs",
            ModpackFormat::Multimc => "multimc",
            ModpackFormat::Hmcl => "hmcl",
            ModpackFormat::GenericZip => "generic_zip",
        }
    }

    pub fn display_label(&self) -> &'static str {
        match self {
            ModpackFormat::Craftshelf => "CraftShelf 预设包 (.mcpreset.zip)",
            ModpackFormat::Mrpack => "Modrinth 整合包 (.mrpack)",
            ModpackFormat::Curseforge => "CurseForge 整合包 (.zip)",
            ModpackFormat::Mcbbs => "MCBBS 整合包 (HMCL / PCL2)",
            ModpackFormat::Multimc => "MultiMC / PrismLauncher 实例包",
            ModpackFormat::Hmcl => "HMCL 旧版整合包 (.zip)",
            ModpackFormat::GenericZip => "通用整合包压缩包 (.zip)",
        }
    }

    pub fn from_export_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "craftshelf" | "mcpreset" => Some(ModpackFormat::Craftshelf),
            "mrpack" | "modrinth" => Some(ModpackFormat::Mrpack),
            "curseforge" | "cf" => Some(ModpackFormat::Curseforge),
            "mcbbs" | "hmcl" | "pcl2" => Some(ModpackFormat::Mcbbs),
            "multimc" | "prism" | "mmc" => Some(ModpackFormat::Multimc),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackPreviewItem {
    pub name: String,
    pub file_name: String,
    pub version: String,
    pub source_kind: String, // "bundled" | "modrinth" | "curseforge"
    pub enabled: bool,
    pub file_size: u64,
    pub already_in_library: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModpackSyncCandidate {
    pub installed_id: String,
    pub preset_id: Option<String>,
    pub preset_name: Option<String>,
    pub version_dir: Option<String>,
    pub version_name: Option<String>,
    pub pack_name: String,
    pub pack_version: String,
    pub mc_version: String,
    pub loader: String,
    pub source: String,
    pub match_reason: String,
    pub compatible: bool,
    pub incompatibility_reason: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackPreview {
    pub file_path: String,
    pub format: ModpackFormat,
    pub format_label: String,
    pub name: String,
    pub pack_version: String,
    pub author: String,
    pub description: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: String,
    pub optifine_version: Option<String>,
    pub accent_color: String,
    pub min_memory_mb: Option<u32>,
    pub bundled_mod_count: usize,
    pub remote_mod_count: usize,
    pub already_in_library: usize,
    pub override_file_count: usize,
    pub override_total_bytes: u64,
    pub total_size: u64,
    pub needs_mc_confirm: bool,
    pub needs_curseforge_key: bool,
    pub warnings: Vec<String>,
    pub mods: Vec<ModpackPreviewItem>,
    #[serde(default)]
    pub matching_installed_packs: Vec<ModpackSyncCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallModpackRequest {
    pub file_path: String,
    pub mode: String, // "deploy_version" | "preset_only"
    pub root_path: Option<String>,
    pub version_name: String,
    pub mc_version: String,
    pub loader_kind: Option<String>,
    pub loader_version: Option<String>,
    pub optifine_version: Option<String>,
    #[serde(default = "default_true")]
    pub create_preset: bool,
    pub preset_name: Option<String>,
    #[serde(default = "default_true")]
    pub download_remote_in_preset_mode: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualModItem {
    pub name: String,
    pub file_name: String,
    pub project_id: Option<u64>,
    pub file_id: Option<u64>,
    pub download_page_url: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallModpackResult {
    pub mode: String,
    pub format: ModpackFormat,
    pub version_id: Option<String>,
    pub root_path: Option<String>,
    pub version_dir: Option<String>,
    pub mods_dir: Option<String>,
    pub preset: Option<PresetSummary>,
    pub bundled_mods_installed: usize,
    pub reused_from_library: usize,
    pub downloaded_mods: usize,
    pub overrides_extracted: usize,
    pub manual_required_mods: Vec<ManualModItem>,
    pub failed_files: Vec<String>,
    pub notes: Vec<String>,
    pub java_compat: Option<JavaCompatCheck>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteManualModsResult {
    pub added_count: usize,
    pub reused_count: usize,
    pub failed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOverrideEntry {
    pub rel_path: String,
    pub label: String,
    pub is_dir: bool,
    pub file_count: usize,
    pub total_bytes: u64,
    pub default_selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionExportInspect {
    pub version_id: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: String,
    pub optifine_version: Option<String>,
    pub mod_count: usize,
    pub enabled_mod_count: usize,
    pub mods_total_bytes: u64,
    pub override_entries: Vec<ExportOverrideEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportModpackRequest {
    pub source_kind: String, // "preset" | "version"
    pub preset_id: Option<String>,
    pub root_path: Option<String>,
    pub version_id: Option<String>,
    pub format: String, // "craftshelf" | "mrpack" | "mcbbs" | "multimc" | "curseforge"
    pub package_mode: String, // "bundled" | "online_prefer"
    pub output_path: String,
    pub name: String,
    pub pack_version: String,
    pub author: String,
    pub description: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub include_disabled: bool,
    #[serde(default)]
    pub include_overrides: Vec<String>,
    #[serde(default)]
    pub server_subset_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportModpackResult {
    pub output_path: String,
    pub format: ModpackFormat,
    pub bundled_mod_count: usize,
    pub remote_mod_count: usize,
    pub override_file_count: usize,
    pub total_bytes: u64,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub excluded_client_only_mods: Vec<String>,
    #[serde(default)]
    pub unknown_side_mods: Vec<String>,
    pub elapsed_ms: u64,
}

#[cfg(test)]
mod progress_tests {
    use super::ProgressEvent;
    use serde_json::json;

    #[test]
    fn progress_round_trips_legacy_and_identified_tasks() {
        let legacy = json!({"task":"install-version","current":1,"total":2,"label":"test"});
        let event: ProgressEvent = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), legacy);
        let event = ProgressEvent::new("install-version", 1, 2, "test");
        assert_eq!(serde_json::to_value(&event).unwrap(), legacy);

        let extended = json!({"task":"install-version","current":1,"total":2,"label":"test",
                              "taskId":"abc","cancellable":false,"status":"cancelled"});
        let identified = event
            .with_task_id("abc")
            .with_cancellable(false)
            .with_status("cancelled");
        assert_eq!(serde_json::to_value(identified).unwrap(), extended);
        let event: ProgressEvent = serde_json::from_value(extended.clone()).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), extended);
    }
}
