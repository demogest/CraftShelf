import type { ModpackSyncCandidate } from "./modpackUpgrade";
import type { TaskStatus } from "./tasks";

export type * from "./tasks";
export type * from "./modpackUpgrade";
export type { CrashAnalysisReport, CrashCategory } from "./crash";
export type * from "./updates";
export type {
  AssetListing,
  DeletedWorldResult,
  InstanceAssetItem,
  InstanceAssetKind,
  InstanceConfigEntry,
  InstanceFileInfo,
  WorldSaveDetailed,
} from "./assets";

export type ModLoader =
  | "fabric"
  | "neoforge"
  | "forge"
  | "quilt"
  | "forge-legacy"
  | "unknown";

export interface ModDependency {
  modId: string;
  versionRange: string;
  mandatory: boolean;
  kind: string;
  loader?: string | null;
}

export interface ModInfo {
  hash: string;
  modId: string;
  name: string;
  version: string;
  description: string;
  authors: string[];
  loader: ModLoader;
  supportedLoaders?: ModLoader[];
  mcVersion: string | null;
  license: string | null;
  homepage: string | null;
  sources: string | null;
  fileSize: number;
  defaultFileName: string;
  hasIcon: boolean;
  dependencies: ModDependency[];
  importedAt: string;
  presetCount: number;
  presetNames: string[];
}

export interface PresetModItem {
  presetId: string;
  modHash: string;
  fileName: string;
  enabled: boolean;
  addedAt: string;
  modInfo: ModInfo;
}

export interface PresetSummary {
  id: string;
  name: string;
  description: string;
  mcVersion: string;
  loader: string;
  accentColor: string;
  targetModsDir: string | null;
  isActiveInDir: boolean;
  createdAt: string;
  updatedAt: string;
  totalMods: number;
  enabledMods: number;
  totalSize: number;
}

export interface PresetIssue {
  severity: "error" | "warning" | string;
  kind: "duplicate_mod_id" | "loader_mismatch" | "missing_dependency" | string;
  message: string;
  modHashes: string[];
}

export interface PresetDetail {
  preset: PresetSummary;
  mods: PresetModItem[];
  issues: PresetIssue[];
}

export type ThemePreference = "system" | "dark" | "light";

export type ModListViewMode = "list" | "grid";

export type SettingsTab = "appearance" | "launch" | "sync" | "downloads" | "storage" | "updates";

export interface AppConfig {
  gameModsDir: string | null;
  activePresetId: string | null;
  disabledMode: "omit" | "rename_disabled" | string;
  theme: ThemePreference | string;
  dataDir: string;
  activeGameRootId: string | null;
  defaultJavaPath: string | null;
  javaInstallDir: string | null;
  downloadMirror: "bmclapi" | "official" | string;
  hasCurseforgeApiKey: boolean;
  onboardingCompleted: boolean;
  protocolPromptDismissed: boolean;
  appVersion: string;
  buildChannel: "stable" | "ci" | string;
  buildCommit: string | null;
  installKind: "nsis" | "portable" | string;
  updateAutoCheck: boolean;
  updateChannel: "stable" | "ci" | string;
  updateMirrorMode: "auto" | "official" | "custom" | string;
  updateCustomMirrorUrl: string | null;
  updateCustomFallback: boolean;
  updateIgnoredVersion: string | null;
}

export interface UpdateSettingsInput {
  autoCheck: boolean;
  channel?: "stable" | "ci";
  mirrorMode: "auto" | "official" | "custom";
  customMirrorUrl: string | null;
  customFallback: boolean;
}

export interface ChangelogItem {
  scope: string | null;
  summary: string;
  hash: string;
}

export interface ChangelogSection {
  kind: string;
  title: string;
  items: ChangelogItem[];
}

export interface AppUpdateInfo {
  hasUpdate: boolean;
  currentVersion: string;
  latestVersion: string;
  tag: string;
  channel: "stable" | "ci" | string;
  commit: string | null;
  pubDate: string;
  releaseUrl: string;
  notes: string;
  changelogSections: ChangelogSection[];
  installKind: "nsis" | "portable" | string;
  assetFilename: string;
  assetSize: number;
  assetSha256: string;
  sourceLabel: string;
  isIgnored: boolean;
  isDevBuild: boolean;
  signatureVerified: boolean;
}

