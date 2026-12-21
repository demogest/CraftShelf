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
import { useEffect, useMemo, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { tConflicts } from "../../i18n/domains/conflicts";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type { DependencyPlan, MarketProject, MarketVersionFile, WorldSaveInfo } from "../../types";
import { datapackSaveTarget, effectiveMarketLoader, matchesMarketFileMode } from "../../types";
import { getErrorMessage as formatAppError, isCancelledError } from "../../utils/errors";
import { formatBytes, formatCount, formatDateTime, getAvatarGradient } from "../../utils/format";
import { buildInstallTargetOptions, type InstallTargetOption } from "../../utils/installTargets";
import { Tooltip } from "../ui/Tooltip";

interface ProjectDetailModalProps {
  project: MarketProject;
  target: InstallTargetOption;
  defaultMcVersion: string;
  defaultLoader: string;
  onClose: () => void;
  allowTargetSwitch?: boolean;
  initialVersionId?: string | null;
  pinnedVersion?: MarketVersionFile | null;
  supportsModMode?: boolean;
  supportsDatapackMode?: boolean;
}

export function ProjectDetailModal({
  project,
  target: initialTarget,
  defaultMcVersion: initialMcVersion,
  defaultLoader: initialLoader,
  allowTargetSwitch = false,
  initialVersionId,
  pinnedVersion,
  supportsModMode,
  supportsDatapackMode,
  onClose,
}: ProjectDetailModalProps) {
  const { locale } = useTranslation();
  const config = useAppStore((s) => s.config);
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const openPreview = useAppStore((s) => s.openModpackPreviewFromData);
  const presets = useAppStore((s) => s.presets);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const scanning = useAppStore((s) => s.versionsLoading || s.envLoading);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);

  const [projectType, setProjectType] = useState(project.projectType);
  const isModpack = projectType === "modpack";
  const progress = useAppStore((s) => isModpack && s.progress?.task === "market-download" ? s.progress : null);
  const isDatapack = projectType === "datapack";
  const filterModeFiles = isDatapack || !!supportsDatapackMode;
  const needsVersion = isDatapack || projectType === "shader" || projectType === "resourcepack";
  const [targetValue, setTargetValue] = useState(initialTarget.value);
  const targets = useMemo(() => {
    const all = buildInstallTargetOptions(presets, installedVersions);
    return needsVersion ? all.filter((o) => o.kind === "version") : all;
  }, [presets, installedVersions, needsVersion]);
  const target = allowTargetSwitch
    ? targets.find((o) => o.value === targetValue) ?? targets[0] ?? initialTarget
    : initialTarget;
  const defaultMcVersion = allowTargetSwitch ? target.mcVersion : initialMcVersion;
  const defaultLoader = allowTargetSwitch ? target.loader : initialLoader;
  const missingVersionDirForPack = needsVersion && !target.versionDir;
  const saveDir = isDatapack ? target.versionDir : null;
  const [saveList, setSaveList] = useState<{ dir: string; target: string; worlds: WorldSaveInfo[] } | null>(null);
  const [saveChoice, setSaveChoice] = useState<string | null>();
  const saves = saveList?.dir === saveDir && saveList.target === target.value ? saveList.worlds : null;
  const saveName = datapackSaveTarget(saves, saveChoice);
  const missingSave = isDatapack && saveName === undefined;
  const saveHint = missingSave && saves && saves.length > 1
    ? "请先选择目标存档或全局 datapacks/ 目录"
    : null;
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saveRetry, setSaveRetry] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setSaveList(null);
    setSaveChoice(undefined);
    setSaveError(null);
    if (!saveDir) return;
    api.listVersionSaves(saveDir).then((worlds) => {
      if (cancelled) return;
      setSaveList({ dir: saveDir, target: target.value, worlds });
    }).catch((e) => {
      if (!cancelled) setSaveError(formatAppError(e));
    });
    return () => { cancelled = true; };
  }, [saveDir, target.value, saveRetry]);

  const [versions, setVersions] = useState<MarketVersionFile[]>([]);
  const [loading, setLoading] = useState(true);
  const [showAllVersions, setShowAllVersions] = useState(isModpack || (!!initialVersionId && !pinnedVersion));
  const pinnedId = pinnedVersion?.versionId ?? initialVersionId;
  const [selectedVersionId, setSelectedVersionId] = useState(pinnedId);
  const [cancelling, setCancelling] = useState(false);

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
    void api.openExternalUrl(url).catch((e) => {
      if (!isCancelledError(e)) pushToast("error", `无法打开链接: ${formatAppError(e)}`);
    });
  };

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setVersions([]);
    const loader = isDatapack && project.source === "modrinth"
      ? "datapack"
      : !showAllVersions && projectType === "mod" && defaultLoader !== "all" ? defaultLoader : null;
    api
      .getMarketProjectVersions({
        source: project.source,
        projectId: project.id,
        mcVersion: showAllVersions ? null : defaultMcVersion.trim() || null,
        loader,
        targetPresetId: projectType === "mod" ? target.presetId : null,
      })
      .then((list) => {
        if (cancelled) return;
        // The fetched version carries installation flags for the current target preset.
        const fetchedPin = list.find((v) => v.versionId === pinnedId);
        const pin = pinnedVersion && fetchedPin
          ? { ...pinnedVersion, dependencies: fetchedPin.dependencies }
          : pinnedVersion ?? fetchedPin;
        // Keep an explicit link pin visible with a warning, even in the other mode.
        const matching = filterModeFiles
          ? list.filter((v) => matchesMarketFileMode(projectType, v.fileName))
          : list;
        setVersions(pin ? [pin, ...matching.filter((v) => v.versionId !== pin.versionId)] : matching);
      })
      .catch((e) => {
        if (cancelled) return;
        if (pinnedVersion) setVersions([pinnedVersion]);
        if (!isCancelledError(e)) pushToast("error", `拉取文件列表失败: ${formatAppError(e)}`);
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
    projectType,
    isDatapack,
    filterModeFiles,
    pinnedVersion,
    pinnedId,
    showAllVersions,
    defaultMcVersion,
    defaultLoader,
    target.presetId,
    pushToast,
  ]);

  const pinMissing = !!pinnedId && !versions.some((v) => v.versionId === pinnedId);
  const chosen = versions.find((v) => v.versionId === selectedVersionId) ??
    (pinMissing ? null : versions[0] ?? null);
  const wrongFormat = !!chosen && filterModeFiles && !matchesMarketFileMode(projectType, chosen.fileName);

  const trimmedDefaultMc = defaultMcVersion.trim();
  const pinMismatch = chosen && chosen.versionId === pinnedId && !isModpack && (
    (trimmedDefaultMc && chosen.gameVersions.length > 0 && !chosen.gameVersions.includes(trimmedDefaultMc)) ||
    (projectType === "mod" && defaultLoader !== "all" && chosen.loaders.length > 0 && !chosen.loaders.includes(defaultLoader))
  );
  const effectiveMcVersion = chosen
    ? !showAllVersions && trimmedDefaultMc && chosen.gameVersions.includes(trimmedDefaultMc)
      ? trimmedDefaultMc
      : chosen.gameVersions[0] || null
    : null;
  const effectiveLoader = chosen
    ? effectiveMarketLoader(projectType, chosen.loaders, showAllVersions ? "all" : defaultLoader)
    : null;

  // Live recursive dependency resolution whenever chosen version changes!
  useEffect(() => {
    if (!chosen || projectType !== "mod" || wrongFormat) {
      setResolvingDeps(false);
      setDepPlan(null);
      setDepError(null);
      setCheckedDepKeys(new Set());
      return;
    }
    let cancelled = false;
    setResolvingDeps(true);
    setDepPlan(null);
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
          setDepError(formatAppError(e));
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
    projectType,
    wrongFormat,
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

  const incompatibleMods = chosen?.dependencies
    .filter((dep) => dep.dependencyType === "incompatible")
    .sort((a, b) => Number(b.alreadyInstalled) - Number(a.alreadyInstalled)) ?? [];
  const hasInstalledConflict = incompatibleMods.some((dep) => dep.alreadyInstalled);
  // A recursive dependency can point back to a project the chosen version rules out.
  const incompatibleKeys = new Set(
    incompatibleMods.filter((dep) => dep.projectId).map((dep) => `${dep.source}:${dep.projectId}`),
  );
  const installableItems = depPlan?.items.filter((item) =>
    (item.dependencyType === "required" || item.dependencyType === "optional") &&
    !incompatibleKeys.has(`${item.source}:${item.projectId}`),
  ) ?? [];
  const requiredItems = installableItems.filter((item) => item.dependencyType === "required");
  const optionalItems = installableItems.filter((item) => item.dependencyType === "optional");
  const excludedRequired = (depPlan?.totalRequired ?? 0) - requiredItems.length;
  const selectedDepObjects = installDeps
    ? installableItems.filter((item) => checkedDepKeys.has(`${item.source}:${item.projectId}`))
    : [];

  const isTargetPresetActive =
    target.kind === "preset" && target.presetId != null && config?.activePresetId === target.presetId;

  const cancelDownload = async () => {
    setCancelling(true);
    try {
      if (!await api.cancelMarketModpackDownload()) setCancelling(false);
    } catch (e) {
      setCancelling(false);
      if (!isCancelledError(e)) pushToast("error", `取消下载失败：${formatAppError(e)}`);
    }
  };

  const handleInstall = async () => {
    if (!isModpack && migrationPendingRestart) {
      pushToast("info", "数据目录已迁移，请先重启应用后再下载安装");
      return;
    }
    if (!chosen || !chosen.downloadUrl) {
      pushToast("error", "该版本未提供直链，请点击「原站页面」在浏览器下载后拖入窗口");
      return;
    }
    if (missingVersionDirForPack || wrongFormat || missingSave) return;
    setInstalling(true);
    try {
      if (isModpack) {
        setProgress(null);
        const preview = await api.downloadMarketModpack({
          source: project.source,
          projectId: project.id,
          versionId: chosen.versionId,
          fileName: chosen.fileName,
          downloadUrl: chosen.downloadUrl,
        });
        openPreview(preview);
        onClose();
        return;
      }
      const res = await api.installMarketItem({
        source: project.source,
        projectId: project.id,
        projectType,
        versionId: chosen.versionId,
        fileName: chosen.fileName,
        downloadUrl: chosen.downloadUrl,
        iconUrl: project.iconUrl,
        targetKind: target.kind,
        targetPresetId: target.presetId,
        targetVersionDir: target.versionDir,
        targetSaveName: isDatapack ? saveName : undefined,
        targetModsDir: target.modsDir,
        autoSyncPreset: autoSync,
        installDependencies: projectType === "mod" && installDeps,
        selectedDependencies: projectType === "mod" && installDeps && depPlan ? selectedDepObjects : null,
        mcVersion: effectiveMcVersion,
        loader: effectiveLoader,
      });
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
      if (isCancelledError(e)) {
        pushToast("info", isModpack ? "整合包下载已取消" : "已取消安装");
      } else {
        pushToast("error", `下载安装失败: ${formatAppError(e)}`);
      }
    } finally {
      setProgress(null);
      setCancelling(false);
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
            <button type="button" autoFocus={allowTargetSwitch} aria-label="关闭" disabled={installing} onClick={onClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div className="modal-body space-y-5" inert={installing}>
          {supportsModMode && supportsDatapackMode && (
            <div className="well inline-flex p-1 gap-1" role="group" aria-label="安装方式">
              {["mod", "datapack"].map((mode) => (
                <button key={mode} type="button" aria-pressed={projectType === mode}
                  className={`btn btn-sm ${projectType === mode ? "btn-primary" : "btn-ghost"}`}
                  onClick={() => setProjectType(mode)}>
                  {mode === "mod" ? "作为模组安装" : "作为数据包安装"}
                </button>
              ))}
            </div>
          )}

          {!isModpack && (
            <div className="well px-3.5 py-2.5 flex items-center justify-between gap-3 flex-wrap">
              <div className="flex flex-1 items-center gap-2 min-w-0 text-[var(--text-secondary)]">
                <Layers className="w-3.5 h-3.5 shrink-0 text-[var(--accent)]" />
                <span className="shrink-0">安装目标</span>
                {allowTargetSwitch ? (
                  <select aria-label="安装目标" className="input input-sm min-w-0 truncate"
                    value={targets.length ? target.value : ""} disabled={!targets.length}
                    onChange={(e) => setTargetValue(e.target.value)}>
                    {!targets.length && <option value="">{scanning ? "正在扫描…" : "暂无游戏版本"}</option>}
                    {targets.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
                  </select>
                ) : (
                  <strong className="font-semibold text-[var(--text-primary)] truncate" title={target.label}>
                    {target.label}
                  </strong>
                )}
              </div>
              <label className="flex items-center gap-1.5 cursor-pointer text-[11px] text-[var(--text-secondary)] select-none">
                <input type="checkbox" checked={showAllVersions} className="accent-[var(--accent)]"
                  onChange={(e) => setShowAllVersions(e.target.checked)} />
                {isDatapack ? "不限 MC 版本" : "显示全部版本（不限筛选）"}
              </label>
              {saveDir && (
                <div className="w-full space-y-1.5">
                  <label className="flex items-center gap-2">
                    <span className="shrink-0">目标存档</span>
                    <select className="input input-sm min-w-0 truncate"
                      value={saveName === undefined ? "" : saveName ?? "/"} disabled={!saves}
                      onChange={(e) => setSaveChoice(e.target.value === "/" ? null : e.target.value)}>
                      {!saves ? <option value="">{saveError ? "无法读取存档" : "正在读取存档…"}</option> : (
                        <>
                          {saves.length > 1 && <option disabled value="">请选择存档或全局目录</option>}
                          {saves.map(({ folderName }) => (
                            <option key={folderName} value={folderName}>saves/{folderName}/datapacks/</option>
                          ))}
                          <option value="/">全局数据包目录 (datapacks/)</option>
                        </>
                      )}
                    </select>
                  </label>
                  {saveError && (
                    <div className="callout callout-danger" role="alert">
                      <span className="flex-1 break-all">{saveError}</span>
                      <button type="button" className="btn btn-sm btn-ghost" onClick={() => setSaveRetry((n) => n + 1)}>
                        重试
                      </button>
                    </div>
                  )}
                  {saves?.length === 1 && saveName && (
                    <p className="text-[11px] text-[var(--text-muted)]">
                      已默认选择此版本唯一的存档「{saveName}」。
                    </p>
                  )}
                  {saveName === null && saves && (
                    <p className="text-[11px] text-[var(--text-muted)]">
                      {!saves.length && "此版本尚无存档。"}全局目录中的数据包需要全局加载模组，或手动移入存档后才会生效。
                    </p>
                  )}
                </div>
              )}
            </div>
          )}

          {missingVersionDirForPack && (
            <div className="callout callout-warning" role="alert">
              <AlertTriangle />
              <span>{allowTargetSwitch
                ? scanning ? "正在扫描已安装的游戏版本…" : "请先在「游戏版本」中安装游戏，或添加已有游戏目录。"
                : "请先在市场顶部将「安装目标」切换为具体的游戏版本。"}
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

            {!loading && pinMissing && (
              <p className="callout callout-warning" role="alert">未找到链接指定版本，请手动选择其他版本。</p>
            )}
            {pinMismatch && !wrongFormat && (
              <p className="callout callout-warning" role="alert">
                链接指定版本与当前安装目标的 MC 版本或加载器不匹配，请检查目标或选择其他文件。
              </p>
            )}
            {wrongFormat && (
              <p className="callout callout-warning" role="alert">
                当前文件不适用于此安装方式，请选择 {isDatapack ? ".zip 数据包" : ".jar 模组"}。
              </p>
            )}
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
                  {showAllVersions ? "此项目暂无可用文件" :
                    `当前筛选条件（MC ${defaultMcVersion || "全部"} / ${isDatapack ? "datapack" : defaultLoader}）下没有匹配的文件`}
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
                          {v.versionId === pinnedId && <span className="badge badge-info shrink-0">链接指定版本</span>}
                          <span className="font-medium text-[var(--text-primary)] truncate" title={v.name}>
                            {v.name}
                          </span>
                          {isPicked && <Check className="w-3.5 h-3.5 shrink-0 text-[var(--accent)]" />}
                        </div>
                        <div className="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] font-mono min-w-0">
                          <span className="truncate" title={v.fileName}>
                            {v.fileName}
                          </span>
                          {!isModpack && <span className="shrink-0">· {v.gameVersions.slice(0, 3).join(", ")}</span>}
                        </div>
                        {isModpack && (
                          <div className="flex flex-wrap gap-1">
                            <span className="badge" title={v.gameVersions.join(", ")}>
                              MC {v.gameVersions.slice(0, 3).join(", ") || "未知"}
                            </span>
                            {v.loaders.map((loader) => <span key={loader} className="badge badge-info">{loader}</span>)}
                          </div>
                        )}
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

          {projectType === "mod" && !wrongFormat && incompatibleMods.length > 0 && (
            <section
              role={hasInstalledConflict ? "alert" : "status"}
              className={`callout callout-danger ${hasInstalledConflict ? "ring-1 ring-rose-500/60" : ""}`}
            >
              <AlertTriangle aria-hidden="true" />
              <div className="min-w-0 space-y-1.5">
                <h3 className="font-semibold text-[var(--danger)]">
                  {tConflicts(locale, hasInstalledConflict ? "installedConflict" : "incompatibleMods")}
                </h3>
                <ul className="flex flex-wrap gap-1.5">
                  {incompatibleMods.map((dep, idx) => {
                    const name = dep.name || dep.projectId || dep.versionId || dep.source;
                    return (
                      <li
                        key={`${dep.source}:${dep.projectId}:${idx}`}
                        className={`badge badge-danger max-w-full h-auto py-1 whitespace-normal ${dep.alreadyInstalled ? "ring-1 ring-current" : ""}`}
                      >
                        <span className="break-all">
                          {dep.alreadyInstalled ? tConflicts(locale, "installedMod", { name }) : name}
                        </span>
                      </li>
                    );
                  })}
                </ul>
                {excludedRequired > 0 && (
                  <p>{tConflicts(locale, "excludedRequired", { count: excludedRequired })}</p>
                )}
              </div>
            </section>
          )}

          {/* Live Recursive Dependency Resolution Panel */}
          {chosen && projectType === "mod" && !wrongFormat && (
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
              ) : excludedRequired > 0 && requiredItems.length === 0 ? null
                : !depPlan || requiredItems.length === 0 ? (
                <div className={`callout text-[11px] ${incompatibleMods.length ? "" : "callout-success"}`}>
                  {incompatibleMods.length ? <Package /> : <ShieldCheck />}
                  <span>
                    该版本未在平台声明额外必需前置（下载完成后系统仍会自动扫描 .jar 内部清单复检）。
                  </span>
                </div>
              ) : (
                <div className="space-y-2">
                  {/* Summary Strip */}
                  <div className="flex items-center gap-1.5 flex-wrap">
                    <span className="badge">共需 {requiredItems.length} 个前置</span>
                    {excludedRequired === 0 && depPlan.alreadyInstalled > 0 && (
                      <span className="badge badge-accent">已安装 {depPlan.alreadyInstalled}</span>
                    )}
                    {excludedRequired === 0 && depPlan.reusableFromLibrary > 0 && (
                      <span className={tealBadge}>仓库已有免下载 {depPlan.reusableFromLibrary}</span>
                    )}
                    {excludedRequired === 0 && depPlan.toDownload > 0 && (
                      <span className="badge badge-info">
                        需下载 {depPlan.toDownload}（{formatBytes(depPlan.downloadBytes)}）
                      </span>
                    )}
                    {excludedRequired === 0 && depPlan.unavailable > 0 && (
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
          {isTargetPresetActive && projectType === "mod" && (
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
        {isModpack && installing ? (
          <div className="modal-footer">
            <div className="flex-1 min-w-0 space-y-1.5">
              <p className="truncate text-xs text-[var(--text-secondary)]" role="status">
                {cancelling ? "正在取消下载…" : progress?.label || "正在准备整合包下载…"}
              </p>
              <progress aria-label="整合包下载进度" className="block w-full h-1.5 accent-[var(--accent)]"
                value={progress?.current} max={progress?.total || 100} />
            </div>
            <button type="button" className="btn btn-danger-soft" disabled={cancelling}
              onClick={() => void cancelDownload()}>取消下载</button>
          </div>
        ) : (
          <div className="modal-footer">
            <span className="mr-auto min-w-0 truncate text-[11px] text-[var(--text-muted)]">
              {chosen && projectType === "mod" && installDeps && selectedDepObjects.length > 0
                ? `本次将安装主模组 + ${selectedDepObjects.length} 个勾选的前置模组`
                : saveHint}
            </span>
            <button type="button" disabled={installing} onClick={onClose} className="btn btn-ghost">
              关闭
            </button>
            <Tooltip
              content={
                !isModpack && migrationPendingRestart
                  ? "数据目录已迁移，请先重启应用后再执行写入操作"
                  : missingVersionDirForPack && !installing
                    ? "请先选择具体的游戏版本"
                    : saveHint
              }
            >
              <span className="inline-flex">
                <button
                  type="button"
                  disabled={loading || installing || !chosen || missingVersionDirForPack || resolvingDeps ||
                    wrongFormat || missingSave || (!isModpack && Boolean(migrationPendingRestart))}
                  onClick={() => void handleInstall()}
                  className="btn btn-primary"
                >
                  {installing ? <Loader2 className="animate-spin" /> : <Download />}
                  {isModpack ? "下载并导入整合包" : installing
                    ? "正在下载安装..."
                    : selectedDepObjects.length > 0
                      ? `下载并安装 (含 ${selectedDepObjects.length} 前置)`
                      : "立即下载并安装"}
                </button>
              </span>
            </Tooltip>
          </div>
        )}
      </div>
    </div>
  );
}
