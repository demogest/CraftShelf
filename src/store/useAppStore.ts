import { create } from "zustand";
import { checkInstanceHealth } from "../api/health";
import { api } from "../api/tauri";
import { getErrorMessage, isCancelledError, parseAppError } from "../utils/errors";
import { createProgressLogEntry, useTaskStore } from "./useTaskStore";
import { getLocale, t } from "../i18n";
import { tHealth } from "../i18n/domains/health";
import {
  resolveLaunchHealthTarget,
  shouldOpenPreLaunchHealthModal,
  shouldRunPreLaunchHealthCheck,
} from "../utils/preLaunchGate";
import type { InstanceHealthReport } from "../types/health";
import {
  extractMissingJavaMajorFromError,
  isUsableJavaRuntime,
  JAVA_STORAGE_CONFIG,
  resolveInstallableJavaMajor,
} from "../config/java";
import type {
  AccountSummary,
  AccountTab,
  AppConfig,
  AppUpdateInfo,
  AppUpdateProgressEvent,
  CompleteManualModsResult,
  CrashAnalysisReport,
  CreatePresetInput,
  GameExitEvent,
  GameLogEntry,
  GameLogEvent,
  GameRoot,
  ImportPreview,
  InstalledVersion,
  InstallJavaRequest,
  InstallJavaResult,
  InstallModpackRequest,
  InstallModpackResult,
  JavaRuntime,
  LaunchGameRequest,
  LaunchProfileConfig,
  MigrateDataDirResult,
  MissingJavaPrompt,
  ModInfo,
  ModListViewMode,
  ModpackPreview,
  MsAuthConfigStatus,
  OnboardingMode,
  PresetDetail,
  PresetSummary,
  ProgressEvent,
  ProgressLogEntry,
  ProtocolHandlerStatus,
  ResolvedExternalLink,
  RunningGameInfo,
  ScanDirResult,
  SettingsTab,
  SyncPreview,
  SystemEnvSummary,
  ThemePreference,
  UpdatePresetInput,
  UpdateSettingsInput,
} from "../types";
import { formatAccountProvider, normalizePathForCompare } from "../utils/format";
import { classifyModpackInstallResult } from "../utils/modpackOutcome";
import { getPresetsForVersion } from "../utils/presetGrouping";
import {
  MIGRATION_LOCK_MESSAGE,
  shouldBlockLaunch,
} from "../utils/migrationGuards";

export interface ToastAction {
  label: string;
  onClick: () => void;
}

export interface GameInstanceMeta {
  instanceId: string;
  versionId: string;
  gameDir: string;
  rootPath: string;
  launchedAtMs: number;
}

export interface LastCrashContext {
  instanceId: string;
  versionId: string;
  gameDir: string;
  launchedAtMs: number;
  message: string;
}

export interface ToastItem {
  id: string;
  type: "success" | "error" | "info";
  message: string;
  action?: ToastAction;
  durationMs?: number;
}

export interface PendingModpackUpgrade {
  installedId?: string;
  packPath: string;
  autoPreview: boolean;
  sourcePreview?: ModpackPreview;
}

export interface LaunchGameOptions {
  /** Skip pre-launch health check (used when proceeding from an already-verified HealthCheckModal). */
  skipHealthCheck?: boolean;
  /** Explicit preset ID for health checking (e.g. freshly imported modpack preset). */
  healthPresetId?: string | null;
}

export interface PreLaunchHealthPrompt {
  presetId: string;
  gameRootId: string | null;
  versionId: string;
  versionLabel: string;
  initialReport: InstanceHealthReport | null;
  pendingLaunch: LaunchGameRequest;
}

interface AppStore {
  initialized: boolean;
  loading: boolean;
  config: AppConfig | null;
  presets: PresetSummary[];
  selectedPresetId: string | null;
  currentDetail: PresetDetail | null;
  syncPreview: SyncPreview | null;
  libraryMods: ModInfo[];
  activeView: "preset" | "discover" | "versions" | "environment" | "library";
  selectedMod: ModInfo | null;
  selectedPresetModEnabled: boolean | null;
  visibleModHashes: string[];
  modListViewMode: ModListViewMode;
  settingsTab: SettingsTab | null;
  progress: ProgressEvent | null;
  progressStartedAt: number | null;
  progressLastUpdatedAt: number | null;
  progressLogs: ProgressLogEntry[];
  toasts: ToastItem[];
  pendingImportPreview: ImportPreview | null;
  pendingModpackPreview: ModpackPreview | null;
  pendingModpackPreviewSeq: number;
  pendingModpackForceFresh: boolean;
  installingModpack: boolean;
  pendingModpackUpgrade: PendingModpackUpgrade | null;
  pendingModpackUpgradeSeq: number;
  protocolStatuses: ProtocolHandlerStatus[];
  mrpackAssocStatus: ProtocolHandlerStatus | null;
  showLinkImportModal: boolean;
  activeExternalLink: ResolvedExternalLink | null;
  resolvingExternalUrl: string | null;
  showProtocolPrompt: boolean;
  protocolPromptCheckedThisSession: boolean;

  // Environment & Versions state
  systemEnv: SystemEnvSummary | null;
  javaRuntimes: JavaRuntime[];
  gameRoots: GameRoot[];
  installedVersions: InstalledVersion[];
  envLoading: boolean;
  versionsLoading: boolean;
  installingJava: boolean;
  showInstallJavaModal: boolean;
  installJavaInitialMajor: number | null;
  missingJavaPrompt: MissingJavaPrompt | null;
  hasCheckedInitialJava: boolean;

  // Onboarding state
  onboardingMode: OnboardingMode;
  onboardingDeferredMissingJava: MissingJavaPrompt | null;

  // Account & Microsoft Auth state
  accounts: AccountSummary[];
  msAuthConfig: MsAuthConfigStatus | null;
  msAuthConfigError: string | null;
  showAccountModal: boolean;
  accountModalInitialTab: AccountTab;
  avatarVersion: number;

  // Game Launcher state
  launchProfile: LaunchProfileConfig | null;
  runningGames: RunningGameInfo[];
  launchingVersionId: string | null;
  checkingPreLaunchVersionId: string | null;
  preLaunchHealthPrompt: PreLaunchHealthPrompt | null;
  savingPreLaunchHealthCheck: boolean;
  gameLogs: GameLogEntry[];
  gameInstances: Record<string, GameInstanceMeta>;
  showConsole: boolean;
  crashReport: CrashAnalysisReport | null;
  crashReportInstanceId: string | null;
  showCrashReportModal: boolean;
  crashAnalyzing: boolean;
  lastCrashContext: LastCrashContext | null;

  // App Auto-Updater state
  appUpdateInfo: AppUpdateInfo | null;
  checkingAppUpdate: boolean;
  updatingApp: boolean;
  appUpdateProgress: AppUpdateProgressEvent | null;
  appUpdateError: string | null;
  showAppUpdateModal: boolean;

  // Post-migration lock state
  migrationPendingRestart: MigrateDataDirResult | null;
  setMigrationPendingRestart: (info: MigrateDataDirResult | null) => void;

  init: () => Promise<void>;
  refreshAll: (preferPresetId?: string | null) => Promise<void>;
  selectPreset: (presetId: string) => Promise<void>;
  setActiveView: (view: "preset" | "discover" | "versions" | "environment" | "library") => void;
  setSelectedMod: (mod: ModInfo | null, enabled?: boolean | null) => void;
  setVisibleModHashes: (hashes: string[]) => void;
  setProgress: (p: ProgressEvent | null) => void;
  pushToast: (
    type: ToastItem["type"],
    message: string,
    options?: { action?: ToastAction; durationMs?: number },
  ) => void;
  dismissToast: (id: string) => void;

  // Environment & Versions actions
  refreshEnvironment: () => Promise<void>;
  selectGameRoot: (rootId: string) => Promise<boolean>;
  addGameRoot: (name: string, path: string) => Promise<GameRoot>;
  removeGameRoot: (rootId: string) => Promise<boolean>;
  refreshInstalledVersions: (overrideRootPath?: string) => Promise<void>;
  setDefaultJava: (path: string | null) => Promise<boolean>;
  setJavaInstallDir: (path: string | null) => Promise<boolean>;
  addCustomJava: (path: string) => Promise<boolean>;
  removeCustomJava: (path: string) => Promise<boolean>;
  installJavaRuntime: (
    req: InstallJavaRequest,
  ) => Promise<{ result: InstallJavaResult | null; cancelled: boolean; error: string | null }>;
  cancelJavaInstall: () => Promise<void>;
  uninstallManagedJava: (managedId: string | null, installDir: string) => Promise<boolean>;
  openInstallJavaModal: (initialMajor?: number | null) => void;
  closeInstallJavaModal: () => void;
  openMissingJavaPrompt: (prompt: MissingJavaPrompt) => void;
  dismissMissingJavaPrompt: (suppressFutureStartup?: boolean) => void;
  startFeatureTour: () => void;
  startSetupWizard: () => void;
  switchTourToWizard: () => void;
  completeOnboarding: (persistCompleted?: boolean) => Promise<void>;
  setDownloadMirror: (mirror: "bmclapi" | "official") => Promise<boolean>;
  setCurseforgeApiKey: (apiKey: string | null) => Promise<{ ok: boolean; error?: string }>;
  renameVersion: (rootPath: string, oldId: string, newId: string) => Promise<boolean>;
  deleteVersion: (rootPath: string, versionId: string) => Promise<boolean>;
  removeAddonFromVersion: (rootPath: string, versionId: string, addonKind: string) => Promise<boolean>;
  linkVersionModsAsPreset: (version: InstalledVersion) => Promise<boolean>;

  setTheme: (theme: ThemePreference) => Promise<void>;
  toggleTheme: () => Promise<void>;
  setModListViewMode: (mode: ModListViewMode) => void;
  openSettings: (tab?: SettingsTab) => void;
  closeSettings: () => void;
  setGameDir: (path: string) => Promise<boolean>;
  setDisabledMode: (mode: string) => Promise<boolean>;
  scanCurrentGameDir: (path: string, createPresetName: string | null) => Promise<boolean>;

