import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  Cpu,
  Download,
  Edit3,
  FolderOpen,
  FolderPlus,
  Gamepad2,
  HardDrive,
  Layers,
  Loader2,
  MemoryStick,
  Play,
  Puzzle,
  RefreshCw,
  Search,
  Sparkles,
  Square,
  Trash2,
  XCircle,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api } from "../api/tauri";
import { resolveInstallableJavaMajor } from "../config/java";
import { useAppStore } from "../store/useAppStore";
import type { InstalledVersion, VersionAddon } from "../types";
import { formatBytes, joinPath, normalizePathForCompare } from "../utils/format";
import { InstallVersionModal } from "./modals/InstallVersionModal";
import { ManageAddonsModal } from "./modals/ManageAddonsModal";
import { PlayerAvatar } from "./PlayerAvatar";
import { Tooltip } from "./ui/Tooltip";

function getAddonBadgeClass(kind: string): string {
  switch (kind.toLowerCase()) {
    case "fabric":
      return "bg-amber-500/12 text-amber-600 dark:text-amber-300 border-amber-500/25";
    case "neoforge":
      return "bg-orange-500/12 text-orange-600 dark:text-orange-300 border-orange-500/25";
    case "forge":
      return "bg-sky-500/12 text-sky-600 dark:text-sky-300 border-sky-500/25";
    case "quilt":
      return "bg-purple-500/12 text-purple-600 dark:text-purple-300 border-purple-500/25";
    case "optifine":
      return "bg-emerald-500/12 text-emerald-600 dark:text-emerald-300 border-emerald-500/25";
    case "liteloader":
      return "bg-indigo-500/12 text-indigo-600 dark:text-indigo-300 border-indigo-500/25";
    default:
      return "bg-slate-500/12 text-slate-600 dark:text-slate-300 border-slate-500/25";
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

const RAM_OPTIONS_MB = [2048, 3072, 4096, 6144, 8192, 12288, 16384];

/** Secondary toolbar button (header) — same 32px height as selects and the primary CTA. */
const TOOLBAR_BTN = "btn btn-secondary";

/** Small resource-folder chip inside a version card. */
const RESOURCE_CHIP =
  "h-6 inline-flex items-center gap-1 px-2 rounded-lg bg-[var(--bg-elevated)] border border-transparent hover:border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors whitespace-nowrap";

export function VersionsView() {
  const config = useAppStore((s) => s.config);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const versionsLoading = useAppStore((s) => s.versionsLoading);
  const selectGameRoot = useAppStore((s) => s.selectGameRoot);
  const addGameRoot = useAppStore((s) => s.addGameRoot);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const renameVersion = useAppStore((s) => s.renameVersion);
  const deleteVersion = useAppStore((s) => s.deleteVersion);
  const linkVersionModsAsPreset = useAppStore((s) => s.linkVersionModsAsPreset);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const openInstallJavaModal = useAppStore((s) => s.openInstallJavaModal);
  const pushToast = useAppStore((s) => s.pushToast);
  const launchProfile = useAppStore((s) => s.launchProfile);
  const saveLaunchProfile = useAppStore((s) => s.saveLaunchProfile);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const stopRunningGame = useAppStore((s) => s.stopRunningGame);
  const runningGames = useAppStore((s) => s.runningGames);
  const launchingVersionId = useAppStore((s) => s.launchingVersionId);
  const accounts = useAppStore((s) => s.accounts);
  const avatarVersion = useAppStore((s) => s.avatarVersion);
  const openAccountModal = useAppStore((s) => s.openAccountModal);

  const [query, setQuery] = useState("");
  const [showInstallModal, setShowInstallModal] = useState(false);
  const [managingVersion, setManagingVersion] = useState<InstalledVersion | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameInput, setRenameInput] = useState("");
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [maxMemInput, setMaxMemInput] = useState(launchProfile?.maxMemoryMb ?? 4096);

  const activeAccount = useMemo(
    () => accounts.find((a) => a.isActive) ?? accounts[0] ?? null,
    [accounts],
  );

  useEffect(() => {
    if (launchProfile) {
      setMaxMemInput(launchProfile.maxMemoryMb);
    }
  }, [launchProfile]);

  const activeRoot =
    gameRoots.find((r) => r.id === config?.activeGameRootId) ?? gameRoots[0] ?? null;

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

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Header */}
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-4 flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
        <div className="min-w-0 flex items-center gap-3">
          <div className="w-10 h-10 rounded-xl bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
            <Gamepad2 className="w-5 h-5" />
          </div>
          <div className="min-w-0 space-y-1">
            <div className="flex items-center gap-2">
              <h1 className="text-lg font-bold tracking-tight leading-6 text-[var(--text-primary)]">游戏版本管理</h1>
              <span className="badge tabular-nums">{installedVersions.length} 个版本</span>
            </div>
            <p className="text-xs text-[var(--text-secondary)] leading-relaxed">
              自动识别 Forge / NeoForge / Fabric / Quilt / OptiFine 等组件栈、Java 兼容性与版本隔离目录。
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 flex-wrap">
          {gameRoots.length > 0 && (
            <Tooltip
              content={activeRoot ? `当前游戏目录：${activeRoot.path}` : "切换游戏根目录"}
              side="bottom"
            >
              <select
                value={activeRoot?.id ?? ""}
                onChange={(e) => void selectGameRoot(e.target.value)}
                aria-label="当前游戏根目录"
                className="input h-8 w-auto pr-2 max-w-[200px] xl:max-w-[240px] truncate"
              >
                {gameRoots.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.name} ({r.versionCount})
                  </option>
                ))}
              </select>
            </Tooltip>
          )}

          <Tooltip content="手动选择其他磁盘的 .minecraft 根目录（如 D:\Minecraft）" side="bottom">
            <button type="button" onClick={() => void handleAddRoot()} className={TOOLBAR_BTN}>
              <FolderPlus className="text-sky-600 dark:text-sky-400" />
              自选游戏目录
            </button>
          </Tooltip>

          <Tooltip content="在 CraftShelf 所在目录直接创建便携 .minecraft 文件夹，不占 C 盘" side="bottom">
            <button type="button" onClick={() => void handleUsePortableMcDir()} className={TOOLBAR_BTN}>
              <FolderOpen className="text-[var(--accent-text)]" />
              程序目录建库
            </button>
          </Tooltip>

          <Tooltip content={versionsLoading ? "正在扫描..." : "重新扫描当前目录版本"} side="bottom">
            <button
              type="button"
              onClick={() => void refreshInstalledVersions()}
              aria-label="重新扫描当前目录版本"
              className="btn btn-secondary w-8 px-0 text-[var(--text-secondary)]"
            >
              <RefreshCw className={versionsLoading ? "animate-spin text-[var(--accent)]" : ""} />
            </button>
          </Tooltip>

          <Tooltip
            content={activeRoot ? "下载并安装新的 Minecraft 版本及加载器" : "请先添加或选择 .minecraft 游戏目录"}
            side="bottom"
          >
            <span className="inline-flex">
              <button
                type="button"
                disabled={!activeRoot}
                onClick={() => setShowInstallModal(true)}
                className="btn btn-primary px-4"
              >
                <Download />
                安装新版本
              </button>
            </span>
          </Tooltip>
        </div>
      </div>

      {/* Sub-toolbar + Quick Launch Settings */}
      {activeRoot && (
        <div className="shrink-0 px-6 py-2.5 border-b border-[var(--border-subtle)] flex flex-wrap items-center justify-between gap-x-3 gap-y-2 bg-[var(--bg-app)]">
          <div className="flex items-center gap-2 flex-wrap flex-1 min-w-[260px]">
            <div className="relative min-w-[180px] max-w-[260px] flex-1">
              <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索版本名或组件..."
                aria-label="搜索版本名或组件"
                className="input h-8 pl-8 bg-[var(--bg-surface)]"
              />
            </div>

            {/* Quick Launch Account & Memory Bar */}
            <div className="h-8 flex items-center gap-2 pl-1.5 pr-2.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] hover:border-[var(--border-strong)] text-xs transition-all">
              <Tooltip
                content={
                  activeAccount
                    ? `当前账号：${activeAccount.username}（${activeAccount.accountType === "microsoft" ? "微软正版" : "离线模式"}）\n点击切换或登录微软正版账号`
                    : "点击配置启动账号或登录微软正版"
                }
                side="bottom"
              >
                <button
                  type="button"
                  onClick={() => openAccountModal()}
                  className="h-6 px-1.5 rounded-lg flex items-center gap-1.5 hover:bg-[var(--bg-hover)] transition-colors max-w-[190px]"
                >
                  <PlayerAvatar
                    uuid={activeAccount?.uuid ?? ""}
                    username={activeAccount?.username ?? launchProfile?.playerName ?? "Player"}
                    accountType={activeAccount?.accountType ?? "offline"}
                    hasAvatar={activeAccount?.hasAvatar ?? false}
                    size="xs"
                    cacheKey={avatarVersion}
                  />
                  <span className="font-medium text-[var(--text-primary)] truncate">
                    {activeAccount?.username ?? launchProfile?.playerName ?? "Player"}
                  </span>
                  <span
                    className={`shrink-0 px-1 py-0.2 rounded text-[10px] font-semibold ${
                      activeAccount?.accountType === "microsoft"
                        ? activeAccount.tokenStatus === "relogin_required"
                          ? "bg-amber-500/15 text-amber-600 dark:text-amber-300"
                          : "bg-emerald-500/15 text-emerald-600 dark:text-emerald-300"
                        : "bg-[var(--bg-elevated)] text-[var(--text-muted)]"
                    }`}
                  >
                    {activeAccount?.accountType === "microsoft"
                      ? activeAccount.tokenStatus === "relogin_required"
                        ? "需重登"
                        : "正版"
                      : "离线"}
                  </span>
                  <ChevronDown className="w-3 h-3 text-[var(--text-muted)] shrink-0" />
                </button>
              </Tooltip>
              <span className="w-px h-4 bg-[var(--border-strong)] shrink-0" aria-hidden />
              <MemoryStick className="w-3.5 h-3.5 text-[var(--text-muted)] shrink-0" />
              <span className="sr-only">最大内存</span>
              <select
                value={maxMemInput}
                onChange={(e) => {
                  const val = Number(e.target.value);
                  setMaxMemInput(val);
                  const fallbackName = activeAccount?.username ?? launchProfile?.playerName ?? "Player";
                  const base = launchProfile ?? {
                    playerName: fallbackName,
                    maxMemoryMb: val,
                    minMemoryMb: 512,
                    javaPath: null,
                    windowWidth: 1280,
                    windowHeight: 720,
                    extraJvmArgs: "",
                  };
                  void saveLaunchProfile({ ...base, maxMemoryMb: val });
                }}
                aria-label="最大内存"
                className="bg-transparent text-[var(--text-primary)] font-mono text-[11px] focus:outline-none focus-visible:outline-none"
              >
                {RAM_OPTIONS_MB.map((mb) => (
                  <option key={mb} value={mb} className="bg-[var(--bg-surface)] text-[var(--text-primary)]">
                    {mb / 1024} GB
                  </option>
                ))}
                {!RAM_OPTIONS_MB.includes(maxMemInput) && (
                  <option
                    value={maxMemInput}
                    className="bg-[var(--bg-surface)] text-[var(--text-primary)]"
                  >
                    {(maxMemInput / 1024).toFixed(maxMemInput % 1024 === 0 ? 0 : 1)} GB ({maxMemInput} MB)
                  </option>
                )}
              </select>
            </div>
          </div>

          <Tooltip content={`在资源管理器中打开：\n${activeRoot.path}`} side="bottom">
            <button
              type="button"
              onClick={() => void handleOpenSubDir(activeRoot.path)}
              className="h-7 px-2 -mr-2 rounded-lg text-[11px] font-mono text-[var(--text-muted)] hover:text-[var(--accent-text)] hover:bg-[var(--bg-hover)] flex items-center gap-1.5 min-w-0 max-w-md transition-colors"
            >
              <FolderOpen className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">{activeRoot.path}</span>
            </button>
          </Tooltip>
        </div>
      )}

      {/* Main Content */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4">
        {!activeRoot ? (
          <div className="empty-state h-full min-h-[280px] rounded-2xl border-2 border-dashed border-[var(--border-strong)] p-8">
            <div className="empty-state-icon text-[var(--accent)]">
              <Gamepad2 />
            </div>
            <h3 className="empty-state-title">尚未发现 .minecraft 游戏根目录</h3>
            <p className="text-[var(--text-secondary)] max-w-md">
              可以手动选择一个已有的 <code className="text-[11px]">.minecraft</code> 目录，或前往「运行环境」页面重新扫描本机启动器（支持 PCL2、HMCL、官方、Prism、Modrinth）。
            </p>
            <div className="mt-2 flex flex-wrap items-center justify-center gap-2">
              <button type="button" onClick={() => void handleAddRoot()} className="btn btn-primary">
                <FolderPlus />
                手动选择 .minecraft 目录
              </button>
              <button
                type="button"
                onClick={() => setActiveView("environment")}
                className="btn btn-secondary"
              >
                前往运行环境检测
              </button>
            </div>
          </div>
        ) : versionsLoading ? (
          <div className="space-y-3" aria-busy>
            <div className="flex items-center gap-2 text-xs text-[var(--text-muted)]" role="status">
              <Loader2 className="w-4 h-4 animate-spin text-[var(--accent)]" />
              <span>正在深度解析版本配置与组件栈...</span>
            </div>
            <div className="grid grid-cols-1 @[780px]:grid-cols-2 gap-3.5">
              {Array.from({ length: Math.min(Math.max(installedVersions.length, 2), 4) }).map((_, idx) => (
                <div key={idx} aria-hidden className="card p-4 flex flex-col gap-3.5">
                  <div className="space-y-2.5">
                    <div className="flex items-center gap-2">
                      <div className="skeleton h-4 w-32" />
                      <div className="skeleton h-4 w-16" />
                    </div>
                    <div className="flex gap-1.5">
                      <div className="skeleton h-5 w-20" />
                      <div className="skeleton h-5 w-16" />
                    </div>
                    <div className="skeleton h-7 w-full rounded-xl" />
                  </div>
                  <div className="pt-2.5 border-t border-[var(--border-subtle)] flex gap-1.5">
                    <div className="skeleton h-6 w-14" />
                    <div className="skeleton h-6 w-12" />
                    <div className="skeleton h-6 w-12" />
                  </div>
                  <div className="skeleton h-9 w-full rounded-xl" />
                </div>
              ))}
            </div>
          </div>
        ) : filtered.length === 0 ? (
          <div className="empty-state py-16">
            <div className="empty-state-icon">
              {installedVersions.length === 0 ? <Sparkles /> : <Search />}
            </div>
            <p className="empty-state-title">
              {installedVersions.length === 0 ? "还没有已安装的游戏版本" : "没有匹配搜索条件的游戏版本"}
            </p>
            <p className="max-w-sm">
              {installedVersions.length === 0
                ? "该 .minecraft/versions 下还没有任何已安装的游戏版本，可一键下载原版或带加载器的版本。"
                : `未找到包含「${query.trim()}」的版本名、MC 版本或组件。`}
            </p>
            {installedVersions.length === 0 && (
              <button
                type="button"
                onClick={() => setShowInstallModal(true)}
                className="btn btn-primary mt-2"
              >
                <Download />
                安装第一个游戏版本
              </button>
            )}
          </div>
        ) : (
          <div className="grid grid-cols-1 @[780px]:grid-cols-2 gap-3.5">
            {filtered.map((ver) => {
              const isRenaming = renamingId === ver.id;
              const isDeleting = deletingId === ver.id;
              const baseResourceDir = ver.isIsolated ? ver.versionDir : ver.rootPath;

              return (
                <div
                  key={ver.id}
                  className="card p-4 flex flex-col justify-between gap-3.5 hover:border-[var(--border-strong)] hover:shadow-[var(--shadow-md)] transition-[border-color,box-shadow] animate-fade-in"
                >
                  {/* Top: Version Name + MC + Addons */}
                  <div className="space-y-2.5">
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0 flex-1">
                        {isRenaming ? (
                          <div className="flex items-center gap-1.5">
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
                              className="input input-sm flex-1 min-w-0"
                            />
                            <button
                              type="button"
                              onClick={() => void handleConfirmRename(ver)}
                              className="btn btn-sm btn-primary"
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
                          <div className="flex items-center gap-2 flex-wrap min-w-0">
                            <h3
                              title={ver.id}
                              className="min-w-0 max-w-full text-sm font-bold leading-snug text-[var(--text-primary)] truncate"
                            >
                              {ver.id}
                            </h3>
                            <span className="badge font-mono font-medium text-[11px]">MC {ver.mcVersion}</span>
                            <Tooltip
                              content={
                                ver.isIsolated
                                  ? "版本隔离：mods / 存档 / 资源包位于该版本自己的文件夹"
                                  : "共享目录：mods / 存档 / 资源包与同根目录下其他版本共用"
                              }
                            >
                              <span className={`badge font-medium ${ver.isIsolated ? "badge-info" : ""}`}>
                                {ver.isIsolated ? "版本隔离" : "共享目录"}
                              </span>
                            </Tooltip>
                          </div>
                        )}
                      </div>

                      <div className="flex items-center gap-0.5 shrink-0 -mr-1 -mt-0.5">
                        <Tooltip content="重命名版本">
                            <button
                              type="button"
                              aria-label="重命名版本"
                              onClick={() => {
                                setRenamingId(ver.id);
                                setRenameInput(ver.id);
                              }}
                              className="btn-icon"
                            >
                              <Edit3 className="!w-3.5 !h-3.5" />
                            </button>
                          </Tooltip>
                        {isDeleting ? (
                          <div
                            role="group"
                            aria-label="确认删除该版本"
                            className="flex items-center gap-1 pl-2 pr-0.5 h-7 rounded-lg bg-rose-500/10 border border-rose-500/30 text-[11px] animate-fade-in"
                          >
                            <span className="text-rose-600 dark:text-rose-300 whitespace-nowrap">删除此版本？</span>
                            <button
                              type="button"
                              onClick={() => {
                                setDeletingId(null);
                                void deleteVersion(ver.rootPath, ver.id);
                              }}
                              className="btn btn-danger h-6 px-2 rounded-md text-[11px]"
                            >
                              确认删除
                            </button>
                            <button
                              type="button"
                              onClick={() => setDeletingId(null)}
                              className="btn btn-ghost h-6 px-2 rounded-md text-[11px]"
                            >
                              取消
                            </button>
                          </div>
                        ) : (
                          <Tooltip content="删除该版本">
                            <button
                              type="button"
                              aria-label="删除该版本"
                              onClick={() => setDeletingId(ver.id)}
                              className="btn-icon hover:!text-rose-500 hover:!bg-rose-500/10"
                            >
                              <Trash2 className="!w-3.5 !h-3.5" />
                            </button>
                          </Tooltip>
                        )}
                      </div>
                    </div>

                    {/* Installed Component Stack */}
                    <div className="flex items-center gap-1.5 flex-wrap">
                      {ver.addons.length === 0 ? (
                        <span className="badge font-medium text-[11px] text-[var(--text-muted)]">纯净原版</span>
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
                            <span className={`badge font-medium text-[11px] ${getAddonBadgeClass(addon.kind)}`}>
                              {getAddonLabel(addon)}
                              {addon.installMode === "mod_jar" ? " · Mod" : ""}
                            </span>
                          </Tooltip>
                        ))
                      )}
                    </div>

                    {/* Java Compat Indicator */}
                    <Tooltip content={ver.javaCompat.message}>
                      <div
                        className={`min-h-7 px-2.5 py-1 rounded-lg text-[11px] flex items-center justify-between gap-2 border ${
                          ver.javaCompat.status === "ok"
                            ? "bg-[var(--accent-soft)] border-emerald-500/20 text-[var(--accent-text)]"
                            : ver.javaCompat.status === "warning"
                              ? "bg-amber-500/10 border-amber-500/25 text-amber-700 dark:text-amber-300"
                              : "bg-rose-500/10 border-rose-500/25 text-rose-600 dark:text-rose-300"
                        }`}
                      >
                        <div className="flex items-center gap-1.5 min-w-0">
                          {ver.javaCompat.status === "ok" ? (
                            <CheckCircle2 className="w-3.5 h-3.5 shrink-0" />
                          ) : ver.javaCompat.status === "warning" ? (
                            <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                          ) : (
                            <XCircle className="w-3.5 h-3.5 shrink-0" />
                          )}
                          <Cpu className="w-3 h-3 shrink-0 opacity-75" />
                          <span className="truncate">{ver.javaCompat.message}</span>
                        </div>
                        {ver.javaCompat.status !== "ok" && (() => {
                          const installMajor = resolveInstallableJavaMajor(ver.javaCompat.recommendedMajor);
                          return (
                            <button
                              type="button"
                              onClick={() => openInstallJavaModal(installMajor)}
                              className="shrink-0 h-5 px-2 rounded-md text-[10px] font-semibold bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)] border border-[var(--border-strong)] inline-flex items-center gap-1 transition-colors"
                            >
                              <Download className="w-2.5 h-2.5" />
                              安装 Java {installMajor}
                            </button>
                          );
                        })()}
                      </div>
                    </Tooltip>
                  </div>

                  {/* Resource Quick Chips */}
                  <div className="flex items-center justify-between gap-2 pt-2.5 border-t border-[var(--border-subtle)] text-[11px]">
                    <div className="flex items-center gap-1.5 flex-wrap">
                      {(
                        [
                          ["Mods", ver.modCount, "打开 mods 文件夹", () => void handleOpenSubDir(ver.modsDir)],
                          ["光影", ver.shaderCount, "打开 shaderpacks 文件夹", () => void handleOpenSubDir(baseResourceDir, "shaderpacks")],
                          ["材质", ver.resourcepackCount, "打开 resourcepacks 文件夹", () => void handleOpenSubDir(baseResourceDir, "resourcepacks")],
                          ["存档", ver.saveCount, "打开 saves 文件夹", () => void handleOpenSubDir(baseResourceDir, "saves")],
                        ] as const
                      ).map(([label, count, tip, onOpen]) => (
                        <Tooltip key={label} content={tip}>
                          <button type="button" onClick={onOpen} className={RESOURCE_CHIP}>
                            {label}
                            <span className="font-semibold tabular-nums text-[var(--text-primary)]">{count}</span>
                          </button>
                        </Tooltip>
                      ))}
                    </div>
                    <Tooltip content="该版本占用的磁盘空间">
                      <span className="flex items-center gap-1 text-[var(--text-muted)] tabular-nums shrink-0">
                        <HardDrive className="w-3 h-3" />
                        {formatBytes(ver.totalSize)}
                      </span>
                    </Tooltip>
                  </div>

                  {/* Action Buttons */}
                  {(() => {
                    const runningInst = runningGames.find(
                      (g) =>
                        g.versionId === ver.id &&
                        normalizePathForCompare(g.rootPath) === normalizePathForCompare(ver.rootPath),
                    );
                    const isLaunching = launchingVersionId === ver.id;
                    return (
                      <div className="space-y-2">
                        {runningInst ? (
                          <Tooltip content={`强制结束进程 PID ${runningInst.pid}，未保存的游戏进度可能丢失`}>
                            <button
                              type="button"
                              onClick={() => void stopRunningGame(runningInst.instanceId)}
                              className="btn btn-lg w-full font-semibold bg-rose-500/12 hover:bg-rose-500 text-rose-600 dark:text-rose-300 hover:text-white dark:hover:text-white border-rose-500/35 hover:border-rose-500"
                            >
                              <span className="relative flex w-2 h-2 shrink-0" aria-hidden>
                                <span className="absolute inline-flex w-full h-full rounded-full bg-rose-500 opacity-60 motion-safe:animate-ping" />
                                <span className="relative inline-flex w-2 h-2 rounded-full bg-rose-500" />
                              </span>
                              <span className="truncate">
                                运行中 (PID {runningInst.pid}) · 点击强制停止
                              </span>
                              <Square className="fill-current !w-3 !h-3" />
                            </button>
                          </Tooltip>
                        ) : (
                          <Tooltip
                            content={
                              launchingVersionId && !isLaunching ? "另一个版本正在启动中，请稍候" : null
                            }
                          >
                            <span className="flex w-full">
                              <button
                                type="button"
                                disabled={Boolean(launchingVersionId)}
                                onClick={() =>
                                  void launchGameVersion({
                                    rootPath: ver.rootPath,
                                    versionId: ver.id,
                                    accountId: activeAccount?.id ?? null,
                                    maxMemoryMb: Number(maxMemInput) || 4096,
                                  })
                                }
                                className={`btn btn-lg btn-primary w-full ${isLaunching ? "disabled:opacity-80 cursor-wait" : ""}`}
                              >
                                {isLaunching ? (
                                  <Loader2 className="animate-spin" />
                                ) : (
                                  <Play className="fill-current" />
                                )}
                                {isLaunching ? "正在补全并启动..." : "一键启动游戏"}
                              </button>
                            </span>
                          </Tooltip>
                        )}
                        <div className="grid grid-cols-2 gap-2">
                          <Tooltip content="安装、升级或移除 Forge / Fabric / OptiFine 等组件">
                            <button
                              type="button"
                              onClick={() => setManagingVersion(ver)}
                              className="btn btn-secondary min-w-0"
                            >
                              <Puzzle className="text-violet-500 dark:text-violet-400" />
                              <span className="truncate">管理插件 / 加载器</span>
                            </button>
                          </Tooltip>

                          <Tooltip content="将该版本的 mods 文件夹接入为一个 Mod 预设，便于统一管理">
                            <button
                              type="button"
                              onClick={() => void linkVersionModsAsPreset(ver)}
                              className="btn btn-soft min-w-0"
                            >
                              <Layers />
                              <span className="truncate">接入 Mod 预设</span>
                            </button>
                          </Tooltip>
                        </div>
                      </div>
                    );
                  })()}
                </div>
              );
            })}
          </div>
        )}
      </div>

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
    </div>
  );
}