export interface AppUpdateProgressEvent {
  stage: "downloading" | "verifying" | "extracting" | "applying";
  downloadedBytes: number;
  totalBytes: number;
  speedBytesPerSec: number;
  sourceLabel: string;
  message: string;
}

export interface MirrorTestResult {
  ok: boolean;
  sourceLabel: string;
  latencyMs: number;
  latestVersion: string | null;
  error: string | null;
}

export interface ApplyAppUpdateResult {
  startedExternalUpdater: boolean;
  installKind: "nsis" | "portable" | string;
  message: string;
}

export type OnboardingMode = "idle" | "tour" | "wizard";

export interface CreatePresetInput {
  name: string;
  description: string;
  mcVersion: string;
  loader: string;
  accentColor: string;
  targetModsDir?: string | null;
}

export interface UpdatePresetInput extends CreatePresetInput {
  id: string;
}

export interface SyncFileItem {
  fileName: string;
  modName: string;
  modHash: string;
  enabled: boolean;
}

export interface SyncPreview {
  presetId: string;
  presetName: string;
  gameModsDir: string;
  toAdd: SyncFileItem[];
  toRemove: string[];
  toKeep: string[];
  untrackedFiles: string[];
  isInSync: boolean;
}

export interface SyncResult {
  presetId: string;
  added: number;
  removed: number;
  kept: number;
  protectedUntracked: number;
  elapsedMs: number;
}

export interface ScanDirResult {
  presetId: string | null;
  importedNew: number;
  reusedExisting: number;
  totalFound: number;
  failedFiles: string[];
}

export interface BatchImportResult {
  importedNew: number;
  reusedExisting: number;
  addedToPreset: number;
  failedFiles: string[];
}

export interface ShareManifestMod {
  hash: string;
  fileName: string;
  enabled: boolean;
  modId: string;
  name: string;
  version: string;
  loader: ModLoader;
  fileSize: number;
}

export interface ImportPreview {
  zipPath: string;
  name: string;
  description: string;
  mcVersion: string;
  loader: string;
  accentColor: string;
  exportedAt: string;
  totalMods: number;
  enabledMods: number;
  newToLibrary: number;
  alreadyInLibrary: number;
  totalSize: number;
  mods: ShareManifestMod[];
}

export interface ImportResult {
  preset: PresetSummary;
  importedNew: number;
  reusedExisting: number;
  elapsedMs: number;
}

export interface ExportResult {
  outputPath: string;
  modCount: number;
  totalBytes: number;
  elapsedMs: number;
}

export type ModpackFormat =
  | "craftshelf"
  | "mrpack"
  | "curseforge"
  | "mcbbs"
  | "multimc"
  | "hmcl"
  | "generic_zip";

export type ExportModpackFormat =
  | "craftshelf"
  | "mrpack"
  | "mcbbs"
  | "multimc"
  | "curseforge";

export interface ModpackPreviewItem {
  name: string;
  fileName: string;
  version: string;
  sourceKind: "bundled" | "modrinth" | "curseforge" | string;
  enabled: boolean;
  fileSize: number;
  alreadyInLibrary: boolean;
}

export interface ModpackPreview {
  filePath: string;
  format: ModpackFormat;
  formatLabel: string;
  name: string;
  packVersion: string;
  author: string;
  description: string;
  mcVersion: string;
  loader: string;
  loaderVersion: string;
  optifineVersion: string | null;
  accentColor: string;
  minMemoryMb: number | null;
  bundledModCount: number;
  remoteModCount: number;
  alreadyInLibrary: number;
  overrideFileCount: number;
  overrideTotalBytes: number;
  totalSize: number;
  needsMcConfirm: boolean;
  needsCurseforgeKey: boolean;
  warnings: string[];
  mods: ModpackPreviewItem[];
  matchingInstalledPacks?: ModpackSyncCandidate[];
}

