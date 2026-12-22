import {
  AlertTriangle,
  Archive,
  Edit3,
  FolderCog,
  FolderOpen,
  FolderPlus,
  FolderUp,
  Gamepad2,
  Layers,
  Loader2,
  MemoryStick,
  MoreHorizontal,
  Play,
  Plus,
  Puzzle,
  RefreshCw,
  Search,
  Share2,
  ShieldCheck,
  Sparkles,
  Square,
  Trash2,
  Wrench,
  X,
  XCircle,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { checkInstanceHealth } from "../api/health";
import { deleteGameVersionSafe } from "../api/saveVault";
import { api } from "../api/tauri";
import { resolveInstallableJavaMajor } from "../config/java";
import { useEscapeKey } from "../hooks/useEscapeKey";
import { tHealth } from "../i18n/domains/health";
import { tSaveVault } from "../i18n/domains/saveVault";
import { useTranslation } from "../i18n/useTranslation";
import { useAppStore } from "../store/useAppStore";
import type { InstalledVersion, VersionAddon } from "../types";
import type { InstanceHealthReport } from "../types/health";
import { getErrorMessage } from "../utils/errors";
import { formatBytes, joinPath, normalizePathForCompare } from "../utils/format";
import {
  resolveVersionHealthPresetIdFromPresets,
  shouldOpenPreLaunchHealthModal,
} from "../utils/preLaunchGate";
import { getActivePresetForVersion, getPresetsForVersion } from "../utils/presetGrouping";
import { PageHeader } from "./layout/PageHeader";
import { ExportModal } from "./modals/ExportModal";
import { HealthCheckModal } from "./modals/HealthCheckModal";
import { InstallVersionModal } from "./modals/InstallVersionModal";
import { InstanceWorkspaceModal, type WorkspaceTab } from "./modals/InstanceWorkspaceModal";
import { ManageAddonsModal } from "./modals/ManageAddonsModal";
import { getPrimaryLoader, type PresetFormDefaults } from "./modals/PresetFormModal";
import { SwitchConfirmModal } from "./modals/SwitchConfirmModal";
import { WorldVaultModal } from "./modals/WorldVaultModal";
import { ActionMenu, type ActionMenuItem } from "./ui/ActionMenu";
import { openContextMenu } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";

function getAddonBadgeClass(kind: string): string {
  switch (kind.toLowerCase()) {
    case "fabric":
      return "bg-amber-500/10 text-amber-700 dark:text-amber-300 border-amber-500/20";
    case "neoforge":
      return "bg-orange-500/10 text-orange-700 dark:text-orange-300 border-orange-500/20";
    case "forge":
      return "bg-sky-500/10 text-sky-700 dark:text-sky-300 border-sky-500/20";
    case "quilt":
      return "bg-purple-500/10 text-purple-700 dark:text-purple-300 border-purple-500/20";
    case "optifine":
      return "bg-emerald-500/10 text-emerald-700 dark:text-emerald-300 border-emerald-500/20";
    case "liteloader":
      return "bg-indigo-500/10 text-indigo-700 dark:text-indigo-300 border-indigo-500/20";
    default:
      return "bg-slate-500/10 text-slate-600 dark:text-slate-300 border-slate-500/20";
  }
}

function getAddonLabel(addon: VersionAddon): string {
  const map: Record<string, string> = {
    forge: "Forge",
    neoforge: "NeoForge",
    fabric: "Fabric",
    quilt: "Quilt",
    optifine: "OptiFine",
    liteloader: "LiteLoader",
  };
  const label = map[addon.kind.toLowerCase()] ?? addon.kind;
  return addon.version && addon.version !== "installed" ? `${label} ${addon.version}` : label;
}

function extractJavaMajor(compat: InstalledVersion["javaCompat"]): number {
  const raw = compat.matchedJavaVersion?.trim();
  if (raw) {
    const m18 = raw.match(/^1\.(\d+)/);
    if (m18) return Number(m18[1]);
    const m = raw.match(/^(\d+)/);
    if (m) return Number(m[1]);
  }
  return compat.recommendedMajor || compat.requiredMajor;
}

function formatRamLabel(mb: number): string {
  const gb = mb / 1024;
  return Number.isInteger(gb) ? `${gb} GB` : `${gb.toFixed(1)} GB`;
}

interface VersionsViewProps {
  onCreatePresetForVersion?: (defaults: PresetFormDefaults) => void;
}

export function VersionsView({ onCreatePresetForVersion }: VersionsViewProps) {
  const { locale } = useTranslation();
  const tVault = tSaveVault.bind(null, locale);
  const config = useAppStore((s) => s.config);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const versionsLoading = useAppStore((s) => s.versionsLoading);
  const selectGameRoot = useAppStore((s) => s.selectGameRoot);
  const addGameRoot = useAppStore((s) => s.addGameRoot);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const presets = useAppStore((s) => s.presets);
  const selectPreset = useAppStore((s) => s.selectPreset);
  const renameVersion = useAppStore((s) => s.renameVersion);
  const deleteVersion = useAppStore((s) => s.deleteVersion);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const linkVersionModsAsPreset = useAppStore((s) => s.linkVersionModsAsPreset);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const openInstallJavaModal = useAppStore((s) => s.openInstallJavaModal);
  const openSettings = useAppStore((s) => s.openSettings);
  const openModpackPreview = useAppStore((s) => s.openModpackPreview);
  const pushToast = useAppStore((s) => s.pushToast);
  const launchProfile = useAppStore((s) => s.launchProfile);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const stopRunningGame = useAppStore((s) => s.stopRunningGame);
  const runningGames = useAppStore((s) => s.runningGames);
  const launchingVersionId = useAppStore((s) => s.launchingVersionId);
  const accounts = useAppStore((s) => s.accounts);

  const [query, setQuery] = useState("");
  const [showInstallModal, setShowInstallModal] = useState(false);
  const [showVault, setShowVault] = useState(false);
  const [switchTargetPreset, setSwitchTargetPreset] = useState<{
    presetId: string;
    modsDir: string;
  } | null>(null);
  const [healthCheckTarget, setHealthCheckTarget] = useState<{
    presetId: string;
    versionId: string;
    rootPath: string;
    maxMemoryMb: number;
    initialReport?: InstanceHealthReport | null;
  } | null>(null);
  const [checkingLaunchVersionId, setCheckingLaunchVersionId] = useState<string | null>(null);
  const [managingVersion, setManagingVersion] = useState<InstalledVersion | null>(null);
  const [workspaceTarget, setWorkspaceTarget] = useState<{
    version: InstalledVersion;
    initialTab?: WorkspaceTab;
  } | null>(null);
  const [exportingVersion, setExportingVersion] = useState<InstalledVersion | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameInput, setRenameInput] = useState("");
  const [confirmDeleteVersion, setConfirmDeleteVersion] = useState<InstalledVersion | null>(null);
  const [ackDeleteSaves, setAckDeleteSaves] = useState(false);
  const [preserveSaves, setPreserveSaves] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteSaveCheck, setDeleteSaveCheck] = useState<{
    status: "idle" | "loading" | "ok" | "error";
    isIsolated: boolean;
    saveCount: number;
    backupCount: number;
    error: string | null;
  }>({
    status: "idle",
    isIsolated: false,
    saveCount: 0,
    backupCount: 0,
    error: null,
  });
  const deleteCheckReqId = useRef(0);

  const isDeletingVersionRunning = useMemo(() => {
    if (!confirmDeleteVersion) return false;
    const targetRoot = normalizePathForCompare(confirmDeleteVersion.rootPath);
    const targetVersionDir = normalizePathForCompare(confirmDeleteVersion.versionDir);
    return runningGames.some(
      (g) =>
        (g.versionId === confirmDeleteVersion.id &&
          normalizePathForCompare(g.rootPath) === targetRoot) ||
        normalizePathForCompare(g.gameDir) === targetVersionDir,
    );
  }, [confirmDeleteVersion, runningGames]);

  const isDeletingVersionLaunching = Boolean(
    confirmDeleteVersion && launchingVersionId === confirmDeleteVersion.id,
  );
  const isDeletingVersionBlocked = isDeletingVersionRunning || isDeletingVersionLaunching;

  useEffect(() => {
    if (!confirmDeleteVersion || isDeletingVersionBlocked) {
      deleteCheckReqId.current += 1;
      setDeleteSaveCheck({
        status: "idle",
        isIsolated: false,
        saveCount: 0,
        backupCount: 0,
        error: null,
      });
      return;
    }

    const reqId = ++deleteCheckReqId.current;
    setAckDeleteSaves(false);
    setDeleteSaveCheck({
      status: "loading",
      isIsolated: confirmDeleteVersion.isIsolated,
      saveCount: 0,
      backupCount: 0,
      error: null,
    });

    api
      .listWorldSavesDetailed(confirmDeleteVersion.versionDir)
      .then((res) => {
        if (reqId !== deleteCheckReqId.current) return;
        const backupCount = res.items.reduce((sum, w) => sum + (w.backupCount || 0), 0);
        setDeleteSaveCheck({
          status: "ok",
          isIsolated: res.isIsolated,
          saveCount: res.items.length,
          backupCount,
          error: null,
        });
      })
      .catch((err) => {
        if (reqId !== deleteCheckReqId.current) return;
        setDeleteSaveCheck({
          status: "error",
          isIsolated: confirmDeleteVersion.isIsolated,
          saveCount: confirmDeleteVersion.saveCount,
          backupCount: 0,
          error: getErrorMessage(err),
        });
      });
  }, [confirmDeleteVersion?.versionDir, confirmDeleteVersion?.id, isDeletingVersionBlocked]);

  const deleteCheckPending =
    !isDeletingVersionBlocked &&
    (deleteSaveCheck.status === "idle" || deleteSaveCheck.status === "loading");

  const activeRoot =
    gameRoots.find((r) => r.id === config?.activeGameRootId) ?? gameRoots[0] ?? null;
  const preserving = Boolean(activeRoot?.id && preserveSaves);
  const deleteRequiresSaveAck =
    !isDeletingVersionBlocked &&
    (deleteSaveCheck.status === "error" ||
      (!preserving && deleteSaveCheck.status === "ok" &&
        ((deleteSaveCheck.isIsolated && deleteSaveCheck.saveCount > 0) ||
          deleteSaveCheck.backupCount > 0)));

  const deleteDisabled = deleting || isDeletingVersionBlocked || deleteCheckPending ||
    (deleteRequiresSaveAck && !ackDeleteSaves);
  useEscapeKey(() => setConfirmDeleteVersion(null), !confirmDeleteVersion || deleting);

  async function handleDeleteVersion(target: InstalledVersion) {
    if (deleteDisabled) return;
    const liveState = useAppStore.getState();
    const rootPath = normalizePathForCompare(target.rootPath);
    const versionDir = normalizePathForCompare(target.versionDir);
    if (liveState.launchingVersionId === target.id || liveState.runningGames.some(
      (g) => (g.versionId === target.id && normalizePathForCompare(g.rootPath) === rootPath) ||
        normalizePathForCompare(g.gameDir) === versionDir,
    )) return;

    // Never silently drop preservation if a rescan removed the selected root.
    if ((preserveSaves && !activeRoot?.id) ||
        (activeRoot && normalizePathForCompare(activeRoot.path) !== rootPath)) {
      pushToast("error", tVault("rootChanged"));
      setConfirmDeleteVersion(null);
      return;
    }
    setDeleting(true);
    try {
      if (!activeRoot?.id) {
        // The legacy store action calls deleteGameVersion and refreshes the environment.
        if (await deleteVersion(target.rootPath, target.id)) setConfirmDeleteVersion(null);
        return;
      }
      const { deletedVersionId, preservedSaves } =
        await deleteGameVersionSafe(activeRoot.id, target.id, preserveSaves);
      setConfirmDeleteVersion(null);
      pushToast("success", preservedSaves
        ? tVault("preserved", {
            version: deletedVersionId,
            worlds: preservedSaves.worldsBackedUp,
            backups: preservedSaves.existingBackupsCopied,
          })
        : tVault("versionDeleted", { version: deletedVersionId }));
      await refreshEnvironment();
    } catch (error) {
      pushToast("error", tVault("deleteFailed", { error: getErrorMessage(error) }));
    } finally {
      setDeleting(false);
    }
  }

  const activeAccount = useMemo(
    () => accounts.find((a) => a.isActive) ?? accounts[0] ?? null,
    [accounts],
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return installedVersions;
    return installedVersions.filter(
      (v) =>
        v.id.toLowerCase().includes(q) ||
        v.mcVersion.toLowerCase().includes(q) ||
        v.addons.some(
          (a) => a.kind.toLowerCase().includes(q) || a.version.toLowerCase().includes(q),
        ),
    );
  }, [installedVersions, query]);

  const handleImportModpackClick = async () => {
    const picked = await api.pickImportZip();
    if (picked) {
      await openModpackPreview(picked);
    }
  };

  const handleAddRoot = async () => {
    const picked = await api.pickFolder("选择 .minecraft 游戏根目录（可自选 D:/E: 盘）");
    if (picked) {
      try {
        await addGameRoot("", picked);
      } catch (e) {
        pushToast("error", String(e));
      }
    }
  };

  const handleUsePortableMcDir = async () => {
    try {
      const exeDir = await api.getExeDir();
      const portableMc = joinPath(exeDir, ".minecraft");
      await addGameRoot("当前程序目录 (.minecraft)", portableMc);
    } catch (e) {
      pushToast("error", `创建便携游戏目录失败: ${String(e)}`);
    }
  };

  const handleOpenSubDir = async (base: string, sub?: string) => {
    const target = sub ? joinPath(base, sub) : base;
    try {
      await api.openFolderInExplorer(target);
    } catch (e) {
      pushToast("error", `打开目录失败：${String(e)}`);
    }
  };

  const handleConfirmRename = async (version: InstalledVersion) => {
    if (!renameInput.trim() || renameInput.trim() === version.id) {
      setRenamingId(null);
      return;
    }
    const ok = await renameVersion(version.rootPath, version.id, renameInput.trim());
    if (ok) {
      setRenamingId(null);
    }
  };

  const headerOverflowItems: ActionMenuItem[] = [
    {
      id: "add-root",
      label: "自选游戏目录",
      icon: <FolderPlus className="w-3.5 h-3.5" />,
      onSelect: () => {
        void handleAddRoot();
      },
    },
    {
      id: "portable-dir",
      label: "程序目录建库",
      icon: <FolderOpen className="w-3.5 h-3.5" />,
      onSelect: () => {
        void handleUsePortableMcDir();
      },
    },
    {
      id: "rescan",
      label: versionsLoading ? "正在扫描..." : "重新扫描",
      icon: <RefreshCw className={`w-3.5 h-3.5 ${versionsLoading ? "animate-spin" : ""}`} />,
      disabled: versionsLoading,
      dividerBefore: true,
      onSelect: () => {
        void refreshInstalledVersions();
      },
    },
    {
      id: "open-root",
      label: "打开游戏根目录",
      icon: <FolderOpen className="w-3.5 h-3.5" />,
      disabled: !activeRoot,
      onSelect: () => {
        if (activeRoot) void handleOpenSubDir(activeRoot.path);
      },
    },
  ];

  const maxMemoryMb = launchProfile?.maxMemoryMb ?? 4096;

  const handleLaunchVersion = async (ver: InstalledVersion) => {
    if (launchingVersionId || checkingLaunchVersionId) return;
    if (!launchProfile?.preLaunchHealthCheck) {
      void launchGameVersion({
        rootPath: ver.rootPath,
        versionId: ver.id,
        accountId: activeAccount?.id ?? null,
        maxMemoryMb,
      });
      return;
    }
    setCheckingLaunchVersionId(ver.id);
    const boundPresetId = resolveVersionHealthPresetIdFromPresets(
      ver.modsDir,
      presets,
      config?.activePresetId,
      config?.gameModsDir,
    );
    try {
      const report = await checkInstanceHealth(boundPresetId, activeRoot?.id ?? null, ver.id);
      if (shouldOpenPreLaunchHealthModal(report, { autoSyncPreset: false })) {
        setHealthCheckTarget({
          presetId: boundPresetId,
          versionId: ver.id,
          rootPath: ver.rootPath,
          maxMemoryMb,
          initialReport: report,
        });
        return;
      }
      void launchGameVersion({
        rootPath: ver.rootPath,
        versionId: ver.id,
        accountId: activeAccount?.id ?? null,
        maxMemoryMb,
      });
    } catch {
      pushToast("info", tHealth(locale, "preLaunchCheckFailed"));
      setHealthCheckTarget({
        presetId: boundPresetId,
        versionId: ver.id,
        rootPath: ver.rootPath,
        maxMemoryMb,
      });
    } finally {
      setCheckingLaunchVersionId(null);
    }
  };

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Compact 64px PageHeader */}
      <PageHeader
        title="游戏版本"
        titleSuffix={
          gameRoots.length > 0 ? (
            <Tooltip
              content={activeRoot ? `当前游戏目录：${activeRoot.path}` : "切换游戏根目录"}
              side="bottom"
            >
              <select
                value={activeRoot?.id ?? ""}
                onChange={(e) => void selectGameRoot(e.target.value)}
                aria-label="当前游戏根目录"
                className="input h-7 w-auto pr-2 max-w-[200px] xl:max-w-[240px] truncate text-xs"
              >
                {gameRoots.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.name} ({r.versionCount})
                  </option>
                ))}
              </select>
            </Tooltip>
          ) : null
        }
        meta={
          activeRoot ? (
            <div className="flex items-center gap-1.5 min-w-0 overflow-hidden whitespace-nowrap">
              <span className="tabular-nums shrink-0">{installedVersions.length} 个版本</span>
              <span aria-hidden="true" className="opacity-45">
                ·
              </span>
              <span className="font-mono text-[11px] truncate" title={activeRoot.path}>
                {activeRoot.path}
              </span>
            </div>
          ) : (
            <span>尚未发现 .minecraft 游戏根目录</span>
          )
        }
        actions={
          <div className="flex items-center gap-1.5 shrink-0">
            <ActionMenu
              align="right"
              trigger={<MoreHorizontal className="w-4 h-4" />}
              triggerLabel="更多目录与扫描操作"
              triggerTooltip="更多操作"
              triggerClassName="btn btn-secondary w-8 px-0 text-[var(--text-secondary)]"
              items={headerOverflowItems}
            />
            <Tooltip content={tVault("title")} side="bottom">
              <button
                type="button"
                className="btn btn-secondary"
                aria-label={tVault("title")}
                onClick={() => setShowVault(true)}
              >
                <Archive />
                <span className="hidden lg:inline">{tVault("title")}</span>
              </button>
            </Tooltip>
            <Tooltip
              content="导入 Modrinth (.mrpack) / CurseForge / MCBBS (HMCL/PCL2) / MultiMC / 通用整合包并一键部署游玩"
              side="bottom"
            >
              <button
                type="button"
                onClick={() => void handleImportModpackClick()}
                className="btn btn-secondary"
              >
                <FolderUp />
                导入整合包
              </button>
            </Tooltip>
            <Tooltip
              content={
                activeRoot
                  ? "下载并安装新的 Minecraft 版本及加载器"
                  : "请先添加或选择 .minecraft 游戏目录"
              }
              side="bottom"
            >
              <span className="inline-flex">
                <button
                  type="button"
                  disabled={!activeRoot}
                  onClick={() => setShowInstallModal(true)}
                  className="btn btn-primary"
                >
                  <Plus />
                  安装版本
                </button>
              </span>
            </Tooltip>
          </div>
        }
      />

      {/* 44px Sub-Toolbar */}
      {activeRoot && (
        <div className="h-11 shrink-0 px-5 border-b border-[var(--border-subtle)] bg-[var(--bg-app)] flex items-center justify-between gap-3">
          <div className="relative flex-1 min-w-[160px] max-w-sm">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索版本名、MC 版本或组件..."
              aria-label="搜索版本名或组件"
              className="input h-8 pl-8 bg-[var(--bg-surface)]"
            />
          </div>

          <Tooltip content="前往「设置 → 启动配置」调整最大内存、分辨率与 JVM 参数" side="bottom">
            <button
              type="button"
              onClick={() => openSettings("launch")}
              className="btn btn-sm btn-ghost text-[var(--text-secondary)] shrink-0"
            >
              <MemoryStick className="text-[var(--text-muted)]" />
              <span className="tabular-nums">{formatRamLabel(maxMemoryMb)}</span>
              <span aria-hidden="true" className="opacity-45">
                ·
              </span>
              <span>启动设置</span>
            </button>
          </Tooltip>
        </div>
      )}

      {/* Main Content */}
      <div className="@container flex-1 overflow-y-auto px-5 py-3">
        {!activeRoot ? (
          <div className="empty-state h-full min-h-[260px] rounded-[var(--radius-xl)] border border-dashed border-[var(--border-strong)] p-8">
            <div className="empty-state-icon text-[var(--accent)]">
              <Gamepad2 />
            </div>
            <h3 className="empty-state-title">尚未发现 .minecraft 游戏根目录</h3>
            <p className="text-[var(--text-secondary)] max-w-md">
              可以手动选择一个已有的 <code className="text-[11px]">.minecraft</code> 目录，或前往「运行环境」页面重新扫描本机启动器。
            </p>
            <div className="mt-2 flex flex-wrap items-center justify-center gap-2">
              <button
                type="button"
                onClick={() => void handleAddRoot()}
                className="btn btn-secondary"
              >
                <FolderPlus />
                手动选择 .minecraft 目录
              </button>
              <button
                type="button"
                onClick={() => setActiveView("environment")}
                className="btn btn-soft"
              >
                前往运行环境检测
              </button>
            </div>
          </div>
        ) : versionsLoading ? (
          <div className="space-y-2.5" aria-busy>
            <div className="flex items-center gap-2 text-xs text-[var(--text-muted)]" role="status">
              <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)]" />
              <span>正在解析版本配置与组件栈...</span>
            </div>
            <div className="rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] divide-y divide-[var(--border-subtle)] overflow-hidden">
              {Array.from({ length: Math.min(Math.max(installedVersions.length, 3), 5) }).map(
                (_, idx) => (
                  <div
                    key={idx}
                    aria-hidden
                    className="min-h-[62px] px-4 py-2.5 flex items-center justify-between gap-4"
                  >
                    <div className="space-y-1.5 flex-1">
                      <div className="flex items-center gap-2">
                        <div className="skeleton h-4 w-36" />
                        <div className="skeleton h-3.5 w-16" />
                      </div>
                      <div className="flex gap-1.5">
                        <div className="skeleton h-4 w-20" />
                        <div className="skeleton h-4 w-16" />
                      </div>
                    </div>
                    <div className="flex items-center gap-3">
                      <div className="skeleton h-4 w-14" />
                      <div className="skeleton h-4 w-14" />
                      <div className="skeleton h-8 w-8 rounded-md" />
                    </div>
                  </div>
                ),
              )}
            </div>
          </div>
        ) : filtered.length === 0 ? (
          <div className="empty-state py-16">
            <div className="empty-state-icon">
              {installedVersions.length === 0 ? <Sparkles /> : <Search />}
            </div>
            <p className="empty-state-title">
              {installedVersions.length === 0
                ? "还没有已安装的游戏版本"
                : "没有匹配搜索条件的游戏版本"}
            </p>
            <p className="max-w-sm">
              {installedVersions.length === 0
                ? "该 .minecraft/versions 下还没有任何已安装的游戏版本，点击右上角「安装版本」即可下载。"
                : `未找到包含「${query.trim()}」的版本名、MC 版本或组件。`}
            </p>
          </div>
        ) : (
          <div className="rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] divide-y divide-[var(--border-subtle)] overflow-hidden">
            {filtered.map((ver) => {
              const versionPresets = getPresetsForVersion(presets, ver.modsDir);
              const activeVersionPreset = getActivePresetForVersion(presets, ver.modsDir);
              const singlePreset = versionPresets.length === 1 ? versionPresets[0] : null;
              const isRenaming = renamingId === ver.id;
              const baseResourceDir = ver.isIsolated ? ver.versionDir : ver.rootPath;
              const runningInst = runningGames.find(
                (g) =>
                  g.versionId === ver.id &&
                  normalizePathForCompare(g.rootPath) === normalizePathForCompare(ver.rootPath),
              );
              const isLaunching = launchingVersionId === ver.id;
              const installMajor = resolveInstallableJavaMajor(ver.javaCompat.recommendedMajor);
              const javaMajor = extractJavaMajor(ver.javaCompat);

              const rowMenuItems: ActionMenuItem[] = [
                {
                  id: "open-workspace",
                  label: "实例工作台（光影/存档/配置）",
                  icon: <FolderCog className="w-3.5 h-3.5" />,
                  onSelect: () => setWorkspaceTarget({ version: ver, initialTab: "shaderpacks" }),
                },
                {
                  id: "manage-addons",
                  label: "管理插件 / 加载器",
                  icon: <Puzzle className="w-3.5 h-3.5" />,
                  onSelect: () => setManagingVersion(ver),
                },
                ...(onCreatePresetForVersion ? [{
                  id: "create-preset",
                  label: "为此版本新建预设",
                  icon: <FolderPlus className="w-3.5 h-3.5" />,
                  onSelect: () => onCreatePresetForVersion({
                    targetModsDir: ver.modsDir,
                    mcVersion: ver.mcVersion,
                    loader: getPrimaryLoader(ver),
                  }),
                }] : []),
                {
                  id: "link-preset",
                  label: "接入 Mod 预设",
                  icon: <Layers className="w-3.5 h-3.5" />,
                  onSelect: () => {
                    void linkVersionModsAsPreset(ver);
                  },
                },
                {
                  id: "export-modpack",
                  label: "导出为整合包",
                  icon: <Share2 className="w-3.5 h-3.5" />,
                  onSelect: () => setExportingVersion(ver),
                },
                {
                  id: "open-mods",
                  label: `打开 mods (${ver.modCount})`,
                  icon: <FolderOpen className="w-3.5 h-3.5" />,
                  dividerBefore: true,
                  onSelect: () => {
                    void handleOpenSubDir(ver.modsDir);
                  },
                },
                {
                  id: "open-shaders",
                  label: `打开光影 (${ver.shaderCount})`,
                  icon: <FolderOpen className="w-3.5 h-3.5" />,
                  onSelect: () => {
                    void handleOpenSubDir(baseResourceDir, "shaderpacks");
                  },
                },
                {
                  id: "open-resourcepacks",
                  label: `打开材质 (${ver.resourcepackCount})`,
                  icon: <FolderOpen className="w-3.5 h-3.5" />,
                  onSelect: () => {
                    void handleOpenSubDir(baseResourceDir, "resourcepacks");
                  },
                },
                {
                  id: "open-saves",
                  label: `打开存档 (${ver.saveCount})`,
                  icon: <FolderOpen className="w-3.5 h-3.5" />,
                  onSelect: () => {
                    void handleOpenSubDir(baseResourceDir, "saves");
                  },
                },
                {
                  id: "rename",
                  label: "重命名",
                  icon: <Edit3 className="w-3.5 h-3.5" />,
                  dividerBefore: true,
                  onSelect: () => {
                    setRenamingId(ver.id);
                    setRenameInput(ver.id);
                  },
                },
                {
                  id: "delete",
                  label: tVault("deleteVersion"),
                  icon: <Trash2 className="w-3.5 h-3.5" />,
                  danger: true,
                  onSelect: () => {
                    setAckDeleteSaves(false);
                    setPreserveSaves(Boolean(activeRoot?.id));
                    setConfirmDeleteVersion(ver);
                  },
                },
              ];

              return (
                <div
                  key={ver.id}
                  data-version-row="true"
                  onContextMenu={(e) => {
                    const primaryAction: ActionMenuItem = runningInst
                      ? {
                          id: "ver-stop",
                          label: "强制停止游戏",
                          icon: <Square className="w-3.5 h-3.5" />,
                          danger: true,
                          onSelect: () => void stopRunningGame(runningInst.instanceId),
                        }
                      : ver.javaCompat.status === "missing"
                        ? {
                            id: "ver-fix-java",
                            label: `安装 Java ${installMajor}`,
                            icon: <Wrench className="w-3.5 h-3.5" />,
                            onSelect: () => openInstallJavaModal(installMajor),
                          }
                        : {
                            id: "ver-launch",
                            label: "启动此版本",
                            icon: <Play className="w-3.5 h-3.5" />,
                            disabled: Boolean(launchingVersionId || checkingLaunchVersionId),
                            onSelect: () => void handleLaunchVersion(ver),
                          };
                    openContextMenu(
                      e,
                      [
                        primaryAction,
                        { ...rowMenuItems[0], dividerBefore: true },
                        ...rowMenuItems.slice(1),
                      ],
                      `版本「${ver.id}」操作`,
                    );
                  }}
                  className="min-h-[62px] px-4 py-2.5 flex items-center justify-between gap-4 hover:bg-[var(--bg-hover)]/50 transition-colors"
                >
                  {/* Left: Name + MC + Addons + Isolation */}
                  <div className="min-w-0 flex-1">
                    {isRenaming ? (
                      <div className="flex items-center gap-1.5 max-w-md">
                        <input
                          type="text"
                          autoFocus
                          value={renameInput}
                          onChange={(e) => setRenameInput(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") void handleConfirmRename(ver);
                            if (e.key === "Escape") setRenamingId(null);
                          }}
                          aria-label="新版本名称"
                          placeholder="输入新的版本名称"
                          className="input input-sm flex-1 min-w-0 bg-[var(--bg-surface)]"
                        />
                        <button
                          type="button"
                          onClick={() => void handleConfirmRename(ver)}
                          className="btn btn-sm btn-soft"
                        >
                          确定
                        </button>
                        <button
                          type="button"
                          onClick={() => setRenamingId(null)}
                          className="btn btn-sm btn-ghost"
                        >
                          取消
                        </button>
                      </div>
                    ) : (
                      <>
                        <div className="flex items-center gap-2 min-w-0">
                          <h3
                            title={ver.id}
                            className="text-[13px] font-semibold leading-5 text-[var(--text-primary)] truncate"
                          >
                            {ver.id}
                          </h3>
                          <span className="text-[11px] font-mono text-[var(--text-muted)] shrink-0">
                            MC {ver.mcVersion}
                          </span>
                          <Tooltip
                            content={
                              ver.isIsolated
                                ? "版本隔离：mods / 存档 / 资源包位于该版本独立文件夹"
                                : "共享目录：mods / 存档 / 资源包与根目录其他版本共用"
                            }
                          >
                            <span className="hidden @[620px]:inline-flex items-center gap-1 text-[11px] text-[var(--text-faint)] shrink-0">
                              <span
                                className={`w-1.5 h-1.5 rounded-full ${
                                  ver.isIsolated ? "bg-[var(--info)]" : "bg-[var(--text-faint)]"
                                }`}
                                aria-hidden="true"
                              />
                              {ver.isIsolated ? "独立目录" : "共享目录"}
                            </span>
                          </Tooltip>
                        </div>

                        <div className="mt-1 flex items-center gap-1.5 flex-wrap">
                          {singlePreset ? (
                            <button
                              type="button"
                              title={`${singlePreset.isActiveInDir ? "查看" : "应用"}预设「${singlePreset.name}」`}
                              className={`badge max-w-full cursor-pointer hover:underline ${
                                singlePreset.isActiveInDir ? "badge-accent" : ""
                              }`}
                              onClick={() => {
                                if (singlePreset.isActiveInDir) void selectPreset(singlePreset.id);
                                else setSwitchTargetPreset({ presetId: singlePreset.id, modsDir: ver.modsDir });
                              }}
                            >
                              <Layers />
                              <span className="truncate">
                                {singlePreset.isActiveInDir ? "✓ " : "应用 "}{singlePreset.name}
                              </span>
                            </button>
                          ) : versionPresets.length > 1 && (
                            <select
                              aria-label={`切换 ${ver.id} 的预设`}
                              className="input h-6 w-auto max-w-full truncate text-[11px]"
                              value={activeVersionPreset?.id ?? ""}
                              onChange={(e) => {
                                const presetId = e.currentTarget.value;
                                if (presetId && presetId !== activeVersionPreset?.id) {
                                  setSwitchTargetPreset({ presetId, modsDir: ver.modsDir });
                                }
                              }}
                            >
                              {!activeVersionPreset && <option value="" disabled>选择预设</option>}
                              {versionPresets.map((p) => (
                                <option key={p.id} value={p.id}>
                                  {p.isActiveInDir ? "✓ " : ""}{p.name}
                                </option>
                              ))}
                            </select>
                          )}
                          {ver.addons.length === 0 ? (
                            <span className="text-[11px] text-[var(--text-muted)]">纯净原版</span>
                          ) : (
                            ver.addons.map((addon, idx) => (
                              <Tooltip
                                key={`${addon.kind}-${idx}`}
                                content={
                                  addon.installMode === "mod_jar"
                                    ? `以 mods/ 插件形式安装 (${addon.fileName ?? ""})`
                                    : "集成于 version.json"
                                }
                              >
                                <span
                                  className={`badge font-medium ${getAddonBadgeClass(addon.kind)}`}
                                >
                                  {getAddonLabel(addon)}
                                  {addon.installMode === "mod_jar" ? " · Mod" : ""}
                                </span>
                              </Tooltip>
                            ))
                          )}
                        </div>
                      </>
                    )}
                  </div>

                  {/* Middle: Java Compatibility — quiet when ok, highlighted when warning/missing */}
                  <div className="shrink-0 flex items-center">
                    <Tooltip content={ver.javaCompat.message}>
                      {ver.javaCompat.status === "ok" ? (
                        <span className="text-xs text-[var(--text-muted)] tabular-nums whitespace-nowrap">
                          Java {javaMajor}
                        </span>
                      ) : ver.javaCompat.status === "warning" ? (
                        <span className="badge badge-warning whitespace-nowrap">
                          <AlertTriangle />
                          建议 Java {ver.javaCompat.recommendedMajor}
                        </span>
                      ) : (
                        <span className="badge badge-danger whitespace-nowrap">
                          <XCircle />
                          缺少 Java {ver.javaCompat.requiredMajor}
                        </span>
                      )}
                    </Tooltip>
                  </div>

                  {/* Right: Disk Size + Row Primary Action + Overflow Menu */}
                  <div className="flex items-center gap-2 shrink-0">
                    <Tooltip content="该版本占用的磁盘空间">
                      <span className="hidden @[580px]:inline-block text-xs text-[var(--text-muted)] tabular-nums w-[70px] text-right">
                        {formatBytes(ver.totalSize)}
                      </span>
                    </Tooltip>

                    {runningInst ? (
                      <Tooltip
                        content={`运行中 (PID ${runningInst.pid}) · 点击强制停止，未保存进度可能丢失`}
                      >
                        <button
                          type="button"
                          onClick={() => void stopRunningGame(runningInst.instanceId)}
                          className="btn btn-sm btn-danger-soft"
                        >
                          <span
                            className="w-1.5 h-1.5 rounded-full bg-rose-500 animate-pulse"
                            aria-hidden="true"
                          />
                          <Square className="fill-current !w-2.5 !h-2.5" />
                          停止
                        </button>
                      </Tooltip>
                    ) : ver.javaCompat.status === "missing" ? (
                      <Tooltip content={`一键安装兼容的 Java ${installMajor}`}>
                        <button
                          type="button"
                          onClick={() => openInstallJavaModal(installMajor)}
                          className="btn btn-sm bg-amber-500/15 hover:bg-amber-500/25 border-amber-500/35 text-amber-700 dark:text-amber-300 font-medium"
                        >
                          <Wrench />
                          修复 Java
                        </button>
                      </Tooltip>
                    ) : (
                      <Tooltip
                        content={
                          checkingLaunchVersionId === ver.id
                            ? tHealth(locale, "checking")
                            : isLaunching
                              ? `正在启动 ${ver.id}...`
                              : launchingVersionId || checkingLaunchVersionId
                                ? "另一个版本正在启动中，请稍候"
                                : `启动游戏版本 ${ver.id}`
                        }
                      >
                        <span className="inline-flex">
                          <button
                            type="button"
                            aria-label={`启动 ${ver.id}`}
                            disabled={Boolean(launchingVersionId || checkingLaunchVersionId)}
                            onClick={() => void handleLaunchVersion(ver)}
                            className="btn btn-secondary w-8 px-0 text-[var(--text-primary)]"
                          >
                            {isLaunching || checkingLaunchVersionId === ver.id ? (
                              <Loader2 className="animate-spin text-[var(--accent)]" />
                            ) : (
                              <Play className="fill-current !w-3.5 !h-3.5" />
                            )}
                          </button>
                        </span>
                      </Tooltip>
                    )}

                    <Tooltip content={tHealth(locale, "title")}>
                      <button
                        type="button"
                        aria-label={`${tHealth(locale, "title")}: ${ver.id}`}
                        onClick={() =>
                          setHealthCheckTarget({
                            presetId: resolveVersionHealthPresetIdFromPresets(
                              ver.modsDir,
                              presets,
                              config?.activePresetId,
                              config?.gameModsDir,
                            ),
                            versionId: ver.id,
                            rootPath: ver.rootPath,
                            maxMemoryMb,
                          })
                        }
                        className="btn-icon"
                      >
                        <ShieldCheck className="w-4 h-4" />
                      </button>
                    </Tooltip>

                    <Tooltip content="实例工作台：管理光影、材质、数据包、存档、配置与截图">
                      <button
                        type="button"
                        aria-label={`打开 ${ver.id} 实例工作台`}
                        onClick={() =>
                          setWorkspaceTarget({ version: ver, initialTab: "shaderpacks" })
                        }
                        className="btn-icon"
                      >
                        <FolderCog className="w-4 h-4" />
                      </button>
                    </Tooltip>

                    <ActionMenu
                      align="right"
                      trigger={<MoreHorizontal className="w-4 h-4" />}
                      triggerLabel={`更多 ${ver.id} 操作`}
                      triggerTooltip="更多操作"
                      triggerClassName="btn-icon"
                      items={rowMenuItems}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {switchTargetPreset && (
        <SwitchConfirmModal
          presetId={switchTargetPreset.presetId}
          initialTargetModsDir={switchTargetPreset.modsDir}
          onClose={() => setSwitchTargetPreset(null)}
        />
      )}

      {showVault && (
        <WorldVaultModal
          key={activeRoot?.id}
          open={showVault}
          onClose={() => setShowVault(false)}
          versions={installedVersions
            .filter((v) => activeRoot &&
              normalizePathForCompare(v.rootPath) === normalizePathForCompare(activeRoot.path))
            .map(({ id, versionDir }) => ({ id, gameDir: versionDir }))}
          onRestored={() => void refreshInstalledVersions()}
        />
      )}

      {/* Delete Confirmation Modal */}
      {confirmDeleteVersion && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby="delete-version-confirm-title"
          onClick={(e) => {
            if (!deleting && e.target === e.currentTarget) setConfirmDeleteVersion(null);
          }}
          className="modal-backdrop"
        >
          <div className="modal-panel max-w-md">
            <div className="modal-header">
              <h2 id="delete-version-confirm-title" className="modal-title wrap-anywhere">
                <Trash2 className="text-[var(--danger)]" />
                {tVault("deleteTitle", { version: confirmDeleteVersion.id })}
              </h2>
              <button
                type="button"
                aria-label={tVault("close")}
                disabled={deleting}
                onClick={() => setConfirmDeleteVersion(null)}
                className="modal-close"
              >
                <X />
              </button>
            </div>
            <div className="modal-body text-[var(--text-secondary)] space-y-3">
              {isDeletingVersionBlocked ? (
                <div role="alert" className="flex items-start gap-2 text-[var(--danger)]">
                  <AlertTriangle className="size-4 shrink-0 mt-0.5" />
                  {tVault(isDeletingVersionRunning ? "running" : "launching")}
                </div>
              ) : (
                <>
                  <p>{tVault("deleteQuestion")}</p>
                  {activeRoot?.id && (
                    <label className="flex items-start gap-2 cursor-pointer font-medium text-[var(--text-primary)]">
                      <input
                        type="checkbox"
                        checked={preserveSaves}
                        disabled={deleting}
                        onChange={(e) => {
                          setPreserveSaves(e.target.checked);
                          setAckDeleteSaves(false);
                        }}
                        className="mt-1 accent-[var(--accent)]"
                      />
                      {tVault("preserve")}
                    </label>
                  )}
                  <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3 space-y-2">
                    <div className="flex items-start gap-2">
                      {preserving
                        ? <Archive className="size-4 shrink-0 mt-0.5 text-[var(--accent)]" />
                        : <AlertTriangle className="size-4 shrink-0 mt-0.5 text-amber-500" />}
                      <p>{tVault(preserving ? "preserveHint" : "discardHint")}</p>
                    </div>
                    {deleteCheckPending ? (
                      <div role="status" className="flex items-center gap-1.5">
                        <Loader2 className="size-3.5 animate-spin text-[var(--accent)]" />
                        {tVault("checking")}
                      </div>
                    ) : deleteSaveCheck.status === "error" ? (
                      <p role="alert" className="text-[var(--danger)] wrap-anywhere">
                        {tVault("checkFailed", { error: deleteSaveCheck.error })}
                      </p>
                    ) : (
                      <p className="text-[var(--text-primary)]">
                        {tVault(deleteSaveCheck.isIsolated ? "isolated" : "shared", {
                          worlds: deleteSaveCheck.saveCount,
                          backups: deleteSaveCheck.backupCount,
                        })}
                      </p>
                    )}
                    <div className="flex flex-wrap items-center gap-1.5">
                      <button
                        type="button"
                        disabled={deleting}
                        onClick={() => void handleOpenSubDir(confirmDeleteVersion.versionDir)}
                        className="btn btn-sm btn-secondary"
                      >
                        <FolderOpen />
                        {tVault("openDir")}
                      </button>
                      <button
                        type="button"
                        disabled={deleting}
                        onClick={() => {
                          setConfirmDeleteVersion(null);
                          setWorkspaceTarget({ version: confirmDeleteVersion, initialTab: "saves" });
                        }}
                        className="btn btn-sm btn-ghost"
                      >
                        <FolderCog />
                        {tVault("viewSaves")}
                      </button>
                    </div>
                    {deleteRequiresSaveAck && (
                      <label className="flex items-start gap-2 cursor-pointer text-[var(--text-primary)]">
                        <input
                          type="checkbox"
                          checked={ackDeleteSaves}
                          disabled={deleting}
                          onChange={(e) => setAckDeleteSaves(e.target.checked)}
                          className="mt-1 accent-rose-500"
                        />
                        {tVault(deleteSaveCheck.status === "error" ? "acknowledgeError" : "acknowledgeLoss")}
                      </label>
                    )}
                  </div>
                </>
              )}
            </div>
            <div className="modal-footer">
              <button
                type="button"
                disabled={deleting}
                onClick={() => setConfirmDeleteVersion(null)}
                className="btn btn-ghost"
              >
                {tVault("cancel")}
              </button>
              <button
                type="button"
                disabled={deleteDisabled}
                onClick={() => void handleDeleteVersion(confirmDeleteVersion)}
                className="btn btn-danger"
              >
                {deleting || deleteCheckPending ? <Loader2 className="animate-spin" /> : <Trash2 />}
                {deleting ? tVault(preserving ? "preserving" : "deleting") : tVault("confirmDelete")}
              </button>
            </div>
          </div>
        </div>
      )}

      {showInstallModal && activeRoot && (
        <InstallVersionModal
          rootPath={activeRoot.path}
          onClose={() => setShowInstallModal(false)}
        />
      )}

      {managingVersion && (
        <ManageAddonsModal
          version={
            installedVersions.find((v) => v.id === managingVersion.id) ?? managingVersion
          }
          onClose={() => setManagingVersion(null)}
        />
      )}

      {exportingVersion && (
        <ExportModal
          version={
            installedVersions.find((v) => v.id === exportingVersion.id) ?? exportingVersion
          }
          onClose={() => setExportingVersion(null)}
        />
      )}

      {healthCheckTarget && (
        <HealthCheckModal
          open={Boolean(healthCheckTarget)}
          presetId={healthCheckTarget.presetId}
          gameRootId={activeRoot?.id ?? null}
          versionId={healthCheckTarget.versionId}
          versionLabel={healthCheckTarget.versionId}
          initialReport={healthCheckTarget.initialReport ?? null}
          onClose={() => setHealthCheckTarget(null)}
          onOpenMissingDeps={(pid) => {
            setHealthCheckTarget(null);
            void selectPreset(pid);
            setActiveView("preset");
          }}
          onOpenInstallJava={(major) => {
            setHealthCheckTarget(null);
            openInstallJavaModal(major);
          }}
          onOpenInstallVersion={
            activeRoot
              ? () => {
                  setHealthCheckTarget(null);
                  setShowInstallModal(true);
                }
              : undefined
          }
          onProceedLaunch={() => {
            const target = healthCheckTarget;
            setHealthCheckTarget(null);
            if (target) {
              void launchGameVersion({
                rootPath: target.rootPath,
                versionId: target.versionId,
                accountId: activeAccount?.id ?? null,
                maxMemoryMb: target.maxMemoryMb,
              });
            }
          }}
          onRefreshAfterFix={() => {
            void refreshAll();
            void refreshEnvironment();
            if (activeRoot) {
              void refreshInstalledVersions(activeRoot.path);
            }
          }}
        />
      )}

      {workspaceTarget && (
        <InstanceWorkspaceModal
          version={
            installedVersions.find(
              (v) =>
                v.id === workspaceTarget.version.id &&
                normalizePathForCompare(v.rootPath) ===
                  normalizePathForCompare(workspaceTarget.version.rootPath),
            ) ?? workspaceTarget.version
          }
          initialTab={workspaceTarget.initialTab}
          onClose={() => setWorkspaceTarget(null)}
          onAssetsChanged={() => void refreshInstalledVersions(workspaceTarget.version.rootPath)}
        />
      )}
    </div>
  );
}
