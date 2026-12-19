import {
  AlertTriangle,
  BookOpen,
  Check,
  CheckCircle2,
  Download,
  ExternalLink,
  Layers,
  Loader2,
  Package,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { DependencyPlan, MarketProject, MarketVersionFile } from "../../types";
import { formatBytes, formatCount, formatDateTime, getAvatarGradient } from "../../utils/format";
import type { InstallTargetOption } from "../DiscoverView";

interface ProjectDetailModalProps {
  project: MarketProject;
  target: InstallTargetOption;
  defaultMcVersion: string;
  defaultLoader: string;
  onClose: () => void;
}

export function ProjectDetailModal({
  project,
  target,
  defaultMcVersion,
  defaultLoader,
  onClose,
}: ProjectDetailModalProps) {
  const config = useAppStore((s) => s.config);
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);

  const [versions, setVersions] = useState<MarketVersionFile[]>([]);
  const [loading, setLoading] = useState(true);
  const [showAllVersions, setShowAllVersions] = useState(false);
  const [selectedVersionId, setSelectedVersionId] = useState<string | null>(null);

  const [depPlan, setDepPlan] = useState<DependencyPlan | null>(null);
  const [depError, setDepError] = useState<string | null>(null);
  const [depRetryNonce, setDepRetryNonce] = useState(0);
  const [resolvingDeps, setResolvingDeps] = useState(false);
  const [checkedDepKeys, setCheckedDepKeys] = useState<Set<string>>(new Set());
  const [showOptionalDeps, setShowOptionalDeps] = useState(false);

  const [installDeps, setInstallDeps] = useState(true);
  const [autoSync, setAutoSync] = useState(true);
  const [installing, setInstalling] = useState(false);

  useEscapeKey(onClose, installing);

  const openExternalSafe = (url: string) => {
    void api.openExternalUrl(url).catch((e) => pushToast("error", `无法打开链接: ${String(e)}`));
  };

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setVersions([]);
    setSelectedVersionId(null);
    api
      .getMarketProjectVersions({
        source: project.source,
        projectId: project.id,
        mcVersion: showAllVersions ? null : defaultMcVersion.trim() || null,
        loader:
          showAllVersions || project.projectType !== "mod" || defaultLoader === "all"
            ? null
            : defaultLoader,
        targetPresetId: target.presetId,
      })
      .then((list) => {
        if (cancelled) return;
        setVersions(list);
        setSelectedVersionId(list[0]?.versionId ?? null);
      })
      .catch((e) => {
        if (!cancelled) pushToast("error", `拉取文件列表失败: ${String(e)}`);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [
    project.source,
    project.id,
    project.projectType,
    showAllVersions,
    defaultMcVersion,
    defaultLoader,
    target.presetId,
    pushToast,
  ]);

  const chosen = versions.find((v) => v.versionId === selectedVersionId) ?? versions[0] ?? null;

  const trimmedDefaultMc = defaultMcVersion.trim();
  const effectiveMcVersion = chosen
    ? !showAllVersions && trimmedDefaultMc && chosen.gameVersions.includes(trimmedDefaultMc)
      ? trimmedDefaultMc
      : chosen.gameVersions[0] || null
    : null;
  const effectiveLoader = chosen
    ? !showAllVersions && defaultLoader !== "all" && chosen.loaders.includes(defaultLoader)
      ? defaultLoader
      : chosen.loaders[0] ?? null
    : null;

  // Live recursive dependency resolution whenever chosen version changes!
  useEffect(() => {
    if (!chosen || project.projectType !== "mod") {
      setDepPlan(null);
      setDepError(null);
      setCheckedDepKeys(new Set());
      return;
    }
    let cancelled = false;
    setResolvingDeps(true);
    setDepError(null);
    api
      .resolveMarketDependencies({
        source: project.source,
        projectId: project.id,
        projectName: project.name,
        versionId: chosen.versionId,
        mcVersion: effectiveMcVersion,
        loader: effectiveLoader,
        targetKind: target.kind,
        targetPresetId: target.presetId,
        targetModsDir: target.modsDir,
      })
      .then((plan) => {
        if (cancelled) return;
        setDepPlan(plan);
        setDepError(null);
        // Auto-check all required dependencies that need download or library reuse
        const defaults = new Set<string>();
        for (const item of plan.items) {
          if (
            item.dependencyType === "required" &&
            (item.status === "missing" || item.status === "in_library")
          ) {
            defaults.add(`${item.source}:${item.projectId}`);
          }
        }
        setCheckedDepKeys(defaults);
      })
      .catch((e) => {
        if (!cancelled) {
          setDepPlan(null);
          setDepError(String(e));
        }
      })
      .finally(() => {
        if (!cancelled) setResolvingDeps(false);
      });

    return () => {
      cancelled = true;
    };
  }, [
    chosen?.versionId,
    project.source,
    project.id,
    project.name,
    project.projectType,
    effectiveMcVersion,
    effectiveLoader,
    target.kind,
    target.presetId,
    target.modsDir,
    depRetryNonce,
  ]);

  const toggleDepCheck = (key: string) => {
    setCheckedDepKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const requiredItems = depPlan?.items.filter((i) => i.dependencyType === "required") ?? [];
  const optionalItems = depPlan?.items.filter((i) => i.dependencyType === "optional") ?? [];
  const selectedDepObjects =
    installDeps && depPlan
      ? depPlan.items.filter((i) => checkedDepKeys.has(`${i.source}:${i.projectId}`))
      : [];

  const isTargetPresetActive =
    target.kind === "preset" && target.presetId != null && config?.activePresetId === target.presetId;

  const isShaderOrPack = project.projectType === "shader" || project.projectType === "resourcepack";
  const missingVersionDirForPack = isShaderOrPack && !target.versionDir;

  const handleInstall = async () => {
    if (!chosen || !chosen.downloadUrl) {
      pushToast("error", "该版本未提供直链，请点击「原站页面」在浏览器下载后拖入窗口");
      return;
    }
    if (missingVersionDirForPack) {
      pushToast("info", "安装光影/材质包请在市场顶部将「安装目标」切换为具体的游戏版本");
      return;
    }
    setInstalling(true);
    try {
      const res = await api.installMarketItem({
        source: project.source,
        projectId: project.id,
        projectType: project.projectType,
        versionId: chosen.versionId,
        fileName: chosen.fileName,
        downloadUrl: chosen.downloadUrl,
        targetKind: target.kind,
        targetPresetId: target.presetId,
        targetVersionDir: target.versionDir,
        targetModsDir: target.modsDir,
        autoSyncPreset: autoSync,
        installDependencies: installDeps,
        selectedDependencies: installDeps && depPlan ? selectedDepObjects : null,
        mcVersion: effectiveMcVersion,
        loader: effectiveLoader,
      });
      setProgress(null);
      await refreshAll();
      if (target.kind === "version") {
        await refreshInstalledVersions();
      }
      const parts: string[] = [];
      if (res.dependenciesInstalled > 0) {
        parts.push(`含 ${res.dependenciesInstalled} 个前置`);
      }
      if (res.reusedFromLibrary > 0) {
        parts.push(`仓库复用 ${res.reusedFromLibrary} 个`);
      }
      if (res.autoDiscoveredFromJar.length > 0) {
        parts.push(`JAR 自动补齐 ${res.autoDiscoveredFromJar.join("、")}`);
      }
      if (res.syncedToGame) {
        parts.push("已同步游戏目录");
      }
      const extra = parts.length > 0 ? `（${parts.join("，")}）` : "";
      pushToast(
        "success",
        `安装完成：${project.name}${extra} · ${(res.elapsedMs / 1000).toFixed(1)}s`,
      );
      if (res.unresolvedDependencies.length > 0) {
        pushToast(
          "info",
          `以下前置未自动匹配到下载源，请手动核查：${res.unresolvedDependencies.join("、")}`,
        );
      }
      onClose();
    } catch (e) {
      setProgress(null);
      pushToast("error", `下载安装失败: ${String(e)}`);
    } finally {
      setInstalling(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !installing) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/55 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-2xl max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        {/* Project Header */}
        <div className="shrink-0 p-5 border-b border-[var(--border-subtle)] flex items-start justify-between gap-4">
          <div className="flex items-start gap-3.5 min-w-0">
            {project.iconUrl ? (
              <img
                src={project.iconUrl}
                alt={project.name}
                className="w-14 h-14 rounded-2xl object-cover shrink-0 bg-black/15 border border-[var(--border-subtle)]"
              />
            ) : (
              <div
                className={`w-14 h-14 rounded-2xl shrink-0 bg-gradient-to-br ${getAvatarGradient(
                  project.name,
                )} text-white font-bold flex items-center justify-center text-lg`}
              >
                {project.name.slice(0, 2).toUpperCase()}
              </div>
            )}
            <div className="min-w-0 space-y-1">
              <div className="flex items-center gap-2 flex-wrap">
                <h2 className="text-base font-bold text-[var(--text-primary)]">{project.name}</h2>
                <span
                  className={`px-2 py-0.5 rounded-md text-[10px] font-semibold border ${
                    project.source === "modrinth"
                      ? "bg-emerald-500/12 text-emerald-500 border-emerald-500/25"
                      : "bg-orange-500/12 text-orange-500 border-orange-500/25"
                  }`}
                >
                  {project.source === "modrinth" ? "Modrinth" : "CurseForge"}
                </span>
                <span className="text-xs text-[var(--text-muted)]">
                  by {project.author} · {formatCount(project.downloads)} 下载
                </span>
              </div>
              <p className="text-xs text-[var(--text-secondary)] line-clamp-2">{project.summary}</p>
              <div className="flex items-center gap-3 pt-1">
                <button
                  type="button"
                  onClick={() => openExternalSafe(project.pageUrl)}
                  className="flex items-center gap-1 text-[11px] text-emerald-500 hover:underline"
                >
                  原站页面
                  <ExternalLink className="w-3 h-3" />
                </button>
                <button
                  type="button"
                  onClick={() =>
                    openExternalSafe(
                      `https://search.mcmod.cn/s?key=${encodeURIComponent(project.name)}`,
                    )
                  }
                  className="flex items-center gap-1 text-[11px] text-sky-500 hover:underline"
                >
                  <BookOpen className="w-3 h-3" />
                  MC 百科查询
                </button>
              </div>
            </div>
          </div>
          <button
            type="button"
            aria-label="关闭"
            onClick={onClose}
            className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] shrink-0"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Body */}
        <div className="flex-1 min-h-0 overflow-y-auto p-5 space-y-4 text-xs">
          {/* Target Banner */}
          <div className="px-3.5 py-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-between gap-2">
            <span className="flex items-center gap-2 text-[var(--text-secondary)]">
              <Layers className="w-3.5 h-3.5 text-emerald-500" />
              安装目标：<strong className="text-[var(--text-primary)]">{target.label}</strong>
            </span>
            <label className="flex items-center gap-1.5 cursor-pointer text-[11px] text-[var(--text-muted)]">
              <input
                type="checkbox"
                checked={showAllVersions}
                onChange={(e) => setShowAllVersions(e.target.checked)}
                className="accent-emerald-500"
              />
              显示全部版本（不限筛选）
            </label>
          </div>

          {missingVersionDirForPack && (
            <div className="p-3 rounded-xl bg-amber-500/10 border border-amber-500/30 text-amber-600 dark:text-amber-300">
              当前安装目标为「{target.label}」；下载光影/材质包时，请先在市场顶部将「安装目标」切换为具体的游戏版本目录。
            </div>
          )}

          {/* Version List */}
          <div className="space-y-2">
            <div className="font-semibold text-[var(--text-secondary)]">
              选择下载版本 ({versions.length})
            </div>

            {loading ? (
              <div className="py-10 flex flex-col items-center gap-2 text-[var(--text-muted)]">
                <Loader2 className="w-5 h-5 animate-spin text-emerald-500" />
                <span>正在获取匹配版本...</span>
              </div>
            ) : versions.length === 0 ? (
              <div className="p-6 text-center rounded-xl bg-[var(--bg-elevated)] text-[var(--text-muted)] space-y-2">
                <p>当前筛选条件（MC {defaultMcVersion || "全部"} / {defaultLoader}）下没有匹配的文件</p>
                {!showAllVersions && (
                  <button
                    type="button"
                    onClick={() => setShowAllVersions(true)}
                    className="text-emerald-500 underline"
                  >
                    点击查看该项目的全部历史版本
                  </button>
                )}
              </div>
            ) : (
              <div className="max-h-44 overflow-y-auto rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] divide-y divide-[var(--border-subtle)]">
                {versions.map((v) => {
                  const isPicked = chosen?.versionId === v.versionId;
                  const relClass =
                    v.releaseType === "release"
                      ? "bg-emerald-500/15 text-emerald-500"
                      : v.releaseType === "beta"
                        ? "bg-amber-500/15 text-amber-500"
                        : "bg-rose-500/15 text-rose-500";
                  return (
                    <button
                      key={v.versionId}
                      type="button"
                      onClick={() => setSelectedVersionId(v.versionId)}
                      className={`w-full px-3.5 py-2.5 text-left flex items-center justify-between gap-3 transition-colors ${
                        isPicked ? "bg-emerald-500/12" : "hover:bg-[var(--bg-hover)]"
                      }`}
                    >
                      <div className="min-w-0 space-y-0.5">
                        <div className="flex items-center gap-2">
                          <span
                            className={`px-1.5 py-0.5 rounded text-[10px] font-semibold uppercase ${relClass}`}
                          >
                            {v.releaseType}
                          </span>
                          <span className="font-medium text-[var(--text-primary)] truncate">
                            {v.name}
                          </span>
                        </div>
                        <div className="flex items-center gap-2 text-[11px] text-[var(--text-muted)] font-mono">
                          <span className="truncate max-w-[260px]">{v.fileName}</span>
                          <span>·</span>
                          <span>{v.gameVersions.slice(0, 3).join(", ")}</span>
                        </div>
                      </div>
                      <div className="text-right shrink-0 text-[11px] text-[var(--text-muted)] tabular-nums">
                        <div>{formatBytes(v.fileSize)}</div>
                        <div className="text-[10px]">
                          {formatDateTime(v.datePublished).split(" ")[0]}
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {/* Live Recursive Dependency Resolution Panel */}
          {chosen && project.projectType === "mod" && (
            <div className="space-y-2.5 pt-2.5 border-t border-[var(--border-subtle)]">
              <div className="flex items-center justify-between gap-2 flex-wrap">
                <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                  <Sparkles className="w-3.5 h-3.5 text-emerald-500" />
                  前置模组自动检查（支持多级依赖与本地核验）
                </span>
                <label className="flex items-center gap-1.5 cursor-pointer text-[11px] text-[var(--text-secondary)]">
                  <input
                    type="checkbox"
                    checked={installDeps}
                    onChange={(e) => setInstallDeps(e.target.checked)}
                    className="accent-emerald-500"
                  />
                  自动安装缺失前置（含下载后 JAR 清单复检）
                </label>
              </div>

              {resolvingDeps ? (
                <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center gap-2 text-[var(--text-muted)]">
                  <Loader2 className="w-4 h-4 animate-spin text-emerald-500 shrink-0" />
                  <span>正在递归搜索所需前置模组并比对目标目录与中央仓库...</span>
                </div>
              ) : depError ? (
                <div className="px-3.5 py-2.5 rounded-xl bg-rose-500/10 border border-rose-500/30 text-rose-500 dark:text-rose-300 flex items-center justify-between gap-2 text-[11px]">
                  <span className="flex items-center gap-2 min-w-0">
                    <AlertTriangle className="w-4 h-4 shrink-0" />
                    <span className="break-all">前置依赖解析失败：{depError}</span>
                  </span>
                  <button
                    type="button"
                    onClick={() => setDepRetryNonce((n) => n + 1)}
                    className="flex items-center gap-1 px-2.5 py-1 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 font-medium shrink-0"
                  >
                    <RefreshCw className="w-3 h-3" />
                    重试
                  </button>
                </div>
              ) : !depPlan || requiredItems.length === 0 ? (
                <div className="px-3.5 py-2.5 rounded-xl bg-emerald-500/8 border border-emerald-500/20 text-emerald-600 dark:text-emerald-300 flex items-center gap-2 text-[11px]">
                  <ShieldCheck className="w-4 h-4 shrink-0" />
                  <span>
                    该版本未在平台声明额外必需前置（下载完成后系统仍会自动扫描 .jar 内部清单复检）。
                  </span>
                </div>
              ) : (
                <div className="space-y-2">
                  {/* Summary Strip */}
                  <div className="flex items-center gap-2 flex-wrap text-[11px]">
                    <span className="px-2 py-0.5 rounded-md bg-[var(--bg-elevated)] text-[var(--text-secondary)]">
                      共需 {depPlan.totalRequired} 个前置
                    </span>
                    {depPlan.alreadyInstalled > 0 && (
                      <span className="px-2 py-0.5 rounded-md bg-emerald-500/12 text-emerald-500">
                        已安装 {depPlan.alreadyInstalled}
                      </span>
                    )}
                    {depPlan.reusableFromLibrary > 0 && (
                      <span className="px-2 py-0.5 rounded-md bg-teal-500/12 text-teal-500">
                        仓库已有免下载 {depPlan.reusableFromLibrary}
                      </span>
                    )}
                    {depPlan.toDownload > 0 && (
                      <span className="px-2 py-0.5 rounded-md bg-sky-500/12 text-sky-500">
                        需下载 {depPlan.toDownload}（{formatBytes(depPlan.downloadBytes)}）
                      </span>
                    )}
                    {depPlan.unavailable > 0 && (
                      <span className="px-2 py-0.5 rounded-md bg-amber-500/12 text-amber-500">
                        未找到兼容版 {depPlan.unavailable}
                      </span>
                    )}
                  </div>

                  {/* Required Dependency Rows */}
                  <div className="rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] divide-y divide-[var(--border-subtle)] max-h-44 overflow-y-auto">
                    {requiredItems.map((dep) => {
                      const key = `${dep.source}:${dep.projectId}`;
                      const isChecked = checkedDepKeys.has(key);
                      const canToggle =
                        installDeps && (dep.status === "missing" || dep.status === "in_library");

                      return (
                        <div
                          key={key}
                          onClick={() => {
                            if (canToggle) toggleDepCheck(key);
                          }}
                          className={`px-3 py-2 flex items-center justify-between gap-2.5 ${
                            canToggle ? "cursor-pointer hover:bg-[var(--bg-hover)]" : ""
                          }`}
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            {dep.status === "installed" ? (
                              <CheckCircle2 className="w-4 h-4 text-emerald-500 shrink-0" />
                            ) : dep.status === "unavailable" ? (
                              <AlertTriangle className="w-4 h-4 text-amber-500 shrink-0" />
                            ) : (
                              <div
                                className={`w-4 h-4 rounded flex items-center justify-center border shrink-0 ${
                                  isChecked && installDeps
                                    ? "bg-emerald-500 border-emerald-500 text-white"
                                    : "border-[var(--border-strong)]"
                                }`}
                              >
                                {isChecked && installDeps && <Check className="w-3 h-3 stroke-[3]" />}
                              </div>
                            )}

                            {dep.iconUrl ? (
                              <img
                                src={dep.iconUrl}
                                alt={dep.name}
                                className="w-6 h-6 rounded-md shrink-0 object-cover"
                              />
                            ) : (
                              <Package className="w-5 h-5 text-[var(--text-muted)] shrink-0" />
                            )}

                            <div className="min-w-0">
                              <div className="flex items-center gap-1.5 flex-wrap">
                                <span className="font-semibold text-[var(--text-primary)] truncate">
                                  {dep.name}
                                </span>
                                {dep.status === "missing" && (
                                  <span
                                    className={`text-[9px] px-1.5 py-0.5 rounded font-medium border shrink-0 ${
                                      dep.source === "modrinth"
                                        ? "bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/25"
                                        : "bg-orange-500/12 text-orange-700 dark:text-orange-300 border-orange-500/25"
                                    }`}
                                  >
                                    {dep.source === "modrinth" ? "Modrinth" : "CurseForge"}
                                    {dep.source !== project.source ? " · 跨源" : ""}
                                  </span>
                                )}
                                {dep.depth >= 2 && (
                                  <span className="text-[10px] px-1.5 py-0.5 rounded bg-violet-500/12 text-violet-700 dark:text-violet-300 shrink-0">
                                    {dep.depth}级传递依赖
                                  </span>
                                )}
                              </div>
                              <div className="text-[10px] text-[var(--text-muted)] truncate font-mono">
                                {dep.matchedVersionNumber
                                  ? `${dep.matchedVersionNumber} · ${formatBytes(dep.matchedFileSize)}`
                                  : `由 ${dep.requiredBy} 需要`}
                              </div>
                            </div>
                          </div>

                          <div className="shrink-0 flex items-center gap-1.5">
                            {dep.status === "installed" ? (
                              <span className="text-[10px] px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-500 font-medium">
                                已安装
                              </span>
                            ) : dep.status === "in_library" ? (
                              <span className="text-[10px] px-2 py-0.5 rounded-full bg-teal-500/15 text-teal-500 font-medium">
                                仓库已有·免下载
                              </span>
                            ) : dep.status === "missing" ? (
                              <span className="text-[10px] px-2 py-0.5 rounded-full bg-sky-500/15 text-sky-500 font-medium">
                                {isChecked && installDeps ? "将自动下载" : "已取消"}
                              </span>
                            ) : dep.pageUrl ? (
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  openExternalSafe(dep.pageUrl!);
                                }}
                                className="text-[10px] px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-500 hover:underline flex items-center gap-0.5"
                              >
                                未找到兼容版
                                <ExternalLink className="w-2.5 h-2.5" />
                              </button>
                            ) : (
                              <span className="text-[10px] px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-500">
                                未找到兼容版
                              </span>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
              )}

              {/* Optional Dependencies (collapsible) */}
              {optionalItems.length > 0 && (
                <div className="space-y-1.5">
                  <button
                    type="button"
                    onClick={() => setShowOptionalDeps((v) => !v)}
                    className="text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] underline"
                  >
                    {showOptionalDeps ? "收起" : "展开"}可选联动模组 ({optionalItems.length})
                  </button>
                  {showOptionalDeps && (
                    <div className="rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] divide-y divide-[var(--border-subtle)] max-h-32 overflow-y-auto">
                      {optionalItems.map((dep) => {
                        const key = `${dep.source}:${dep.projectId}`;
                        const isChecked = checkedDepKeys.has(key);
                        const canToggle =
                          installDeps && (dep.status === "missing" || dep.status === "in_library");
                        return (
                          <div
                            key={key}
                            onClick={() => {
                              if (canToggle) toggleDepCheck(key);
                            }}
                            className={`px-3 py-1.5 flex items-center justify-between gap-2 ${
                              canToggle ? "cursor-pointer hover:bg-[var(--bg-hover)]" : ""
                            }`}
                          >
                            <div className="flex items-center gap-2 min-w-0">
                              <input
                                type="checkbox"
                                checked={dep.status === "installed" || (isChecked && installDeps)}
                                disabled={!canToggle}
                                readOnly
                                className="accent-emerald-500"
                              />
                              <span className="truncate text-[var(--text-secondary)]">
                                {dep.name}
                              </span>
                            </div>
                            <span className="text-[10px] text-[var(--text-muted)] shrink-0">
                              {dep.status === "installed"
                                ? "已安装"
                                : dep.status === "in_library"
                                  ? "仓库已有"
                                  : "可选"}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          {/* Auto Sync Option */}
          {isTargetPresetActive && project.projectType === "mod" && (
            <label className="flex items-center gap-2 p-3 rounded-xl bg-emerald-500/8 border border-emerald-500/20 cursor-pointer text-[var(--text-secondary)]">
              <input
                type="checkbox"
                checked={autoSync}
                onChange={(e) => setAutoSync(e.target.checked)}
                className="accent-emerald-500"
              />
              目标预设当前正在生效：下载入库后立即自动同步到游戏 mods 目录
            </label>
          )}
        </div>

        {/* Footer */}
        <div className="shrink-0 px-5 py-3.5 border-t border-[var(--border-subtle)] flex items-center justify-between gap-2 bg-[var(--bg-elevated)]">
          <div className="text-[11px] text-[var(--text-muted)]">
            {chosen && project.projectType === "mod" && installDeps && selectedDepObjects.length > 0
              ? `本次将安装主模组 + ${selectedDepObjects.length} 个勾选的前置模组`
              : ""}
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3.5 py-2 rounded-xl text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
            >
              关闭
            </button>
            <button
              type="button"
              disabled={loading || installing || !chosen || missingVersionDirForPack || resolvingDeps}
              onClick={() => void handleInstall()}
              className="flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-sm disabled:opacity-45 transition-colors"
            >
              {installing ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Download className="w-3.5 h-3.5" />
              )}
              {installing
                ? "正在下载安装..."
                : selectedDepObjects.length > 0
                  ? `下载并安装 (含 ${selectedDepObjects.length} 前置)`
                  : "立即下载并安装"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