  createPreset: (input: CreatePresetInput) => Promise<PresetSummary | null>;
  updatePreset: (input: UpdatePresetInput) => Promise<boolean>;
  setPresetTargetModsDir: (presetId: string, targetModsDir: string | null) => Promise<boolean>;
  deletePreset: (presetId: string) => Promise<boolean>;
  clonePreset: (sourceId: string, newName: string) => Promise<boolean>;

  importJars: (paths: string[], targetPresetId: string | null) => Promise<void>;
  addLibraryMods: (presetId: string, hashes: string[]) => Promise<boolean>;
  setModsEnabled: (presetId: string, hashes: string[], enabled: boolean) => Promise<boolean>;
  removeModsFromPreset: (presetId: string, hashes: string[]) => Promise<boolean>;
  deleteLibraryMods: (hashes: string[]) => Promise<boolean>;
  gcOrphans: () => Promise<boolean>;

  refreshSyncStatus: (
    presetId?: string | null,
    overrideTargetModsDir?: string | null,
  ) => Promise<SyncPreview | null>;
  applyPresetNow: (
    presetId: string,
    targetModsDir?: string | null,
    bindTarget?: boolean,
  ) => Promise<boolean>;

  openImportPreview: (zipPath: string) => Promise<void>;
  clearImportPreview: () => void;
  confirmImportZip: (zipPath: string, customName: string | null) => Promise<boolean>;
  openModpackPreview: (filePath: string) => Promise<void>;
  openModpackPreviewFromData: (preview: ModpackPreview) => void;
  openModpackUpgrade: (opts: {
    installedId?: string;
    packPath: string;
    autoPreview?: boolean;
    sourcePreview?: ModpackPreview;
  }) => void;
  clearModpackUpgrade: () => void;
  returnToModpackImport: (overridePackPath?: string) => Promise<void>;
  openLinkImportModal: () => void;
  closeLinkImportModal: () => void;
  clearActiveExternalLink: () => void;
  handleExternalLink: (rawUrl: string) => Promise<void>;
  refreshProtocolStatuses: () => Promise<void>;
  registerProtocolHandler: (scheme: string) => Promise<boolean>;
  unregisterProtocolHandler: (scheme: string) => Promise<boolean>;
  refreshMrpackAssocStatus: () => Promise<void>;
  registerMrpackAssociation: () => Promise<boolean>;
  unregisterMrpackAssociation: () => Promise<boolean>;
  setProtocolPromptDismissed: (dismissed: boolean) => Promise<boolean>;
  openProtocolPrompt: () => void;
  closeProtocolPrompt: () => void;
  checkStartupProtocolPrompt: () => void;
  clearModpackPreview: () => void;
  installModpack: (req: InstallModpackRequest) => Promise<InstallModpackResult | null>;
  cancelModpackInstall: () => Promise<void>;
  completeManualModpackMods: (
    versionDir: string,
    presetId: string | null,
    jarPaths: string[],
  ) => Promise<CompleteManualModsResult | null>;

  // Account & Microsoft Auth actions
  loadAccounts: () => Promise<void>;
  loadMsAuthConfig: () => Promise<void>;
  setActiveAccount: (accountId: string) => Promise<boolean>;
  createOfflineAccount: (username: string) => Promise<AccountSummary | null>;
  updateOfflineAccount: (accountId: string, username: string) => Promise<boolean>;
  deleteAccount: (accountId: string) => Promise<boolean>;
  setMsAuthClientId: (clientId: string | null) => Promise<{ ok: boolean; error?: string }>;
  refreshMicrosoftAccount: (accountId: string) => Promise<boolean>;
  openAccountModal: (initialTab?: AccountTab) => void;
  closeAccountModal: () => void;
  bumpAvatarVersion: () => void;

  // Game Launcher actions
  loadLaunchProfile: () => Promise<void>;
  saveLaunchProfile: (profile: LaunchProfileConfig) => Promise<void>;
  setPreLaunchHealthCheck: (enabled: boolean) => Promise<void>;
  dismissPreLaunchHealthPrompt: () => void;
  launchGameVersion: (req: LaunchGameRequest, options?: LaunchGameOptions) => Promise<void>;
  stopRunningGame: (instanceId: string) => Promise<void>;
  appendGameLog: (evt: GameLogEvent) => void;
  appendGameLogs: (evts: GameLogEvent[]) => void;
  handleGameExit: (evt: GameExitEvent) => void;
  clearGameLogs: () => void;
  setShowConsole: (show: boolean) => void;
  analyzeCrashForInstance: (opts?: {
    instanceId?: string | null;
    versionId?: string | null;
    gameDir?: string | null;
    launchedAtMs?: number | null;
    openModal?: boolean;
  }) => Promise<CrashAnalysisReport | null>;
  openCrashReportModal: () => void;
  closeCrashReportModal: () => void;
  dismissLastCrash: () => void;

  // App Auto-Updater actions
  checkForAppUpdates: (silent?: boolean) => Promise<AppUpdateInfo | null>;
  startAppUpdate: () => Promise<boolean>;
  cancelAppUpdate: () => Promise<void>;
  openAppUpdateModal: () => void;
  closeAppUpdateModal: () => void;
  ignoreCurrentAppUpdate: () => Promise<boolean>;
  clearIgnoredAppUpdate: () => Promise<boolean>;
  saveUpdateSettings: (input: UpdateSettingsInput) => Promise<boolean>;
  setAppUpdateProgress: (evt: AppUpdateProgressEvent | null) => void;
}

let selectPresetReqId = 0;
let refreshVersionsReqId = 0;
let refreshSyncReqId = 0;
let nextLogSeq = 1;
let hasScheduledStartupUpdateCheck = false;
let hasAutoOpenedAppUpdateModal = false;
const exitedInstanceIds = new Set<string>();
const manualStopInstanceIds = new Set<string>();
let crashAnalysisSeq = 0;

function resolveSelectedPresetId(
  presets: PresetSummary[],
  currentId: string | null,
  config: AppConfig,
): string | null {
  return (
    presets.find((p) => p.id === currentId)?.id ??
    presets.find((p) => p.id === config.activePresetId)?.id ??
    presets.find((p) => p.isActiveInDir)?.id ??
    presets[0]?.id ??
    null
  );
}

function recordManualStop(instanceId: string) {
  manualStopInstanceIds.add(instanceId);
  if (manualStopInstanceIds.size > 200) {
    const oldest = manualStopInstanceIds.values().next().value;
    if (oldest !== undefined) manualStopInstanceIds.delete(oldest);
  }
}

function hasOpenModalDialog(): boolean {
  return typeof document !== "undefined" && document.querySelector(".modal-backdrop") !== null;
}

function parseStartedAtMs(startedAt: string): number {
  const parsed = Date.parse(startedAt);
  return Number.isFinite(parsed) ? parsed : Date.now();
}

function recordExitedInstance(instanceId: string) {
  exitedInstanceIds.add(instanceId);
  if (exitedInstanceIds.size > 200) {
    const oldest = exitedInstanceIds.values().next().value;
    if (oldest !== undefined) exitedInstanceIds.delete(oldest);
  }
}

const THEME_STORAGE_KEY = "craftshelf.theme";
const MOD_LIST_VIEW_MODE_KEY = "craftshelf.modListViewMode";

export function resolveIsDark(theme: string): boolean {
  if (theme === "dark") return true;
  if (theme === "light") return false;
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  }
  return false;
}

function readInitialModListViewMode(): ModListViewMode {
  try {
    const raw = window.localStorage.getItem(MOD_LIST_VIEW_MODE_KEY);
    if (raw === "grid" || raw === "list") return raw;
  } catch {
    // ignore storage restrictions
  }
  return "list";
}

function applyThemeClass(theme: string) {
  const isDark = resolveIsDark(theme);
  document.documentElement.classList.toggle("dark", isDark);
  try {
    const normalized: ThemePreference =
      theme === "dark" || theme === "light" ? theme : "system";
    window.localStorage.setItem(THEME_STORAGE_KEY, normalized);
  } catch {
    // ignore storage restrictions
  }
}

// Closing a loading dialog must also invalidate late results, even for a retry of the same URL.
let linkRequestId = 0;

async function changeProtocolHandler(scheme: string, enable: boolean) {
  try {
    const updated = enable
      ? await api.registerProtocolHandler(scheme)
      : await api.unregisterProtocolHandler(scheme);
    useAppStore.setState(({ protocolStatuses }) => ({
      protocolStatuses: protocolStatuses.map((s) => s.scheme === scheme ? updated : s),
    }));
    return true;
  } catch (e) {
    useAppStore.getState().pushToast("error", `修改 ${scheme}:// 接管设置失败：${getErrorMessage(e)}`);
    return false;
  }
}

