import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  ReleaseChannel,
  PresetUpdateCheckResult,
  UpdateSelection,
  ApplyUpdatesResultV2,
  PresetSnapshot,
  SnapshotDiff,
  AccountSummary,
  YggdrasilLoginResult,
  YggdrasilServer,
  AddonOpResult,
  AppConfig,
  AppUpdateInfo,
  AppUpdateProgressEvent,
  ApplyAppUpdateResult,
  AssetListing,
  AttachAddonRequest,
  BatchImportResult,
  CompleteManualModsResult,
  CrashAnalysisReport,
  CreatePresetInput,
  DataDirRecoveryAction,
  DataDirRecoveryState,
  DeletedWorldResult,
  DependencyPlan,
  DetectedMcDir,
  DeviceCodeStartInfo,
  DownloadOutcome,
  DownloadPolicy,
  ExportModpackFormat,
  ExportModpackRequest,
  ExportModpackResult,
  ExportResult,
  FailedDownloadRecord,
  GameExitEvent,
  GameLogEvent,
  GameRoot,
  GcResult,
  ImportPreview,
  ImportResult,
  InstalledVersion,
  InstanceAssetItem,
  InstanceAssetKind,
  InstanceConfigEntry,
  InstanceFileInfo,
  InstallJavaRequest,
  InstallJavaResult,
  InstallMarketItemRequest,
  DownloadMarketModpackRequest,
  ProtocolHandlerStatus,
  ResolvedExternalLink,
  WorldSaveInfo,
  InstallMarketItemResult,
  InstallModpackRequest,
  InstallModpackResult,
  InstallVersionRequest,
  InstallVersionResult,
  JavaRuntime,
  LaunchGameRequest,
  LaunchProfileConfig,
  MarketSearchRequest,
  MarketSearchResult,
  MarketVersionFile,
  MigrateDataDirResult,
  MirrorTestResult,
  ModInfo,
  ModpackPreview,
  InstalledModpack,
  ModpackUpgradePreview,
  ModpackUpgradeRequest,
  ModpackUpgradeResult,
  MsAuthConfigStatus,
  MsAuthStageEvent,
  PlatformCapabilities,
  PresetDetail,
  PresetSummary,
  ProgressEvent,
  RemoteAddonsBundle,
  RemoteJavaRelease,
  RemoteMcVersion,
  ResolveDependenciesRequest,
  ResolvedDependencyItem,
  RunningGameInfo,
  ScanDirResult,
  SyncPreview,
  SyncResult,
  SystemEnvSummary,
  TaskSnapshot,
  UpdatePresetInput,
  UpdateSettingsInput,
  VersionExportInspect,
  WorldSaveDetailed,
} from "../types";