export interface InstallModpackRequest {
  filePath: string;
  mode: "deploy_version" | "preset_only";
  rootPath: string | null;
  versionName: string;
  mcVersion: string;
  loaderKind: string | null;
  loaderVersion: string | null;
  optifineVersion: string | null;
  createPreset: boolean;
  presetName: string | null;
  downloadRemoteInPresetMode: boolean;
}

export interface ManualModItem {
  name: string;
  fileName: string;
  projectId: number | null;
  fileId: number | null;
  downloadPageUrl: string;
  reason: string;
}

export interface InstallModpackResult {
  mode: "deploy_version" | "preset_only" | string;
  format: ModpackFormat;
  versionId: string | null;
  rootPath: string | null;
  versionDir: string | null;
  modsDir: string | null;
  preset: PresetSummary | null;
  bundledModsInstalled: number;
  reusedFromLibrary: number;
  downloadedMods: number;
  overridesExtracted: number;
  manualRequiredMods: ManualModItem[];
  failedFiles: string[];
  notes: string[];
  javaCompat: JavaCompatCheck | null;
  elapsedMs: number;
}

export interface CompleteManualModsResult {
  addedCount: number;
  reusedCount: number;
  failedFiles: string[];
}

export interface ExportOverrideEntry {
  relPath: string;
  label: string;
  isDir: boolean;
  fileCount: number;
  totalBytes: number;
  defaultSelected: boolean;
}

export interface VersionExportInspect {
  versionId: string;
  mcVersion: string;
  loader: string;
  loaderVersion: string;
  optifineVersion: string | null;
  modCount: number;
  enabledModCount: number;
  modsTotalBytes: number;
  overrideEntries: ExportOverrideEntry[];
}

export interface ExportModpackRequest {
  sourceKind: "preset" | "version";
  presetId: string | null;
  rootPath: string | null;
  versionId: string | null;
  format: ExportModpackFormat;
  packageMode: "bundled" | "online_prefer";
  outputPath: string;
  name: string;
  packVersion: string;
  author: string;
  description: string;
  mcVersion: string;
  loader: string;
  loaderVersion: string | null;
  includeDisabled: boolean;
  includeOverrides: string[];
  serverSubsetOnly?: boolean;
}

export interface ExportModpackResult {
  outputPath: string;
  format: ModpackFormat;
  bundledModCount: number;
  remoteModCount: number;
  overrideFileCount: number;
  totalBytes: number;
  warnings: string[];
  excludedClientOnlyMods: string[];
  unknownSideMods: string[];
  elapsedMs: number;
}

export interface DetectedMcDir {
  label: string;
  path: string;
  jarCount: number;
}

export interface GcResult {
  removedMods: number;
  freedBytes: number;
}

export interface ProgressEvent {
  task: string;
  taskId?: string;
  cancellable?: boolean;
  status?: TaskStatus;
  pausable?: boolean;
  speedBps?: number;
  current: number;
  total: number;
  label: string;
  stage?: string;
  detail?: string;
}

export interface ProgressLogEntry {
  id: number;
  time: string;
  message: string;
  stage?: string;
}

export interface JavaRuntime {
  path: string;
  majorVersion: number;
  fullVersion: string;
  vendor: string;
  arch: string;
  isJdk: boolean;
  source: string;
  valid: boolean;
  managedId: string | null;
  installDir: string | null;
}

export interface RemoteJavaRelease {
  majorVersion: number;
  fullVersion: string;
  imageType: "jre" | "jdk" | string;
  arch: string;
  vendor: string;
  fileName: string;
  downloadUrl: string;
  fallbackUrls: string[];
  sha256: string;
  fileSize: number | null;
  sourceLabel: string;
  mcHint: string;
  recommended: boolean;
}

export interface InstallJavaRequest {
  majorVersion: number;
  imageType: "jre" | "jdk";
  installRootDir: string | null;
  saveAsDefaultDir: boolean;
  setAsDefaultJava: boolean;
}

export interface InstallJavaResult {
  runtime: JavaRuntime;
  installDir: string;
  elapsedMs: number;
}

export interface MissingJavaPrompt {
  reason: "startup" | "launch";
  requiredMajor: number;
  recommendedMajor: number;
  versionId?: string;
  mcVersion?: string;
  message: string;
  pendingLaunch?: LaunchGameRequest;
}

