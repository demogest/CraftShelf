import { create } from "zustand";
import { api } from "../api/tauri";
import type {
  AppConfig,
  CreatePresetInput,
  GameExitEvent,
  GameLogEntry,
  GameLogEvent,
  GameRoot,
  ImportPreview,
  InstalledVersion,
  JavaRuntime,
  LaunchGameRequest,
  LaunchProfileConfig,
  ModInfo,
  PresetDetail,
  PresetSummary,
  ProgressEvent,
  RunningGameInfo,
  SyncPreview,
  SystemEnvSummary,
  UpdatePresetInput,
} from "../types";

export interface ToastItem {
  id: string;
  type: "success" | "error" | "info";
  message: string;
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
  progress: ProgressEvent | null;
  toasts: ToastItem[];
  pendingImportPreview: ImportPreview | null;

  // Environment & Versions state
  systemEnv: SystemEnvSummary | null;
  javaRuntimes: JavaRuntime[];
  gameRoots: GameRoot[];
  installedVersions: InstalledVersion[];
  envLoading: boolean;
  versionsLoading: boolean;

  // Game Launcher state
  launchProfile: LaunchProfileConfig | null;
  runningGames: RunningGameInfo[];
  launchingVersionId: string | null;
  gameLogs: GameLogEntry[];
  showConsole: boolean;

  init: () => Promise<void>;
  refreshAll: (preferPresetId?: string | null) => Promise<void>;
  selectPreset: (presetId: string) => Promise<void>;
  setActiveView: (view: "preset" | "discover" | "versions" | "environment" | "library") => void;
  setSelectedMod: (mod: ModInfo | null, enabled?: boolean | null) => void;
  setProgress: (p: ProgressEvent | null) => void;
  pushToast: (type: ToastItem["type"], message: string) => void;
  dismissToast: (id: string) => void;

  // Environment & Versions actions
  refreshEnvironment: () => Promise<void>;
  selectGameRoot: (rootId: string) => Promise<boolean>;
  addGameRoot: (name: string, path: string) => Promise<GameRoot>;
  removeGameRoot: (rootId: string) => Promise<boolean>;
  refreshInstalledVersions: (overrideRootPath?: string) => Promise<void>;
  setDefaultJava: (path: string | null) => Promise<boolean>;
  addCustomJava: (path: string) => Promise<boolean>;
  removeCustomJava: (path: string) => Promise<boolean>;
  setDownloadMirror: (mirror: "bmclapi" | "official") => Promise<boolean>;
  setCurseforgeApiKey: (apiKey: string | null) => Promise<{ ok: boolean; error?: string }>;
  renameVersion: (rootPath: string, oldId: string, newId: string) => Promise<boolean>;
  deleteVersion: (rootPath: string, versionId: string) => Promise<boolean>;
  removeAddonFromVersion: (rootPath: string, versionId: string, addonKind: string) => Promise<boolean>;
  linkVersionModsAsPreset: (version: InstalledVersion) => Promise<boolean>;

  toggleTheme: () => Promise<void>;
  setGameDir: (path: string) => Promise<boolean>;
  setDisabledMode: (mode: string) => Promise<boolean>;
  scanCurrentGameDir: (path: string, createPresetName: string | null) => Promise<boolean>;

  createPreset: (input: CreatePresetInput) => Promise<PresetSummary | null>;
  updatePreset: (input: UpdatePresetInput) => Promise<boolean>;
  deletePreset: (presetId: string) => Promise<boolean>;
  clonePreset: (sourceId: string, newName: string) => Promise<boolean>;

  importJars: (paths: string[], targetPresetId: string | null) => Promise<void>;
  addLibraryMods: (presetId: string, hashes: string[]) => Promise<boolean>;
  setModsEnabled: (presetId: string, hashes: string[], enabled: boolean) => Promise<boolean>;
  removeModsFromPreset: (presetId: string, hashes: string[]) => Promise<boolean>;
  deleteLibraryMods: (hashes: string[]) => Promise<boolean>;
  gcOrphans: () => Promise<boolean>;

  refreshSyncStatus: (presetId?: string | null) => Promise<SyncPreview | null>;
  applyPresetNow: (presetId: string) => Promise<boolean>;

  openImportPreview: (zipPath: string) => Promise<void>;
  clearImportPreview: () => void;
  confirmImportZip: (zipPath: string, customName: string | null) => Promise<boolean>;