export const api = {
  getPlatformCapabilities: () => invoke<PlatformCapabilities>("get_platform_capabilities"),
  getDataDirRecoveryState: () => invoke<DataDirRecoveryState | null>("get_data_dir_recovery_state"),
  resolveDataDirRecovery: (action: DataDirRecoveryAction, newPath?: string | null) =>
    invoke<DataDirRecoveryState>("resolve_data_dir_recovery", { action, newPath: newPath ?? null }),

  getDownloadPolicy: () => invoke<DownloadPolicy>("get_download_policy"),
  saveDownloadPolicy: (policy: DownloadPolicy) =>
    invoke<DownloadPolicy>("save_download_policy", { policy }),
  listFailedDownloads: () => invoke<FailedDownloadRecord[]>("list_failed_downloads"),
  retryFailedDownload: (id: string) => invoke<DownloadOutcome>("retry_failed_download", { id }),
  clearFailedDownloads: () => invoke<number>("clear_failed_downloads"),

  listTasks: () => invoke<TaskSnapshot[]>("list_tasks"),
  cancelTask: (taskId: string) => invoke<TaskSnapshot>("cancel_task", { taskId }),
  pauseTask: (taskId: string) => invoke<TaskSnapshot>("pause_task", { taskId }),
  resumeTask: (taskId: string) => invoke<TaskSnapshot>("resume_task", { taskId }),
  dismissTask: (taskId: string) => invoke<boolean>("dismiss_task", { taskId }),
  clearCompletedTasks: () => invoke<number>("clear_completed_tasks"),
  retryTaskFailedItem: (taskId: string, itemId: string) =>
    invoke<TaskSnapshot>("retry_task_failed_item", { taskId, itemId }),

  getConfig: () => invoke<AppConfig>("get_config"),
  setGameModsDir: (path: string) => invoke<AppConfig>("set_game_mods_dir", { path }),
  setDisabledMode: (mode: string) => invoke<AppConfig>("set_disabled_mode", { mode }),
  setTheme: (theme: string) => invoke<AppConfig>("set_theme", { theme }),
  setOnboardingCompleted: (completed: boolean) =>
    invoke<AppConfig>("set_onboarding_completed", { completed }),
  detectMinecraftDirs: () => invoke<DetectedMcDir[]>("detect_minecraft_dirs"),
  getExeDir: () => invoke<string>("get_exe_dir"),
  migrateDataDir: (targetDir: string | null, usePortable: boolean) =>
    invoke<MigrateDataDirResult>("migrate_data_dir", { targetDir, usePortable }),
  restartApp: () => invoke<void>("restart_app"),

  // App Auto-Updater
  checkAppUpdate: () => invoke<AppUpdateInfo>("check_app_update"),
  downloadAndApplyAppUpdate: () => invoke<ApplyAppUpdateResult>("download_and_apply_app_update"),
  cancelAppUpdate: () => invoke<boolean>("cancel_app_update"),
  saveUpdateSettings: (input: UpdateSettingsInput) =>
    invoke<AppConfig>("save_update_settings", { input }),
  setIgnoredUpdateVersion: (version: string | null) =>
    invoke<AppConfig>("set_ignored_update_version", { version }),
  testUpdateMirror: (mode: string, customUrl: string | null, channel?: string | null) =>
    invoke<MirrorTestResult>("test_update_mirror", { mode, customUrl, channel: channel ?? null }),

  // Accounts & Microsoft Official Auth
  listAccounts: () => invoke<AccountSummary[]>("list_accounts"),
  discoverYggdrasilServer: (rawUrl: string) =>
    invoke<YggdrasilServer>("discover_yggdrasil_server", { rawUrl }),
  loginYggdrasilAccount: (
    { apiRoot, serverName, prefetchedMetaB64 }: YggdrasilServer,
    emailOrUsername: string,
    password: string,
    selectedProfileId?: string,
  ) =>
    invoke<YggdrasilLoginResult>("login_yggdrasil_account", {
      apiRoot, serverName, prefetchedMetaB64, emailOrUsername, password, selectedProfileId,
    }),
  refreshYggdrasilAccount: (accountId: string) =>
    invoke<AccountSummary>("refresh_yggdrasil_account", { accountId }),
  ensureAuthlibInjectorReady: () =>
    invoke<{ version: string; source: string; sha256: string; jarPath: string }>("ensure_authlib_injector_ready"),
  setActiveAccount: (accountId: string) =>
    invoke<AccountSummary[]>("set_active_account", { accountId }),
  createOfflineAccount: (username: string) =>
    invoke<AccountSummary>("create_offline_account", { username }),
  updateOfflineAccount: (accountId: string, username: string) =>
    invoke<AccountSummary>("update_offline_account", { accountId, username }),
  deleteAccount: (accountId: string) => invoke<AccountSummary[]>("delete_account", { accountId }),
  getMsAuthConfig: () => invoke<MsAuthConfigStatus>("get_ms_auth_config"),
  setMsAuthClientId: (clientId: string | null) =>
    invoke<MsAuthConfigStatus>("set_ms_auth_client_id", { clientId }),
  startMicrosoftLogin: () => invoke<DeviceCodeStartInfo>("start_microsoft_login"),
  pollMicrosoftLogin: (deviceCode: string, interval: number, expiresIn: number) =>
    invoke<AccountSummary>("poll_microsoft_login", { deviceCode, interval, expiresIn }),
  cancelMicrosoftLogin: () => invoke<boolean>("cancel_microsoft_login"),
  refreshMicrosoftAccount: (accountId: string) =>
    invoke<AccountSummary>("refresh_microsoft_account", { accountId }),

  // Game Launcher
  getLaunchProfile: () => invoke<LaunchProfileConfig>("get_launch_profile"),
  saveLaunchProfile: (profile: LaunchProfileConfig) =>
    invoke<LaunchProfileConfig>("save_launch_profile", { profile }),
  launchGame: (req: LaunchGameRequest) => invoke<RunningGameInfo>("launch_game", { req }),
  listRunningGames: () => invoke<RunningGameInfo[]>("list_running_games"),
  stopRunningGame: (instanceId: string) => invoke<void>("stop_running_game", { instanceId }),
  analyzeGameCrash: (
    gameDir: string,
    versionId: string | null,
    presetId: string | null,
    launchedAtMs: number | null,
    recentLogs: string[] = [],
  ) => invoke<CrashAnalysisReport>("analyze_game_crash", {
    gameDir, versionId, presetId, launchedAtMs, recentLogs,
  }),
  exportSanitizedCrashReport: (report: CrashAnalysisReport, outputPath: string) =>
    invoke<string>("export_sanitized_crash_report", { report, outputPath }),
  pickCrashReportPath: () => save({
    title: "保存脱敏诊断报告",
    defaultPath: "CraftShelf-crash.md",
    filters: [{ name: "Markdown", extensions: ["md"] }],
  }),

  listLibraryMods: () => invoke<ModInfo[]>("list_library_mods"),
  importJarFiles: (paths: string[], presetId: string | null) =>
    invoke<BatchImportResult>("import_jar_files", { paths, presetId }),
  deleteLibraryMods: (hashes: string[]) => invoke<GcResult>("delete_library_mods", { hashes }),
  gcOrphanMods: () => invoke<GcResult>("gc_orphan_mods"),

  listPresets: () => invoke<PresetSummary[]>("list_presets"),
  getPresetDetail: (presetId: string) => invoke<PresetDetail>("get_preset_detail", { presetId }),
  createPreset: (input: CreatePresetInput) => invoke<PresetSummary>("create_preset", { input }),
  updatePreset: (input: UpdatePresetInput) => invoke<PresetSummary>("update_preset", { input }),
  setPresetTargetModsDir: (presetId: string, targetModsDir: string | null) =>
    invoke<PresetSummary>("set_preset_target_mods_dir", { presetId, targetModsDir }),
  deletePreset: (presetId: string) => invoke<void>("delete_preset", { presetId }),
  clonePreset: (sourceId: string, newName: string) =>
    invoke<PresetSummary>("clone_preset", { sourceId, newName }),
  addLibraryModsToPreset: (presetId: string, modHashes: string[]) =>
    invoke<number>("add_library_mods_to_preset", { presetId, modHashes }),
  setPresetModsEnabled: (presetId: string, modHashes: string[], enabled: boolean) =>
    invoke<void>("set_preset_mods_enabled", { presetId, modHashes, enabled }),
  removeModsFromPreset: (presetId: string, modHashes: string[]) =>
    invoke<void>("remove_mods_from_preset", { presetId, modHashes }),

  scanGameDir: (dirPath: string, createPresetName: string | null) =>
    invoke<ScanDirResult>("scan_game_dir", { dirPath, createPresetName }),
  previewSwitchPreset: (presetId: string, targetModsDir?: string | null) =>
    invoke<SyncPreview>("preview_switch_preset", { presetId, targetModsDir: targetModsDir ?? null }),
  applyPreset: (presetId: string, targetModsDir?: string | null, bindTarget?: boolean) =>
    invoke<SyncResult>("apply_preset", {
      presetId,
      targetModsDir: targetModsDir ?? null,
      bindTarget: bindTarget ?? null,
    }),

  exportPresetZip: (presetId: string, outputPath: string, includeDisabled: boolean) =>
    invoke<ExportResult>("export_preset_zip", { presetId, outputPath, includeDisabled }),
  previewImportZip: (zipPath: string) => invoke<ImportPreview>("preview_import_zip", { zipPath }),
  confirmImportZip: (zipPath: string, customName: string | null) =>
    invoke<ImportResult>("confirm_import_zip", { zipPath, customName }),
  exportPresetText: (presetId: string, format: "markdown" | "text") =>
    invoke<string>("export_preset_text", { presetId, format }),

  // Universal & Multi-Launcher Modpack Import / Export
  listInstalledModpacks: () => invoke<InstalledModpack[]>("list_installed_modpacks"),
  checkModpackUpstreamUpdate: (installedId: string) =>
    invoke<MarketVersionFile | null>("check_modpack_upstream_update", { installedId }),
  previewModpackUpgrade: (installedId: string, newPackPath: string) =>
    invoke<ModpackUpgradePreview>("preview_modpack_upgrade", { installedId, newPackPath }),
  applyModpackUpgrade: (req: ModpackUpgradeRequest) =>
    invoke<ModpackUpgradeResult>("apply_modpack_upgrade", { req }),
  previewModpack: (filePath: string) =>
    invoke<ModpackPreview>("preview_modpack", { filePath }),
  installModpack: (req: InstallModpackRequest) =>
    invoke<InstallModpackResult>("install_modpack", { req }),
  cancelModpackInstall: () => invoke<boolean>("cancel_modpack_install"),
  completeManualModpackMods: (
    versionDir: string,
    presetId: string | null,
    jarPaths: string[],
  ) =>
    invoke<CompleteManualModsResult>("complete_manual_modpack_mods", {
      versionDir,
      presetId,
      jarPaths,
    }),
  inspectVersionForExport: (rootPath: string, versionId: string) =>
    invoke<VersionExportInspect>("inspect_version_for_export", { rootPath, versionId }),
  exportModpack: (req: ExportModpackRequest) =>
    invoke<ExportModpackResult>("export_modpack", { req }),

  // Environment & Game Discovery
  getSystemEnv: () => invoke<SystemEnvSummary>("get_system_env"),
  scanJavaRuntimes: () => invoke<JavaRuntime[]>("scan_java_runtimes"),
  addCustomJava: (path: string) => invoke<JavaRuntime[]>("add_custom_java", { path }),
  removeCustomJava: (path: string) => invoke<void>("remove_custom_java", { path }),
  setDefaultJava: (path: string | null) => invoke<AppConfig>("set_default_java", { path }),
  setJavaInstallDir: (path: string | null) => invoke<AppConfig>("set_java_install_dir", { path }),
  fetchRemoteJavaReleases: (imageType: "jre" | "jdk" = "jre") =>
    invoke<RemoteJavaRelease[]>("fetch_remote_java_releases", { imageType }),
  installJavaRuntime: (req: InstallJavaRequest) =>
    invoke<InstallJavaResult>("install_java_runtime", { req }),
  cancelJavaInstall: () => invoke<boolean>("cancel_java_install"),
  uninstallManagedJava: (managedId: string | null, installDir: string) =>
    invoke<JavaRuntime[]>("uninstall_managed_java", { managedId, installDir }),
  setDownloadMirror: (mirror: string) => invoke<AppConfig>("set_download_mirror", { mirror }),
  scanGameRoots: () => invoke<GameRoot[]>("scan_game_roots"),
  addGameRoot: (name: string, path: string) => invoke<GameRoot>("add_game_root", { name, path }),
  removeGameRoot: (rootId: string) => invoke<void>("remove_game_root", { rootId }),
  setActiveGameRoot: (rootId: string) => invoke<AppConfig>("set_active_game_root", { rootId }),

  // Game Versions & Addons
  listInstalledVersions: (rootPath: string) =>
    invoke<InstalledVersion[]>("list_installed_versions", { rootPath }),
  renameGameVersion: (rootPath: string, oldId: string, newId: string) =>
    invoke<void>("rename_game_version", { rootPath, oldId, newId }),
  deleteGameVersion: (rootPath: string, versionId: string) =>
    invoke<void>("delete_game_version", { rootPath, versionId }),

  // Instance Assets Workspace
  listInstanceAssets: (
    gameDir: string,
    kind: InstanceAssetKind,
    saveName: string | null = null,
  ) =>
    invoke<AssetListing<InstanceAssetItem>>("list_instance_assets", {
      gameDir,
      kind,
      saveName,
    }),
  toggleInstanceAsset: (
    gameDir: string,
    kind: InstanceAssetKind,
    fileName: string,
    enabled: boolean,
    saveName: string | null = null,
  ) =>
    invoke<string>("toggle_instance_asset", {
      gameDir,
      kind,
      fileName,
      enabled,
      saveName,
    }),
  deleteInstanceAsset: (
    gameDir: string,
    kind: InstanceAssetKind,
    fileName: string,
    saveName: string | null = null,
  ) =>
    invoke<void>("delete_instance_asset", {
      gameDir,
      kind,
      fileName,
      saveName,
    }),
  importInstanceAssets: (
    gameDir: string,
    kind: InstanceAssetKind,
    sourcePaths: string[],
    saveName: string | null = null,
  ) =>
    invoke<string[]>("import_instance_assets", {
      gameDir,
      kind,
      sourcePaths,
      saveName,
    }),
  listWorldSavesDetailed: (gameDir: string) =>
    invoke<AssetListing<WorldSaveDetailed>>("list_world_saves_detailed", { gameDir }),
  backupWorldSave: (gameDir: string, saveName: string) =>
    invoke<InstanceFileInfo>("backup_world_save", { gameDir, saveName }),
  listWorldSaveBackups: (gameDir: string, saveName: string) =>
    invoke<AssetListing<InstanceFileInfo>>("list_world_save_backups", { gameDir, saveName }),
  restoreWorldSaveBackup: (gameDir: string, saveName: string, backupFileName: string) =>
    invoke<void>("restore_world_save_backup", { gameDir, saveName, backupFileName }),
  deleteWorldSave: (gameDir: string, saveName: string, backupFirst: boolean) =>
    invoke<DeletedWorldResult>("delete_world_save", { gameDir, saveName, backupFirst }),
  listInstanceScreenshots: (gameDir: string) =>
    invoke<AssetListing<InstanceFileInfo>>("list_instance_screenshots", { gameDir }),
  listInstanceConfigs: (gameDir: string) =>
    invoke<AssetListing<InstanceConfigEntry>>("list_instance_configs", { gameDir }),
  readInstanceConfig: (gameDir: string, relPath: string) =>
    invoke<string>("read_instance_config", { gameDir, relPath }),
  saveInstanceConfig: (gameDir: string, relPath: string, content: string) =>
    invoke<void>("save_instance_config", { gameDir, relPath, content }),
  pickAssetFiles: async (kind: "shaderpacks" | "resourcepacks" | "datapacks"): Promise<string[]> => {
    const labelMap = {
      shaderpacks: "光影包 (.zip)",
      resourcepacks: "材质包 (.zip)",
      datapacks: "数据包 (.zip)",
    };
    const res = await open({
      multiple: true,
      title: `选择要导入的${labelMap[kind]}`,
      filters: [
        { name: labelMap[kind], extensions: ["zip", "disabled"] },
        { name: "所有文件", extensions: ["*"] },
      ],
    });
    if (!res) return [];
    return Array.isArray(res) ? res : [res];
  },
  fetchRemoteMcVersions: () => invoke<RemoteMcVersion[]>("fetch_remote_mc_versions"),
  fetchRemoteAddons: (mcVersion: string) =>
    invoke<RemoteAddonsBundle>("fetch_remote_addons", { mcVersion }),
  installGameVersion: (req: InstallVersionRequest) =>
    invoke<InstallVersionResult>("install_game_version", { req }),
  cancelVersionInstall: () => invoke<boolean>("cancel_version_install"),
  attachVersionAddon: (req: AttachAddonRequest) =>
    invoke<AddonOpResult>("attach_version_addon", { req }),
  cancelAddonAttach: () => invoke<boolean>("cancel_addon_attach"),
  removeVersionAddon: (rootPath: string, versionId: string, addonKind: string) =>
    invoke<AddonOpResult>("remove_version_addon", { rootPath, versionId, addonKind }),

  // Marketplace (Modrinth + CurseForge) & Updates
  getProtocolHandlerStatuses: () =>
    invoke<ProtocolHandlerStatus[]>("get_protocol_handler_statuses"),
  registerProtocolHandler: (scheme: string) =>
    invoke<ProtocolHandlerStatus>("register_protocol_handler", { scheme }),
  unregisterProtocolHandler: (scheme: string) =>
    invoke<ProtocolHandlerStatus>("unregister_protocol_handler", { scheme }),
  getMrpackAssociationStatus: () =>
    invoke<ProtocolHandlerStatus>("get_mrpack_association_status"),
  registerMrpackAssociation: () =>
    invoke<ProtocolHandlerStatus>("register_mrpack_association"),
  unregisterMrpackAssociation: () =>
    invoke<ProtocolHandlerStatus>("unregister_mrpack_association"),
  setProtocolPromptDismissed: (dismissed: boolean) =>
    invoke<AppConfig>("set_protocol_prompt_dismissed", { dismissed }),
  takePendingDeepLinks: () => invoke<string[]>("take_pending_deep_links"),
  takePendingModpackFiles: () => invoke<string[]>("take_pending_modpack_files"),
  resolveExternalLink: (url: string) => invoke<ResolvedExternalLink>("resolve_external_link", { url }),
  listVersionSaves: (versionDir: string) => invoke<WorldSaveInfo[]>("list_version_saves", { versionDir }),
  downloadMarketModpack: (req: DownloadMarketModpackRequest) =>
    invoke<ModpackPreview>("download_market_modpack", { req }),
  cancelMarketModpackDownload: () => invoke<boolean>("cancel_market_modpack_download"),
  setCurseforgeApiKey: (apiKey: string | null) =>
    invoke<AppConfig>("set_curseforge_api_key", { apiKey }),
  searchMarket: (req: MarketSearchRequest) =>
    invoke<MarketSearchResult>("search_market", { req }),
  getMarketProjectVersions: (params: {
    source: string;
    projectId: string;
    mcVersion: string | null;
    loader: string | null;
    targetPresetId: string | null;
  }) => invoke<MarketVersionFile[]>("get_market_project_versions", params),
  installMarketItem: (req: InstallMarketItemRequest) =>
    invoke<InstallMarketItemResult>("install_market_item", { req }),
  checkPresetUpdatesV2: (
    presetId: string,
    releaseChannel: ReleaseChannel,
    onlyModHashes?: string[],
  ) =>
    invoke<PresetUpdateCheckResult>("check_preset_updates_v2", {
      presetId,
      releaseChannel,
      ...(onlyModHashes && onlyModHashes.length > 0 ? { onlyModHashes } : {}),
    }),
  applyPresetUpdatesV2: (presetId: string, items: UpdateSelection[], createSnapshotFirst: boolean) =>
    invoke<ApplyUpdatesResultV2>("apply_preset_updates_v2", { presetId, items, createSnapshotFirst }),
  createPresetSnapshot: (presetId: string, label: string, reason = "manual") =>
    invoke<string>("create_preset_snapshot", { presetId, label, reason }),
  listPresetSnapshots: (presetId: string) =>
    invoke<PresetSnapshot[]>("list_preset_snapshots", { presetId }),
  diffPresetSnapshot: (presetId: string, snapshotId: string) =>
    invoke<SnapshotDiff>("diff_preset_snapshot", { presetId, snapshotId }),
  restorePresetSnapshot: (presetId: string, snapshotId: string) =>
    invoke<boolean>("restore_preset_snapshot", { presetId, snapshotId }),
  deleteExpiredSnapshots: (presetId: string, before: string) =>
    invoke<number>("delete_expired_snapshots", { presetId, before }),
  deletePresetSnapshot: (snapshotId: string) =>
    invoke<void>("delete_preset_snapshot", { snapshotId }),
  resolveMarketDependencies: (req: ResolveDependenciesRequest) =>
    invoke<DependencyPlan>("resolve_market_dependencies", { req }),
  resolveMissingPresetDependencies: (presetId: string) =>
    invoke<DependencyPlan>("resolve_missing_preset_dependencies", { presetId }),
  installResolvedDependencies: (presetId: string, items: ResolvedDependencyItem[]) =>
    invoke<InstallMarketItemResult>("install_resolved_dependencies", { presetId, items }),

  // Native dialogs & OS helpers
  pickFolder: async (title: string): Promise<string | null> => {
    const res = await open({ directory: true, multiple: false, title });
    return typeof res === "string" ? res : null;
  },
  pickJavaExe: async (): Promise<string | null> => {
    const res = await open({
      multiple: false,
      title: "选择 Java 可执行文件 (java.exe)",
      filters: [{ name: "Java 可执行程序", extensions: ["exe"] }],
    });
    return typeof res === "string" ? res : null;
  },
  pickLocalAddonJar: async (): Promise<string | null> => {
    const res = await open({
      multiple: false,
      title: "选择本地 Forge / NeoForge / OptiFine 安装包 (.jar)",
      filters: [{ name: "Java 归档安装包", extensions: ["jar"] }],
    });
    return typeof res === "string" ? res : null;
  },
  pickJarFiles: async (): Promise<string[]> => {
    const res = await open({
      multiple: true,
      title: "选择 Minecraft Mod (.jar) 文件",
      filters: [{ name: "Minecraft Mod", extensions: ["jar", "disabled"] }],
    });
    if (!res) return [];
    return Array.isArray(res) ? res : [res];
  },
  pickImportZip: async (): Promise<string | null> => {
    const res = await open({
      multiple: false,
      title: "选择整合包或预设分享包 (.mrpack / .zip)",
      filters: [
        { name: "整合包与分享包", extensions: ["mrpack", "zip"] },
        { name: "Modrinth 整合包 (.mrpack)", extensions: ["mrpack"] },
        { name: "ZIP 整合包 / 预设包 (.zip)", extensions: ["zip"] },
      ],
    });
    return typeof res === "string" ? res : null;
  },
  pickExportZipPath: async (defaultName: string): Promise<string | null> => {
    const safeName = defaultName.replace(/[<>:"/\\|?*]+/g, "_").trim() || "preset";
    const res = await save({
      title: "导出完整预设分享包",
      defaultPath: `${safeName}.mcpreset.zip`,
      filters: [{ name: "CraftShelf 预设分享包", extensions: ["zip"] }],
    });
    return res ?? null;
  },
  pickExportModpackPath: async (
    defaultName: string,
    format: ExportModpackFormat,
  ): Promise<string | null> => {
    const safeName = defaultName.replace(/[<>:"/\\|?*]+/g, "_").trim() || "modpack";
    const spec: Record<
      ExportModpackFormat,
      { title: string; defaultPath: string; filterName: string; extensions: string[] }
    > = {
      craftshelf: {
        title: "导出 CraftShelf 预设分享包",
        defaultPath: `${safeName}.mcpreset.zip`,
        filterName: "CraftShelf 预设包 (.mcpreset.zip)",
        extensions: ["zip"],
      },
      mrpack: {
        title: "导出 Modrinth 整合包 (.mrpack)",
        defaultPath: `${safeName}.mrpack`,
        filterName: "Modrinth 整合包 (.mrpack)",
        extensions: ["mrpack"],
      },
      mcbbs: {
        title: "导出 MCBBS 整合包 (HMCL / PCL2)",
        defaultPath: `${safeName}-mcbbs.zip`,
        filterName: "MCBBS 整合包 (.zip)",
        extensions: ["zip"],
      },
      multimc: {
        title: "导出 MultiMC / PrismLauncher 实例包",
        defaultPath: `${safeName}-multimc.zip`,
        filterName: "MultiMC / Prism 实例包 (.zip)",
        extensions: ["zip"],
      },
      curseforge: {
        title: "导出 CurseForge 整合包",
        defaultPath: `${safeName}-curseforge.zip`,
        filterName: "CurseForge 整合包 (.zip)",
        extensions: ["zip"],
      },
    };
    const chosen = spec[format];
    const res = await save({
      title: chosen.title,
      defaultPath: chosen.defaultPath,
      filters: [{ name: chosen.filterName, extensions: chosen.extensions }],
    });
    return res ?? null;
  },
  openFolderInExplorer: (path: string) => invoke<void>("open_local_path", { path }),
  openExternalUrl: async (url: string): Promise<void> => {
    const trimmed = url.trim();
    let parsed: URL;
    try {
      parsed = new URL(trimmed);
    } catch {
      throw new Error(`无效的链接地址：${trimmed || "(空)"}`);
    }
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      throw new Error(`出于安全限制，仅允许打开 http:// 或 https:// 协议的链接（检测到 ${parsed.protocol}）`);
    }
    await openUrl(parsed.toString());
  },
  onTaskUpdated: (handler: (task: TaskSnapshot) => void): Promise<UnlistenFn> =>
    listen<TaskSnapshot>("task-updated", (e) => handler(e.payload)),
  onTaskRemoved: (handler: (taskId: string) => void): Promise<UnlistenFn> =>
    listen<string>("task-removed", (e) => handler(e.payload)),
  onProgress: (handler: (evt: ProgressEvent) => void): Promise<UnlistenFn> =>
    listen<ProgressEvent>("task-progress", (e) => handler(e.payload)),
  onDeepLinkReceived: (handler: (url: string) => void): Promise<UnlistenFn> =>
    listen<string>("deep-link-received", (e) => handler(e.payload)),
  onModpackFileReceived: (handler: (filePath: string) => void): Promise<UnlistenFn> =>
    listen<string>("modpack-file-received", (e) => handler(e.payload)),
  onGameLog: (handler: (evt: GameLogEvent) => void): Promise<UnlistenFn> =>
    listen<GameLogEvent>("game-log", (e) => handler(e.payload)),
  onGameExit: (handler: (evt: GameExitEvent) => void): Promise<UnlistenFn> =>
    listen<GameExitEvent>("game-exit", (e) => handler(e.payload)),
  onMsAuthStage: (handler: (evt: MsAuthStageEvent) => void): Promise<UnlistenFn> =>
    listen<MsAuthStageEvent>("ms-auth-stage", (e) => handler(e.payload)),
  onAppUpdateProgress: (cb: (e: AppUpdateProgressEvent) => void): Promise<UnlistenFn> =>
    listen<AppUpdateProgressEvent>("app-update-progress", (e) => cb(e.payload)),
  onModsMetadataUpgraded: (handler: () => void): Promise<UnlistenFn> =>
    listen("mods-metadata-upgraded", () => handler()),
};
