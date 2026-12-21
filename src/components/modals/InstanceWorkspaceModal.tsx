import {
  AlertTriangle,
  Archive,
  ChevronDown,
  ChevronRight,
  Database,
  FileCode2,
  FolderOpen,
  Globe2,
  History,
  Image as ImageIcon,
  LayoutGrid,
  List,
  Loader2,
  Paintbrush,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  Sparkles,
  ToggleLeft,
  ToggleRight,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { backupWorldToVault } from "../../api/saveVault";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { tSaveVault } from "../../i18n/domains/saveVault";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type {
  InstalledVersion,
  InstanceAssetItem,
  InstanceAssetKind,
  InstanceConfigEntry,
  InstanceFileInfo,
  WorldSaveDetailed,
} from "../../types";
import {
  formatBytes,
  formatDateTime,
  joinPath,
  normalizePathForCompare,
} from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";
import { AssetUpdatesPanel } from "./AssetUpdatesPanel";

export type WorkspaceTab =
  | "shaderpacks"
  | "resourcepacks"
  | "datapacks"
  | "saves"
  | "configs"
  | "screenshots";

interface InstanceWorkspaceModalProps {
  version: InstalledVersion;
  initialTab?: WorkspaceTab;
  onClose: () => void;
  onAssetsChanged?: () => void;
}

const TAB_ITEMS: Array<{ id: WorkspaceTab; label: string; icon: typeof Sparkles }> = [
  { id: "shaderpacks", label: "光影包", icon: Sparkles },
  { id: "resourcepacks", label: "材质包", icon: Paintbrush },
  { id: "datapacks", label: "数据包", icon: Database },
  { id: "saves", label: "世界存档", icon: Globe2 },
  { id: "configs", label: "模组配置", icon: FileCode2 },
  { id: "screenshots", label: "截图画廊", icon: ImageIcon },
];

function flattenConfigFiles(entries: InstanceConfigEntry[]): InstanceConfigEntry[] {
  const out: InstanceConfigEntry[] = [];
  const visit = (nodes: InstanceConfigEntry[]) => {
    for (const node of nodes) {
      if (node.isDir) {
        visit(node.children);
      } else {
        out.push(node);
      }
    }
  };
  visit(entries);
  return out.sort((a, b) => a.relPath.localeCompare(b.relPath));
}

function getAssetDisplayName(fileName: string, enabled: boolean): string {
  if (!enabled && fileName.endsWith(".disabled")) {
    return fileName.slice(0, -".disabled".length);
  }
  return fileName;
}

function formatError(err: unknown): string {
  return typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
}

export function InstanceWorkspaceModal({
  version,
  initialTab = "shaderpacks",
  onClose,
  onAssetsChanged,
}: InstanceWorkspaceModalProps) {
  const runningGames = useAppStore((s) => s.runningGames);
  const { locale } = useTranslation();
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<WorkspaceTab>(initialTab);
  const [resolvedGameDir, setResolvedGameDir] = useState<string>(
    version.isIsolated ? version.versionDir : version.rootPath,
  );
  const [resolvedIsolated, setResolvedIsolated] = useState<boolean>(version.isIsolated);
  const [sharedWarning, setSharedWarning] = useState<string | null>(
    version.isIsolated
      ? null
      : "当前游戏目录由多个版本共享，修改会影响所有使用该目录的版本。",
  );

  // Asset lists (shaderpacks / resourcepacks / datapacks) bound to target context
  type ManageableAssetKind = Exclude<InstanceAssetKind, "screenshots">;
  const [assetState, setAssetState] = useState<{
    kind: ManageableAssetKind;
    saveName: string | null;
    items: InstanceAssetItem[];
  } | null>(null);
  const [assetsLoading, setAssetsLoading] = useState(false);
  const [assetError, setAssetError] = useState<string | null>(null);
  const [assetQuery, setAssetQuery] = useState("");
  const [selectedDatapackWorld, setSelectedDatapackWorld] = useState<string>("");
  const [confirmDeleteAsset, setConfirmDeleteAsset] = useState<{
    kind: ManageableAssetKind;
    saveName: string | null;
    item: InstanceAssetItem;
  } | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);

  // World saves & backups
  const [worlds, setWorlds] = useState<WorldSaveDetailed[]>([]);
  const [worldsLoading, setWorldsLoading] = useState(false);
  const [worldsError, setWorldsError] = useState<string | null>(null);
  const [expandedWorld, setExpandedWorld] = useState<string | null>(null);
  const [worldBackups, setWorldBackups] = useState<Record<string, InstanceFileInfo[]>>({});
  const [backupsLoadingWorld, setBackupsLoadingWorld] = useState<string | null>(null);
  const [deleteWorldTarget, setDeleteWorldTarget] = useState<WorldSaveDetailed | null>(null);
  const [deleteBackupFirst, setDeleteBackupFirst] = useState(true);
  const [restoreTarget, setRestoreTarget] = useState<{
    saveName: string;
    backup: InstanceFileInfo;
  } | null>(null);

  // Config editor
  const [configEntries, setConfigEntries] = useState<InstanceConfigEntry[]>([]);
  const [configsLoading, setConfigsLoading] = useState(false);
  const [configsError, setConfigsError] = useState<string | null>(null);
  const [configQuery, setConfigQuery] = useState("");
  const [selectedConfigPath, setSelectedConfigPath] = useState<string | null>(null);
  const [configOriginal, setConfigOriginal] = useState("");
  const [configDraft, setConfigDraft] = useState("");
  const [configContentLoading, setConfigContentLoading] = useState(false);
  const [configContentError, setConfigContentError] = useState<string | null>(null);
  const [configSaving, setConfigSaving] = useState(false);
  const [pendingDiscardAction, setPendingDiscardAction] = useState<(() => void) | null>(null);

  // Screenshots
  const [screenshots, setScreenshots] = useState<InstanceFileInfo[]>([]);
  const [screenshotsLoading, setScreenshotsLoading] = useState(false);
  const [screenshotsError, setScreenshotsError] = useState<string | null>(null);
  const [screenshotQuery, setScreenshotQuery] = useState("");
  const [screenshotLayout, setScreenshotLayout] = useState<"grid" | "list">("grid");
  const [confirmDeleteShot, setConfirmDeleteShot] = useState<InstanceFileInfo | null>(null);

  const assetReqId = useRef(0);
  const worldsReqId = useRef(0);
  const backupsReqId = useRef(0);
  const configsReqId = useRef(0);
  const configReadReqId = useRef(0);
  const shotsReqId = useRef(0);

  const activeAssetKind: ManageableAssetKind | null =
    tab === "shaderpacks" || tab === "resourcepacks" || tab === "datapacks" ? tab : null;
  const activeAssetSaveName: string | null =
    tab === "datapacks" ? selectedDatapackWorld || null : null;
  const activeAssetContextRef = useRef<{
    kind: ManageableAssetKind | null;
    saveName: string | null;
  }>({ kind: activeAssetKind, saveName: activeAssetSaveName });
  activeAssetContextRef.current = { kind: activeAssetKind, saveName: activeAssetSaveName };

  const configDirty =
    selectedConfigPath !== null && !configContentLoading && configDraft !== configOriginal;
  const anyBusy = busyKey !== null || configSaving;

  const runningConflicts = useMemo(
    () =>
      runningGames.filter(
        (g) => normalizePathForCompare(g.gameDir) === normalizePathForCompare(resolvedGameDir),
      ),
    [runningGames, resolvedGameDir],
  );
  const isGameDirRunning = runningConflicts.length > 0;

  const applyListingMeta = useCallback(
    (meta: { gameDir: string; isIsolated: boolean; warning: string | null }) => {
      setResolvedGameDir(meta.gameDir);
      setResolvedIsolated(meta.isIsolated);
      setSharedWarning(meta.warning);
    },
    [],
  );

  const requestClose = useCallback(() => {
    if (anyBusy) return;
    if (configDirty) {
      setPendingDiscardAction(() => onClose);
      return;
    }
    onClose();
  }, [anyBusy, configDirty, onClose]);

  useEscapeKey(() => {
    if (pendingDiscardAction) {
      setPendingDiscardAction(null);
      return;
    }
    if (restoreTarget) {
      setRestoreTarget(null);
      return;
    }
    if (deleteWorldTarget) {
      setDeleteWorldTarget(null);
      return;
    }
    if (confirmDeleteAsset) {
      setConfirmDeleteAsset(null);
      return;
    }
    if (confirmDeleteShot) {
      setConfirmDeleteShot(null);
      return;
    }
    requestClose();
  }, anyBusy);

  const loadAssets = useCallback(
    async (kind: ManageableAssetKind, saveName: string | null) => {
      const reqId = ++assetReqId.current;
      setAssetsLoading(true);
      setAssetError(null);
      setAssetState((prev) =>
        prev && prev.kind === kind && prev.saveName === saveName ? prev : null,
      );
      try {
        const res = await api.listInstanceAssets(version.versionDir, kind, saveName);
        if (
          reqId !== assetReqId.current ||
          activeAssetContextRef.current.kind !== kind ||
          activeAssetContextRef.current.saveName !== saveName
        ) {
          return;
        }
        applyListingMeta(res);
        setAssetState({ kind, saveName, items: res.items });
      } catch (e) {
        if (
          reqId !== assetReqId.current ||
          activeAssetContextRef.current.kind !== kind ||
          activeAssetContextRef.current.saveName !== saveName
        ) {
          return;
        }
        setAssetError(formatError(e));
        setAssetState({ kind, saveName, items: [] });
      } finally {
        if (reqId === assetReqId.current) setAssetsLoading(false);
      }
    },
    [version.versionDir, applyListingMeta],
  );

  const loadWorlds = useCallback(async () => {
    const reqId = ++worldsReqId.current;
    setWorldsLoading(true);
    setWorldsError(null);
    try {
      const res = await api.listWorldSavesDetailed(version.versionDir);
      if (reqId !== worldsReqId.current) return;
      applyListingMeta(res);
      setWorlds(res.items);
      setSelectedDatapackWorld((prev) =>
        prev && !res.items.some((w) => w.saveName === prev) ? "" : prev,
      );
    } catch (e) {
      if (reqId !== worldsReqId.current) return;
      setWorldsError(formatError(e));
      setWorlds([]);
    } finally {
      if (reqId === worldsReqId.current) setWorldsLoading(false);
    }
  }, [version.versionDir, applyListingMeta]);

  const loadBackups = useCallback(
    async (saveName: string) => {
      const reqId = ++backupsReqId.current;
      setBackupsLoadingWorld(saveName);
      try {
        const res = await api.listWorldSaveBackups(version.versionDir, saveName);
        if (reqId !== backupsReqId.current) return;
        applyListingMeta(res);
        setWorldBackups((prev) => ({ ...prev, [saveName]: res.items }));
      } catch (e) {
        if (reqId !== backupsReqId.current) return;
        pushToast("error", `读取备份列表失败: ${formatError(e)}`);
      } finally {
        if (reqId === backupsReqId.current) {
          setBackupsLoadingWorld((prev) => (prev === saveName ? null : prev));
        }
      }
    },
    [version.versionDir, applyListingMeta, pushToast],
  );

  const loadConfigs = useCallback(async () => {
    const reqId = ++configsReqId.current;
    setConfigsLoading(true);
    setConfigsError(null);
    try {
      const res = await api.listInstanceConfigs(version.versionDir);
      if (reqId !== configsReqId.current) return;
      applyListingMeta(res);
      setConfigEntries(res.items);
    } catch (e) {
      if (reqId !== configsReqId.current) return;
      setConfigsError(formatError(e));
      setConfigEntries([]);
    } finally {
      if (reqId === configsReqId.current) setConfigsLoading(false);
    }
  }, [version.versionDir, applyListingMeta]);

  const openConfigFile = useCallback(
    async (relPath: string) => {
      const reqId = ++configReadReqId.current;
      setSelectedConfigPath(relPath);
      setConfigContentLoading(true);
      setConfigContentError(null);
      try {
        const text = await api.readInstanceConfig(version.versionDir, relPath);
        if (reqId !== configReadReqId.current) return;
        setConfigOriginal(text);
        setConfigDraft(text);
      } catch (e) {
        if (reqId !== configReadReqId.current) return;
        setConfigOriginal("");
        setConfigDraft("");
        setConfigContentError(formatError(e));
      } finally {
        if (reqId === configReadReqId.current) setConfigContentLoading(false);
      }
    },
    [version.versionDir],
  );

  const loadScreenshots = useCallback(async () => {
    const reqId = ++shotsReqId.current;
    setScreenshotsLoading(true);
    setScreenshotsError(null);
    try {
      const res = await api.listInstanceScreenshots(version.versionDir);
      if (reqId !== shotsReqId.current) return;
      applyListingMeta(res);
      setScreenshots(res.items);
    } catch (e) {
      if (reqId !== shotsReqId.current) return;
      setScreenshotsError(formatError(e));
      setScreenshots([]);
    } finally {
      if (reqId === shotsReqId.current) setScreenshotsLoading(false);
    }
  }, [version.versionDir, applyListingMeta]);

  useEffect(() => {
    setConfirmDeleteAsset(null);
    setConfirmDeleteShot(null);
    setAssetQuery("");
    if (tab === "shaderpacks" || tab === "resourcepacks") {
      void loadAssets(tab, null);
    } else if (tab === "datapacks") {
      void loadWorlds();
    } else {
      assetReqId.current += 1;
      setAssetsLoading(false);
      if (tab === "saves") {
        void loadWorlds();
      } else if (tab === "configs") {
        void loadConfigs();
      } else if (tab === "screenshots") {
        void loadScreenshots();
      }
    }
  }, [tab, loadAssets, loadWorlds, loadConfigs, loadScreenshots]);

  useEffect(() => {
    if (tab !== "datapacks") return;
    setConfirmDeleteAsset(null);
    void loadAssets("datapacks", selectedDatapackWorld || null);
  }, [tab, selectedDatapackWorld, loadAssets]);

  const isGameDirRunningLive = useCallback(
    () =>
      useAppStore
        .getState()
        .runningGames.some(
          (g) => normalizePathForCompare(g.gameDir) === normalizePathForCompare(resolvedGameDir),
        ),
    [resolvedGameDir],
  );

  const handleToggleAsset = async (
    kind: ManageableAssetKind,
    saveName: string | null,
    item: InstanceAssetItem,
  ) => {
    if (
      activeAssetContextRef.current.kind !== kind ||
      activeAssetContextRef.current.saveName !== saveName
    ) {
      return;
    }
    if (kind === "datapacks" && saveName && isGameDirRunningLive()) {
      pushToast("error", "当前游戏正在运行中，已禁止修改世界级数据包，请先关闭游戏再操作");
      return;
    }
    setBusyKey(`toggle:${item.fileName}`);
    try {
      await api.toggleInstanceAsset(version.versionDir, kind, item.fileName, !item.enabled, saveName);
      pushToast(
        "success",
        `已${item.enabled ? "禁用" : "启用"}「${getAssetDisplayName(item.fileName, item.enabled)}」`,
      );
      if (
        activeAssetContextRef.current.kind === kind &&
        activeAssetContextRef.current.saveName === saveName
      ) {
        await loadAssets(kind, saveName);
      }
      onAssetsChanged?.();
    } catch (e) {
      pushToast("error", `切换状态失败: ${formatError(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const handleDeleteAsset = async (target: {
    kind: ManageableAssetKind;
    saveName: string | null;
    item: InstanceAssetItem;
  }) => {
    if (
      activeAssetContextRef.current.kind !== target.kind ||
      activeAssetContextRef.current.saveName !== target.saveName
    ) {
      setConfirmDeleteAsset(null);
      return;
    }
    if (target.kind === "datapacks" && target.saveName && isGameDirRunningLive()) {
      pushToast("error", "当前游戏正在运行中，已禁止删除世界级数据包，请先关闭游戏再操作");
      return;
    }
    setBusyKey(`delete:${target.item.fileName}`);
    try {
      await api.deleteInstanceAsset(
        version.versionDir,
        target.kind,
        target.item.fileName,
        target.saveName,
      );
      setConfirmDeleteAsset(null);
      pushToast("info", `已删除「${target.item.fileName}」`);
      if (
        activeAssetContextRef.current.kind === target.kind &&
        activeAssetContextRef.current.saveName === target.saveName
      ) {
        await loadAssets(target.kind, target.saveName);
      }
      onAssetsChanged?.();
    } catch (e) {
      pushToast("error", `删除失败: ${formatError(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const handleImportAssets = async (kind: ManageableAssetKind, saveName: string | null) => {
    if (
      activeAssetContextRef.current.kind !== kind ||
      activeAssetContextRef.current.saveName !== saveName
    ) {
      return;
    }
    if (kind === "datapacks" && saveName && isGameDirRunningLive()) {
      pushToast("error", "当前游戏正在运行中，已禁止导入世界级数据包，请先关闭游戏再操作");
      return;
    }
    try {
      const files = await api.pickAssetFiles(kind);
      if (files.length === 0) return;
      if (
        activeAssetContextRef.current.kind !== kind ||
        activeAssetContextRef.current.saveName !== saveName
      ) {
        return;
      }
      if (kind === "datapacks" && saveName && isGameDirRunningLive()) {
        pushToast("error", "当前游戏正在运行中，已禁止导入世界级数据包，请先关闭游戏再操作");
        return;
      }
      setBusyKey("import");
      const imported = await api.importInstanceAssets(version.versionDir, kind, files, saveName);
      pushToast("success", `成功导入 ${imported.length} 个文件`);
      if (
        activeAssetContextRef.current.kind === kind &&
        activeAssetContextRef.current.saveName === saveName
      ) {
        await loadAssets(kind, saveName);
      }
      onAssetsChanged?.();
    } catch (e) {
      pushToast("error", `导入失败: ${formatError(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const handleBackupWorld = async (saveName: string) => {
    setBusyKey(`backup:${saveName}`);
    try {
      const info = await api.backupWorldSave(version.versionDir, saveName);
      pushToast("success", `已备份存档「${saveName}」(${formatBytes(info.size)})`);
      await loadWorlds();
      if (expandedWorld === saveName) {
        await loadBackups(saveName);
      }
    } catch (e) {
      pushToast("error", `备份存档失败: ${formatError(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const handleBackupWorldToVault = async (saveName: string) => {
    setBusyKey(`vault:${saveName}`);
    try {
      const backup = await backupWorldToVault(version.versionDir, saveName, version.id, null);
      pushToast(
        "success",
        tSaveVault(locale, "backedUpToVault", {
          world: saveName,
          size: formatBytes(backup.size),
        }),
      );
    } catch (e) {
      pushToast(
        "error",
        tSaveVault(locale, "backupToVaultFailed", { error: formatError(e) }),
      );
    } finally {
      setBusyKey(null);
    }
  };

  const handleToggleExpandWorld = (saveName: string) => {
    if (expandedWorld === saveName) {
      setExpandedWorld(null);
      return;
    }
    setExpandedWorld(saveName);
    void loadBackups(saveName);
  };

  const handleConfirmRestore = async () => {
    if (!restoreTarget) return;
    const { saveName, backup } = restoreTarget;
    setBusyKey(`restore:${saveName}`);
    try {
      await api.restoreWorldSaveBackup(version.versionDir, saveName, backup.fileName);
      setRestoreTarget(null);
      pushToast("success", `已从备份「${backup.fileName}」还原存档「${saveName}」`);
      await loadWorlds();
      await loadBackups(saveName);
      onAssetsChanged?.();
    } catch (e) {
      pushToast("error", `还原存档失败: ${formatError(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const handleConfirmDeleteWorld = async () => {
    if (!deleteWorldTarget) return;
    const target = deleteWorldTarget;
    setBusyKey(`delete-world:${target.saveName}`);
    try {
      const res = await api.deleteWorldSave(
        version.versionDir,
        target.saveName,
        deleteBackupFirst,
      );
      setDeleteWorldTarget(null);
      if (expandedWorld === target.saveName) setExpandedWorld(null);
      pushToast(
        "info",
        res.backup
          ? `已先备份（${res.backup.fileName}）并删除存档「${res.saveName}」`
          : `已删除存档「${res.saveName}」`,
      );
      await loadWorlds();
      onAssetsChanged?.();
    } catch (e) {
      pushToast("error", `删除存档失败: ${formatError(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const handleSaveConfig = async () => {
    if (
      !selectedConfigPath ||
      !configDirty ||
      configSaving ||
      configContentLoading ||
      Boolean(configContentError)
    ) {
      return;
    }
    setConfigSaving(true);
    try {
      await api.saveInstanceConfig(version.versionDir, selectedConfigPath, configDraft);
      setConfigOriginal(configDraft);
      pushToast("success", `已保存「${selectedConfigPath}」（已自动生成 .bak 备份）`);
      await loadConfigs();
    } catch (e) {
      pushToast("error", `保存配置失败: ${formatError(e)}`);
    } finally {
      setConfigSaving(false);
    }
  };

  const handleSelectConfig = (relPath: string) => {
    if (configSaving || relPath === selectedConfigPath) return;
    const run = () => {
      void openConfigFile(relPath);
    };
    if (configDirty) {
      setPendingDiscardAction(() => run);
      return;
    }
    run();
  };

  const handleTabChange = (next: WorkspaceTab) => {
    if (anyBusy || next === tab) return;
    const run = () => setTab(next);
    if (tab === "configs" && configDirty) {
      setPendingDiscardAction(() => run);
      return;
    }
    run();
  };

  const handleDeleteScreenshot = async (item: InstanceFileInfo) => {
    setBusyKey(`shot:${item.fileName}`);
    try {
      await api.deleteInstanceAsset(version.versionDir, "screenshots", item.fileName, null);
      setConfirmDeleteShot(null);
      pushToast("info", `已删除截图「${item.fileName}」`);
      await loadScreenshots();
    } catch (e) {
      pushToast("error", `删除截图失败: ${formatError(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const openPath = (path: string) => {
    void api
      .openFolderInExplorer(path)
      .catch((e) => pushToast("error", `打开路径失败: ${formatError(e)}`));
  };

  const flatConfigs = useMemo(() => flattenConfigFiles(configEntries), [configEntries]);
  const filteredConfigs = useMemo(() => {
    const q = configQuery.trim().toLowerCase();
    if (!q) return flatConfigs;
    return flatConfigs.filter((c) => c.relPath.toLowerCase().includes(q));
  }, [flatConfigs, configQuery]);

  const filteredScreenshots = useMemo(() => {
    const q = screenshotQuery.trim().toLowerCase();
    if (!q) return screenshots;
    return screenshots.filter((s) => s.fileName.toLowerCase().includes(q));
  }, [screenshots, screenshotQuery]);

  const renderAssetTab = (kind: ManageableAssetKind) => {
    const isDatapack = kind === "datapacks";
    const expectedSaveName = isDatapack ? selectedDatapackWorld || null : null;
    const contextMatches =
      assetState !== null &&
      assetState.kind === kind &&
      assetState.saveName === expectedSaveName;
    const currentAssets = contextMatches ? assetState.items : [];
    const normalizedQuery = assetQuery.trim().toLowerCase();
    const filteredAssets = normalizedQuery
      ? currentAssets.filter((a) => a.fileName.toLowerCase().includes(normalizedQuery))
      : currentAssets;
    const isWorldDatapackLocked = isDatapack && Boolean(expectedSaveName) && isGameDirRunning;
    const targetFolder =
      isDatapack && expectedSaveName
        ? joinPath(resolvedGameDir, "saves", expectedSaveName, "datapacks")
        : joinPath(resolvedGameDir, kind);
    const kindLabel =
      kind === "shaderpacks" ? "光影包" : kind === "resourcepacks" ? "材质包" : "数据包";

    return (
      <div className="flex flex-col h-full min-h-0 gap-3">
        {isWorldDatapackLocked && (
          <div
            role="alert"
            className="shrink-0 rounded-[var(--radius-lg)] border border-rose-500/35 bg-rose-500/10 px-3.5 py-2.5 flex items-start gap-2.5 text-xs text-rose-700 dark:text-rose-300"
          >
            <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
            <div>
              <strong>当前游戏目录正在运行中</strong>
              （{runningConflicts.map((g) => `${g.versionId} PID ${g.pid}`).join("、")}）。
              为防止存档损坏，已禁用对世界级数据包的导入、启用/禁用与删除操作，请先关闭游戏再操作。
            </div>
          </div>
        )}

        <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
          <div className="flex flex-wrap items-center gap-2 min-w-0 flex-1">
            {isDatapack && (
              <select
                aria-label="数据包作用范围"
                value={selectedDatapackWorld}
                disabled={anyBusy}
                onChange={(e) => {
                  if (anyBusy) return;
                  setConfirmDeleteAsset(null);
                  setSelectedDatapackWorld(e.target.value);
                }}
                className="input h-8 w-auto max-w-[220px] text-xs bg-[var(--bg-surface)] disabled:opacity-60"
              >
                <option value="">全局 datapacks/</option>
                {worlds.map((w) => (
                  <option key={w.saveName} value={w.saveName}>
                    存档：{w.saveName}
                  </option>
                ))}
              </select>
            )}
            <div className="relative min-w-[160px] flex-1 max-w-xs">
              <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                type="search"
                value={assetQuery}
                onChange={(e) => setAssetQuery(e.target.value)}
                placeholder={`筛选${kindLabel}文件名...`}
                className="input h-8 pl-8 text-xs bg-[var(--bg-surface)]"
              />
            </div>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              disabled={assetsLoading || anyBusy}
              onClick={() => void loadAssets(kind, expectedSaveName)}
              className="btn btn-sm btn-ghost"
            >
              <RefreshCw className={assetsLoading ? "animate-spin" : ""} />
              刷新
            </button>
            <button
              type="button"
              onClick={() => openPath(targetFolder)}
              className="btn btn-sm btn-secondary"
            >
              <FolderOpen />
              打开目录
            </button>
            <button
              type="button"
              disabled={anyBusy || isWorldDatapackLocked || !contextMatches}
              onClick={() => void handleImportAssets(kind, expectedSaveName)}
              className="btn btn-sm btn-primary"
            >
              {busyKey === "import" ? <Loader2 className="animate-spin" /> : <Upload />}
              导入{kindLabel}
            </button>
          </div>
        </div>

        <AssetUpdatesPanel
          gameDir={resolvedGameDir}
          kind={kind}
          saveName={expectedSaveName}
          mcVersion={version.mcVersion || null}
          isGameRunning={isGameDirRunning}
          onUpdated={() => {
            void loadAssets(kind, expectedSaveName);
            onAssetsChanged?.();
          }}
        />

        <div className="flex-1 min-h-0 overflow-y-auto rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)]">
          {assetsLoading || !contextMatches ? (
            <div className="h-full min-h-[180px] flex items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
              <Loader2 className="w-4 h-4 animate-spin text-[var(--accent)]" />
              正在读取{kindLabel}列表...
            </div>
          ) : assetError ? (
            <div className="h-full min-h-[180px] flex flex-col items-center justify-center gap-2 p-6 text-center text-xs text-[var(--danger)]">
              <AlertTriangle className="w-5 h-5" />
              <span>{assetError}</span>
            </div>
          ) : filteredAssets.length === 0 ? (
            <div className="h-full min-h-[180px] flex flex-col items-center justify-center gap-2 p-6 text-center text-xs text-[var(--text-muted)]">
              <p>
                {currentAssets.length === 0
                  ? isDatapack && expectedSaveName
                    ? `存档「${expectedSaveName}」下暂无数据包`
                    : `当前目录暂无${kindLabel}`
                  : `没有匹配「${assetQuery.trim()}」的${kindLabel}`}
              </p>
              {currentAssets.length === 0 && (
                <button
                  type="button"
                  disabled={anyBusy || isWorldDatapackLocked}
                  onClick={() => void handleImportAssets(kind, expectedSaveName)}
                  className="btn btn-sm btn-soft mt-1"
                >
                  <Upload />
                  选择本地文件导入
                </button>
              )}
            </div>
          ) : (
            <div className="divide-y divide-[var(--border-subtle)]">
              {filteredAssets.map((item) => {
                const displayName = getAssetDisplayName(item.fileName, item.enabled);
                const isConfirming =
                  confirmDeleteAsset !== null &&
                  confirmDeleteAsset.kind === kind &&
                  confirmDeleteAsset.saveName === expectedSaveName &&
                  confirmDeleteAsset.item.fileName === item.fileName;
                const rowBusy =
                  busyKey === `toggle:${item.fileName}` || busyKey === `delete:${item.fileName}`;
                return (
                  <div
                    key={`${kind}:${expectedSaveName ?? ""}:${item.fileName}`}
                    className={`px-4 py-2.5 flex items-center justify-between gap-3 transition-colors ${
                      item.enabled ? "hover:bg-[var(--bg-hover)]/45" : "opacity-75 bg-[var(--bg-elevated)]/30"
                    }`}
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2 min-w-0">
                        <span
                          title={item.fileName}
                          className={`text-xs font-medium truncate ${
                            item.enabled ? "text-[var(--text-primary)]" : "text-[var(--text-muted)] line-through"
                          }`}
                        >
                          {displayName}
                        </span>
                        {item.isDir && <span className="badge text-[10px]">文件夹</span>}
                        {!item.enabled && (
                          <span className="badge badge-warning text-[10px]">已禁用</span>
                        )}
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--text-muted)] tabular-nums">
                        {formatBytes(item.size)} · {formatDateTime(item.modifiedAt)}
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5 shrink-0">
                      {isConfirming ? (
                        <>
                          <span className="text-[11px] text-[var(--danger)] mr-1">确认删除？</span>
                          <button
                            type="button"
                            disabled={rowBusy}
                            onClick={() => setConfirmDeleteAsset(null)}
                            className="btn btn-sm btn-ghost"
                          >
                            取消
                          </button>
                          <button
                            type="button"
                            disabled={rowBusy || anyBusy || isWorldDatapackLocked}
                            onClick={() => void handleDeleteAsset(confirmDeleteAsset)}
                            className="btn btn-sm btn-danger"
                          >
                            {rowBusy ? <Loader2 className="animate-spin" /> : "删除"}
                          </button>
                        </>
                      ) : (
                        <>
                          <Tooltip
                            content={
                              isWorldDatapackLocked
                                ? "游戏正在运行中，已禁用修改世界级数据包"
                                : item.enabled
                                  ? "禁用此项（添加 .disabled 后缀）"
                                  : "启用此项"
                            }
                          >
                            <span className="inline-flex">
                              <button
                                type="button"
                                disabled={rowBusy || anyBusy || isWorldDatapackLocked}
                                onClick={() => void handleToggleAsset(kind, expectedSaveName, item)}
                                className={`btn btn-sm ${item.enabled ? "btn-soft" : "btn-secondary"}`}
                              >
                                {item.enabled ? <ToggleRight /> : <ToggleLeft />}
                                {item.enabled ? "已启用" : "已禁用"}
                              </button>
                            </span>
                          </Tooltip>
                          <Tooltip
                            content={
                              isWorldDatapackLocked
                                ? "游戏正在运行中，已禁用删除世界级数据包"
                                : "删除文件"
                            }
                          >
                            <span className="inline-flex">
                              <button
                                type="button"
                                aria-label={`删除 ${item.fileName}`}
                                disabled={rowBusy || anyBusy || isWorldDatapackLocked}
                                onClick={() =>
                                  setConfirmDeleteAsset({ kind, saveName: expectedSaveName, item })
                                }
                                className="btn-icon btn-icon-sm hover:text-[var(--danger)]"
                              >
                                <Trash2 />
                              </button>
                            </span>
                          </Tooltip>
                        </>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    );
  };

  const renderSavesTab = () => (
    <div className="flex flex-col h-full min-h-0 gap-3">
      {isGameDirRunning && (
        <div
          role="alert"
          className="shrink-0 rounded-[var(--radius-lg)] border border-rose-500/35 bg-rose-500/10 px-3.5 py-2.5 flex items-start gap-2.5 text-xs text-rose-700 dark:text-rose-300"
        >
          <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
          <div>
            <strong>当前游戏目录正在运行中</strong>
            （{runningConflicts.map((g) => `${g.versionId} PID ${g.pid}`).join("、")}）。
            为防止存档损坏，已禁用「还原备份」和「删除存档」等破坏性操作，请先关闭游戏再操作。
          </div>
        </div>
      )}

      <div className="flex items-center justify-between gap-2 shrink-0">
        <span className="text-xs text-[var(--text-muted)]">
          共 <span className="tabular-nums font-medium text-[var(--text-primary)]">{worlds.length}</span> 个世界存档 · 备份保存至 <code className="text-[11px]">craftshelf_backups/saves</code>
        </span>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={worldsLoading || anyBusy}
            onClick={() => void loadWorlds()}
            className="btn btn-sm btn-ghost"
          >
            <RefreshCw className={worldsLoading ? "animate-spin" : ""} />
            刷新
          </button>
          <button
            type="button"
            onClick={() => openPath(joinPath(resolvedGameDir, "saves"))}
            className="btn btn-sm btn-secondary"
          >
            <FolderOpen />
            打开存档目录
          </button>
        </div>
      </div>

      <div className="flex-1 min-h-0 overflow-y-auto rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)]">
        {worldsLoading ? (
          <div className="h-full min-h-[180px] flex items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
            <Loader2 className="w-4 h-4 animate-spin text-[var(--accent)]" />
            正在扫描存档大小与备份记录...
          </div>
        ) : worldsError ? (
          <div className="h-full min-h-[180px] flex flex-col items-center justify-center gap-2 p-6 text-center text-xs text-[var(--danger)]">
            <AlertTriangle className="w-5 h-5" />
            <span>{worldsError}</span>
          </div>
        ) : worlds.length === 0 ? (
          <div className="h-full min-h-[180px] flex items-center justify-center text-xs text-[var(--text-muted)]">
            当前实例还没有世界存档
          </div>
        ) : (
          <div className="divide-y divide-[var(--border-subtle)]">
            {worlds.map((world) => {
              const isExpanded = expandedWorld === world.saveName;
              const backups = worldBackups[world.saveName] ?? [];
              const loadingThisBackups = backupsLoadingWorld === world.saveName;
              const backingUpThis = busyKey === `backup:${world.saveName}`;
              const backingUpVaultThis = busyKey === `vault:${world.saveName}`;

              return (
                <div key={world.saveName} className="bg-[var(--bg-surface)]">
                  <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-3 hover:bg-[var(--bg-hover)]/40 transition-colors">
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2 flex-wrap">
                        <span className="text-xs font-semibold text-[var(--text-primary)] truncate">
                          {world.saveName}
                        </span>
                        {!world.hasLevelDat && (
                          <span className="badge badge-warning text-[10px]">缺少 level.dat</span>
                        )}
                        <span className="badge text-[10px] tabular-nums">
                          {world.backupCount} 个备份
                        </span>
                      </div>
                      <div className="mt-1 text-[11px] text-[var(--text-muted)] tabular-nums">
                        {formatBytes(world.size)} · 更新于 {formatDateTime(world.modifiedAt)}
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5 shrink-0">
                      <button
                        type="button"
                        disabled={anyBusy}
                        onClick={() => void handleBackupWorld(world.saveName)}
                        className="btn btn-sm btn-soft"
                      >
                        {backingUpThis ? <Loader2 className="animate-spin" /> : <Archive />}
                        ZIP 备份
                      </button>
                      <button
                        type="button"
                        disabled={anyBusy}
                        onClick={() => void handleBackupWorldToVault(world.saveName)}
                        className="btn btn-sm btn-secondary"
                      >
                        {backingUpVaultThis ? <Loader2 className="animate-spin" /> : <Database />}
                        {tSaveVault(locale, "backupToVault")}
                      </button>
                      <button
                        type="button"
                        onClick={() => handleToggleExpandWorld(world.saveName)}
                        aria-expanded={isExpanded}
                        className="btn btn-sm btn-secondary"
                      >
                        {isExpanded ? <ChevronDown /> : <ChevronRight />}
                        备份列表
                      </button>
                      <Tooltip
                        content={
                          isGameDirRunning
                            ? "游戏正在运行中，已禁用删除存档"
                            : "删除此世界存档（可选删除前自动备份）"
                        }
                      >
                        <span className="inline-flex">
                          <button
                            type="button"
                            disabled={isGameDirRunning || anyBusy}
                            onClick={() => {
                              setDeleteBackupFirst(true);
                              setDeleteWorldTarget(world);
                            }}
                            className="btn btn-sm btn-danger-soft"
                          >
                            <Trash2 />
                            删除
                          </button>
                        </span>
                      </Tooltip>
                    </div>
                  </div>

                  {isExpanded && (
                    <div className="px-4 pb-3 pt-1 bg-[var(--bg-elevated)]/60 border-t border-[var(--border-subtle)] space-y-2">
                      <div className="flex items-center justify-between text-[11px] text-[var(--text-muted)]">
                        <span className="flex items-center gap-1.5">
                          <History className="w-3.5 h-3.5" />
                          存档备份历史（按时间倒序）
                        </span>
                        <button
                          type="button"
                          onClick={() => openPath(joinPath(version.versionDir, "craftshelf_backups", "saves"))}
                          className="hover:text-[var(--text-primary)] underline underline-offset-2"
                        >
                          打开备份目录
                        </button>
                      </div>

                      {loadingThisBackups ? (
                        <div className="py-3 flex items-center gap-2 text-[11px] text-[var(--text-muted)]">
                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          正在加载备份...
                        </div>
                      ) : backups.length === 0 ? (
                        <p className="py-2 text-[11px] text-[var(--text-muted)]">
                          该存档暂无 ZIP 备份，点击「ZIP 备份」可立即创建。
                        </p>
                      ) : (
                        <div className="space-y-1.5">
                          {backups.map((bk) => (
                            <div
                              key={bk.fileName}
                              className="flex items-center justify-between gap-3 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-2 text-[11px]"
                            >
                              <div className="min-w-0 flex-1">
                                <div className="font-mono truncate text-[var(--text-primary)]" title={bk.fileName}>
                                  {bk.fileName}
                                </div>
                                <div className="text-[var(--text-muted)] tabular-nums">
                                  {formatBytes(bk.size)} · {formatDateTime(bk.modifiedAt)}
                                </div>
                              </div>
                              <Tooltip
                                content={
                                  isGameDirRunning
                                    ? "游戏正在运行中，请先关闭再还原"
                                    : "将当前存档安全替换为该备份"
                                }
                              >
                                <span className="inline-flex">
                                  <button
                                    type="button"
                                    disabled={isGameDirRunning || anyBusy}
                                    onClick={() =>
                                      setRestoreTarget({ saveName: world.saveName, backup: bk })
                                    }
                                    className="btn btn-sm btn-secondary"
                                  >
                                    <RotateCcw />
                                    一键还原
                                  </button>
                                </span>
                              </Tooltip>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );

  const renderConfigsTab = () => (
    <div className="grid grid-cols-1 md:grid-cols-[260px_1fr] gap-3 h-full min-h-0">
      {/* Left file list */}
      <div className="flex flex-col min-h-0 rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] overflow-hidden">
        <div className="p-2.5 border-b border-[var(--border-subtle)] flex items-center gap-1.5">
          <div className="relative flex-1 min-w-0">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="search"
              value={configQuery}
              onChange={(e) => setConfigQuery(e.target.value)}
              placeholder="搜索配置文件..."
              className="input h-7 pl-7 text-xs bg-[var(--bg-elevated)]"
            />
          </div>
          <Tooltip content="刷新配置目录">
            <button
              type="button"
              aria-label="刷新配置目录"
              disabled={configsLoading || configSaving}
              onClick={() => void loadConfigs()}
              className="btn-icon btn-icon-sm"
            >
              <RefreshCw className={configsLoading ? "animate-spin" : ""} />
            </button>
          </Tooltip>
          <Tooltip content="打开 config 文件夹">
            <button
              type="button"
              aria-label="打开 config 文件夹"
              onClick={() => openPath(joinPath(resolvedGameDir, "config"))}
              className="btn-icon btn-icon-sm"
            >
              <FolderOpen />
            </button>
          </Tooltip>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto divide-y divide-[var(--border-subtle)]/60">
          {configsLoading ? (
            <div className="p-6 flex items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
              扫描配置...
            </div>
          ) : configsError ? (
            <div className="p-4 text-xs text-[var(--danger)]">{configsError}</div>
          ) : filteredConfigs.length === 0 ? (
            <div className="p-6 text-center text-xs text-[var(--text-muted)]">
              {flatConfigs.length === 0 ? "config/ 下暂无可编辑文本配置" : "未找到匹配配置文件"}
            </div>
          ) : (
            filteredConfigs.map((entry) => {
              const active = selectedConfigPath === entry.relPath;
              return (
                <button
                  key={entry.relPath}
                  type="button"
                  disabled={configSaving}
                  onClick={() => handleSelectConfig(entry.relPath)}
                  className={`w-full text-left px-3 py-2 transition-colors disabled:opacity-60 disabled:cursor-not-allowed ${
                    active
                      ? "bg-[var(--accent-soft)] text-[var(--accent-text)]"
                      : "hover:bg-[var(--bg-hover)]/60 text-[var(--text-primary)]"
                  }`}
                >
                  <div className="text-[11px] font-mono break-all leading-snug">
                    {entry.relPath}
                  </div>
                  <div className="mt-0.5 text-[10px] text-[var(--text-muted)] tabular-nums">
                    {formatBytes(entry.size)}
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>

      {/* Right editor */}
      <div className="flex flex-col min-h-0 rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] overflow-hidden">
        {!selectedConfigPath ? (
          <div className="h-full min-h-[220px] flex flex-col items-center justify-center gap-2 p-6 text-xs text-[var(--text-muted)]">
            <FileCode2 className="w-6 h-6 opacity-50" />
            <p>从左侧选择配置文件开始编辑</p>
            <p className="text-[11px] opacity-80">保存时后端会自动在原目录创建 .bak 备份</p>
          </div>
        ) : (
          <>
            <div className="px-3.5 py-2 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)] flex items-center justify-between gap-2 shrink-0">
              <div className="flex items-center gap-2 min-w-0">
                <span className="font-mono text-xs text-[var(--text-primary)] truncate" title={selectedConfigPath}>
                  {selectedConfigPath}
                </span>
                {configDirty && (
                  <span className="badge badge-warning text-[10px] shrink-0">● 未保存修改</span>
                )}
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {configDirty && (
                  <button
                    type="button"
                    disabled={configSaving}
                    onClick={() => {
                      if (configSaving) return;
                      setPendingDiscardAction(() => () => setConfigDraft(configOriginal));
                    }}
                    className="btn btn-sm btn-ghost"
                  >
                    还原
                  </button>
                )}
                <button
                  type="button"
                  disabled={configContentLoading || configSaving}
                  onClick={() => {
                    const run = () => void openConfigFile(selectedConfigPath);
                    if (configDirty) {
                      setPendingDiscardAction(() => run);
                      return;
                    }
                    run();
                  }}
                  className="btn btn-sm btn-secondary"
                >
                  <RefreshCw className={configContentLoading ? "animate-spin" : ""} />
                  重载
                </button>
                <button
                  type="button"
                  disabled={!configDirty || configSaving || Boolean(configContentError)}
                  onClick={() => void handleSaveConfig()}
                  className="btn btn-sm btn-primary"
                >
                  {configSaving ? <Loader2 className="animate-spin" /> : <Save />}
                  保存（自动 .bak）
                </button>
              </div>
            </div>

            {configContentLoading ? (
              <div className="flex-1 flex items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
                <Loader2 className="w-4 h-4 animate-spin text-[var(--accent)]" />
                正在读取配置文件...
              </div>
            ) : configContentError ? (
              <div className="flex-1 flex flex-col items-center justify-center gap-2 p-6 text-center text-xs text-[var(--danger)]">
                <AlertTriangle className="w-5 h-5" />
                <span>{configContentError}</span>
              </div>
            ) : (
              <textarea
                aria-label={`编辑配置文件 ${selectedConfigPath}`}
                spellCheck={false}
                readOnly={configSaving}
                value={configDraft}
                onChange={(e) => setConfigDraft(e.target.value)}
                onKeyDown={(e) => {
                  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
                    e.preventDefault();
                    void handleSaveConfig();
                  }
                }}
                className="flex-1 min-h-0 w-full resize-none bg-[#0c1118] text-slate-100 font-mono text-xs leading-relaxed p-3.5 focus:outline-none"
              />
            )}
          </>
        )}
      </div>
    </div>
  );

  const renderScreenshotsTab = () => (
    <div className="flex flex-col h-full min-h-0 gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
        <div className="relative min-w-[160px] flex-1 max-w-xs">
          <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            type="search"
            value={screenshotQuery}
            onChange={(e) => setScreenshotQuery(e.target.value)}
            placeholder="搜索截图文件名..."
            className="input h-8 pl-8 text-xs bg-[var(--bg-surface)]"
          />
        </div>
        <div className="flex items-center gap-1.5 shrink-0">
          <div className="flex items-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface)] p-0.5">
            <button
              type="button"
              aria-label="网格视图"
              onClick={() => setScreenshotLayout("grid")}
              className={`btn-icon btn-icon-sm ${screenshotLayout === "grid" ? "bg-[var(--accent-soft)] text-[var(--accent-text)]" : ""}`}
            >
              <LayoutGrid />
            </button>
            <button
              type="button"
              aria-label="列表视图"
              onClick={() => setScreenshotLayout("list")}
              className={`btn-icon btn-icon-sm ${screenshotLayout === "list" ? "bg-[var(--accent-soft)] text-[var(--accent-text)]" : ""}`}
            >
              <List />
            </button>
          </div>
          <button
            type="button"
            disabled={screenshotsLoading || anyBusy}
            onClick={() => void loadScreenshots()}
            className="btn btn-sm btn-ghost"
          >
            <RefreshCw className={screenshotsLoading ? "animate-spin" : ""} />
            刷新
          </button>
          <button
            type="button"
            onClick={() => openPath(joinPath(resolvedGameDir, "screenshots"))}
            className="btn btn-sm btn-secondary"
          >
            <FolderOpen />
            打开截图目录
          </button>
        </div>
      </div>

      <div className="flex-1 min-h-0 overflow-y-auto rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] p-3">
        {screenshotsLoading ? (
          <div className="h-full min-h-[180px] flex items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
            <Loader2 className="w-4 h-4 animate-spin text-[var(--accent)]" />
            正在读取截图列表...
          </div>
        ) : screenshotsError ? (
          <div className="h-full min-h-[180px] flex flex-col items-center justify-center gap-2 p-6 text-center text-xs text-[var(--danger)]">
            <AlertTriangle className="w-5 h-5" />
            <span>{screenshotsError}</span>
          </div>
        ) : filteredScreenshots.length === 0 ? (
          <div className="h-full min-h-[180px] flex flex-col items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
            <ImageIcon className="w-6 h-6 opacity-45" />
            <p>{screenshots.length === 0 ? "暂无游戏截图（按 F2 截图后会出现在此处）" : "没有匹配的截图"}</p>
          </div>
        ) : screenshotLayout === "grid" ? (
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
            {filteredScreenshots.map((shot) => {
              const confirming = confirmDeleteShot?.fileName === shot.fileName;
              const deleting = busyKey === `shot:${shot.fileName}`;
              return (
                <div
                  key={shot.fileName}
                  className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)]/60 overflow-hidden flex flex-col"
                >
                  <button
                    type="button"
                    onClick={() => openPath(joinPath(resolvedGameDir, "screenshots"))}
                    className="h-24 flex flex-col items-center justify-center gap-1.5 bg-[var(--bg-app)]/70 hover:bg-[var(--accent-soft)]/40 text-[var(--text-muted)] hover:text-[var(--accent-text)] transition-colors"
                  >
                    <ImageIcon className="w-6 h-6" />
                    <span className="text-[10px]">打开所在文件夹</span>
                  </button>
                  <div className="p-2.5 space-y-2 flex-1 flex flex-col justify-between">
                    <div className="min-w-0">
                      <div className="text-xs font-medium text-[var(--text-primary)] truncate" title={shot.fileName}>
                        {shot.fileName}
                      </div>
                      <div className="text-[10px] text-[var(--text-muted)] tabular-nums">
                        {formatBytes(shot.size)} · {formatDateTime(shot.modifiedAt)}
                      </div>
                    </div>
                    <div className="flex items-center justify-end gap-1.5">
                      {confirming ? (
                        <>
                          <button
                            type="button"
                            disabled={deleting}
                            onClick={() => setConfirmDeleteShot(null)}
                            className="btn btn-sm btn-ghost"
                          >
                            取消
                          </button>
                          <button
                            type="button"
                            disabled={deleting}
                            onClick={() => void handleDeleteScreenshot(shot)}
                            className="btn btn-sm btn-danger"
                          >
                            确认删除
                          </button>
                        </>
                      ) : (
                        <>
                          <button
                            type="button"
                            onClick={() => openPath(joinPath(resolvedGameDir, "screenshots"))}
                            className="btn btn-sm btn-secondary"
                          >
                            <FolderOpen />
                            所在文件夹
                          </button>
                          <button
                            type="button"
                            aria-label={`删除截图 ${shot.fileName}`}
                            disabled={anyBusy}
                            onClick={() => setConfirmDeleteShot(shot)}
                            className="btn-icon btn-icon-sm hover:text-[var(--danger)]"
                          >
                            <Trash2 />
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        ) : (
          <div className="divide-y divide-[var(--border-subtle)] -m-3">
            {filteredScreenshots.map((shot) => {
              const confirming = confirmDeleteShot?.fileName === shot.fileName;
              const deleting = busyKey === `shot:${shot.fileName}`;
              return (
                <div
                  key={shot.fileName}
                  className="px-4 py-2.5 flex items-center justify-between gap-3 hover:bg-[var(--bg-hover)]/40"
                >
                  <div className="flex items-center gap-2.5 min-w-0 flex-1">
                    <ImageIcon className="w-4 h-4 text-[var(--text-muted)] shrink-0" />
                    <div className="min-w-0">
                      <div className="text-xs font-medium text-[var(--text-primary)] truncate" title={shot.fileName}>
                        {shot.fileName}
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] tabular-nums">
                        {formatBytes(shot.size)} · {formatDateTime(shot.modifiedAt)}
                      </div>
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    {confirming ? (
                      <>
                        <button
                          type="button"
                          disabled={deleting}
                          onClick={() => setConfirmDeleteShot(null)}
                          className="btn btn-sm btn-ghost"
                        >
                          取消
                        </button>
                        <button
                          type="button"
                          disabled={deleting}
                          onClick={() => void handleDeleteScreenshot(shot)}
                          className="btn btn-sm btn-danger"
                        >
                          确认删除
                        </button>
                      </>
                    ) : (
                      <>
                        <button
                          type="button"
                          onClick={() => openPath(joinPath(resolvedGameDir, "screenshots"))}
                          className="btn btn-sm btn-secondary"
                        >
                          <FolderOpen />
                          所在文件夹
                        </button>
                        <button
                          type="button"
                          aria-label={`删除截图 ${shot.fileName}`}
                          disabled={anyBusy}
                          onClick={() => setConfirmDeleteShot(shot)}
                          className="btn-icon btn-icon-sm hover:text-[var(--danger)]"
                        >
                          <Trash2 />
                        </button>
                      </>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="instance-workspace-title"
      className="modal-backdrop"
      onClick={(e) => {
        if (e.target === e.currentTarget) requestClose();
      }}
    >
      <div className="modal-panel max-w-5xl w-[94vw] h-[84vh] max-h-[820px] flex flex-col">
        {/* Header */}
        <div className="modal-header shrink-0">
          <div className="flex min-w-0 items-center gap-3">
            <div className="modal-icon">
              <FolderOpen />
            </div>
            <div className="min-w-0">
              <div className="flex items-center gap-2 min-w-0">
                <h2 id="instance-workspace-title" className="modal-title truncate">
                  实例工作台 · {version.id}
                </h2>
                <span className={`badge text-[10px] shrink-0 ${resolvedIsolated ? "badge-info" : "badge-warning"}`}>
                  {resolvedIsolated ? "独立目录" : "共享目录"}
                </span>
              </div>
              <p className="modal-subtitle font-mono text-[11px] truncate" title={resolvedGameDir}>
                {resolvedGameDir}
              </p>
            </div>
          </div>
          <button
            type="button"
            aria-label="关闭"
            disabled={anyBusy}
            onClick={requestClose}
            className="modal-close"
          >
            <X />
          </button>
        </div>

        {/* Shared Directory Warning Banner */}
        {!resolvedIsolated && (
          <div
            role="alert"
            className="shrink-0 mx-5 mt-3 rounded-[var(--radius-lg)] border border-amber-500/40 bg-amber-500/12 px-3.5 py-2 flex items-center gap-2 text-xs text-amber-800 dark:text-amber-200"
          >
            <AlertTriangle className="w-4 h-4 shrink-0 text-amber-500" />
            <span>
              <strong>共享目录提醒：</strong>
              {sharedWarning ||
                "该版本未开启版本隔离，此处的光影、材质、数据包、存档、配置与截图操作将影响共享 .minecraft 目录下的其他非隔离版本。"}
            </span>
          </div>
        )}

        {/* Tab Bar */}
        <div className="shrink-0 px-5 pt-3 border-b border-[var(--border-subtle)] flex items-center gap-1 overflow-x-auto">
          {TAB_ITEMS.map(({ id, label, icon: Icon }) => {
            const active = tab === id;
            return (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={active}
                disabled={anyBusy}
                onClick={() => handleTabChange(id)}
                className={`px-3 py-2 text-xs font-medium inline-flex items-center gap-1.5 border-b-2 transition-colors whitespace-nowrap shrink-0 disabled:opacity-50 disabled:cursor-not-allowed ${
                  active
                    ? "border-[var(--accent)] text-[var(--accent-text)]"
                    : "border-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                <Icon className="w-3.5 h-3.5" />
                {label}
              </button>
            );
          })}
        </div>

        {/* Content */}
        <div className="flex-1 min-h-0 p-5 overflow-hidden">
          {tab === "shaderpacks" && renderAssetTab("shaderpacks")}
          {tab === "resourcepacks" && renderAssetTab("resourcepacks")}
          {tab === "datapacks" && renderAssetTab("datapacks")}
          {tab === "saves" && renderSavesTab()}
          {tab === "configs" && renderConfigsTab()}
          {tab === "screenshots" && renderScreenshotsTab()}
        </div>

        {/* Inner Confirmation: Delete World Save */}
        {deleteWorldTarget && (
          <div className="fixed inset-0 z-[70] flex items-center justify-center bg-black/50 p-4">
            <div role="alertdialog" aria-modal="true" className="modal-panel max-w-md w-full">
              <div className="modal-header">
                <h3 className="modal-title text-[var(--danger)]">
                  <Trash2 className="text-[var(--danger)]" />
                  删除世界存档「{deleteWorldTarget.saveName}」
                </h3>
                <button
                  type="button"
                  aria-label="关闭"
                  disabled={Boolean(busyKey)}
                  onClick={() => setDeleteWorldTarget(null)}
                  className="modal-close"
                >
                  <X />
                </button>
              </div>
              <div className="modal-body space-y-3 text-xs text-[var(--text-secondary)]">
                <p>
                  确认删除世界存档{" "}
                  <strong className="text-[var(--text-primary)]">{deleteWorldTarget.saveName}</strong>（
                  {formatBytes(deleteWorldTarget.size)}）吗？
                </p>
                <label className="flex items-start gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-2.5 cursor-pointer text-[var(--text-primary)]">
                  <input
                    type="checkbox"
                    checked={deleteBackupFirst}
                    onChange={(e) => setDeleteBackupFirst(e.target.checked)}
                    className="mt-0.5 accent-emerald-500"
                  />
                  <span>
                    <span className="font-medium">删除前先自动备份为 ZIP（推荐）</span>
                    <span className="block text-[11px] text-[var(--text-muted)]">
                      将先完整打包至 craftshelf_backups/saves，备份成功后才移除原存档。
                    </span>
                  </span>
                </label>
                {!deleteBackupFirst && (
                  <p className="text-[11px] text-[var(--danger)]">
                    警告：未勾选备份，删除后该存档将无法恢复！
                  </p>
                )}
                {isGameDirRunning && (
                  <p role="alert" className="text-[11px] text-rose-600 dark:text-rose-300 font-medium">
                    检测到该游戏目录正在运行中，请先关闭游戏后再删除存档。
                  </p>
                )}
              </div>
              <div className="modal-footer">
                <button
                  type="button"
                  disabled={Boolean(busyKey)}
                  onClick={() => setDeleteWorldTarget(null)}
                  className="btn btn-ghost"
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={Boolean(busyKey) || isGameDirRunning}
                  onClick={() => void handleConfirmDeleteWorld()}
                  className="btn btn-danger"
                >
                  {busyKey === `delete-world:${deleteWorldTarget.saveName}` ? (
                    <Loader2 className="animate-spin" />
                  ) : (
                    <Trash2 />
                  )}
                  {deleteBackupFirst ? "先备份并删除" : "永久删除"}
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Inner Confirmation: Restore World Backup */}
        {restoreTarget && (
          <div className="fixed inset-0 z-[70] flex items-center justify-center bg-black/50 p-4">
            <div role="alertdialog" aria-modal="true" className="modal-panel max-w-md w-full">
              <div className="modal-header">
                <h3 className="modal-title">
                  <RotateCcw className="text-[var(--accent)]" />
                  安全还原存档备份
                </h3>
                <button
                  type="button"
                  aria-label="关闭"
                  disabled={Boolean(busyKey)}
                  onClick={() => setRestoreTarget(null)}
                  className="modal-close"
                >
                  <X />
                </button>
              </div>
              <div className="modal-body space-y-2 text-xs text-[var(--text-secondary)]">
                <p>
                  将存档 <strong className="text-[var(--text-primary)]">{restoreTarget.saveName}</strong>{" "}
                  还原为备份：
                </p>
                <code className="block rounded-md bg-[var(--bg-elevated)] px-2.5 py-1.5 font-mono text-[11px] break-all text-[var(--text-primary)]">
                  {restoreTarget.backup.fileName}
                </code>
                <p className="text-[11px] text-[var(--warning)]">
                  当前存档目录将被该备份内容替换。如有未备份的新进度，建议先点击「ZIP 备份」。
                </p>
                {isGameDirRunning && (
                  <p role="alert" className="text-[11px] text-rose-600 dark:text-rose-300 font-medium">
                    检测到该游戏目录正在运行中，请先关闭游戏后再还原存档。
                  </p>
                )}
              </div>
              <div className="modal-footer">
                <button
                  type="button"
                  disabled={Boolean(busyKey)}
                  onClick={() => setRestoreTarget(null)}
                  className="btn btn-ghost"
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={Boolean(busyKey) || isGameDirRunning}
                  onClick={() => void handleConfirmRestore()}
                  className="btn btn-primary"
                >
                  {busyKey === `restore:${restoreTarget.saveName}` ? (
                    <Loader2 className="animate-spin" />
                  ) : (
                    <RotateCcw />
                  )}
                  确认还原
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Inner Confirmation: Unsaved Config Changes */}
        {pendingDiscardAction && (
          <div className="fixed inset-0 z-[70] flex items-center justify-center bg-black/50 p-4">
            <div role="alertdialog" aria-modal="true" className="modal-panel max-w-sm w-full">
              <div className="modal-header">
                <h3 className="modal-title">有未保存的配置修改</h3>
                <button
                  type="button"
                  aria-label="关闭"
                  onClick={() => setPendingDiscardAction(null)}
                  className="modal-close"
                >
                  <X />
                </button>
              </div>
              <div className="modal-body text-xs text-[var(--text-secondary)]">
                放弃对 <strong className="font-mono text-[var(--text-primary)]">{selectedConfigPath}</strong> 的未保存修改吗？
              </div>
              <div className="modal-footer">
                <button
                  type="button"
                  onClick={() => setPendingDiscardAction(null)}
                  className="btn btn-ghost"
                >
                  继续编辑
                </button>
                <button
                  type="button"
                  disabled={configSaving}
                  onClick={() => {
                    if (configSaving) return;
                    const action = pendingDiscardAction;
                    setPendingDiscardAction(null);
                    setConfigDraft(configOriginal);
                    action();
                  }}
                  className="btn btn-danger"
                >
                  放弃修改
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