  // Game Launcher actions
  loadLaunchProfile: () => Promise<void>;
  saveLaunchProfile: (profile: LaunchProfileConfig) => Promise<void>;
  launchGameVersion: (req: LaunchGameRequest) => Promise<void>;
  stopRunningGame: (instanceId: string) => Promise<void>;
  appendGameLog: (evt: GameLogEvent) => void;
  appendGameLogs: (evts: GameLogEvent[]) => void;
  handleGameExit: (evt: GameExitEvent) => void;
  clearGameLogs: () => void;
  setShowConsole: (show: boolean) => void;
}

let selectPresetReqId = 0;
let refreshVersionsReqId = 0;
let refreshSyncReqId = 0;
let nextLogSeq = 1;
const exitedInstanceIds = new Set<string>();

function recordExitedInstance(instanceId: string) {
  exitedInstanceIds.add(instanceId);
  if (exitedInstanceIds.size > 200) {
    const oldest = exitedInstanceIds.values().next().value;
    if (oldest !== undefined) exitedInstanceIds.delete(oldest);
  }
}

function applyThemeClass(theme: string) {
  const root = document.documentElement;
  if (theme === "light") {
    root.classList.remove("dark");
  } else {
    root.classList.add("dark");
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
  progress: null,
  toasts: [],
  pendingImportPreview: null,
  systemEnv: null,
  javaRuntimes: [],
  gameRoots: [],
  installedVersions: [],
  envLoading: false,
  versionsLoading: false,
  launchProfile: null,
  runningGames: [],
  launchingVersionId: null,
  gameLogs: [],
  showConsole: false,

  pushToast: (type, message) => {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, type, message }] }));
    window.setTimeout(() => {
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    }, 4200);
  },

  dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
  setProgress: (progress) => set({ progress }),
  setActiveView: (activeView) => set({ activeView, selectedMod: null }),
  setSelectedMod: (selectedMod, enabled = null) =>
    set({ selectedMod, selectedPresetModEnabled: enabled }),

  init: async () => {
    set({ loading: true });
    try {
      const [config, presets, libraryMods] = await Promise.all([
        api.getConfig(),
        api.listPresets(),
        api.listLibraryMods(),
      ]);
      applyThemeClass(config.theme);
      const initialId =
        (config.activePresetId && presets.some((p) => p.id === config.activePresetId)
          ? config.activePresetId
          : presets[0]?.id) ?? null;

      set({
        config,
        presets,
        libraryMods,
        selectedPresetId: initialId,
        initialized: true,
        loading: false,
      });

      if (initialId) {
        await get().selectPreset(initialId);
      }
      // Auto-discover Java, hardware, launchers, and installed game versions in background
      void get().refreshEnvironment();
      void get().loadLaunchProfile();
    } catch (e) {
      set({ initialized: true, loading: false });
      get().pushToast("error", `初始化失败: ${String(e)}`);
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
              downloadMirror: freshConfig.downloadMirror,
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
    } catch (e) {
      set({ envLoading: false });
      get().pushToast("error", `环境探测失败: ${String(e)}`);
    }
  },

  selectGameRoot: async (rootId) => {
    try {
      const config = await api.setActiveGameRoot(rootId);
      set({ config });
      const root = get().gameRoots.find((r) => r.id === rootId);
      if (root) {
        await get().refreshInstalledVersions(root.path);
      }
      return true;
    } catch (e) {
      get().pushToast("error", `切换游戏根目录失败: ${String(e)}`);
      return false;
    }
  },

  addGameRoot: async (name, path) => {
    const added = await api.addGameRoot(name, path);
    await get().refreshEnvironment();
    await get().selectGameRoot(added.id);
    get().pushToast("success", `已添加游戏根目录「${added.name}」`);
    return added;
  },

  removeGameRoot: async (rootId) => {
    try {
      await api.removeGameRoot(rootId);
      await get().refreshEnvironment();
      get().pushToast("info", "已移除该游戏根目录记录");
      return true;
    } catch (e) {
      get().pushToast("error", `移除游戏根目录失败: ${String(e)}`);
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
      get().pushToast("error", `读取版本列表失败: ${String(e)}`);
    }
  },

  setDefaultJava: async (path) => {
    try {
      const config = await api.setDefaultJava(path);
      set({ config });
      await get().refreshInstalledVersions();
      get().pushToast("success", path ? "已更新默认 Java 运行时" : "已恢复自动匹配 Java");
      return true;
    } catch (e) {
      get().pushToast("error", `更新默认 Java 失败: ${String(e)}`);
      return false;
    }
  },

  addCustomJava: async (path) => {
    try {
      const javaRuntimes = await api.addCustomJava(path);
      set({ javaRuntimes });
      await get().refreshInstalledVersions();
      get().pushToast("success", "已添加自定义 Java 运行环境");
      return true;
    } catch (e) {
      get().pushToast("error", `添加 Java 失败: ${String(e)}`);
      return false;
    }
  },

  removeCustomJava: async (path) => {
    try {
      await api.removeCustomJava(path);
      await get().refreshEnvironment();
      get().pushToast("info", "已移除自定义 Java 记录");
      return true;
    } catch (e) {
      get().pushToast("error", `移除 Java 记录失败: ${String(e)}`);
      return false;
    }
  },

  setDownloadMirror: async (mirror) => {
    try {
      const config = await api.setDownloadMirror(mirror);
      set({ config });
      get().pushToast(
        "success",
        mirror === "bmclapi" ? "已切换至 BMCLAPI 国内加速镜像源" : "已切换至官方源",
      );
      return true;
    } catch (e) {
      get().pushToast("error", `切换下载源失败: ${String(e)}`);
      return false;
    }
  },

  setCurseforgeApiKey: async (apiKey) => {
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
      const msg = String(e);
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
      get().pushToast("error", `重命名失败: ${String(e)}`);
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
      get().pushToast("error", `删除版本失败: ${String(e)}`);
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
      get().pushToast("error", `移除组件失败: ${String(e)}`);
      return false;
    }
  },

  linkVersionModsAsPreset: async (version) => {
    const dirOk = await get().setGameDir(version.modsDir);
    if (!dirOk) return false;

    const existing = get().presets.find(
      (p) => p.name.toLowerCase() === version.id.toLowerCase(),
    );
    if (existing) {
      await get().selectPreset(existing.id);
      set({ activeView: "preset" });
      get().pushToast("info", `已切换至关联预设「${existing.name}」并绑定该版本 mods 目录`);
      return true;
    }

    const scanOk = await get().scanCurrentGameDir(version.modsDir, version.id);
    if (scanOk) {
      const created = get().presets.find(
        (p) => p.name.toLowerCase() === version.id.toLowerCase(),
      );
      const versionLoader =
        version.addons.find((a) =>
          ["neoforge", "forge", "fabric", "quilt"].includes(a.kind.toLowerCase()),
        )?.kind.toLowerCase() ?? "mixed";
      if (
        created &&
        (created.mcVersion !== version.mcVersion || created.loader !== versionLoader)
      ) {
        await get().updatePreset({
          id: created.id,
          name: created.name,
          description: created.description || `绑定自游戏版本 ${version.id} (MC ${version.mcVersion})`,
          mcVersion: version.mcVersion || created.mcVersion,
          loader: versionLoader,
          accentColor: created.accentColor,
        });
      }
      set({ activeView: "preset" });
    }
    return scanOk;
  },

  refreshAll: async (preferPresetId) => {
    const [config, presets, libraryMods] = await Promise.all([
      api.getConfig(),
      api.listPresets(),
      api.listLibraryMods(),
    ]);
    applyThemeClass(config.theme);
    const currentId = preferPresetId !== undefined ? preferPresetId : get().selectedPresetId;
    const validId =
      (currentId && presets.some((p) => p.id === currentId)
        ? currentId
        : config.activePresetId && presets.some((p) => p.id === config.activePresetId)
          ? config.activePresetId
          : presets[0]?.id) ?? null;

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
      get().pushToast("error", `加载预设失败: ${String(e)}`);
    }
  },

  toggleTheme: async () => {
    const prevTheme = get().config?.theme ?? "dark";
    const next = prevTheme === "light" ? "dark" : "light";
    applyThemeClass(next);
    try {
      const config = await api.setTheme(next);
      set({ config });
    } catch (e) {
      applyThemeClass(prevTheme);
      get().pushToast("error", `切换主题失败: ${String(e)}`);
    }
  },

  setGameDir: async (path) => {
    try {
      const config = await api.setGameModsDir(path);
      set({ config });
      await get().refreshSyncStatus();
      get().pushToast("success", "已绑定游戏 mods 目录");
      return true;
    } catch (e) {
      get().pushToast("error", `绑定游戏目录失败: ${String(e)}`);
      return false;
    }
  },

  setDisabledMode: async (mode) => {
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
      get().pushToast("error", `切换同步策略失败: ${String(e)}`);
      return false;
    }
  },

  scanCurrentGameDir: async (path, createPresetName) => {
    try {
      const res = await api.scanGameDir(path, createPresetName);
      set({ progress: null });
      await get().refreshAll(res.presetId ?? undefined);
      get().pushToast(
        "success",
        `扫描完成：发现 ${res.totalFound} 个模组（新增 ${res.importedNew}，复用 ${res.reusedExisting}）`,
      );
      return true;
    } catch (e) {
      set({ progress: null });
      get().pushToast("error", `扫描目录失败: ${String(e)}`);
      return false;
    }
  },

  createPreset: async (input) => {
    try {
      const created = await api.createPreset(input);
      await get().refreshAll(created.id);
      set({ activeView: "preset" });
      get().pushToast("success", `已创建预设「${created.name}」`);
      return created;
    } catch (e) {
      get().pushToast("error", `创建预设失败: ${String(e)}`);
      return null;
    }
  },

  updatePreset: async (input) => {
    try {
      await api.updatePreset(input);
      await get().refreshAll(input.id);
      get().pushToast("success", `已更新预设「${input.name}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `更新预设失败: ${String(e)}`);
      return false;
    }
  },

  deletePreset: async (presetId) => {
    const target = get().presets.find((p) => p.id === presetId);
    try {
      await api.deletePreset(presetId);
      await get().refreshAll(null);
      get().pushToast("info", `已删除预设「${target?.name ?? ""}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `删除预设失败: ${String(e)}`);
      return false;
    }
  },

  clonePreset: async (sourceId, newName) => {
    try {
      const cloned = await api.clonePreset(sourceId, newName);
      await get().refreshAll(cloned.id);
      set({ activeView: "preset" });
      get().pushToast("success", `已克隆预设「${cloned.name}」`);
      return true;
    } catch (e) {
      get().pushToast("error", `克隆预设失败: ${String(e)}`);
      return false;
    }
  },

  importJars: async (paths, targetPresetId) => {
    if (paths.length === 0) return;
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
      get().pushToast("error", `导入失败: ${String(e)}`);
    }
  },

  addLibraryMods: async (presetId, hashes) => {
    if (hashes.length === 0) return false;
    try {
      const count = await api.addLibraryModsToPreset(presetId, hashes);
      await get().refreshAll(presetId);
      get().pushToast("success", `已向当前预设添加 ${count} 个模组`);
      return true;
    } catch (e) {
      get().pushToast("error", `添加模组失败: ${String(e)}`);
      return false;
    }
  },

  setModsEnabled: async (presetId, hashes, enabled) => {
    if (hashes.length === 0) return false;
    try {
      await api.setPresetModsEnabled(presetId, hashes, enabled);
      await get().refreshAll(presetId);
      const sel = get().selectedMod;
      if (sel && hashes.includes(sel.hash)) {
        set({ selectedPresetModEnabled: enabled });
      }
      return true;
    } catch (e) {
      get().pushToast("error", `更新模组状态失败: ${String(e)}`);
      return false;
    }
  },

  removeModsFromPreset: async (presetId, hashes) => {
    if (hashes.length === 0) return false;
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
      get().pushToast("error", `移除模组失败: ${String(e)}`);
      return false;
    }
  },

  deleteLibraryMods: async (hashes) => {
    if (hashes.length === 0) return false;
    try {
      const res = await api.deleteLibraryMods(hashes);
      set({ selectedMod: null });
      await get().refreshAll();
      get().pushToast("info", `已彻底删除 ${res.removedMods} 个模组`);
      return true;
    } catch (e) {
      get().pushToast("error", `删除仓库模组失败: ${String(e)}`);
      return false;
    }
  },

  gcOrphans: async () => {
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
      get().pushToast("error", `清理仓库失败: ${String(e)}`);
      return false;
    }
  },

  refreshSyncStatus: async (presetId) => {
    const reqId = ++refreshSyncReqId;
    const pid = presetId ?? get().selectedPresetId;
    const gameDir = get().config?.gameModsDir;
    if (!pid || !gameDir) {
      set({ syncPreview: null });
      return null;
    }
    try {
      const preview = await api.previewSwitchPreset(pid);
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

  applyPresetNow: async (presetId) => {
    try {
      const res = await api.applyPreset(presetId);
      await get().refreshAll(presetId);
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
      get().pushToast("error", `应用预设失败: ${String(e)}`);
      return false;
    }
  },

  openImportPreview: async (zipPath) => {
    try {
      const preview = await api.previewImportZip(zipPath);
      set({ pendingImportPreview: preview });
    } catch (e) {
      get().pushToast("error", `无法解析分享包: ${String(e)}`);
    }
  },

  clearImportPreview: () => set({ pendingImportPreview: null }),

  confirmImportZip: async (zipPath, customName) => {
    try {
      const res = await api.confirmImportZip(zipPath, customName);
      set({ progress: null, pendingImportPreview: null, activeView: "preset" });
      await get().refreshAll(res.preset.id);
      get().pushToast(
        "success",
        `已导入预设「${res.preset.name}」（新增 ${res.importedNew}，复用 ${res.reusedExisting}，耗时 ${res.elapsedMs}ms）`,
      );
      return true;
    } catch (e) {
      set({ progress: null });
      get().pushToast("error", `导入预设失败: ${String(e)}`);
      return false;
    }
  },

  loadLaunchProfile: async () => {
    try {
      const [launchProfile, runningGames] = await Promise.all([
        api.getLaunchProfile(),
        api.listRunningGames(),
      ]);
      set({
        launchProfile,
        runningGames: runningGames.filter((g) => !exitedInstanceIds.has(g.instanceId)),
      });
    } catch {
      // ignore on boot
    }
  },

  saveLaunchProfile: async (profile) => {
    try {
      const saved = await api.saveLaunchProfile(profile);
      set({ launchProfile: saved });
      get().pushToast(
        "success",
        `已保存启动配置（玩家：${saved.playerName}，内存：${saved.maxMemoryMb} MB）`,
      );
    } catch (e) {
      get().pushToast("error", `保存启动配置失败: ${String(e)}`);
    }
  },

  launchGameVersion: async (req) => {
    if (get().launchingVersionId) {
      get().pushToast("info", "已有版本正在准备启动，请稍候...");
      return;
    }
    set({ launchingVersionId: req.versionId, showConsole: true });
    try {
      const info = await api.launchGame(req);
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
        };
      });

      if (!alreadyExited) {
        get().pushToast(
          "success",
          `已启动 ${info.versionId}（PID ${info.pid}），等待游戏窗口加载...`,
        );
      }
      if (req.syncPresetId) {
        await get().refreshAll(req.syncPresetId);
      }
    } catch (e) {
      set({ progress: null, launchingVersionId: null });
      get().pushToast("error", `启动失败: ${String(e)}`);
    }
  },

  stopRunningGame: async (instanceId) => {
    try {
      await api.stopRunningGame(instanceId);
      get().pushToast("info", "已发送终止信号给游戏进程");
    } catch (e) {
      get().pushToast("error", String(e));
    }
  },

  appendGameLog: (evt) => {
    set((s) => ({
      gameLogs: [...s.gameLogs.slice(-599), { ...evt, seq: nextLogSeq++ }],
    }));
  },

  appendGameLogs: (evts) => {
    if (evts.length === 0) return;
    set((s) => {
      const stamped: GameLogEntry[] = evts.map((evt) => ({ ...evt, seq: nextLogSeq++ }));
      const combined = s.gameLogs.concat(stamped);
      return {
        gameLogs: combined.length > 600 ? combined.slice(-600) : combined,
      };
    });
  },

  handleGameExit: (evt) => {
    recordExitedInstance(evt.instanceId);
    set((s) => ({
      runningGames: s.runningGames.filter((g) => g.instanceId !== evt.instanceId),
      showConsole: evt.crashed ? true : s.showConsole,
      gameLogs: [
        ...s.gameLogs.slice(-599),
        {
          instanceId: evt.instanceId,
          versionId: evt.versionId,
          stream: evt.crashed ? "stderr" : "system",
          line: `[CraftShelf] ${evt.message}`,
          seq: nextLogSeq++,
        },
      ],
    }));
    get().pushToast(evt.crashed ? "error" : "info", evt.message);
  },

  clearGameLogs: () => set({ gameLogs: [] }),
  setShowConsole: (showConsole) => set({ showConsole }),
}));