export interface SystemEnvSummary {
  totalMemoryMb: number;
  availableMemoryMb: number;
  recommendedMinMb: number;
  recommendedMaxMb: number;
  cpuCores: number;
  osArch: string;
}

export interface JavaCompatCheck {
  requiredMajor: number;
  recommendedMajor: number;
  status: "ok" | "warning" | "missing" | string;
  matchedJavaPath: string | null;
  matchedJavaVersion: string | null;
  message: string;
}

export interface GameRoot {
  id: string;
  name: string;
  path: string;
  launcherType: "pcl2" | "hmcl" | "official" | "prism" | "modrinth" | "custom" | string;
  versionCount: number;
  autoDetected: boolean;
}

export interface VersionAddon {
  kind: "forge" | "neoforge" | "fabric" | "quilt" | "optifine" | "liteloader" | string;
  version: string;
  installMode: "version_json" | "mod_jar" | string;
  fileName: string | null;
}

export interface InstalledVersion {
  id: string;
  rootPath: string;
  versionDir: string;
  modsDir: string;
  isIsolated: boolean;
  mcVersion: string;
  versionType: string;
  mainClass: string | null;
  addons: VersionAddon[];
  modCount: number;
  shaderCount: number;
  resourcepackCount: number;
  saveCount: number;
  totalSize: number;
  lastModified: string | null;
  javaCompat: JavaCompatCheck;
}

export interface RemoteMcVersion {
  id: string;
  versionType: string;
  releaseTime: string;
  url: string;
}

export interface RemoteAddonOption {
  kind: string;
  version: string;
  mcVersion: string;
  rawId: string;
  downloadUrl: string | null;
  recommended: boolean;
}

export interface RemoteAddonsBundle {
  mcVersion: string;
  fabric: RemoteAddonOption[];
  neoforge: RemoteAddonOption[];
  forge: RemoteAddonOption[];
  quilt: RemoteAddonOption[];
  optifine: RemoteAddonOption[];
}

export interface InstallVersionRequest {
  rootPath: string;
  versionName: string;
  mcVersion: string;
  loaderKind: string | null;
  loaderVersion: string | null;
  optifineVersion: string | null;
  isolated: boolean;
  createPreset: boolean;
}

export interface InstallVersionResult {
  versionId: string;
  versionDir: string;
  modsDir: string;
  createdPresetId: string | null;
  notes: string[];
  elapsedMs: number;
}

export interface AttachAddonRequest {
  rootPath: string;
  versionId: string;
  addonKind: string;
  addonVersion: string | null;
  installMode: string | null;
  localInstallerPath: string | null;
}

export interface AddonOpResult {
  versionId: string;
  addonKind: string;
  message: string;
}

export interface MarketSearchRequest {
  query: string;
  source: "all" | "modrinth" | "curseforge";
  projectType: "mod" | "modpack" | "shader" | "resourcepack" | "datapack";
  mcVersion: string | null;
  loader: string | null;
  sortBy: "relevance" | "downloads" | "updated" | "follows";
  page: number;
  pageSize: number;
}

export interface MarketProject {
  source: "modrinth" | "curseforge" | string;
  id: string;
  slug: string;
  name: string;
  summary: string;
  author: string;
  iconUrl: string | null;
  downloads: number;
  follows: number;
  updatedAt: string;
  categories: string[];
  loaders: string[];
  gameVersions: string[];
  projectType: string;
  pageUrl: string;
}

// The batch request has no save picker or modpack import step.
export function canBatchInstall(projectType: string): boolean {
  return projectType === "mod" || projectType === "shader" || projectType === "resourcepack";
}

export function effectiveMarketLoader(
  projectType: string,
  loaders: string[],
  preferred: string,
): string | null {
  const isMod = projectType === "mod";
  if (preferred !== "all" && (!isMod || preferred.toLowerCase() !== "datapack") && loaders.includes(preferred)) {
    return preferred;
  }
  if (isMod) return loaders.find((l) => l.toLowerCase() !== "datapack") ?? null;
  return loaders[0] ?? null;
}

export function matchesMarketFileMode(projectType: string, fileName: string): boolean {
  if (projectType === "mod") return fileName.toLowerCase().endsWith(".jar");
  if (projectType === "datapack") return fileName.toLowerCase().endsWith(".zip");
  return true;
}

