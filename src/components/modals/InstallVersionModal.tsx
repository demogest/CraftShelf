import {
  AlertTriangle,
  Download,
  FolderOpen,
  HardDrive,
  Info,
  Loader2,
  Search,
  Sparkles,
  X,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api } from "../../api/tauri";
import { getRequiredJavaForMc, hasCompatibleJavaForMc } from "../../config/java";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { RemoteAddonsBundle, RemoteMcVersion } from "../../types";
import { getErrorMessage as formatAppError, isCancelledError } from "../../utils/errors";
import { joinPath } from "../../utils/format";
import {
  MIGRATION_LOCK_MESSAGE,
  shouldBlockVersionInstall,
} from "../../utils/migrationGuards";
import { CancelInstallButton } from "../ProgressToast";
import { Tooltip } from "../ui/Tooltip";

interface InstallVersionModalProps {
  rootPath: string;
  onClose: () => void;
}

type LoaderChoice = "none" | "fabric" | "neoforge" | "forge" | "quilt";

export function InstallVersionModal({ rootPath, onClose }: InstallVersionModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const addGameRoot = useAppStore((s) => s.addGameRoot);
  const javaRuntimes = useAppStore((s) => s.javaRuntimes);
  const openInstallJavaModal = useAppStore((s) => s.openInstallJavaModal);
  const showInstallJavaModal = useAppStore((s) => s.showInstallJavaModal);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);

  const [targetRoot, setTargetRoot] = useState(rootPath);
  const [mcVersions, setMcVersions] = useState<RemoteMcVersion[]>([]);
  const [loadingMc, setLoadingMc] = useState(true);
  const [mcTypeFilter, setMcTypeFilter] = useState<"release" | "snapshot" | "all">("release");
  const [mcSearch, setMcSearch] = useState("");
  const [selectedMc, setSelectedMc] = useState<string>("");

  const [addons, setAddons] = useState<RemoteAddonsBundle | null>(null);
  const [loadingAddons, setLoadingAddons] = useState(false);

  const [loaderKind, setLoaderKind] = useState<LoaderChoice>("none");
  const [loaderVersion, setLoaderVersion] = useState("");
  const [optifineVersion, setOptifineVersion] = useState("");
  const [versionName, setVersionName] = useState("");
  const [isCustomName, setIsCustomName] = useState(false);
  const [isolated, setIsolated] = useState(true);
  const [createPreset, setCreatePreset] = useState(true);
  const [phase, setPhase] = useState<"installing" | "refreshing" | null>(null);
  const installing = phase !== null;

  useEscapeKey(onClose, installing || showInstallJavaModal);

  useEffect(() => {
    let cancelled = false;
    setLoadingMc(true);
    api
      .fetchRemoteMcVersions()
      .then((list) => {
        if (cancelled) return;
        setMcVersions(list);
        const latestRel = list.find((v) => v.versionType === "release")?.id ?? list[0]?.id ?? "";
        setSelectedMc(latestRel);
      })
      .catch((e) => {
        if (!cancelled && !isCancelledError(e)) pushToast("error", `拉取在线版本清单失败: ${formatAppError(e)}`);
      })
      .finally(() => {
        if (!cancelled) setLoadingMc(false);
      });
    return () => {
      cancelled = true;
    };
  }, [pushToast]);

  useEffect(() => {
    if (!selectedMc) return;
    let cancelled = false;
    setLoadingAddons(true);
    setAddons(null);
    setLoaderKind("none");
    setLoaderVersion("");
    setOptifineVersion("");
    api
      .fetchRemoteAddons(selectedMc)
      .then((res) => {
        if (!cancelled) setAddons(res);
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setLoadingAddons(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedMc]);

  // Auto-generate friendly version name when selections change (unless user customized it)
  useEffect(() => {
    if (!selectedMc || isCustomName) return;
    const parts = [selectedMc];
    if (loaderKind !== "none") {
      const label =
        loaderKind === "fabric"
          ? "Fabric"
          : loaderKind === "neoforge"
            ? "NeoForge"
            : loaderKind === "forge"
              ? "Forge"
              : "Quilt";
      parts.push(label);
    }
    if (optifineVersion) {
      parts.push("OptiFine");
    }
    setVersionName(parts.join("-"));
  }, [selectedMc, loaderKind, optifineVersion, isCustomName]);

  const filteredMc = useMemo(() => {
    const q = mcSearch.trim().toLowerCase();
    return mcVersions
      .filter((v) => {
        if (mcTypeFilter === "release" && v.versionType !== "release") return false;
        if (mcTypeFilter === "snapshot" && v.versionType !== "snapshot") return false;
        if (!q) return true;
        return v.id.toLowerCase().includes(q);
      })
      .slice(0, 60);
  }, [mcVersions, mcTypeFilter, mcSearch]);

  const currentLoaderList = useMemo(() => {
    if (!addons || loaderKind === "none") return [];
    return addons[loaderKind] ?? [];
  }, [addons, loaderKind]);

  const handleSelectLoaderKind = (kind: LoaderChoice) => {
    setLoaderKind(kind);
    if (kind === "none" || !addons) {
      setLoaderVersion("");
    } else {
      const list = addons[kind] ?? [];
      setLoaderVersion(list[0]?.version ?? "");
    }
  };

  const handlePickTargetRoot = async () => {
    if (useAppStore.getState().migrationPendingRestart) {
      pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    try {
      const picked = await api.pickFolder("选择游戏安装目录（.minecraft 根目录，可放 D:/E: 盘）");
      if (!picked) return;
      await addGameRoot("", picked);
      setTargetRoot(picked);
    } catch (e) {
      if (!isCancelledError(e)) pushToast("error", `切换安装目录失败: ${formatAppError(e)}`);
    }
  };

  const handleUsePortableRoot = async () => {
    if (useAppStore.getState().migrationPendingRestart) {
      pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    try {
      const exeDir = await api.getExeDir();
      const portableMc = joinPath(exeDir, ".minecraft");
      await addGameRoot("当前程序目录 (.minecraft)", portableMc);
      setTargetRoot(portableMc);
    } catch (e) {
      if (!isCancelledError(e)) pushToast("error", `创建便携安装目录失败: ${formatAppError(e)}`);
    }
  };

  const migrationLocked = Boolean(migrationPendingRestart);
  const installBlockedByMigration = shouldBlockVersionInstall(migrationPendingRestart, createPreset);

  const handleInstall = async () => {
    if (!selectedMc || !versionName.trim()) return;
    if (shouldBlockVersionInstall(useAppStore.getState().migrationPendingRestart, createPreset)) {
      pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    setPhase("installing");
    try {
      const res = await api.installGameVersion({
        rootPath: targetRoot,
        versionName: versionName.trim(),
        mcVersion: selectedMc,
        loaderKind: loaderKind === "none" ? null : loaderKind,
        loaderVersion: loaderKind === "none" ? null : loaderVersion || null,
        optifineVersion: optifineVersion || null,
        isolated,
        createPreset,
      });
      setPhase("refreshing");
      await refreshEnvironment();
      if (res.createdPresetId) {
        await refreshAll(res.createdPresetId);
      }
      pushToast(
        "success",
        `版本「${res.versionId}」安装完成（耗时 ${(res.elapsedMs / 1000).toFixed(1)}s）`,
      );
      if (res.notes && res.notes.length > 0) {
        pushToast("info", res.notes.join("；"));
      }
      onClose();
    } catch (e) {
      if (isCancelledError(e)) {
        pushToast("info", "已取消安装并清理临时文件");
      } else {
        pushToast("error", `安装失败: ${formatAppError(e)}`);
      }
    } finally {
      setPhase(null);
    }
  };

  const stepBadge = (n: number) => (
    <span className="w-4 h-4 rounded-full grid place-items-center shrink-0 bg-emerald-500/15 text-[var(--accent-text)] text-[10px] font-bold tabular-nums">
      {n}
    </span>
  );

  const selectClass =
    "input font-mono";

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="install-version-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !installing) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-2xl">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Download className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <h2 id="install-version-title" className="modal-title">
                <span className="truncate">安装新 Minecraft 游戏版本（含加载器与 OptiFine）</span>
              </h2>
              <div className="mt-1 flex items-center gap-1.5 min-w-0 text-[11px]">
                <span className="text-[var(--text-muted)] shrink-0">安装位置</span>
                <Tooltip content={targetRoot} side="bottom">
                  <span className="min-w-0 truncate font-mono text-[var(--text-secondary)]">
                    {targetRoot}
                  </span>
                </Tooltip>
                <Tooltip
                  content={
                    migrationLocked
                      ? MIGRATION_LOCK_MESSAGE
                      : "选择其他 .minecraft 根目录（可放 D:/E: 盘）"
                  }
                  side="bottom"
                >
                  <span className="inline-flex shrink-0">
                    <button
                      type="button"
                      disabled={migrationLocked}
                      onClick={() => void handlePickTargetRoot()}
                      className="shrink-0 inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-sky-600 dark:text-sky-400 enabled:hover:bg-sky-500/12 disabled:opacity-45 disabled:cursor-not-allowed transition-colors"
                    >
                      <FolderOpen className="w-3 h-3" />
                      换到其他盘
                    </button>
                  </span>
                </Tooltip>
                <Tooltip
                  content={
                    migrationLocked
                      ? MIGRATION_LOCK_MESSAGE
                      : "在本程序所在目录下创建便携 .minecraft"
                  }
                  side="bottom"
                >
                  <span className="inline-flex shrink-0">
                    <button
                      type="button"
                      disabled={migrationLocked}
                      onClick={() => void handleUsePortableRoot()}
                      className="shrink-0 inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-[var(--accent-text)] enabled:hover:bg-[var(--accent-soft)] disabled:opacity-45 disabled:cursor-not-allowed transition-colors"
                    >
                      <HardDrive className="w-3 h-3" />
                      放当前程序目录
                    </button>
                  </span>
                </Tooltip>
              </div>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" className="modal-close" aria-label="关闭" disabled={installing} onClick={onClose}>
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div inert={installing} className="modal-body grid grid-cols-1 md:grid-cols-12 gap-5">
          {/* Left 5 cols: MC Version Picker */}
          <section className="md:col-span-5 flex flex-col gap-2.5 min-w-0">
            <div className="flex items-center justify-between gap-2 h-6">
              <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                {stepBadge(1)}
                选择 MC 版本
              </span>
              <div
                role="group"
                aria-label="版本类型筛选"
                className="flex items-center gap-0.5 p-0.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[11px]"
              >
                {(
                  [
                    ["release", "正式"],
                    ["snapshot", "快照"],
                    ["all", "全部"],
                  ] as const
                ).map(([t, label]) => (
                  <button
                    key={t}
                    type="button"
                    aria-pressed={mcTypeFilter === t}
                    onClick={() => setMcTypeFilter(t)}
                    className={`px-2 py-0.5 rounded-md font-medium transition-colors ${
                      mcTypeFilter === t
                        ? "bg-emerald-500 text-white shadow-xs"
                        : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <div className="relative">
              <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                type="text"
                value={mcSearch}
                onChange={(e) => setMcSearch(e.target.value)}
                placeholder="筛选如 1.21.1 / 1.20.1 / 1.12.2"
                aria-label="筛选 MC 版本"
                className="input pl-8 font-mono placeholder:font-sans"
              />
            </div>

            <div
              aria-label="MC 版本列表"
              className="flex-1 min-h-[240px] max-h-[320px] overflow-y-auto well divide-y divide-[var(--border-subtle)]"
            >
              {loadingMc ? (
                <div className="py-12 flex flex-col items-center gap-2 text-[var(--text-muted)]">
                  <Loader2 className="w-5 h-5 animate-spin text-emerald-500" />
                  <span>正在拉取版本列表...</span>
                </div>
              ) : filteredMc.length === 0 ? (
                <div className="py-12 px-4 flex flex-col items-center gap-1.5 text-center text-[var(--text-muted)]">
                  <Search className="w-5 h-5 opacity-60" />
                  <span>
                    {mcVersions.length === 0 ? "暂未获取到在线版本清单" : "没有匹配的版本"}
                  </span>
                  {mcVersions.length > 0 && (
                    <span className="text-[11px]">尝试切换「全部」或修改筛选关键词</span>
                  )}
                </div>
              ) : (
                filteredMc.map((v) => (
                  <button
                    key={v.id}
                    type="button"
                    aria-pressed={selectedMc === v.id}
                    onClick={() => setSelectedMc(v.id)}
                    className={`w-full px-3 py-2 flex items-center justify-between gap-2 text-left transition-colors focus-visible:-outline-offset-2 ${
                      selectedMc === v.id
                        ? "bg-emerald-500/15 text-[var(--accent-text)] font-semibold"
                        : "text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                    }`}
                  >
                    <span className="font-mono truncate">{v.id}</span>
                    <span
                      className={`shrink-0 text-[10px] ${
                        v.versionType === "release"
                          ? "text-[var(--text-muted)]"
                          : "px-1.5 py-px rounded bg-amber-500/12 text-amber-600 dark:text-amber-400"
                      }`}
                    >
                      {v.versionType === "release" ? "正式版" : v.versionType}
                    </span>
                  </button>
                ))
              )}
            </div>
          </section>

          {/* Right 7 cols: Loader, OptiFine, and Options */}
          <div className="md:col-span-7 flex flex-col gap-5 min-w-0">
            <section className="space-y-2.5">
              <div className="flex items-center justify-between gap-2 h-6">
                <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                  {stepBadge(2)}
                  叠加模组加载器
                  <span className="font-normal text-[var(--text-muted)]">（可选）</span>
                </span>
                {loadingAddons && (
                  <span className="flex items-center gap-1 text-[11px] text-[var(--accent-text)]">
                    <Loader2 className="w-3 h-3 animate-spin" />
                    查询可用版本...
                  </span>
                )}
              </div>

              <div className="grid grid-cols-5 gap-1.5">
                {(
                  [
                    ["none", "无", true],
                    ["fabric", "Fabric", (addons?.fabric.length ?? 0) > 0],
                    ["neoforge", "NeoForge", (addons?.neoforge.length ?? 0) > 0],
                    ["forge", "Forge", (addons?.forge.length ?? 0) > 0],
                    ["quilt", "Quilt", (addons?.quilt.length ?? 0) > 0],
                  ] as [LoaderChoice, string, boolean][]
                ).map(([k, label, available]) => (
                  <Tooltip
                    key={k}
                    content={
                      !available && k !== "none"
                        ? loadingAddons
                          ? "正在查询可用版本..."
                          : `MC ${selectedMc || "-"} 暂无可用的 ${label}`
                        : null
                    }
                  >
                    <span className="flex min-w-0">
                      <button
                        type="button"
                        disabled={!available && k !== "none"}
                        aria-pressed={loaderKind === k}
                        onClick={() => handleSelectLoaderKind(k)}
                        className={`w-full h-8 px-1 rounded-xl font-medium border truncate transition-colors disabled:opacity-40 disabled:cursor-not-allowed ${
                          loaderKind === k
                            ? "bg-emerald-500 text-white border-emerald-500 shadow-sm shadow-emerald-500/20"
                            : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] enabled:hover:text-[var(--text-primary)] enabled:hover:border-[var(--border-strong)]"
                        }`}
                      >
                        {label}
                      </button>
                    </span>
                  </Tooltip>
                ))}
              </div>

              {loaderKind !== "none" && currentLoaderList.length > 0 && (
                <select
                  value={loaderVersion}
                  onChange={(e) => setLoaderVersion(e.target.value)}
                  aria-label="加载器版本"
                  className={selectClass}
                >
                  {currentLoaderList.map((opt) => (
                    <option key={opt.rawId} value={opt.version}>
                      {opt.version} {opt.recommended ? "（推荐）" : ""}
                    </option>
                  ))}
                </select>
              )}
              {(loaderKind === "forge" || loaderKind === "neoforge") &&
                selectedMc &&
                !hasCompatibleJavaForMc(javaRuntimes, selectedMc) && (() => {
                  const reqJava = getRequiredJavaForMc(selectedMc);
                  return (
                    <div className="callout callout-warning text-[11px] items-center justify-between gap-2">
                      <div className="flex items-start gap-2 min-w-0">
                        <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
                        <span>
                          安装 {loaderKind === "neoforge" ? "NeoForge" : "Forge"} 客户端补丁需要{" "}
                          <strong>Java {reqJava.recommended}</strong>，当前本机未检测到兼容版本。
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() => openInstallJavaModal(reqJava.recommended)}
                        className="btn btn-sm btn-primary shrink-0"
                      >
                        <Download />
                        先安装 Java {reqJava.recommended}
                      </button>
                    </div>
                  );
                })()}
            </section>

            {/* OptiFine */}
            <section className="space-y-2.5">
              <div className="flex items-center justify-between gap-2 h-6">
                <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                  {stepBadge(3)}
                  附加 OptiFine 高清修复
                  <span className="font-normal text-[var(--text-muted)]">（可选）</span>
                </span>
                {addons && (
                  <span className="flex items-center gap-1 text-[11px] text-[var(--text-muted)] tabular-nums">
                    <Sparkles className="w-3 h-3 text-emerald-500" />
                    {addons.optifine.length} 个可用
                  </span>
                )}
              </div>
              <select
                value={optifineVersion}
                onChange={(e) => setOptifineVersion(e.target.value)}
                disabled={!addons || addons.optifine.length === 0}
                aria-label="OptiFine 版本"
                className={selectClass}
              >
                <option value="">
                  {!addons
                    ? "请先选择 MC 版本"
                    : addons.optifine.length === 0
                      ? "该 MC 版本暂无可用 OptiFine"
                      : "不安装 OptiFine"}
                </option>
                {addons?.optifine.map((opt) => (
                  <option key={opt.rawId} value={opt.version}>
                    OptiFine {opt.version} {opt.recommended ? "（最新）" : ""}
                  </option>
                ))}
              </select>
              {optifineVersion && (
                <div className="callout callout-success text-[11px] leading-relaxed">
                  <Info />
                  <span>
                    {loaderKind === "forge" || loaderKind === "neoforge"
                      ? "检测到 Forge/NeoForge：将自动以 mods/ 插件形式安装 OptiFine 以获得最佳兼容性。"
                      : "将作为独立优化补丁集成至版本配置，兼容 PCL2 / HMCL / 官方启动器。"}
                  </span>
                </div>
              )}
            </section>

            {/* Custom Name & Toggles */}
            <section className="space-y-2.5 pt-4 border-t border-[var(--border-subtle)]">
              <label
                htmlFor="install-version-name"
                className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5"
              >
                {stepBadge(4)}
                版本名称与联动设置
              </label>
              <input
                id="install-version-name"
                type="text"
                value={versionName}
                onChange={(e) => {
                  const val = e.target.value;
                  setVersionName(val);
                  setIsCustomName(val.trim().length > 0);
                }}
                placeholder="自定义版本文件夹名称"
                className="input font-mono placeholder:font-sans"
              />
              <p className="text-[11px] text-[var(--text-muted)]">
                {isCustomName ? "已使用自定义名称；清空后将恢复自动命名" : "根据所选版本与组件自动生成，可直接修改"}
              </p>
              <div className="space-y-1 pt-1">
                <label className="flex items-start gap-2 px-2 py-1.5 -mx-2 rounded-lg cursor-pointer text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] transition-colors">
                  <input
                    type="checkbox"
                    checked={isolated}
                    onChange={(e) => setIsolated(e.target.checked)}
                    className="mt-px w-3.5 h-3.5 shrink-0 accent-emerald-500"
                  />
                  <span>开启版本隔离（在该版本目录下创建独立 mods 文件夹）</span>
                </label>
                <label className="flex items-start gap-2 px-2 py-1.5 -mx-2 rounded-lg cursor-pointer text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] transition-colors">
                  <input
                    type="checkbox"
                    checked={createPreset}
                    onChange={(e) => setCreatePreset(e.target.checked)}
                    className="mt-px w-3.5 h-3.5 shrink-0 accent-emerald-500"
                  />
                  <span>安装完成后自动创建并绑定对应的 CraftShelf Mod 预设</span>
                </label>
                {migrationLocked && createPreset && (
                  <div className="callout callout-warning text-[11px] leading-relaxed">
                    <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
                    <span>
                      数据目录已迁移，请先重启应用后再创建并绑定预设；如需仅安装游戏版本文件，可取消勾选上方选项。
                    </span>
                  </div>
                )}
              </div>
            </section>
          </div>
        </div>

        {/* Footer */}
        <div className="modal-footer">
          {versionName.trim() && (
            <span className="mr-auto min-w-0 truncate text-[11px] text-[var(--text-muted)]">
              将安装为{" "}
              <span className="font-mono text-[var(--text-secondary)]">{versionName.trim()}</span>
            </span>
          )}
          {phase === "installing" ? (
            <CancelInstallButton cancel={api.cancelVersionInstall} />
          ) : (
            <button type="button" onClick={onClose} disabled={installing} className="btn btn-ghost shrink-0">
              取消
            </button>
          )}
          <Tooltip
            content={
              installing
                ? null
                : installBlockedByMigration
                  ? MIGRATION_LOCK_MESSAGE
                  : !selectedMc
                    ? "请先选择 MC 版本"
                    : !versionName.trim()
                      ? "请填写版本名称"
                      : null
            }
          >
            <span className="inline-flex shrink-0">
              <button
                type="button"
                disabled={installing || installBlockedByMigration || !selectedMc || !versionName.trim()}
                onClick={() => void handleInstall()}
                className="btn btn-primary"
              >
                {installing ? <Loader2 className="animate-spin" /> : <Download />}
                {phase === "refreshing" ? "正在刷新..." : installing ? "正在下载安装..." : "开始安装"}
              </button>
            </span>
          </Tooltip>
        </div>
      </div>
    </div>
  );
}