export const useAppStore = create<AppStore>((set, get) => ({
  initialized: false,
  loading: false,
  config: null,
  presets: [],
  selectedPresetId: null,
  currentDetail: null,
  syncPreview: null,
  libraryMods: [],
  activeView: "preset",
  selectedMod: null,
  selectedPresetModEnabled: null,
  visibleModHashes: [],
  modListViewMode: readInitialModListViewMode(),
  settingsTab: null,
  progress: null,
  progressStartedAt: null,
  progressLastUpdatedAt: null,
  progressLogs: [],
  toasts: [],
  pendingImportPreview: null,
  pendingModpackPreview: null,
  pendingModpackPreviewSeq: 0,
  pendingModpackForceFresh: false,
  installingModpack: false,
  pendingModpackUpgrade: null,
  pendingModpackUpgradeSeq: 0,
  protocolStatuses: [],
  mrpackAssocStatus: null,
  showLinkImportModal: false,
  activeExternalLink: null,
  resolvingExternalUrl: null,
  showProtocolPrompt: false,
  protocolPromptCheckedThisSession: false,
  systemEnv: null,
  javaRuntimes: [],
  gameRoots: [],
  installedVersions: [],
  envLoading: false,
  versionsLoading: false,
  installingJava: false,
  showInstallJavaModal: false,
  installJavaInitialMajor: null,
  missingJavaPrompt: null,
  hasCheckedInitialJava: false,
  onboardingMode: "idle",
  onboardingDeferredMissingJava: null,
  accounts: [],
  msAuthConfig: null,
  msAuthConfigError: null,
  showAccountModal: false,
  accountModalInitialTab: "offline",
  avatarVersion: 1,
  launchProfile: null,
  runningGames: [],
  launchingVersionId: null,
  checkingPreLaunchVersionId: null,
  preLaunchHealthPrompt: null,
  savingPreLaunchHealthCheck: false,
  gameLogs: [],
  gameInstances: {},
  showConsole: false,
  crashReport: null,
  crashReportInstanceId: null,
  showCrashReportModal: false,
  crashAnalyzing: false,
  lastCrashContext: null,
  appUpdateInfo: null,
  checkingAppUpdate: false,
  updatingApp: false,
  appUpdateProgress: null,
  appUpdateError: null,
  showAppUpdateModal: false,
  migrationPendingRestart: null,

  setMigrationPendingRestart: (migrationPendingRestart) => set({ migrationPendingRestart }),

  pushToast: (type, message, options) => {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const durationMs = options?.durationMs ?? 4200;
    set((s) => ({
      toasts: [
        ...s.toasts.slice(-3),
        { id, type, message, action: options?.action, durationMs },
      ],
    }));
    window.setTimeout(() => {
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    }, durationMs);
  },

  dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
  setProgress: (progress) =>
    set((s) => {
      if (!progress) {
        return {
          progress: null,
          progressStartedAt: null,
          progressLastUpdatedAt: null,
          progressLogs: [],
        };
      }
      const now = Date.now();
      const sameTask = s.progress?.task === progress.task && s.progress.taskId === progress.taskId;
      const progressStartedAt = sameTask && s.progressStartedAt !== null ? s.progressStartedAt : now;
      const prevLogs = sameTask ? s.progressLogs : [];

      const entry = createProgressLogEntry(progress, prevLogs.at(-1), new Date(now));
      const progressLogs = entry ? [...prevLogs.slice(-119), entry] : prevLogs;

      return {
        progress,
        progressStartedAt,
        progressLastUpdatedAt: now,
        progressLogs,
      };
    }),
  setActiveView: (activeView) => set({ activeView, selectedMod: null }),
  setSelectedMod: (selectedMod, enabled = null) =>
    set({ selectedMod, selectedPresetModEnabled: enabled }),
  setVisibleModHashes: (visibleModHashes) => set({ visibleModHashes }),

  init: async () => {
    set({ loading: true });
    try {
      const [config, presets, libraryMods, protocolStatuses] = await Promise.all([
        api.getConfig(),
        api.listPresets(),
        api.listLibraryMods(),
        api.getProtocolHandlerStatuses().catch(() => []),
        useTaskStore.getState().initTaskSystem().catch((e) => {
          get().pushToast("error", `任务系统初始化失败: ${getErrorMessage(e)}`);
        }),
      ]);
      applyThemeClass(config.theme);
      const initialId = resolveSelectedPresetId(presets, get().selectedPresetId, config);
      const shouldAutoTour = !config.onboardingCompleted;

      set({
        config,
        presets,
        libraryMods,
        protocolStatuses,
        selectedPresetId: initialId,
        onboardingMode: shouldAutoTour ? "tour" : "idle",
        initialized: true,
        loading: false,
      });

      if (initialId) {
        await get().selectPreset(initialId);
      }
      // Auto-discover Java, hardware, launchers, accounts, and installed game versions in background
      void get().refreshEnvironment();
      void get().loadLaunchProfile();
      void get().loadAccounts();
      void get().loadMsAuthConfig();

      // Lightweight post-update notice ONLY for Stable releases (never interrupts CI builds or first-time users)
      try {
        const isStableRelease =
          config.buildChannel !== "ci" && !config.appVersion.includes("-ci.");
        if (isStableRelease && config.appVersion) {
          const storageKey = "craftshelf.lastSeenStableVersion";
          const prevVersion = window.localStorage.getItem(storageKey);
          window.localStorage.setItem(storageKey, config.appVersion);
          if (prevVersion && prevVersion !== config.appVersion && !shouldAutoTour) {
            const ver = config.appVersion;
            get().pushToast("success", `CraftShelf 已更新至正式版 v${ver}`, {
              durationMs: 9000,
              action: {
                label: "查看更新内容",
                onClick: () => {
                  const releaseUrl = `https://github.com/demogest/CraftShelf/releases/tag/v${ver}`;
                  void api.openExternalUrl(releaseUrl).catch(() => {
                    get().openSettings("updates");
                  });
                },
              },
            });
          }
        }
      } catch {
        // Ignore storage access errors
      }

      // Schedule background silent app update check ~2.5s after init
      if (config.updateAutoCheck && !hasScheduledStartupUpdateCheck) {
        hasScheduledStartupUpdateCheck = true;
        window.setTimeout(() => {
          if (get().config?.updateAutoCheck) {
            void get().checkForAppUpdates(true);
          }
        }, 2500);
      }
    } catch (e) {
      set({ initialized: true, loading: false });
      get().pushToast("error", `初始化失败: ${getErrorMessage(e)}`);
    }
  },

  refreshEnvironment: async () => {
    set({ envLoading: true });
    try {
      // Await scanGameRoots before getConfig so activeGameRootId reflects newly discovered roots
      const [systemEnv, javaRuntimes, gameRoots] = await Promise.all([
        api.getSystemEnv(),
        api.scanJavaRuntimes(),
        api.scanGameRoots(),
      ]);
      const freshConfig = await api.getConfig();
      set((s) => ({
        systemEnv,
        javaRuntimes,
        gameRoots,
        config: s.config
          ? {
              ...s.config,
              activeGameRootId: freshConfig.activeGameRootId,
              defaultJavaPath: freshConfig.defaultJavaPath,
              javaInstallDir: freshConfig.javaInstallDir,
              downloadMirror: freshConfig.downloadMirror,
              appVersion: freshConfig.appVersion,
              buildChannel: freshConfig.buildChannel,
              buildCommit: freshConfig.buildCommit,
              installKind: freshConfig.installKind,
              updateAutoCheck: freshConfig.updateAutoCheck,
              updateChannel: freshConfig.updateChannel,
              updateMirrorMode: freshConfig.updateMirrorMode,
              updateCustomMirrorUrl: freshConfig.updateCustomMirrorUrl,
              updateCustomFallback: freshConfig.updateCustomFallback,
              updateIgnoredVersion: freshConfig.updateIgnoredVersion,
            }
          : freshConfig,
        envLoading: false,
      }));
      const activeRoot =
        gameRoots.find((r) => r.id === freshConfig.activeGameRootId) ?? gameRoots[0] ?? null;
      if (activeRoot) {
        await get().refreshInstalledVersions(activeRoot.path);
      } else {
        refreshVersionsReqId++;
        set({ installedVersions: [], versionsLoading: false });
      }

      // Auto-detect missing Java once per session after initial scan completes
      if (!get().hasCheckedInitialJava) {
        set({ hasCheckedInitialJava: true });
        const usableJavas = get().javaRuntimes.filter(isUsableJavaRuntime);
        let suppressed = false;
        try {
          suppressed =
            window.localStorage.getItem(JAVA_STORAGE_CONFIG.suppressStartupPromptStorageKey) === "1";
        } catch {
          suppressed = false;
        }
        if (usableJavas.length === 0 && !suppressed && !get().missingJavaPrompt) {
          const versions = get().installedVersions;
          let recommendedMajor: number = JAVA_STORAGE_CONFIG.defaultRecommendedMajor;
          if (versions.length > 0) {
            const counts = new Map<number, number>();
            for (const v of versions) {
              const maj = resolveInstallableJavaMajor(
                v.javaCompat.recommendedMajor || JAVA_STORAGE_CONFIG.defaultRecommendedMajor,
              );
              counts.set(maj, (counts.get(maj) ?? 0) + 1);
            }
            let topCount = 0;
            for (const [maj, cnt] of counts.entries()) {
              if (cnt > topCount) {
                topCount = cnt;
                recommendedMajor = maj;
              }
            }
          }
          const promptObj: MissingJavaPrompt = {
            reason: "startup",
            requiredMajor: recommendedMajor,
            recommendedMajor,
            message:
              "未检测到本机可用的 Java 运行环境。一键安装 Eclipse Temurin 绿色版 Java 后即可直接启动 Minecraft 与加载器。",
          };
          if (get().onboardingMode !== "idle") {
            set({ onboardingDeferredMissingJava: promptObj });
          } else {
            set({ missingJavaPrompt: promptObj });
          }
        }
      }
    } catch (e) {
      set({ envLoading: false });
      get().pushToast("error", `环境探测失败: ${getErrorMessage(e)}`);
    }
  },

  selectGameRoot: async (rootId) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.setActiveGameRoot(rootId);
      set({ config });
      const root = get().gameRoots.find((r) => r.id === rootId);
      if (root) {
        await get().refreshInstalledVersions(root.path);
      }
      return true;
    } catch (e) {
      get().pushToast("error", `切换游戏根目录失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  addGameRoot: async (name, path) => {
    if (get().migrationPendingRestart) {
      throw new Error(MIGRATION_LOCK_MESSAGE);
    }
    const added = await api.addGameRoot(name, path);
    await get().refreshEnvironment();
    await get().selectGameRoot(added.id);
    get().pushToast("success", `已添加游戏根目录「${added.name}」`);
    return added;
  },

  removeGameRoot: async (rootId) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      await api.removeGameRoot(rootId);
      await get().refreshEnvironment();
      get().pushToast("info", "已移除该游戏根目录记录");
      return true;
    } catch (e) {
      get().pushToast("error", `移除游戏根目录失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  refreshInstalledVersions: async (overrideRootPath) => {
    const reqId = ++refreshVersionsReqId;
    const state = get();
    const rootPath =
      overrideRootPath ??
      state.gameRoots.find((r) => r.id === state.config?.activeGameRootId)?.path ??
      state.gameRoots[0]?.path;
    if (!rootPath) {
      set({ installedVersions: [], versionsLoading: false });
      return;
    }
    set({ versionsLoading: true });
    try {
      const list = await api.listInstalledVersions(rootPath);
      if (reqId !== refreshVersionsReqId) return;
      set({ installedVersions: list, versionsLoading: false });
    } catch (e) {
      if (reqId !== refreshVersionsReqId) return;
      set({ versionsLoading: false });
      get().pushToast("error", `读取版本列表失败: ${getErrorMessage(e)}`);
    }
  },

  setDefaultJava: async (path) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.setDefaultJava(path);
      set({ config });
      await get().refreshInstalledVersions();
      get().pushToast("success", path ? "已更新默认 Java 运行时" : "已恢复自动匹配 Java");
      return true;
    } catch (e) {
      get().pushToast("error", `更新默认 Java 失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setJavaInstallDir: async (path) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.setJavaInstallDir(path);
      set({ config });
      get().pushToast(
        "success",
        config.javaInstallDir ? "已更新默认 Java 安装目录" : "已恢复默认 Java 安装目录",
      );
      return true;
    } catch (e) {
      get().pushToast("error", `更新 Java 安装目录失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  installJavaRuntime: async (req) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return { result: null, cancelled: false, error: MIGRATION_LOCK_MESSAGE };
    }
    if (get().installingJava) {
      const msg = "已有 Java 安装任务正在进行，请稍候或先取消";
      get().pushToast("info", msg);
      return { result: null, cancelled: false, error: msg };
    }
    set({ installingJava: true });
    try {
      const result = await api.installJavaRuntime(req);
      const [javaRuntimes, freshConfig] = await Promise.all([
        api.scanJavaRuntimes(),
        api.getConfig(),
      ]);
      set({
        javaRuntimes,
        config: freshConfig,
        installingJava: false,
        progress: null,
      });
      await get().refreshInstalledVersions();
      get().pushToast(
        "success",
        `已安装 Java ${result.runtime.majorVersion} (${result.runtime.fullVersion})`,
      );
      return { result, cancelled: false, error: null };
    } catch (e) {
      set({ installingJava: false, progress: null });
      if (isCancelledError(e)) {
        get().pushToast("info", "已取消 Java 安装");
        return { result: null, cancelled: true, error: null };
      }
      const errMsg = getErrorMessage(e);
      get().pushToast("error", `安装 Java 失败: ${errMsg}`);
      return { result: null, cancelled: false, error: errMsg };
    }
  },

  cancelJavaInstall: async () => {
    try {
      await api.cancelJavaInstall();
    } catch {
      // ignore if already finished
    }
  },

  uninstallManagedJava: async (managedId, installDir) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const javaRuntimes = await api.uninstallManagedJava(managedId, installDir);
      const freshConfig = await api.getConfig();
      set({ javaRuntimes, config: freshConfig });
      await get().refreshInstalledVersions();
      get().pushToast("info", "已卸载托管的 Java 运行环境");
      return true;
    } catch (e) {
      get().pushToast("error", `卸载 Java 失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  openInstallJavaModal: (initialMajor = null) =>
    set({ showInstallJavaModal: true, installJavaInitialMajor: initialMajor ?? null }),

  closeInstallJavaModal: () =>
    set((s) => (s.installingJava ? s : { showInstallJavaModal: false, installJavaInitialMajor: null })),

  openMissingJavaPrompt: (missingJavaPrompt) => set({ missingJavaPrompt }),

  dismissMissingJavaPrompt: (suppressFutureStartup = false) => {
    if (suppressFutureStartup) {
      try {
        window.localStorage.setItem(JAVA_STORAGE_CONFIG.suppressStartupPromptStorageKey, "1");
      } catch {
        // ignore storage restrictions
      }
    }
    set((s) => (s.installingJava ? s : { missingJavaPrompt: null }));
  },

  startFeatureTour: () => set({ onboardingMode: "tour" }),

  startSetupWizard: () => set({ onboardingMode: "wizard" }),

  switchTourToWizard: () => set({ onboardingMode: "wizard" }),

  completeOnboarding: async (persistCompleted = true) => {
    const state = get();
    const prevMode = state.onboardingMode;
    const deferred = state.onboardingDeferredMissingJava;
    const currentConfig = state.config;

    let suppressed = false;
    try {
      suppressed =
        window.localStorage.getItem(JAVA_STORAGE_CONFIG.suppressStartupPromptStorageKey) === "1";
    } catch {
      suppressed = false;
    }

    const usableJavaCount = state.javaRuntimes.filter(isUsableJavaRuntime).length;
    const shouldPromoteJavaPrompt =
      prevMode === "tour" &&
      deferred !== null &&
      usableJavaCount === 0 &&
      !suppressed &&
      !state.missingJavaPrompt;

    const needsPersist = persistCompleted && currentConfig != null && !currentConfig.onboardingCompleted;

    set({
      onboardingMode: "idle",
      onboardingDeferredMissingJava: null,
      ...(shouldPromoteJavaPrompt ? { missingJavaPrompt: deferred } : {}),
      ...(needsPersist
        ? { config: { ...currentConfig, onboardingCompleted: true } }
        : {}),
    });

    if (needsPersist && !state.migrationPendingRestart) {
      try {
        const updated = await api.setOnboardingCompleted(true);
        set({ config: updated });
      } catch {
        // Keep optimistic state if persistence fails transiently
      }
    }
  },

  addCustomJava: async (path) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const javaRuntimes = await api.addCustomJava(path);
      set({ javaRuntimes });
      await get().refreshInstalledVersions();
      get().pushToast("success", "已添加自定义 Java 运行环境");
      return true;
    } catch (e) {
      get().pushToast("error", `添加 Java 失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  removeCustomJava: async (path) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      await api.removeCustomJava(path);
      await get().refreshEnvironment();
      get().pushToast("info", "已移除自定义 Java 记录");
      return true;
    } catch (e) {
      get().pushToast("error", `移除 Java 记录失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setDownloadMirror: async (mirror) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.setDownloadMirror(mirror);
      set({ config });
      get().pushToast(
        "success",
        mirror === "bmclapi" ? "已切换至 BMCLAPI 国内加速镜像源" : "已切换至官方源",
      );
      return true;
    } catch (e) {
      get().pushToast("error", `切换下载源失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setCurseforgeApiKey: async (apiKey) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return { ok: false, error: MIGRATION_LOCK_MESSAGE };
    }
    try {
      const config = await api.setCurseforgeApiKey(apiKey);
      set({ config });
      get().pushToast(
        "success",
        apiKey && apiKey.trim()
          ? "CurseForge API Key 实时验证通过！已解锁聚合搜索与下载"
          : "已清除 CurseForge API Key",
      );
      return { ok: true };
    } catch (e) {
      const msg = getErrorMessage(e);
      get().pushToast("error", msg);
      return { ok: false, error: msg };
    }
  },

  renameVersion: async (rootPath, oldId, newId) => {
    try {
      await api.renameGameVersion(rootPath, oldId, newId);
      await get().refreshInstalledVersions(rootPath);
      get().pushToast("success", `已将版本重命名为「${newId}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `重命名失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  deleteVersion: async (rootPath, versionId) => {
    try {
      await api.deleteGameVersion(rootPath, versionId);
      await get().refreshEnvironment();
      get().pushToast("info", `已删除游戏版本「${versionId}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `删除版本失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  removeAddonFromVersion: async (rootPath, versionId, addonKind) => {
    try {
      const res = await api.removeVersionAddon(rootPath, versionId, addonKind);
      await get().refreshInstalledVersions(rootPath);
      get().pushToast("success", res.message);
      return true;
    } catch (e) {
      get().pushToast("error", `移除组件失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  linkVersionModsAsPreset: async (version) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }

    const bound = getPresetsForVersion(get().presets, version.modsDir);
    const existing = bound.find((p) => p.isActiveInDir) ?? bound[0];
    if (existing) {
      await get().selectPreset(existing.id);
      get().pushToast("info", `已切换至关联预设「${existing.name}」`);
      return true;
    }

    const versionLoader =
      version.addons.find((a) =>
        ["neoforge", "forge", "fabric", "quilt"].includes(a.kind.toLowerCase()),
      )?.kind.toLowerCase() ?? "mixed";
    const description = `绑定自游戏版本 ${version.id} (MC ${version.mcVersion})`;
    let scan: ScanDirResult | undefined;
    try {
      scan = await api.scanGameDir(version.modsDir, version.id);
      await finishGameDirScan(scan);
      const created = get().presets.find((p) => p.id === scan?.presetId);
      if (
        created &&
        (created.mcVersion !== version.mcVersion || created.loader !== versionLoader)
      ) {
        await get().updatePreset({
          id: created.id,
          name: created.name,
          description: created.description || description,
          mcVersion: version.mcVersion || created.mcVersion,
          loader: versionLoader,
          accentColor: created.accentColor,
        });
      }
      set({ activeView: "preset" });
      return true;
    } catch (e) {
      set({ progress: null });
      // A new version may not have a mods directory until its first sync.
      if (!scan && parseAppError(e).code === "NOT_FOUND") {
        const created = await get().createPreset({
          name: version.id,
          description,
          mcVersion: version.mcVersion,
          loader: versionLoader,
          accentColor: "#10B981",
          targetModsDir: version.modsDir,
        });
        return created !== null;
      }
      get().pushToast("error", `扫描目录失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  refreshAll: async (preferPresetId) => {
    const [config, presets, libraryMods] = await Promise.all([
      api.getConfig(),
      api.listPresets(),
      api.listLibraryMods(),
    ]);
    applyThemeClass(config.theme);
    const currentId = preferPresetId !== undefined ? preferPresetId : get().selectedPresetId;
    const validId = resolveSelectedPresetId(presets, currentId, config);

    const reqId = ++selectPresetReqId;
    set({ config, presets, libraryMods, selectedPresetId: validId });
    if (validId) {
      const detail = await api.getPresetDetail(validId);
      if (reqId !== selectPresetReqId) return;
      set({ currentDetail: detail });
      await get().refreshSyncStatus(validId);
    } else {
      refreshSyncReqId++;
      set({ currentDetail: null, syncPreview: null });
    }
  },

  selectPreset: async (presetId) => {
    const reqId = ++selectPresetReqId;
    set({ selectedPresetId: presetId, activeView: "preset", selectedMod: null });
    try {
      const detail = await api.getPresetDetail(presetId);
      if (reqId !== selectPresetReqId) return;
      set({ currentDetail: detail });
      await get().refreshSyncStatus(presetId);
    } catch (e) {
      if (reqId !== selectPresetReqId) return;
      get().pushToast("error", `加载预设失败: ${getErrorMessage(e)}`);
    }
  },

  setTheme: async (theme) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    const prevTheme = get().config?.theme ?? "system";
    applyThemeClass(theme);
    set((s) => (s.config ? { config: { ...s.config, theme } } : s));
    try {
      const config = await api.setTheme(theme);
      applyThemeClass(config.theme);
      set({ config });
    } catch (e) {
      applyThemeClass(prevTheme);
      set((s) => (s.config ? { config: { ...s.config, theme: prevTheme } } : s));
      get().pushToast("error", `切换主题失败: ${getErrorMessage(e)}`);
    }
  },

  toggleTheme: async () => {
    const currentTheme = get().config?.theme ?? "system";
    const next: ThemePreference = resolveIsDark(currentTheme) ? "light" : "dark";
    await get().setTheme(next);
  },

  setModListViewMode: (modListViewMode) => {
    try {
      window.localStorage.setItem(MOD_LIST_VIEW_MODE_KEY, modListViewMode);
    } catch {
      // ignore storage restrictions
    }
    set({ modListViewMode });
  },

  openSettings: (tab = "appearance") => set({ settingsTab: tab }),

  closeSettings: () => set({ settingsTab: null }),

  openLinkImportModal: () => set({ showLinkImportModal: true }),
  closeLinkImportModal: () => set({ showLinkImportModal: false }),
  clearActiveExternalLink: () => {
    linkRequestId++;
    set({ activeExternalLink: null, resolvingExternalUrl: null });
  },
  handleExternalLink: async (rawUrl) => {
    const url = rawUrl.trim();
    if (!url || get().resolvingExternalUrl) return;
    const requestId = ++linkRequestId;
    set({ resolvingExternalUrl: url });
    try {
      const activeExternalLink = await api.resolveExternalLink(url);
      if (requestId !== linkRequestId) return;
      set({
        activeExternalLink,
        resolvingExternalUrl: null,
        showLinkImportModal: false,
        showProtocolPrompt: false,
      });
    } catch (e) {
      if (requestId !== linkRequestId) return;
      set({ resolvingExternalUrl: null });
      get().pushToast("error", `链接解析失败：${getErrorMessage(e)}`);
    }
  },

  refreshProtocolStatuses: async () => {
    try {
      set({ protocolStatuses: await api.getProtocolHandlerStatuses() });
    } catch (e) {
      get().pushToast("error", `读取协议接管状态失败：${getErrorMessage(e)}`);
    }
  },
  registerProtocolHandler: (scheme) => changeProtocolHandler(scheme, true),
  unregisterProtocolHandler: (scheme) => changeProtocolHandler(scheme, false),
  refreshMrpackAssocStatus: async () => {
    try {
      set({ mrpackAssocStatus: await api.getMrpackAssociationStatus() });
    } catch (e) {
      get().pushToast("error", `读取 .mrpack 文件关联状态失败：${getErrorMessage(e)}`);
    }
  },
  registerMrpackAssociation: async () => {
    try {
      set({ mrpackAssocStatus: await api.registerMrpackAssociation() });
      return true;
    } catch (e) {
      get().pushToast("error", `关联 .mrpack 文件失败：${getErrorMessage(e)}`);
      return false;
    }
  },
  unregisterMrpackAssociation: async () => {
    try {
      set({ mrpackAssocStatus: await api.unregisterMrpackAssociation() });
      return true;
    } catch (e) {
      get().pushToast("error", `取消 .mrpack 文件关联失败：${getErrorMessage(e)}`);
      return false;
    }
  },
  setProtocolPromptDismissed: async (dismissed) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      set({ config: await api.setProtocolPromptDismissed(dismissed) });
      return true;
    } catch (e) {
      get().pushToast("error", `保存启动提示设置失败：${getErrorMessage(e)}`);
      return false;
    }
  },
  openProtocolPrompt: () => set({ showProtocolPrompt: true }),
  closeProtocolPrompt: () => set({ showProtocolPrompt: false }),
  checkStartupProtocolPrompt: () => {
    const state = get();
    if (!state.initialized || state.onboardingMode !== "idle" || state.protocolPromptCheckedThisSession ||
        state.activeExternalLink || state.resolvingExternalUrl) return;
    const showProtocolPrompt = state.protocolStatuses.some(({ state: status }) =>
      status === "registered_stale" ||
      (!state.config?.protocolPromptDismissed && (status === "unregistered" || status === "owned_by_other")),
    );
    set({ protocolPromptCheckedThisSession: true, showProtocolPrompt });
  },

  setGameDir: async (path) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.setGameModsDir(path);
      set({ config });
      await get().refreshSyncStatus();
      get().pushToast("success", "已绑定游戏 mods 目录");
      return true;
    } catch (e) {
      get().pushToast("error", `绑定游戏目录失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setDisabledMode: async (mode) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.setDisabledMode(mode);
      set({ config });
      await get().refreshSyncStatus();
      get().pushToast(
        "info",
        mode === "omit" ? "已切换为干净同步模式" : "已切换为 .disabled 后缀模式",
      );
      return true;
    } catch (e) {
      get().pushToast("error", `切换同步策略失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  scanCurrentGameDir: async (path, createPresetName) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const res = await api.scanGameDir(path, createPresetName);
      await finishGameDirScan(res);
      return true;
    } catch (e) {
      set({ progress: null });
      get().pushToast("error", `扫描目录失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  createPreset: async (input) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return null;
    }
    try {
      const created = await api.createPreset(input);
      await get().refreshAll(created.id);
      set({ activeView: "preset" });
      get().pushToast("success", `已创建预设「${created.name}」`);
      return created;
    } catch (e) {
      get().pushToast("error", `创建预设失败: ${getErrorMessage(e)}`);
      return null;
    }
  },

  updatePreset: async (input) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      await api.updatePreset(input);
      await get().refreshAll(input.id);
      get().pushToast("success", `已更新预设「${input.name}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `更新预设失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setPresetTargetModsDir: async (presetId, targetModsDir) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const updated = await api.setPresetTargetModsDir(presetId, targetModsDir);
      await get().refreshAll(get().selectedPresetId ?? updated.id);
      get().pushToast("success", targetModsDir ? "已更新预设绑定的 mods 目录" : "已解除预设目录绑定");
      return true;
    } catch (e) {
      get().pushToast("error", `更新预设目录绑定失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  deletePreset: async (presetId) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    const target = get().presets.find((p) => p.id === presetId);
    try {
      await api.deletePreset(presetId);
      await get().refreshAll(null);
      get().pushToast("info", `已删除预设「${target?.name ?? ""}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `删除预设失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  clonePreset: async (sourceId, newName) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const cloned = await api.clonePreset(sourceId, newName);
      await get().refreshAll(cloned.id);
      set({ activeView: "preset" });
      get().pushToast("success", `已克隆预设「${cloned.name}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `克隆预设失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  importJars: async (paths, targetPresetId) => {
    if (paths.length === 0) return;
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    try {
      const res = await api.importJarFiles(paths, targetPresetId);
      set({ progress: null });
      await get().refreshAll();
      const extra = res.failedFiles.length > 0 ? `，跳过 ${res.failedFiles.length} 个无效文件` : "";
      get().pushToast(
        "success",
        `导入完成：新增 ${res.importedNew}，复用 ${res.reusedExisting}${extra}`,
      );
    } catch (e) {
      set({ progress: null });
      get().pushToast("error", `导入失败: ${getErrorMessage(e)}`);
    }
  },

  addLibraryMods: async (presetId, hashes) => {
    if (hashes.length === 0) return false;
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const count = await api.addLibraryModsToPreset(presetId, hashes);
      await get().refreshAll(presetId);
      get().pushToast("success", `已向当前预设添加 ${count} 个模组`);
      return true;
    } catch (e) {
      get().pushToast("error", `添加模组失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setModsEnabled: async (presetId, hashes, enabled) => {
    if (hashes.length === 0) return false;
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      await api.setPresetModsEnabled(presetId, hashes, enabled);
      await get().refreshAll(presetId);
      const sel = get().selectedMod;
      if (sel && hashes.includes(sel.hash)) {
        set({ selectedPresetModEnabled: enabled });
      }
      return true;
    } catch (e) {
      get().pushToast("error", `更新模组状态失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  removeModsFromPreset: async (presetId, hashes) => {
    if (hashes.length === 0) return false;
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      await api.removeModsFromPreset(presetId, hashes);
      const sel = get().selectedMod;
      if (sel && hashes.includes(sel.hash)) {
        set({ selectedMod: null });
      }
      await get().refreshAll(presetId);
      get().pushToast("info", `已从当前预设移除 ${hashes.length} 个模组（中央仓库仍保留）`);
      return true;
    } catch (e) {
      get().pushToast("error", `移除模组失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  deleteLibraryMods: async (hashes) => {
    if (hashes.length === 0) return false;
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const res = await api.deleteLibraryMods(hashes);
      set({ selectedMod: null });
      await get().refreshAll();
      get().pushToast("info", `已彻底删除 ${res.removedMods} 个模组`);
      return true;
    } catch (e) {
      get().pushToast("error", `删除仓库模组失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  gcOrphans: async () => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const res = await api.gcOrphanMods();
      await get().refreshAll();
      if (res.removedMods === 0) {
        get().pushToast("info", "中央仓库很干净，没有未被任何预设引用的模组");
      } else {
        get().pushToast("success", `已清理 ${res.removedMods} 个未引用模组`);
      }
      return true;
    } catch (e) {
      get().pushToast("error", `清理仓库失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  refreshSyncStatus: async (presetId, overrideTargetModsDir) => {
    const reqId = ++refreshSyncReqId;
    const { selectedPresetId, presets, currentDetail } = get();
    const pid = presetId ?? selectedPresetId;
    const preset =
      presets.find((p) => p.id === pid) ??
      (currentDetail?.preset.id === pid ? currentDetail.preset : null);
    const effectiveDir = overrideTargetModsDir ?? preset?.targetModsDir ?? null;
    if (!pid || !effectiveDir) {
      set({ syncPreview: null });
      return null;
    }
    try {
      const preview = await api.previewSwitchPreset(pid, effectiveDir);
      if (reqId !== refreshSyncReqId) return null;
      set({ syncPreview: preview });
      return preview;
    } catch {
      if (reqId === refreshSyncReqId) {
        set({ syncPreview: null });
      }
      return null;
    }
  },

  applyPresetNow: async (presetId, targetModsDir, bindTarget) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const res = await api.applyPreset(presetId, targetModsDir ?? null, bindTarget);
      await get().refreshAll(presetId);
      void get().refreshInstalledVersions();
      const protectedHint =
        res.protectedUntracked > 0
          ? `，并自动保护收录了 ${res.protectedUntracked} 个手动放入的模组`
          : "";
      get().pushToast(
        "success",
        `已应用预设（+${res.added} / -${res.removed} / 保留 ${res.kept}，耗时 ${res.elapsedMs}ms${protectedHint}）`,
      );
      return true;
    } catch (e) {
      get().pushToast("error", `应用预设失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  openImportPreview: async (zipPath) => {
    await get().openModpackPreview(zipPath);
  },

  clearImportPreview: () => set({ pendingImportPreview: null, pendingModpackPreview: null }),

  confirmImportZip: async (zipPath, customName) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const res = await api.confirmImportZip(zipPath, customName);
      set({ progress: null, pendingImportPreview: null, pendingModpackPreview: null, activeView: "preset" });
      await get().refreshAll(res.preset.id);
      get().pushToast(
        "success",
        `已导入预设「${res.preset.name}」（新增 ${res.importedNew}，复用 ${res.reusedExisting}，耗时 ${res.elapsedMs}ms）`,
      );
      return true;
    } catch (e) {
      set({ progress: null });
      get().pushToast("error", `导入预设失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  openModpackPreviewFromData: (preview) =>
    set((s) => ({
      pendingModpackPreview: preview,
      pendingModpackPreviewSeq: s.pendingModpackPreviewSeq + 1,
      pendingModpackForceFresh: false,
    })),
  openModpackPreview: async (filePath) => {
    try {
      const preview = await api.previewModpack(filePath);
      set((s) => ({
        pendingModpackPreview: preview,
        pendingModpackPreviewSeq: s.pendingModpackPreviewSeq + 1,
        pendingModpackForceFresh: false,
      }));
    } catch (e) {
      get().pushToast("error", `无法解析整合包: ${getErrorMessage(e)}`);
    }
  },

  clearModpackPreview: () =>
    set({ pendingModpackPreview: null, pendingModpackForceFresh: false }),

  openModpackUpgrade: ({ installedId, packPath, autoPreview = false, sourcePreview }) =>
    set((s) => ({
      pendingModpackPreview: null,
      pendingModpackForceFresh: false,
      pendingModpackUpgrade: { installedId, packPath, autoPreview, sourcePreview },
      pendingModpackUpgradeSeq: s.pendingModpackUpgradeSeq + 1,
    })),

  clearModpackUpgrade: () => set({ pendingModpackUpgrade: null }),

  returnToModpackImport: async (overridePackPath) => {
    const current = get().pendingModpackUpgrade;
    const source = current?.sourcePreview ?? null;
    const trimmedOverride = overridePackPath?.trim() ?? "";
    if (trimmedOverride && (!source || trimmedOverride !== source.filePath)) {
      set({ pendingModpackUpgrade: null });
      try {
        const preview = await api.previewModpack(trimmedOverride);
        set((s) => ({
          pendingModpackPreview: preview,
          pendingModpackForceFresh: true,
          pendingModpackPreviewSeq: s.pendingModpackPreviewSeq + 1,
        }));
      } catch (e) {
        get().pushToast("error", `无法解析整合包: ${getErrorMessage(e)}`);
      }
      return;
    }
    set((s) => ({
      pendingModpackUpgrade: null,
      pendingModpackPreview: source,
      pendingModpackForceFresh: Boolean(source),
      pendingModpackPreviewSeq: source
        ? s.pendingModpackPreviewSeq + 1
        : s.pendingModpackPreviewSeq,
    }));
  },

  installModpack: async (req) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return null;
    }
    set({ installingModpack: true });
    try {
      const res = await api.installModpack(req);
      get().setProgress(null);
      await get().refreshAll(res.preset?.id ?? null);
      if (res.rootPath) {
        await get().refreshInstalledVersions(res.rootPath);
      }
      const outcome = classifyModpackInstallResult(res);
      get().pushToast(outcome.toastType, outcome.toastMessage, {
        durationMs: outcome.outcome === "success" ? 4200 : 7500,
      });
      return res;
    } catch (e) {
      get().setProgress(null);
      const message = getErrorMessage(e);
      if (isCancelledError(e)) {
        get().pushToast("info", message);
      } else {
        get().pushToast("error", `整合包安装失败: ${message}`, { durationMs: 6500 });
      }
      return null;
    } finally {
      set({ installingModpack: false });
    }
  },

  cancelModpackInstall: async () => {
    try {
      await api.cancelModpackInstall();
    } catch {
      // ignore
    }
  },

  completeManualModpackMods: async (versionDir, presetId, jarPaths) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return null;
    }
    try {
      const res = await api.completeManualModpackMods(versionDir, presetId, jarPaths);
      await get().refreshAll(presetId);
      await get().refreshInstalledVersions();
      if (res.addedCount + res.reusedCount > 0) {
        get().pushToast(
          "success",
          `已补齐 ${res.addedCount + res.reusedCount} 个模组并同步到版本目录`,
        );
      }
      if (res.failedFiles.length > 0) {
        get().pushToast("error", `部分文件补齐失败: ${res.failedFiles.slice(0, 2).join("；")}`);
      }
      return res;
    } catch (e) {
      get().pushToast("error", `补齐模组失败: ${getErrorMessage(e)}`);
      return null;
    }
  },

  loadAccounts: async () => {
    try {
      const accounts = await api.listAccounts();
      set({ accounts });
    } catch {
      // ignore on boot
    }
  },

  loadMsAuthConfig: async () => {
    try {
      const msAuthConfig = await api.getMsAuthConfig();
      set({ msAuthConfig, msAuthConfigError: null });
    } catch (e) {
      set({ msAuthConfigError: getErrorMessage(e) });
    }
  },

  setActiveAccount: async (accountId) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const accounts = await api.setActiveAccount(accountId);
      set({ accounts });
      const active = accounts.find((a) => a.isActive);
      if (active) {
        const provider = formatAccountProvider(active, t);
        get().pushToast(
          "success",
          t("accounts.switched", { provider, username: active.username }),
        );
      }
      return true;
    } catch (e) {
      get().pushToast("error", `切换账号失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  createOfflineAccount: async (username) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return null;
    }
    try {
      const created = await api.createOfflineAccount(username);
      const accounts = await api.listAccounts();
      set({ accounts });
      get().pushToast("success", `已添加并切换至离线账号「${created.username}」`);
      return created;
    } catch (e) {
      get().pushToast("error", `添加离线账号失败: ${getErrorMessage(e)}`);
      return null;
    }
  },

  updateOfflineAccount: async (accountId, username) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const updated = await api.updateOfflineAccount(accountId, username);
      const accounts = await api.listAccounts();
      set({ accounts });
      get().pushToast("success", `已将离线账号重命名为「${updated.username}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `修改离线账号失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  deleteAccount: async (accountId) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const accounts = await api.deleteAccount(accountId);
      set((s) => ({ accounts, avatarVersion: s.avatarVersion + 1 }));
      get().pushToast("info", "已移除该账号");
      return true;
    } catch (e) {
      get().pushToast("error", `删除账号失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setMsAuthClientId: async (clientId) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return { ok: false, error: MIGRATION_LOCK_MESSAGE };
    }
    try {
      const msAuthConfig = await api.setMsAuthClientId(clientId);
      set({ msAuthConfig });
      get().pushToast(
        "success",
        clientId && clientId.trim()
          ? "已保存自定义 Azure Client ID"
          : "已清除自定义 Azure Client ID",
      );
      return { ok: true };
    } catch (e) {
      const msg = getErrorMessage(e);
      get().pushToast("error", msg);
      return { ok: false, error: msg };
    }
  },

  refreshMicrosoftAccount: async (accountId) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const refreshed = await api.refreshMicrosoftAccount(accountId);
      const accounts = await api.listAccounts();
      set((s) => ({ accounts, avatarVersion: s.avatarVersion + 1 }));
      get().pushToast("success", `已刷新微软正版账号「${refreshed.username}」的凭证与皮肤`);
      return true;
    } catch (e) {
      const raw = getErrorMessage(e);
      const clean = raw.replace("[AUTH_RELOGIN_REQUIRED]", "").trim();
      void get().loadAccounts();
      get().pushToast("error", `刷新凭证失败: ${clean}`);
      return false;
    }
  },

  openAccountModal: (initialTab) =>
    set((s) => ({
      showAccountModal: true,
      accountModalInitialTab:
        initialTab ?? (s.msAuthConfig?.enabled ? "microsoft" : "offline"),
    })),

  closeAccountModal: () => set({ showAccountModal: false }),

  bumpAvatarVersion: () => set((s) => ({ avatarVersion: s.avatarVersion + 1 })),

  loadLaunchProfile: async () => {
    try {
      const [launchProfile, runningGames] = await Promise.all([
        api.getLaunchProfile(),
        api.listRunningGames(),
      ]);
      set((s) => {
        const active = runningGames.filter((g) => !exitedInstanceIds.has(g.instanceId));
        const nextInstances = { ...s.gameInstances };
        for (const g of active) {
          nextInstances[g.instanceId] = {
            instanceId: g.instanceId,
            versionId: g.versionId,
            gameDir: g.gameDir,
            rootPath: g.rootPath,
            launchedAtMs: parseStartedAtMs(g.startedAt),
          };
        }
        return {
          launchProfile,
          runningGames: active,
          gameInstances: nextInstances,
        };
      });
    } catch {
      // ignore on boot
    }
  },

  saveLaunchProfile: async (profile) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    try {
      const saved = await api.saveLaunchProfile(profile);
      set({ launchProfile: saved });
      get().pushToast(
        "success",
        `已保存启动配置（玩家：${saved.playerName}，内存：${saved.maxMemoryMb} MB）`,
      );
    } catch (e) {
      get().pushToast("error", `保存启动配置失败: ${getErrorMessage(e)}`);
    }
  },

  setPreLaunchHealthCheck: async (enabled) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    if (get().savingPreLaunchHealthCheck) return;
    set({ savingPreLaunchHealthCheck: true });
    try {
      const current = get().launchProfile ?? (await api.getLaunchProfile());
      const saved = await api.saveLaunchProfile({
        ...current,
        preLaunchHealthCheck: enabled,
      });
      set({ launchProfile: saved });
      get().pushToast(
        "success",
        tHealth(getLocale(), enabled ? "preLaunchGateEnabledToast" : "preLaunchGateDisabledToast"),
      );
    } catch (e) {
      get().pushToast(
        "error",
        `${tHealth(getLocale(), "preLaunchGateSaveFailed")}: ${getErrorMessage(e)}`,
      );
    } finally {
      set({ savingPreLaunchHealthCheck: false });
    }
  },

  dismissPreLaunchHealthPrompt: () => set({ preLaunchHealthPrompt: null }),

  launchGameVersion: async (req, options) => {
    const accounts = get().accounts;
    const reqAccountId = req.accountId?.trim();
    const targetAccount =
      (reqAccountId ? accounts.find((a) => a.id === reqAccountId) : accounts.find((a) => a.isActive)) ??
      null;
    if (shouldBlockLaunch(get().migrationPendingRestart, req, targetAccount)) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    if (get().launchingVersionId || get().checkingPreLaunchVersionId) {
      get().pushToast("info", "已有版本正在准备启动，请稍候...");
      return;
    }
    let activeProfile = get().launchProfile;
    if (!activeProfile && !options?.skipHealthCheck) {
      activeProfile = await api.getLaunchProfile().catch(() => null);
      if (activeProfile) set({ launchProfile: activeProfile });
    }
    if (shouldRunPreLaunchHealthCheck(activeProfile, options)) {
      set({ checkingPreLaunchVersionId: req.versionId });
      const state = get();
      const target = resolveLaunchHealthTarget(
        req,
        {
          gameRoots: state.gameRoots,
          installedVersions: state.installedVersions,
          presets: state.presets,
          activePresetId: state.config?.activePresetId,
          gameModsDir: state.config?.gameModsDir,
        },
        options?.healthPresetId,
      );
      try {
        const report = await checkInstanceHealth(
          target.presetId,
          target.gameRootId,
          req.versionId,
        );
        if (shouldOpenPreLaunchHealthModal(report, { autoSyncPreset: target.autoSyncPreset })) {
          set({
            preLaunchHealthPrompt: {
              presetId: target.presetId,
              gameRootId: target.gameRootId,
              versionId: req.versionId,
              versionLabel: req.versionId,
              initialReport: report,
              pendingLaunch: req,
            },
          });
          return;
        }
      } catch {
        get().pushToast("info", tHealth(getLocale(), "preLaunchCheckFailed"));
        set({
          preLaunchHealthPrompt: {
            presetId: target.presetId,
            gameRootId: target.gameRootId,
            versionId: req.versionId,
            versionLabel: req.versionId,
            initialReport: null,
            pendingLaunch: req,
          },
        });
        return;
      } finally {
        set({ checkingPreLaunchVersionId: null });
      }
    }
    // Pre-check compatibility and prompt user to auto-install Java if missing
    if (!req.javaPath) {
      const matchedVer = get().installedVersions.find(
        (v) =>
          v.id === req.versionId &&
          normalizePathForCompare(v.rootPath) === normalizePathForCompare(req.rootPath),
      );
      if (matchedVer && matchedVer.javaCompat.status !== "ok") {
        const installMajor = resolveInstallableJavaMajor(matchedVer.javaCompat.recommendedMajor);
        set({
          missingJavaPrompt: {
            reason: "launch",
            requiredMajor: matchedVer.javaCompat.requiredMajor,
            recommendedMajor: installMajor,
            versionId: matchedVer.id,
            mcVersion: matchedVer.mcVersion,
            message: matchedVer.javaCompat.message,
            pendingLaunch: req,
          },
        });
        return;
      }
    }

    set({ launchingVersionId: req.versionId, showConsole: true });
    try {
      const activeAcc = get().accounts.find((a) => a.isActive) ?? null;
      const effectiveReq: LaunchGameRequest = {
        ...req,
        accountId: req.accountId ?? activeAcc?.id ?? null,
      };
      const info = await api.launchGame(effectiveReq);
      const liveGames = await api.listRunningGames().catch(() => null);
      const alreadyExited =
        exitedInstanceIds.has(info.instanceId) ||
        (liveGames !== null && !liveGames.some((g) => g.instanceId === info.instanceId));

      set((s) => {
        let nextRunning: RunningGameInfo[];
        if (liveGames !== null) {
          nextRunning = liveGames.filter((g) => !exitedInstanceIds.has(g.instanceId));
        } else if (alreadyExited) {
          nextRunning = s.runningGames.filter((g) => g.instanceId !== info.instanceId);
        } else {
          nextRunning = [...s.runningGames.filter((g) => g.instanceId !== info.instanceId), info];
        }
        return {
          progress: null,
          launchingVersionId: null,
          runningGames: nextRunning,
          gameInstances: {
            ...s.gameInstances,
            [info.instanceId]: {
              instanceId: info.instanceId,
              versionId: info.versionId,
              gameDir: info.gameDir,
              rootPath: info.rootPath,
              launchedAtMs: parseStartedAtMs(info.startedAt),
            },
          },
        };
      });

      if (!alreadyExited) {
        get().pushToast(
          "success",
          `已启动 ${info.versionId}（PID ${info.pid}），等待游戏窗口加载...`,
        );
      }
      if (effectiveReq.syncPresetId) {
        await get().refreshAll(effectiveReq.syncPresetId);
        void get().refreshInstalledVersions();
      }
      void get().loadAccounts();
    } catch (e) {
      set({ progress: null, launchingVersionId: null });
      const error = parseAppError(e);
      const rawErr = getErrorMessage(error);
      if (error.code === "AUTH_RELOGIN_REQUIRED" || rawErr.includes("[AUTH_RELOGIN_REQUIRED]")) {
        const clean = rawErr.replace("[AUTH_RELOGIN_REQUIRED]", "").trim();
        void get().loadAccounts();
        set((s) => ({
          showAccountModal: true,
          accountModalInitialTab: s.msAuthConfig?.enabled ? "microsoft" : "offline",
        }));
        get().pushToast("error", clean);
        return;
      }
      const missingMajor = !req.javaPath ? extractMissingJavaMajorFromError(rawErr) : null;
      if (missingMajor) {
        const installMajor = resolveInstallableJavaMajor(missingMajor);
        set({
          missingJavaPrompt: {
            reason: "launch",
            requiredMajor: missingMajor,
            recommendedMajor: installMajor,
            versionId: req.versionId,
            message: rawErr,
            pendingLaunch: req,
          },
        });
        return;
      }
      get().pushToast("error", `启动失败: ${rawErr}`);
    }
  },

  stopRunningGame: async (instanceId) => {
    try {
      await api.stopRunningGame(instanceId);
      recordManualStop(instanceId);
      get().pushToast("info", "已发送终止信号给游戏进程");
    } catch (e) {
      get().pushToast("error", getErrorMessage(e));
    }
  },

  appendGameLog: (evt) => {
    set((s) => ({
      gameLogs: [...s.gameLogs.slice(-999), { ...evt, seq: nextLogSeq++ }],
    }));
  },

  appendGameLogs: (evts) => {
    if (evts.length === 0) return;
    set((s) => {
      const stamped: GameLogEntry[] = evts.map((evt) => ({ ...evt, seq: nextLogSeq++ }));
      const combined = s.gameLogs.concat(stamped);
      return {
        gameLogs: combined.length > 1000 ? combined.slice(-1000) : combined,
      };
    });
  },

  handleGameExit: (evt) => {
    recordExitedInstance(evt.instanceId);
    const wasManuallyStopped = manualStopInstanceIds.has(evt.instanceId);
    const isRealCrash = evt.crashed === true && !wasManuallyStopped;
    const state = get();
    const meta = state.gameInstances[evt.instanceId];
    const matchedVer = !meta
      ? state.installedVersions.find((v) => v.id === evt.versionId)
      : undefined;
    const resolvedGameDir = (
      meta?.gameDir ??
      (matchedVer
        ? matchedVer.isIsolated
          ? matchedVer.versionDir
          : matchedVer.rootPath
        : "")
    ).trim();
    const launchedAtMs = meta?.launchedAtMs ?? Date.now();

    set((s) => ({
      runningGames: s.runningGames.filter((g) => g.instanceId !== evt.instanceId),
      showConsole: isRealCrash ? true : s.showConsole,
      lastCrashContext: isRealCrash
        ? {
            instanceId: evt.instanceId,
            versionId: evt.versionId,
            gameDir: resolvedGameDir,
            launchedAtMs,
            message: evt.message,
          }
        : s.lastCrashContext,
      gameLogs: [
        ...s.gameLogs.slice(-999),
        {
          instanceId: evt.instanceId,
          versionId: evt.versionId,
          stream: isRealCrash ? "stderr" : "system",
          line: `[CraftShelf] ${evt.message}`,
          seq: nextLogSeq++,
        },
      ],
    }));
    get().pushToast(isRealCrash ? "error" : "info", evt.message);

    if (isRealCrash) {
      if (resolvedGameDir) {
        void get().analyzeCrashForInstance({
          instanceId: evt.instanceId,
          versionId: evt.versionId,
          gameDir: resolvedGameDir,
          launchedAtMs,
          openModal: false,
        });
      } else {
        crashAnalysisSeq += 1;
        set({
          crashReport: null,
          crashReportInstanceId: null,
          crashAnalyzing: false,
          showCrashReportModal: false,
        });
        get().pushToast("error", "未找到该实例的游戏目录，无法执行崩溃诊断");
      }
    }
  },

  clearGameLogs: () =>
    set((s) => {
      const keepIds = new Set(s.runningGames.map((g) => g.instanceId));
      if (s.lastCrashContext) keepIds.add(s.lastCrashContext.instanceId);
      const keptInstances: Record<string, GameInstanceMeta> = {};
      for (const [id, meta] of Object.entries(s.gameInstances)) {
        if (keepIds.has(id)) keptInstances[id] = meta;
      }
      return { gameLogs: [], gameInstances: keptInstances };
    }),
  setShowConsole: (showConsole) => set({ showConsole }),

  analyzeCrashForInstance: async (opts = {}) => {
    const state = get();
    const targetId =
      opts.instanceId !== undefined
        ? opts.instanceId
        : (state.lastCrashContext?.instanceId ?? null);
    const meta = targetId ? state.gameInstances[targetId] : undefined;
    const lastCrashForTarget =
      targetId !== null &&
      state.lastCrashContext !== null &&
      state.lastCrashContext.instanceId === targetId
        ? state.lastCrashContext
        : null;
    const versionId =
      opts.versionId ??
      meta?.versionId ??
      lastCrashForTarget?.versionId ??
      null;
    const matchedVer = versionId
      ? state.installedVersions.find((v) => v.id === versionId)
      : undefined;
    const gameDir = (
      opts.gameDir?.trim() ||
      meta?.gameDir?.trim() ||
      lastCrashForTarget?.gameDir?.trim() ||
      (matchedVer
        ? matchedVer.isIsolated
          ? matchedVer.versionDir
          : matchedVer.rootPath
        : "")
    ).trim();
    if (!gameDir) {
      crashAnalysisSeq += 1;
      set({
        crashReport: null,
        crashReportInstanceId: null,
        crashAnalyzing: false,
        showCrashReportModal: false,
      });
      get().pushToast("error", "未找到该实例的游戏目录，无法执行崩溃诊断");
      return null;
    }
    const launchedAtMs =
      opts.launchedAtMs ?? meta?.launchedAtMs ?? lastCrashForTarget?.launchedAtMs ?? null;
    const instanceLogs = targetId
      ? state.gameLogs.filter((l) => l.instanceId === targetId)
      : state.gameLogs;
    const recentLogs = instanceLogs.slice(-300).map((l) => l.line);

    const seq = ++crashAnalysisSeq;
    set((s) => ({
      crashAnalyzing: true,
      ...(s.crashReportInstanceId !== targetId
        ? { crashReport: null, crashReportInstanceId: null, showCrashReportModal: false }
        : {}),
    }));
    try {
      const report = await api.analyzeGameCrash(
        gameDir,
        versionId,
        null,
        launchedAtMs,
        recentLogs,
      );
      if (seq !== crashAnalysisSeq) {
        return null;
      }
      const shouldShow = opts.openModal ? true : !hasOpenModalDialog();
      set({
        crashReport: report,
        crashReportInstanceId: targetId,
        crashAnalyzing: false,
        showCrashReportModal: shouldShow,
      });
      if (!shouldShow) {
        get().pushToast("info", "已生成崩溃诊断报告，关闭当前窗口后可在控制台点击查看", {
          action: {
            label: "查看报告",
            onClick: () => {
              if (get().crashReport === report) {
                set({ showCrashReportModal: true });
              }
            },
          },
        });
      }
      return report;
    } catch (e) {
      if (seq !== crashAnalysisSeq) {
        return null;
      }
      set({ crashAnalyzing: false });
      get().pushToast("error", `崩溃诊断失败: ${getErrorMessage(e)}`);
      return null;
    }
  },

  openCrashReportModal: () => {
    const state = get();
    if (
      state.crashReport &&
      state.lastCrashContext &&
      state.crashReportInstanceId === state.lastCrashContext.instanceId
    ) {
      set({ showCrashReportModal: true });
    } else if (state.lastCrashContext) {
      void get().analyzeCrashForInstance({
        instanceId: state.lastCrashContext.instanceId,
        versionId: state.lastCrashContext.versionId,
        gameDir: state.lastCrashContext.gameDir,
        launchedAtMs: state.lastCrashContext.launchedAtMs,
        openModal: true,
      });
    }
  },

  closeCrashReportModal: () => set({ showCrashReportModal: false }),

  dismissLastCrash: () => {
    crashAnalysisSeq += 1;
    set({
      lastCrashContext: null,
      crashReport: null,
      crashReportInstanceId: null,
      crashAnalyzing: false,
      showCrashReportModal: false,
    });
  },

  checkForAppUpdates: async (silent = false) => {
    if (get().checkingAppUpdate) {
      return get().appUpdateInfo;
    }
    set((s) => ({
      checkingAppUpdate: true,
      appUpdateError: silent ? s.appUpdateError : null,
    }));
    try {
      const info = await api.checkAppUpdate();
      set({
        appUpdateInfo: info,
        checkingAppUpdate: false,
        appUpdateError: null,
      });
      if (info.hasUpdate) {
        if (silent) {
          if (
            !info.isIgnored &&
            get().onboardingMode === "idle" &&
            !hasAutoOpenedAppUpdateModal
          ) {
            hasAutoOpenedAppUpdateModal = true;
            set({ showAppUpdateModal: true });
          }
        } else {
          set({ showAppUpdateModal: true });
        }
      } else if (!silent) {
        get().pushToast("success", `已是最新版本 v${info.currentVersion}`);
      }
      return info;
    } catch (e) {
      set({ checkingAppUpdate: false });
      if (!silent) {
        get().pushToast("error", `检查更新失败: ${getErrorMessage(e)}`);
      }
      return null;
    }
  },

  startAppUpdate: async () => {
    if (get().updatingApp) return false;
    set({ updatingApp: true, appUpdateError: null, appUpdateProgress: null });
    try {
      const res = await api.downloadAndApplyAppUpdate();
      set({ updatingApp: false, appUpdateProgress: null });
      if (res.startedExternalUpdater) {
        get().pushToast("success", res.message || "更新已准备就绪，正在重启以完成安装...");
      } else {
        get().pushToast("info", res.message || "更新包已完成下载与完整性校验");
      }
      return true;
    } catch (e) {
      const msg = getErrorMessage(e);
      if (isCancelledError(e)) {
        set({ updatingApp: false, appUpdateProgress: null, appUpdateError: null });
        get().pushToast("info", "已取消应用更新下载");
        return false;
      }
      set({ updatingApp: false, appUpdateProgress: null, appUpdateError: msg });
      get().pushToast("error", `更新失败: ${msg}`);
      return false;
    }
  },

  cancelAppUpdate: async () => {
    try {
      await api.cancelAppUpdate();
    } catch {
      // ignore if already finished
    }
  },

  openAppUpdateModal: () => set({ showAppUpdateModal: true, appUpdateError: null }),

  closeAppUpdateModal: () =>
    set((s) => (s.updatingApp ? s : { showAppUpdateModal: false })),

  ignoreCurrentAppUpdate: async () => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    const ver = get().appUpdateInfo?.latestVersion;
    if (!ver) return false;
    try {
      const config = await api.setIgnoredUpdateVersion(ver);
      set((s) => ({
        config,
        showAppUpdateModal: false,
        appUpdateInfo: s.appUpdateInfo ? { ...s.appUpdateInfo, isIgnored: true } : null,
      }));
      get().pushToast("info", `已忽略版本 v${ver}，可在设置中随时取消忽略`);
      return true;
    } catch (e) {
      get().pushToast("error", `忽略版本失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  clearIgnoredAppUpdate: async () => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.setIgnoredUpdateVersion(null);
      set((s) => ({
        config,
        appUpdateInfo: s.appUpdateInfo ? { ...s.appUpdateInfo, isIgnored: false } : null,
      }));
      get().pushToast("success", "已取消忽略更新版本");
      return true;
    } catch (e) {
      get().pushToast("error", `取消忽略失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  saveUpdateSettings: async (input) => {
    if (get().migrationPendingRestart) {
      get().pushToast("info", MIGRATION_LOCK_MESSAGE);
      return false;
    }
    try {
      const config = await api.saveUpdateSettings(input);
      set({ config });
      get().pushToast("success", "已保存应用更新与镜像设置");
      return true;
    } catch (e) {
      get().pushToast("error", `保存更新设置失败: ${getErrorMessage(e)}`);
      return false;
    }
  },

  setAppUpdateProgress: (appUpdateProgress) => set({ appUpdateProgress }),
}));

async function finishGameDirScan(res: ScanDirResult) {
  useAppStore.setState({ progress: null });
  await useAppStore.getState().refreshAll(res.presetId ?? undefined);
  useAppStore.getState().pushToast(
    "success",
    `扫描完成：发现 ${res.totalFound} 个模组（新增 ${res.importedNew}，复用 ${res.reusedExisting}）`,
  );
}

if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
  const darkMediaQuery = window.matchMedia("(prefers-color-scheme: dark)");
  const handleSystemThemeChange = () => {
    const currentTheme = useAppStore.getState().config?.theme ?? "system";
    if (currentTheme !== "dark" && currentTheme !== "light") {
      applyThemeClass("system");
    }
  };
  if (typeof darkMediaQuery.addEventListener === "function") {
    darkMediaQuery.addEventListener("change", handleSystemThemeChange);
  } else if (typeof darkMediaQuery.addListener === "function") {
    darkMediaQuery.addListener(handleSystemThemeChange);
  }
}