export function marketProjectModes(project: Pick<MarketProject, "source" | "projectType" | "loaders">) {
  const { projectType, source, loaders } = project;
  const checkLoaders = source === "modrinth" && (projectType === "mod" || projectType === "datapack");
  return {
    supportsModMode: projectType === "mod" ||
      (checkLoaders && loaders.some((l) => ["fabric", "forge", "neoforge", "quilt"].includes(l))),
    supportsDatapackMode: projectType === "datapack" || (checkLoaders && loaders.includes("datapack")),
  };
}

export interface MarketSearchResult {
  items: MarketProject[];
  totalHits: number;
  expandedQuery: string | null;
  curseforgeEnabled: boolean;
  warnings: string[];
}

export interface MarketDependency {
  source: string;
  projectId: string;
  versionId: string | null;
  name: string;
  iconUrl: string | null;
  dependencyType: "required" | "optional" | "incompatible" | string;
  alreadyInstalled: boolean;
}

export interface MarketVersionFile {
  source: string;
  projectId: string;
  versionId: string;
  name: string;
  versionNumber: string;
  releaseType: "release" | "beta" | "alpha" | string;
  fileName: string;
  downloadUrl: string | null;
  fileSize: number;
  sha512: string | null;
  datePublished: string;
  gameVersions: string[];
  loaders: string[];
  dependencies: MarketDependency[];
}

export interface ResolvedDependencyItem {
  source: string;
  projectId: string;
  slug: string;
  name: string;
  iconUrl: string | null;
  dependencyType: "required" | "optional" | string;
  status: "installed" | "in_library" | "missing" | "unavailable" | string;
  depth: number;
  requiredBy: string;
  matchedVersionId: string | null;
  matchedVersionNumber: string | null;
  matchedFileName: string | null;
  matchedDownloadUrl: string | null;
  matchedFileSize: number;
  localModHash: string | null;
  pageUrl: string | null;
}

export interface ResolveDependenciesRequest {
  source: string;
  projectId: string;
  projectName: string;
  versionId: string;
  mcVersion: string | null;
  loader: string | null;
  targetKind: "preset" | "version" | "library";
  targetPresetId: string | null;
  targetModsDir: string | null;
}

export interface DependencyPlan {
  items: ResolvedDependencyItem[];
  totalRequired: number;
  alreadyInstalled: number;
  reusableFromLibrary: number;
  toDownload: number;
  unavailable: number;
  downloadBytes: number;
}

export interface ProtocolHandlerStatus {
  scheme: string;
  state:
    | "registered_current"
    | "registered_stale"
    | "owned_by_other"
    | "unregistered"
    | "bundle_managed"
    | "unsupported_os"
    | string;
  currentCommand: string | null;
  ownerLabel: string | null;
  hasBackup: boolean;
  backupOwnerLabel: string | null;
}

export interface ResolvedExternalLink {
  rawUrl: string;
  source: string;
  project: MarketProject | null;
  pinnedVersion: MarketVersionFile | null;
  pinnedVersionId: string | null;
  supported: boolean;
  unsupportedReason: string | null;
  needsCurseforgeKey: boolean;
  supportsModMode: boolean;
  supportsDatapackMode: boolean;
}

export interface WorldSaveInfo {
  folderName: string;
  path: string;
  hasLevelDat: boolean;
}

// undefined blocks installation. Only null should be sent for the global directory.
export function datapackSaveTarget(
  saves: Pick<WorldSaveInfo, "folderName">[] | null,
  selection?: string | null,
): string | null | undefined {
  if (!saves) return undefined;
  if (selection === null) return null;
  if (selection !== undefined) return saves.some((s) => s.folderName === selection) ? selection : undefined;
  return saves.length > 1 ? undefined : saves[0]?.folderName ?? null;
}

export interface DownloadMarketModpackRequest {
  source: string;
  projectId: string;
  versionId: string;
  fileName: string;
  downloadUrl: string;
}

