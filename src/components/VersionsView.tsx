import {
  AlertTriangle,
  CheckCircle2,
  Cpu,
  Download,
  Edit3,
  FolderOpen,
  FolderPlus,
  Gamepad2,
  Layers,
  Loader2,
  Play,
  Puzzle,
  RefreshCw,
  Search,
  Sparkles,
  Square,
  Trash2,
  User,
  XCircle,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import type { InstalledVersion, VersionAddon } from "../types";
import { formatBytes, joinPath, normalizePathForCompare } from "../utils/format";
import { InstallVersionModal } from "./modals/InstallVersionModal";
import { ManageAddonsModal } from "./modals/ManageAddonsModal";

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
  const pushToast = useAppStore((s) => s.pushToast);
  const launchProfile = useAppStore((s) => s.launchProfile);
  const saveLaunchProfile = useAppStore((s) => s.saveLaunchProfile);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const stopRunningGame = useAppStore((s) => s.stopRunningGame);
  const runningGames = useAppStore((s) => s.runningGames);
  const launchingVersionId = useAppStore((s) => s.launchingVersionId);

  const [query, setQuery] = useState("");
  const [showInstallModal, setShowInstallModal] = useState(false);
  const [managingVersion, setManagingVersion] = useState<InstalledVersion | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameInput, setRenameInput] = useState("");
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [playerNameInput, setPlayerNameInput] = useState(launchProfile?.playerName ?? "Player");
  const [maxMemInput, setMaxMemInput] = useState(launchProfile?.maxMemoryMb ?? 4096);

  useEffect(() => {
    if (launchProfile) {
      setPlayerNameInput(launchProfile.playerName);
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

  const handleSaveQuickLaunch = async () => {
    const nextPlayer = playerNameInput.trim() || "Player";
    const nextMaxMem = Number(maxMemInput) || 4096;
    const prevPlayer = launchProfile?.playerName ?? "Player";
    const prevMaxMem = launchProfile?.maxMemoryMb ?? 4096;
    if (nextPlayer === prevPlayer && nextMaxMem === prevMaxMem) {
      if (playerNameInput !== nextPlayer) setPlayerNameInput(nextPlayer);
      return;
    }
    const base = launchProfile ?? {
      playerName: "Player",
      maxMemoryMb: 4096,
      minMemoryMb: 512,
      javaPath: null,
      windowWidth: 1280,
      windowHeight: 720,
      extraJvmArgs: "",
    };
    await saveLaunchProfile({
      ...base,
      playerName: nextPlayer,
      maxMemoryMb: nextMaxMem,
    });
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
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-4 flex flex-wrap items-center justify-between gap-4">
        <div className="space-y-1 min-w-0">
          <div className="flex items-center gap-2">
            <Gamepad2 className="w-5 h-5 text-emerald-500 shrink-0" />
            <h1 className="text-lg font-bold text-[var(--text-primary)]">游戏版本管理</h1>
            <span className="text-xs px-2 py-0.5 rounded-full bg-[var(--bg-elevated)] text-[var(--text-muted)] tabular-nums">
              {installedVersions.length} 个版本
            </span>
          </div>
          <p className="text-xs text-[var(--text-secondary)]">
            自动识别 Forge / NeoForge / Fabric / Quilt / OptiFine 等组件栈、Java 兼容性与版本隔离目录。
          </p>
        </div>

        <div className="flex items-center gap-2 flex-wrap">
          {gameRoots.length > 0 && (
            <select
              value={activeRoot?.id ?? ""}
              onChange={(e) => void selectGameRoot(e.target.value)}
              className="px-3 py-1.5 rounded-xl text-xs bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] max-w-[200px] xl:max-w-[240px]"
            >
              {gameRoots.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name} ({r.versionCount})
                </option>
              ))}
            </select>
          )}

          <button
            type="button"
            onClick={() => void handleAddRoot()}
            title="手动选择其他磁盘的 .minecraft 根目录（如 D:\Minecraft）"
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
          >
            <FolderPlus className="w-3.5 h-3.5 text-sky-600 dark:text-sky-400" />
            自选游戏目录
          </button>

          <button
            type="button"
            onClick={() => void handleUsePortableMcDir()}
            title="在 CraftShelf 所在目录直接创建便携 .minecraft 文件夹，不占 C 盘"
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
          >
            <FolderOpen className="w-3.5 h-3.5 text-emerald-600 dark:text-emerald-400" />
            程序目录建库
          </button>

          <button
            type="button"
            onClick={() => void refreshInstalledVersions()}
            title="重新扫描当前目录版本"
            aria-label="重新扫描当前目录版本"
            className="p-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${versionsLoading ? "animate-spin" : ""}`} />
          </button>

          <button
            type="button"
            disabled={!activeRoot}
            onClick={() => setShowInstallModal(true)}
            className="flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-md shadow-emerald-500/20 disabled:opacity-45 transition-colors"
          >
            <Download className="w-3.5 h-3.5" />
            安装新版本
          </button>
        </div>
      </div>

      {/* Sub-toolbar + Quick Launch Settings */}
      {activeRoot && (
        <div className="shrink-0 px-6 py-2.5 border-b border-[var(--border-subtle)] flex flex-wrap items-center justify-between gap-3 bg-[var(--bg-app)]">
          <div className="flex items-center gap-2 flex-wrap flex-1 min-w-[260px]">
            <div className="relative min-w-[180px] max-w-[240px] flex-1">
              <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2" />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索版本名或组件..."
                className="w-full pl-8 pr-3 py-1.5 rounded-xl text-xs bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500/60"
              />
            </div>

            {/* Quick Launch Player & Memory Bar */}
            <div className="flex items-center gap-1.5 px-2.5 py-1 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-xs">
              <User className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
              <input
                type="text"
                value={playerNameInput}
                onChange={(e) => setPlayerNameInput(e.target.value)}
                onBlur={() => void handleSaveQuickLaunch()}
                placeholder="离线玩家名"
                title="离线模式游戏昵称"
                className="w-24 bg-transparent text-[var(--text-primary)] focus:outline-none font-medium"
              />
              <span className="text-[var(--border-strong)]">|</span>
              <span className="text-[11px] text-[var(--text-muted)] shrink-0">内存</span>
              <select
                value={maxMemInput}
                onChange={(e) => {
                  const val = Number(e.target.value);
                  setMaxMemInput(val);
                  const trimmedPlayer = playerNameInput.trim() || "Player";
                  const base = launchProfile ?? {
                    playerName: trimmedPlayer,
                    maxMemoryMb: val,
                    minMemoryMb: 512,
                    javaPath: null,
                    windowWidth: 1280,
                    windowHeight: 720,
                    extraJvmArgs: "",
                  };
                  void saveLaunchProfile({ ...base, playerName: trimmedPlayer, maxMemoryMb: val });
                }}
                className="bg-transparent text-[var(--text-primary)] font-mono text-[11px] focus:outline-none"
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

          <button
            type="button"
            onClick={() => void handleOpenSubDir(activeRoot.path)}
            className="text-[11px] font-mono text-[var(--text-muted)] hover:text-emerald-500 flex items-center gap-1 truncate max-w-md"
          >
            <FolderOpen className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">{activeRoot.path}</span>
          </button>
        </div>
      )}

      {/* Main Content */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4">
        {!activeRoot ? (
          <div className="h-full min-h-[260px] flex flex-col items-center justify-center rounded-2xl border-2 border-dashed border-[var(--border-strong)] p-8 text-center space-y-3">
            <Gamepad2 className="w-10 h-10 text-emerald-500/70" />
            <h3 className="text-sm font-semibold text-[var(--text-primary)]">
              尚未发现 .minecraft 游戏根目录
            </h3>
            <p className="text-xs text-[var(--text-secondary)] max-w-md">
              可以手动选择一个已有的 `.minecraft` 目录，或前往「运行环境」页面重新扫描本机启动器（支持 PCL2、HMCL、官方、Prism、Modrinth）。
            </p>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => void handleAddRoot()}
                className="px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white"
              >
                手动选择 .minecraft 目录
              </button>
              <button
                type="button"
                onClick={() => setActiveView("environment")}
                className="px-4 py-2 rounded-xl text-xs font-medium bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
              >
                前往运行环境检测
              </button>
            </div>
          </div>
        ) : versionsLoading ? (
          <div className="py-16 flex flex-col items-center gap-2 text-xs text-[var(--text-muted)]">
            <Loader2 className="w-6 h-6 animate-spin text-emerald-500" />
            <span>正在深度解析版本配置与组件栈...</span>
          </div>
        ) : filtered.length === 0 ? (
          <div className="py-16 text-center space-y-3">
            <Sparkles className="w-8 h-8 text-[var(--text-muted)] mx-auto opacity-50" />
            <p className="text-sm text-[var(--text-muted)]">
              {installedVersions.length === 0
                ? "该 .minecraft/versions 下还没有任何已安装的游戏版本"
                : "没有匹配搜索条件的游戏版本"}
            </p>
            {installedVersions.length === 0 && (
              <button
                type="button"
                onClick={() => setShowInstallModal(true)}
                className="px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white"
              >
                + 安装第一个游戏版本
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
                  className="rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] hover:border-[var(--border-strong)] p-4 flex flex-col justify-between gap-3.5 transition-all animate-fade-in"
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
                              className="px-2 py-1 rounded-lg text-xs bg-[var(--bg-elevated)] border border-emerald-500 text-[var(--text-primary)] focus:outline-none"
                            />
                            <button
                              type="button"
                              onClick={() => void handleConfirmRename(ver)}
                              className="px-2 py-1 rounded-lg text-xs font-semibold bg-emerald-500 text-white"
                            >
                              确定
                            </button>
                            <button
                              type="button"
                              onClick={() => setRenamingId(null)}
                              className="px-2 py-1 rounded-lg text-xs text-[var(--text-muted)]"
                            >
                              取消
                            </button>
                          </div>
                        ) : (
                          <div className="flex items-center gap-2 flex-wrap">
                            <h3 className="text-sm font-bold text-[var(--text-primary)] truncate">
                              {ver.id}
                            </h3>
                            <span className="px-2 py-0.5 rounded-md text-[11px] font-mono font-medium bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)]">
                              MC {ver.mcVersion}
                            </span>
                            <span
                              className={`px-1.5 py-0.5 rounded-md text-[10px] font-medium ${
                                ver.isIsolated
                                  ? "bg-sky-500/12 text-sky-600 dark:text-sky-300"
                                  : "bg-slate-500/12 text-[var(--text-muted)]"
                              }`}
                            >
                              {ver.isIsolated ? "版本隔离" : "共享目录"}
                            </span>
                          </div>
                        )}
                      </div>

                      <div className="flex items-center gap-1 shrink-0">
                        <button
                          type="button"
                          title="重命名版本"
                          onClick={() => {
                            setRenamingId(ver.id);
                            setRenameInput(ver.id);
                          }}
                          className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                        >
                          <Edit3 className="w-3.5 h-3.5" />
                        </button>
                        {isDeleting ? (
                          <div className="flex items-center gap-1 bg-rose-500/15 border border-rose-500/30 rounded-lg px-2 py-0.5 text-[11px]">
                            <button
                              type="button"
                              onClick={() => {
                                setDeletingId(null);
                                void deleteVersion(ver.rootPath, ver.id);
                              }}
                              className="text-rose-500 font-semibold hover:underline"
                            >
                              确认删
                            </button>
                            <button
                              type="button"
                              onClick={() => setDeletingId(null)}
                              className="text-[var(--text-muted)]"
                            >
                              取消
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            title="删除该版本"
                            onClick={() => setDeletingId(ver.id)}
                            className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-rose-500 hover:bg-rose-500/10"
                          >
                            <Trash2 className="w-3.5 h-3.5" />
                          </button>
                        )}
                      </div>
                    </div>

                    {/* Installed Component Stack */}
                    <div className="flex items-center gap-1.5 flex-wrap">
                      {ver.addons.length === 0 ? (
                        <span className="px-2 py-0.5 rounded-md text-[11px] bg-[var(--bg-elevated)] text-[var(--text-muted)] border border-[var(--border-subtle)]">
                          纯净原版
                        </span>
                      ) : (
                        ver.addons.map((addon, idx) => (
                          <span
                            key={`${addon.kind}-${idx}`}
                            title={
                              addon.installMode === "mod_jar"
                                ? `以 mods/ 插件形式安装 (${addon.fileName ?? ""})`
                                : "集成于 version.json"
                            }
                            className={`px-2 py-0.5 rounded-md text-[11px] font-medium border ${getAddonBadgeClass(
                              addon.kind,
                            )}`}
                          >
                            {getAddonLabel(addon)}
                            {addon.installMode === "mod_jar" ? " · Mod" : ""}
                          </span>
                        ))
                      )}
                    </div>

                    {/* Java Compat Indicator */}
                    <div
                      title={ver.javaCompat.message}
                      className={`px-2.5 py-1.5 rounded-xl text-[11px] flex items-center gap-1.5 border ${
                        ver.javaCompat.status === "ok"
                          ? "bg-emerald-500/8 border-emerald-500/20 text-emerald-600 dark:text-emerald-300"
                          : ver.javaCompat.status === "warning"
                            ? "bg-amber-500/10 border-amber-500/25 text-amber-600 dark:text-amber-300"
                            : "bg-rose-500/10 border-rose-500/25 text-rose-500 dark:text-rose-300"
                      }`}
                    >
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
                  </div>

                  {/* Resource Quick Chips */}
                  <div className="flex items-center justify-between gap-2 pt-2 border-t border-[var(--border-subtle)] text-[11px]">
                    <div className="flex items-center gap-1.5 flex-wrap">
                      <button
                        type="button"
                        onClick={() => void handleOpenSubDir(ver.modsDir)}
                        className="px-2 py-1 rounded-lg bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                      >
                        Mods {ver.modCount}
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleOpenSubDir(baseResourceDir, "shaderpacks")}
                        className="px-2 py-1 rounded-lg bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                      >
                        光影 {ver.shaderCount}
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleOpenSubDir(baseResourceDir, "resourcepacks")}
                        className="px-2 py-1 rounded-lg bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                      >
                        材质 {ver.resourcepackCount}
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleOpenSubDir(baseResourceDir, "saves")}
                        className="px-2 py-1 rounded-lg bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                      >
                        存档 {ver.saveCount}
                      </button>
                    </div>
                    <span className="text-[var(--text-muted)] tabular-nums shrink-0">
                      {formatBytes(ver.totalSize)}
                    </span>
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
                          <button
                            type="button"
                            onClick={() => void stopRunningGame(runningInst.instanceId)}
                            className="w-full flex items-center justify-center gap-1.5 py-2 px-3 rounded-xl text-xs font-semibold bg-rose-500/15 hover:bg-rose-500 text-rose-500 hover:text-white border border-rose-500/35 transition-colors"
                          >
                            <Square className="w-3.5 h-3.5 fill-current" />
                            运行中 (PID {runningInst.pid}) · 点击强制停止
                          </button>
                        ) : (
                          <button
                            type="button"
                            disabled={Boolean(launchingVersionId)}
                            onClick={() =>
                              void launchGameVersion({
                                rootPath: ver.rootPath,
                                versionId: ver.id,
                                playerName: playerNameInput.trim() || "Player",
                                maxMemoryMb: Number(maxMemInput) || 4096,
                              })
                            }
                            className="w-full flex items-center justify-center gap-1.5 py-2 px-3 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-sm shadow-emerald-500/20 disabled:opacity-50 transition-colors"
                          >
                            {isLaunching ? (
                              <Loader2 className="w-3.5 h-3.5 animate-spin" />
                            ) : (
                              <Play className="w-3.5 h-3.5 fill-current" />
                            )}
                            {isLaunching ? "正在补全并启动..." : "一键启动游戏"}
                          </button>
                        )}
                        <div className="grid grid-cols-2 gap-2">
                          <button
                            type="button"
                            onClick={() => setManagingVersion(ver)}
                            className="flex items-center justify-center gap-1.5 py-1.5 px-3 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] transition-colors"
                          >
                            <Puzzle className="w-3.5 h-3.5 text-violet-400" />
                            管理插件 / 加载器
                          </button>

                          <button
                            type="button"
                            onClick={() => void linkVersionModsAsPreset(ver)}
                            className="flex items-center justify-center gap-1.5 py-1.5 px-3 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-emerald-500/15 text-emerald-600 dark:text-emerald-300 border border-emerald-500/30 transition-colors"
                          >
                            <Layers className="w-3.5 h-3.5" />
                            接入 Mod 预设
                          </button>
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
