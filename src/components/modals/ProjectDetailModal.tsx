import {
  AlertTriangle,
  BookOpen,
  Check,
  CheckCircle2,
  ChevronDown,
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
import { Tooltip } from "../ui/Tooltip";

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
        iconUrl: project.iconUrl,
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

  const curseBadge =
    "badge bg-orange-500/10 text-orange-700 dark:text-orange-300 border-orange-500/25";
  const tealBadge = "badge bg-teal-500/10 text-teal-700 dark:text-teal-300 border-teal-500/25";

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="project-detail-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !installing) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-2xl">
        {/* Project Header */}
        <div className="modal-header gap-4">
          <div className="flex items-start gap-3.5 min-w-0">
            {project.iconUrl ? (
              <img
                src={project.iconUrl}
                alt=""
                className="w-14 h-14 rounded-2xl object-cover shrink-0 bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
              />
            ) : (
              <div
                aria-hidden="true"
                className={`w-14 h-14 rounded-2xl shrink-0 bg-gradient-to-br ${getAvatarGradient(
                  project.name,
                )} text-white font-bold flex items-center justify-center text-lg`}
              >
                {project.name.slice(0, 2).toUpperCase()}
              </div>
            )}
            <div className="min-w-0 space-y-1">
              <div className="flex items-center gap-2 min-w-0">
                <h2
                  id="project-detail-title"
                  className="text-base font-semibold leading-6 text-[var(--text-primary)] truncate"
                  title={project.name}
                >
                  {project.name}
                </h2>
                <span className={project.source === "modrinth" ? "badge badge-accent shrink-0" : `${curseBadge} shrink-0`}>
                  {project.source === "modrinth" ? "Modrinth" : "CurseForge"}
                </span>
              </div>
              <div className="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] min-w-0">
                <span className="truncate">by {project.author}</span>
                <span aria-hidden="true">·</span>
                <span className="inline-flex items-center gap-1 shrink-0 tabular-nums">
                  <Download className="w-3 h-3" />
                  {formatCount(project.downloads)} 下载
                </span>
              </div>
              <p className="text-xs leading-relaxed text-[var(--text-secondary)] line-clamp-2">{project.summary}</p>
              <div className="flex items-center gap-1 pt-0.5 -ml-2">
                <button
                  type="button"
                  onClick={() => openExternalSafe(project.pageUrl)}
                  className="btn btn-ghost btn-sm text-[var(--accent-text)]"
                >
                  <ExternalLink />
                  原站页面
                </button>
                <Tooltip content="在 MC 百科（mcmod.cn）搜索该模组的中文资料">
                  <button
                    type="button"
                    onClick={() =>
                      openExternalSafe(
                        `https://search.mcmod.cn/s?key=${encodeURIComponent(project.name)}`,
                      )
                    }
                    className="btn btn-ghost btn-sm text-sky-600 dark:text-sky-400"
                  >
                    <BookOpen />
                    MC 百科查询
                  </button>
                </Tooltip>
              </div>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" aria-label="关闭" onClick={onClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div className="modal-body space-y-5">
          {/* Target Banner */}
          <div className="well px-3.5 py-2.5 flex items-center justify-between gap-3 flex-wrap">
            <span className="flex items-center gap-2 min-w-0 text-[var(--text-secondary)]">
              <Layers className="w-3.5 h-3.5 shrink-0 text-[var(--accent)]" />
              <span className="shrink-0">安装目标</span>
              <strong className="font-semibold text-[var(--text-primary)] truncate" title={target.label}>
                {target.label}
              </strong>
            </span>
            <label className="flex items-center gap-1.5 cursor-pointer text-[11px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] select-none">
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
            <div className="callout callout-warning" role="alert">
              <AlertTriangle />
              <span>
                当前安装目标为「{target.label}」；下载光影/材质包时，请先在市场顶部将「安装目标」切换为具体的游戏版本目录。
              </span>
            </div>
          )}

          {/* Version List */}
          <section className="space-y-2" aria-labelledby="project-versions-heading">
            <h3
              id="project-versions-heading"
              className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]"
            >
              <Package className="w-3.5 h-3.5 text-[var(--accent)]" />
              选择下载版本
              {!loading && <span className="badge tabular-nums">{versions.length}</span>}
            </h3>

            {loading ? (
              <div className="well divide-y divide-[var(--border-subtle)] overflow-hidden" role="status" aria-label="正在获取匹配版本">
                {[0, 1, 2].map((i) => (
                  <div key={i} className="px-3.5 py-3 flex items-center justify-between gap-3">
                    <div className="space-y-1.5 flex-1">
                      <div className="skeleton h-3 w-1/2" />
                      <div className="skeleton h-2.5 w-3/4" />
                    </div>
                    <div className="skeleton h-3 w-12" />
                  </div>
                ))}
              </div>
            ) : versions.length === 0 ? (
              <div className="well empty-state py-6">
                <div className="empty-state-title">没有匹配的文件</div>
                <p className="text-[11px]">
                  当前筛选条件（MC {defaultMcVersion || "全部"} / {defaultLoader}）下没有匹配的文件
                </p>
                {!showAllVersions && (
                  <button
                    type="button"
                    onClick={() => setShowAllVersions(true)}
                    className="btn btn-soft btn-sm mt-1"
                  >
                    点击查看该项目的全部历史版本
                  </button>
                )}
              </div>
            ) : (
              <div className="well max-h-52 overflow-y-auto divide-y divide-[var(--border-subtle)]">
                {versions.map((v) => {
                  const isPicked = chosen?.versionId === v.versionId;
                  const relClass =
                    v.releaseType === "release"
                      ? "badge badge-accent"
                      : v.releaseType === "beta"
                        ? "badge badge-warning"
                        : "badge badge-danger";
                  return (
                    <button
                      key={v.versionId}
                      type="button"
                      aria-pressed={isPicked}
                      onClick={() => setSelectedVersionId(v.versionId)}
                      className={`relative w-full pl-4 pr-3.5 py-2.5 text-left flex items-center justify-between gap-3 transition-colors ${
                        isPicked ? "bg-[var(--accent-soft)]" : "hover:bg-[var(--bg-hover)]"
                      }`}
                    >
                      {isPicked && (
                        <span aria-hidden="true" className="absolute left-0 top-2 bottom-2 w-[3px] rounded-r-full bg-[var(--accent)]" />
                      )}
                      <div className="min-w-0 space-y-1">
                        <div className="flex items-center gap-2 min-w-0">
                          <span className={`${relClass} uppercase shrink-0`}>{v.releaseType}</span>
                          <span className="font-medium text-[var(--text-primary)] truncate" title={v.name}>
                            {v.name}
                          </span>
                          {isPicked && <Check className="w-3.5 h-3.5 shrink-0 text-[var(--accent)]" />}
                        </div>
                        <div className="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] font-mono min-w-0">
                          <span className="truncate" title={v.fileName}>
                            {v.fileName}
                          </span>
                          <span aria-hidden="true" className="shrink-0">·</span>
                          <span className="shrink-0">{v.gameVersions.slice(0, 3).join(", ")}</span>
                        </div>
                      </div>
                      <div className="text-right shrink-0 text-[11px] leading-4 text-[var(--text-muted)] tabular-nums">
                        <div className="text-[var(--text-secondary)]">{formatBytes(v.fileSize)}</div>
                        <div className="text-[10px]">
                          {formatDateTime(v.datePublished).split(" ")[0]}
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>
            )}
          </section>

          {/* Live Recursive Dependency Resolution Panel */}
          {chosen && project.projectType === "mod" && (
            <section
              className="space-y-2.5 pt-5 border-t border-[var(--border-subtle)]"
              aria-labelledby="project-deps-heading"
            >
              <div className="flex items-center justify-between gap-x-3 gap-y-1.5 flex-wrap">
                <h3
                  id="project-deps-heading"
                  className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]"
                >
                  <Sparkles className="w-3.5 h-3.5 text-[var(--accent)]" />
                  前置模组自动检查
                  <span className="font-normal text-[11px] text-[var(--text-muted)]">（支持多级依赖与本地核验）</span>
                </h3>
                <label className="flex items-center gap-1.5 cursor-pointer text-[11px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] select-none">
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
                <div className="callout" role="status">
                  <Loader2 className="animate-spin text-[var(--accent)]" />
                  <span className="text-[var(--text-muted)]">正在递归搜索所需前置模组并比对目标目录与中央仓库...</span>
                </div>
              ) : depError ? (
                <div className="callout callout-danger items-center" role="alert">
                  <AlertTriangle />
                  <span className="flex-1 min-w-0 text-[11px] break-all text-[var(--danger)]">
                    前置依赖解析失败：{depError}
                  </span>
                  <button
                    type="button"
                    onClick={() => setDepRetryNonce((n) => n + 1)}
                    className="btn btn-danger-soft btn-sm shrink-0"
                  >
                    <RefreshCw />
                    重试
                  </button>
                </div>
              ) : !depPlan || requiredItems.length === 0 ? (
                <div className="callout callout-success text-[11px]">
                  <ShieldCheck />
                  <span>
                    该版本未在平台声明额外必需前置（下载完成后系统仍会自动扫描 .jar 内部清单复检）。
                  </span>
                </div>
              ) : (
                <div className="space-y-2">
                  {/* Summary Strip */}
                  <div className="flex items-center gap-1.5 flex-wrap">
                    <span className="badge">共需 {depPlan.totalRequired} 个前置</span>
                    {depPlan.alreadyInstalled > 0 && (
                      <span className="badge badge-accent">已安装 {depPlan.alreadyInstalled}</span>
                    )}
                    {depPlan.reusableFromLibrary > 0 && (
                      <span className={tealBadge}>仓库已有免下载 {depPlan.reusableFromLibrary}</span>
                    )}
                    {depPlan.toDownload > 0 && (
                      <span className="badge badge-info">
                        需下载 {depPlan.toDownload}（{formatBytes(depPlan.downloadBytes)}）
                      </span>
                    )}
                    {depPlan.unavailable > 0 && (
                      <span className="badge badge-warning">未找到兼容版 {depPlan.unavailable}</span>
                    )}
                  </div>

                  {/* Required Dependency Rows */}
                  <div className="well divide-y divide-[var(--border-subtle)] max-h-48 overflow-y-auto">
                    {requiredItems.map((dep) => {
                      const key = `${dep.source}:${dep.projectId}`;
                      const isChecked = checkedDepKeys.has(key);
                      const canToggle =
                        installDeps && (dep.status === "missing" || dep.status === "in_library");

                      return (
                        <div
                          key={key}
                          role={canToggle ? "checkbox" : undefined}
                          aria-checked={canToggle ? isChecked : undefined}
                          tabIndex={canToggle ? 0 : undefined}
                          onClick={() => {
                            if (canToggle) toggleDepCheck(key);
                          }}
                          onKeyDown={(e) => {
                            if (canToggle && e.target === e.currentTarget && (e.key === " " || e.key === "Enter")) {
                              e.preventDefault();
                              toggleDepCheck(key);
                            }
                          }}
                          className={`px-3 py-2 flex items-center justify-between gap-2.5 transition-colors focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:-outline-offset-2 ${
                            canToggle ? "cursor-pointer hover:bg-[var(--bg-hover)]" : ""
                          }`}
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            {dep.status === "installed" ? (
                              <CheckCircle2 className="w-4 h-4 text-[var(--success)] shrink-0" />
                            ) : dep.status === "unavailable" ? (
                              <AlertTriangle className="w-4 h-4 text-[var(--warning)] shrink-0" />
                            ) : (
                              <div
                                className={`w-4 h-4 rounded flex items-center justify-center border shrink-0 transition-colors ${
                                  isChecked && installDeps
                                    ? "bg-[var(--accent)] border-[var(--accent)] text-white"
                                    : "border-[var(--border-strong)] bg-[var(--bg-surface)]"
                                } ${!installDeps ? "opacity-50" : ""}`}
                              >
                                {isChecked && installDeps && <Check className="w-3 h-3 stroke-[3]" />}
                              </div>
                            )}

                            {dep.iconUrl ? (
                              <img
                                src={dep.iconUrl}
                                alt=""
                                className="w-6 h-6 rounded-md shrink-0 object-cover bg-[var(--bg-surface)]"
                              />
                            ) : (
                              <div className="w-6 h-6 rounded-md shrink-0 grid place-items-center bg-[var(--bg-surface)] border border-[var(--border-subtle)]">
                                <Package className="w-3.5 h-3.5 text-[var(--text-muted)]" />
                              </div>
                            )}

                            <div className="min-w-0">
                              <div className="flex items-center gap-1.5 min-w-0">
                                <span className="font-semibold text-[var(--text-primary)] truncate" title={dep.name}>
                                  {dep.name}
                                </span>
                                {dep.status === "missing" && (
                                  <span
                                    className={`${
                                      dep.source === "modrinth" ? "badge badge-accent" : curseBadge
                                    } h-4 px-1.5 text-[9px] font-medium shrink-0`}
                                  >
                                    {dep.source === "modrinth" ? "Modrinth" : "CurseForge"}
                                    {dep.source !== project.source ? " · 跨源" : ""}
                                  </span>
                                )}
                                {dep.depth >= 2 && (
                                  <span className="badge h-4 px-1.5 text-[9px] font-medium bg-violet-500/10 text-violet-700 dark:text-violet-300 border-violet-500/25 shrink-0">
                                    {dep.depth}级传递依赖
                                  </span>
                                )}
                              </div>
                              <div className="text-[10px] leading-4 text-[var(--text-muted)] truncate font-mono">
                                {dep.matchedVersionNumber
                                  ? `${dep.matchedVersionNumber} · ${formatBytes(dep.matchedFileSize)}`
                                  : `由 ${dep.requiredBy} 需要`}
                              </div>
                            </div>
                          </div>

                          <div className="shrink-0 flex items-center gap-1.5">
                            {dep.status === "installed" ? (
                              <span className="badge badge-accent rounded-full">已安装</span>
                            ) : dep.status === "in_library" ? (
                              <span className={`${tealBadge} rounded-full`}>仓库已有·免下载</span>
                            ) : dep.status === "missing" ? (
                              <span className={`${isChecked && installDeps ? "badge badge-info" : "badge"} rounded-full`}>
                                {isChecked && installDeps ? "将自动下载" : "已取消"}
                              </span>
                            ) : dep.pageUrl ? (
                              <Tooltip content="在浏览器中打开该前置的项目页面手动下载">
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    openExternalSafe(dep.pageUrl!);
                                  }}
                                  className="badge badge-warning rounded-full hover:underline"
                                >
                                  未找到兼容版
                                  <ExternalLink className="w-2.5 h-2.5" />
                                </button>
                              </Tooltip>
                            ) : (
                              <span className="badge badge-warning rounded-full">未找到兼容版</span>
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
                    aria-expanded={showOptionalDeps}
                    onClick={() => setShowOptionalDeps((v) => !v)}
                    className="btn btn-ghost btn-sm -ml-2 text-[var(--text-muted)]"
                  >
                    <ChevronDown
                      className={`transition-transform ${showOptionalDeps ? "rotate-180" : ""}`}
                    />
                    {showOptionalDeps ? "收起" : "展开"}可选联动模组 ({optionalItems.length})
                  </button>
                  {showOptionalDeps && (
                    <div className="well divide-y divide-[var(--border-subtle)] max-h-36 overflow-y-auto animate-fade-in">
                      {optionalItems.map((dep) => {
                        const key = `${dep.source}:${dep.projectId}`;
                        const isChecked = checkedDepKeys.has(key);
                        const canToggle =
                          installDeps && (dep.status === "missing" || dep.status === "in_library");
                        return (
                          <div
                            key={key}
                            role={canToggle ? "checkbox" : undefined}
                            aria-checked={canToggle ? isChecked : undefined}
                            tabIndex={canToggle ? 0 : undefined}
                            onClick={() => {
                              if (canToggle) toggleDepCheck(key);
                            }}
                            onKeyDown={(e) => {
                              if (canToggle && e.target === e.currentTarget && (e.key === " " || e.key === "Enter")) {
                                e.preventDefault();
                                toggleDepCheck(key);
                              }
                            }}
                            className={`px-3 py-1.5 flex items-center justify-between gap-2 transition-colors focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:-outline-offset-2 ${
                              canToggle ? "cursor-pointer hover:bg-[var(--bg-hover)]" : ""
                            }`}
                          >
                            <div className="flex items-center gap-2 min-w-0">
                              <input
                                type="checkbox"
                                tabIndex={-1}
                                aria-hidden="true"
                                checked={dep.status === "installed" || (isChecked && installDeps)}
                                disabled={!canToggle}
                                readOnly
                                className="accent-emerald-500"
                              />
                              <span className="truncate text-[var(--text-secondary)]" title={dep.name}>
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
            </section>
          )}

          {/* Auto Sync Option */}
          {isTargetPresetActive && project.projectType === "mod" && (
            <label className="callout callout-success items-center cursor-pointer select-none">
              <input
                type="checkbox"
                checked={autoSync}
                onChange={(e) => setAutoSync(e.target.checked)}
                className="accent-emerald-500"
              />
              <span>目标预设当前正在生效：下载入库后立即自动同步到游戏 mods 目录</span>
            </label>
          )}
        </div>

        {/* Footer */}
        <div className="modal-footer">
          <span className="mr-auto min-w-0 truncate text-[11px] text-[var(--text-muted)]">
            {chosen && project.projectType === "mod" && installDeps && selectedDepObjects.length > 0
              ? `本次将安装主模组 + ${selectedDepObjects.length} 个勾选的前置模组`
              : ""}
          </span>
          <button type="button" onClick={onClose} className="btn btn-ghost">
            关闭
          </button>
          <Tooltip
            content={
              missingVersionDirForPack && !installing
                ? "请先在市场顶部将「安装目标」切换为具体的游戏版本"
                : null
            }
          >
            <span className="inline-flex">
              <button
                type="button"
                disabled={loading || installing || !chosen || missingVersionDirForPack || resolvingDeps}
                onClick={() => void handleInstall()}
                className="btn btn-primary"
              >
                {installing ? <Loader2 className="animate-spin" /> : <Download />}
                {installing
                  ? "正在下载安装..."
                  : selectedDepObjects.length > 0
                    ? `下载并安装 (含 ${selectedDepObjects.length} 前置)`
                    : "立即下载并安装"}
              </button>
            </span>
          </Tooltip>
        </div>
      </div>
    </div>
  );
}