export interface InstallMarketItemRequest {
  source: string;
  projectId: string;
  projectType: string;
  versionId: string;
  fileName: string;
  downloadUrl: string;
  iconUrl?: string | null;
  targetKind: "preset" | "version" | "library";
  targetPresetId: string | null;
  targetVersionDir: string | null;
  targetSaveName?: string | null;
  targetModsDir: string | null;
  autoSyncPreset: boolean;
  installDependencies: boolean;
  selectedDependencies: ResolvedDependencyItem[] | null;
  mcVersion: string | null;
  loader: string | null;
}

export interface InstallMarketItemResult {
  installedFiles: string[];
  dependenciesInstalled: number;
  reusedFromLibrary: number;
  skippedExisting: number;
  autoDiscoveredFromJar: string[];
  unresolvedDependencies: string[];
  syncedToGame: boolean;
  elapsedMs: number;
}

export interface ModUpdateItem {
  modHash: string;
  modName: string;
  currentVersion: string;
  latestVersion: string;
  latestVersionId: string;
  latestFileName: string;
  downloadUrl: string;
  fileSize: number;
  projectId: string;
  changelogPreview: string;
}

export interface ApplyUpdateItem {
  oldModHash: string;
  fileName: string;
  downloadUrl: string;
}

export interface ApplyUpdatesResult {
  updatedCount: number;
  failedItems: string[];
  elapsedMs: number;
}

export interface MigrateDataDirResult {
  oldDataDir: string;
  newDataDir: string;
  copiedFiles: number;
  isPortable: boolean;
}

export interface LaunchProfileConfig {
  playerName: string;
  maxMemoryMb: number;
  minMemoryMb: number;
  javaPath: string | null;
  windowWidth: number;
  windowHeight: number;
  extraJvmArgs: string;
  preLaunchHealthCheck?: boolean;
}

export interface LaunchGameRequest {
  rootPath: string;
  versionId: string;
  accountId?: string | null;
  playerName?: string | null;
  maxMemoryMb?: number | null;
  javaPath?: string | null;
  windowWidth?: number | null;
  windowHeight?: number | null;
  extraJvmArgs?: string | null;
  syncPresetId?: string | null;
}

export type AccountTab = "microsoft" | "offline" | "yggdrasil";

export interface RunningGameInfo {
  instanceId: string;
  versionId: string;
  rootPath: string;
  pid: number;
  playerName: string;
  accountType?: AccountTab | string;
  javaPath: string;
  gameDir: string;
  startedAt: string;
}

export interface AccountSummary {
  id: string;
  accountType: AccountTab | string;
  authServerUrl?: string | null;
  authServerName?: string | null;
  username: string;
  uuid: string;
  xuid: string | null;
  hasAvatar: boolean;
  isActive: boolean;
  tokenStatus: "valid" | "needs_refresh" | "relogin_required" | "offline" | string;
  mcTokenExpiresAt: string | null;
  lastUsedAt: string | null;
  createdAt: string;
}

export interface YggdrasilServer {
  apiRoot: string;
  serverName: string;
  skinDomains: string[];
  prefetchedMetaB64: string;
}

export interface YggdrasilProfile {
  id: string;
  name: string;
}

export type YggdrasilLoginResult = AccountSummary | { availableProfiles: YggdrasilProfile[] };

export interface MsAuthConfigStatus {
  enabled: boolean;
  hasBuiltinClientId: boolean;
  customClientId: string | null;
  effectiveConfigured: boolean;
  source: "builtin" | "custom" | "none" | string;
  reason: "disabled" | "missing" | "invalid" | null;
}

export interface DeviceCodeStartInfo {
  deviceCode: string;
  userCode: string;
  verificationUri: string;
  expiresIn: number;
  interval: number;
  message: string;
}

export interface MsAuthStageEvent {
  stage: "polling" | "xbl" | "xsts" | "minecraft" | "profile" | "done" | string;
  label: string;
}

export interface GameLogEvent {
  instanceId: string;
  versionId: string;
  stream: "stdout" | "stderr" | "system" | string;
  line: string;
}

export interface GameLogEntry extends GameLogEvent {
  seq: number;
}

export interface GameExitEvent {
  instanceId: string;
  versionId: string;
  exitCode: number | null;
  crashed: boolean;
  message: string;
}
