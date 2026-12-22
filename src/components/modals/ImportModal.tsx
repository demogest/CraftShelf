import {
  AlertTriangle,
  ArrowUpCircle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Download,
  ExternalLink,
  FolderOpen,
  FolderPlus,
  FolderUp,
  Gamepad2,
  HardDrive,
  KeyRound,
  Layers,
  Loader2,
  Package,
  Play,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Terminal,
  Wrench,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { resolveInstallableJavaMajor } from "../../config/java";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type {
  InstallModpackResult,
  ModpackPreview,
  RemoteAddonsBundle,
  RemoteMcVersion,
} from "../../types";
import { formatBytes, getLoaderStyle, joinPath } from "../../utils/format";
import {
  classifyModpackInstallResult,
  getManualModKey,
  reconcileManualModCompletion,
} from "../../utils/modpackOutcome";
import {
  collectConflictingVersionNames,
  formatVersionTransition,
  getMatchReasonLabel,
  partitionSyncCandidates,
  suggestNonConflictingVersionName,
} from "../../utils/modpackSync";
import { Tooltip } from "../ui/Tooltip";

interface ImportModalProps {
  preview: ModpackPreview;
  forceFreshImport?: boolean;
  onClose: () => void;
}

const LOADER_OPTIONS = [
  { value: "", label: "原版 (无加载器)" },
  { value: "fabric", label: "Fabric" },
  { value: "neoforge", label: "NeoForge" },
  { value: "forge", label: "Forge" },
  { value: "quilt", label: "Quilt" },
];

const DEPLOY_STAGES = [
  { id: "env", label: "环境与加载器" },
  { id: "bundled", label: "内置文件" },
  { id: "remote", label: "联网补齐" },
  { id: "preset", label: "关联预设" },
] as const;

const PRESET_ONLY_STAGES = [
  { id: "bundled", label: "内置模组" },
  { id: "remote", label: "联网补齐" },
  { id: "preset", label: "创建预设" },
] as const;

function formatElapsedClock(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  const mins = Math.floor(s / 60);
  const secs = s % 60;
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}

export function ImportModal({ preview, forceFreshImport = false, onClose }: ImportModalProps) {
  const config = useAppStore((s) => s.config);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const progress = useAppStore((s) => s.progress);
  const progressStartedAt = useAppStore((s) => s.progressStartedAt);
  const progressLastUpdatedAt = useAppStore((s) => s.progressLastUpdatedAt);
  const progressLogs = useAppStore((s) => s.progressLogs);
  const accounts = useAppStore((s) => s.accounts);
  const launchProfile = useAppStore((s) => s.launchProfile);
  const addGameRoot = useAppStore((s) => s.addGameRoot);
  const installModpack = useAppStore((s) => s.installModpack);
  const cancelModpackInstall = useAppStore((s) => s.cancelModpackInstall);
  const completeManualModpackMods = useAppStore((s) => s.completeManualModpackMods);
  const openModpackUpgrade = useAppStore((s) => s.openModpackUpgrade);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const openSettings = useAppStore((s) => s.openSettings);
  const openInstallJavaModal = useAppStore((s) => s.openInstallJavaModal);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const selectPreset = useAppStore((s) => s.selectPreset);
  const pushToast = useAppStore((s) => s.pushToast);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);

  const activeRoot =
    gameRoots.find((r) => r.id === config?.activeGameRootId) ?? gameRoots[0] ?? null;

  const {
    compatible: compatibleMatches,
    incompatible: incompatibleMatches,
    bestCompatible,
  } = useMemo(
    () => partitionSyncCandidates(preview.matchingInstalledPacks),
    [preview.matchingInstalledPacks],
  );
  const hasCompatibleMatch = compatibleMatches.length > 0;

  const [mode, setMode] = useState<"sync_upgrade" | "deploy_version" | "preset_only">(
    !forceFreshImport && hasCompatibleMatch ? "sync_upgrade" : "deploy_version",
  );
  const [selectedSyncId, setSelectedSyncId] = useState<string>(bestCompatible?.installedId ?? "");
  const [hasAnyInstalledModpacks, setHasAnyInstalledModpacks] = useState<boolean>(
    (preview.matchingInstalledPacks?.length ?? 0) > 0,
  );
  const [selectedRootPath, setSelectedRootPath] = useState<string>(activeRoot?.path ?? "");
  const [versionName, setVersionName] = useState<string>(preview.name);
  const [mcVersion, setMcVersion] = useState<string>(preview.mcVersion);
  const [loaderKind, setLoaderKind] = useState<string>(
    preview.loader === "forge-legacy" ? "forge" : preview.loader,
  );
  const [loaderVersion, setLoaderVersion] = useState<string>(preview.loaderVersion);
  const [optifineVersion] = useState<string>(preview.optifineVersion ?? "");
  const [createPreset, setCreatePreset] = useState<boolean>(true);
  const [downloadRemoteInPreset, setDownloadRemoteInPreset] = useState<boolean>(true);
  const [showEnvEditor, setShowEnvEditor] = useState<boolean>(
    preview.needsMcConfirm || !preview.mcVersion,
  );

  const [remoteMcList, setRemoteMcList] = useState<RemoteMcVersion[]>([]);
  const [addonsBundle, setAddonsBundle] = useState<RemoteAddonsBundle | null>(null);
  const [loadingAddons, setLoadingAddons] = useState(false);

  const [importing, setImporting] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [installStartedAt, setInstallStartedAt] = useState<number | null>(null);
  const [nowTick, setNowTick] = useState<number>(() => Date.now());
  const [showLogs, setShowLogs] = useState(false);
  const logEndRef = useRef<HTMLDivElement | null>(null);
  const [result, setResult] = useState<InstallModpackResult | null>(null);
  const [confirmLaunchWithIssues, setConfirmLaunchWithIssues] = useState(false);
  const [completedManualKeys, setCompletedManualKeys] = useState<Set<string>>(() => new Set());
  const [completingManual, setCompletingManual] = useState(false);

  const matchedManualCount = useMemo(() => {
    if (!result) return 0;
    let count = 0;
    result.manualRequiredMods.forEach((m, idx) => {
      if (completedManualKeys.has(getManualModKey(m, idx))) count += 1;
    });
    return Math.min(result.manualRequiredMods.length, count);
  }, [result, completedManualKeys]);

  const remainingManualCount = result
    ? Math.max(0, result.manualRequiredMods.length - matchedManualCount)
    : 0;

  const effectiveResult = useMemo(() => {
    if (!result) return null;
    if (completedManualKeys.size === 0) return result;
    const remainingMods = result.manualRequiredMods.filter(
      (m, idx) => !completedManualKeys.has(getManualModKey(m, idx)),
    );
    return {
      ...result,
      manualRequiredMods: remainingMods,
    };
  }, [result, completedManualKeys]);

  const resultOutcome = useMemo(
    () => (effectiveResult ? classifyModpackInstallResult(effectiveResult) : null),
    [effectiveResult],
  );
  const needsLaunchConfirmation =
    resultOutcome !== null && resultOutcome.outcome !== "success";

  useEscapeKey(onClose, importing);

  useEffect(() => {
    if (!importing) return;
    setNowTick(Date.now());
    const timer = window.setInterval(() => {
      setNowTick(Date.now());
    }, 1000);
    return () => window.clearInterval(timer);
  }, [importing]);

  useEffect(() => {
    if (showLogs && logEndRef.current) {
      logEndRef.current.scrollIntoView({ behavior: "smooth", block: "end" });
    }
  }, [showLogs, progressLogs.length]);

  useEffect(() => {
    if (!selectedRootPath && activeRoot?.path) {
      setSelectedRootPath(activeRoot.path);
    }
  }, [activeRoot?.path, selectedRootPath]);

  useEffect(() => {
    if (hasCompatibleMatch) {
      setHasAnyInstalledModpacks(true);
      return;
    }
    let active = true;
    api
      .listInstalledModpacks()
      .then((rows) => {
        if (active) setHasAnyInstalledModpacks(rows.length > 0);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [hasCompatibleMatch]);

  const selectedSyncCandidate = useMemo(
    () =>
      compatibleMatches.find((c) => c.installedId === selectedSyncId) ?? bestCompatible ?? null,
    [compatibleMatches, selectedSyncId, bestCompatible],
  );

  const existingVersionNamesInRoot = useMemo(
    () =>
      collectConflictingVersionNames(
        installedVersions,
        preview.matchingInstalledPacks,
        selectedRootPath,
      ),
    [installedVersions, selectedRootPath, preview.matchingInstalledPacks],
  );

  const versionNameConflict = useMemo(() => {
    const trimmed = versionName.trim().toLowerCase();
    if (!trimmed) return false;
    return existingVersionNamesInRoot.some((n) => n.trim().toLowerCase() === trimmed);
  }, [versionName, existingVersionNamesInRoot]);

  const suggestedFreshVersionName = useMemo(
    () =>
      suggestNonConflictingVersionName(
        versionName || preview.name,
        mcVersion || preview.mcVersion,
        preview.packVersion,
        existingVersionNamesInRoot,
      ),
    [
      versionName,
      preview.name,
      mcVersion,
      preview.mcVersion,
      preview.packVersion,
      existingVersionNamesInRoot,
    ],
  );

  useEffect(() => {
    if (!showEnvEditor || remoteMcList.length > 0) return;
    let cancelled = false;
    api
      .fetchRemoteMcVersions()
      .then((list) => {
        if (!cancelled) {
          setRemoteMcList(list.filter((v) => v.versionType === "release").slice(0, 60));
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [showEnvEditor, remoteMcList.length]);

  useEffect(() => {
    if (!showEnvEditor || !mcVersion.trim() || !loaderKind) {
      setAddonsBundle(null);
      return;
    }
    let cancelled = false;
    setLoadingAddons(true);
    api
      .fetchRemoteAddons(mcVersion.trim())
      .then((bundle) => {
        if (!cancelled) setAddonsBundle(bundle);
      })
      .catch(() => {
        if (!cancelled) setAddonsBundle(null);
      })
      .finally(() => {
        if (!cancelled) setLoadingAddons(false);
      });
    return () => {
      cancelled = true;
    };
  }, [showEnvEditor, mcVersion, loaderKind]);

  const loaderVersionOptions = useMemo(() => {
    if (!addonsBundle) return [];
    switch (loaderKind) {
      case "fabric":
        return addonsBundle.fabric;
      case "neoforge":
        return addonsBundle.neoforge;
      case "forge":
        return addonsBundle.forge;
      case "quilt":
        return addonsBundle.quilt;
      default:
        return [];
    }
  }, [addonsBundle, loaderKind]);

  const displayMcVersion = mode === "sync_upgrade" ? preview.mcVersion : mcVersion;
  const displayLoaderKind =
    mode === "sync_upgrade"
      ? preview.loader === "forge-legacy"
        ? "forge"
        : preview.loader
      : loaderKind;
  const displayLoaderVersion = mode === "sync_upgrade" ? preview.loaderVersion : loaderVersion;
  const loaderStyle = getLoaderStyle(displayLoaderKind || "unknown");

  const handlePickGameRoot = async () => {
    const picked = await api.pickFolder("选择 .minecraft 游戏根目录");
    if (!picked) return;
    try {
      const added = await addGameRoot("", picked);
      setSelectedRootPath(added.path);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleCreatePortableRoot = async () => {
    try {
      const exeDir = await api.getExeDir();
      const portableMc = joinPath(exeDir, ".minecraft");
      const added = await addGameRoot("当前程序目录 (.minecraft)", portableMc);
      setSelectedRootPath(added.path);
    } catch (e) {
      pushToast("error", `创建便携游戏目录失败: ${String(e)}`);
    }
  };

  const handleStartSyncUpgrade = () => {
    if (migrationPendingRestart) {
      pushToast("info", "数据目录已迁移，请先重启应用后再同步更新整合包");
      return;
    }
    if (!selectedSyncCandidate) {
      pushToast("error", "请选择要同步更新的已安装整合包");
      return;
    }
    openModpackUpgrade({
      installedId: selectedSyncCandidate.installedId,
      packPath: preview.filePath,
      autoPreview: true,
      sourcePreview: preview,
    });
  };

  const handleOpenManualUpgrade = () => {
    if (migrationPendingRestart) {
      pushToast("info", "数据目录已迁移，请先重启应用后再同步更新整合包");
      return;
    }
    openModpackUpgrade({
      packPath: preview.filePath,
      autoPreview: false,
      sourcePreview: preview,
    });
  };

  const handleStartInstall = async () => {
    if (mode === "sync_upgrade") {
      handleStartSyncUpgrade();
      return;
    }
    if (mode === "deploy_version") {
      if (!selectedRootPath.trim()) {
        pushToast("error", "请先选择或创建一个 .minecraft 游戏根目录");
        return;
      }
      if (!mcVersion.trim()) {
        setShowEnvEditor(true);
        pushToast("error", "请指定该整合包对应的 Minecraft 游戏版本");
        return;
      }
      if (!versionName.trim()) {
        pushToast("error", "请输入部署后的版本名称");
        return;
      }
    }

    setImporting(true);
    setCancelling(false);
    setShowLogs(false);
    setConfirmLaunchWithIssues(false);
    setInstallStartedAt(Date.now());
    try {
      const res = await installModpack({
        filePath: preview.filePath,
        mode,
        rootPath: mode === "deploy_version" ? selectedRootPath.trim() : null,
        versionName: versionName.trim() || preview.name,
        mcVersion: mcVersion.trim(),
        loaderKind: loaderKind || null,
        loaderVersion: loaderVersion.trim() || null,
        optifineVersion: optifineVersion.trim() || null,
        createPreset,
        presetName: versionName.trim() || preview.name,
        downloadRemoteInPresetMode: downloadRemoteInPreset,
      });
      if (res) {
        setCompletedManualKeys(new Set());
        setConfirmLaunchWithIssues(false);
        setResult(res);
      }
    } finally {
      setImporting(false);
      setCancelling(false);
    }
  };

  const handleCancelInstall = async () => {
    setCancelling(true);
    await cancelModpackInstall();
  };

  const handleCompleteManualPick = async () => {
    if (!result?.versionDir) return;
    if (migrationPendingRestart) {
      pushToast("info", "数据目录已迁移，请先重启应用后再补齐模组");
      return;
    }
    const files = await api.pickJarFiles();
    if (files.length === 0) return;
    setCompletingManual(true);
    try {
      const res = await completeManualModpackMods(
        result.versionDir,
        result.preset?.id ?? null,
        files,
      );
      if (res) {
        const update = reconcileManualModCompletion(
          result.manualRequiredMods,
          completedManualKeys,
          files,
          res,
        );
        setCompletedManualKeys(update.nextCompletedKeys);
        if (update.unmatchedSuccessCount > 0 && update.remainingCount > 0) {
          pushToast(
            "info",
            `已入库 ${update.unmatchedSuccessCount} 个未匹配待补齐文件名的模组，仍有 ${update.remainingCount} 个受限模组待核对`,
          );
        }
      }
    } finally {
      setCompletingManual(false);
    }
  };

  const handleLaunchNow = async () => {
    if (!result?.rootPath || !result?.versionId) return;
    if (needsLaunchConfirmation && !confirmLaunchWithIssues) return;
    const activeAccount = accounts.find((a) => a.isActive) ?? accounts[0] ?? null;
    const req = {
      rootPath: result.rootPath,
      versionId: result.versionId,
      accountId: activeAccount?.id ?? null,
      maxMemoryMb: Math.max(launchProfile?.maxMemoryMb ?? 4096, preview.minMemoryMb ?? 0),
    };
    setActiveView("versions");
    onClose();
    await launchGameVersion(req, {
      healthPresetId: result.preset?.id ?? null,
    });
  };

  const progressPct =
    progress && progress.total > 0
      ? Math.min(100, Math.round((progress.current / progress.total) * 100))
      : 0;

  const stages = mode === "deploy_version" ? DEPLOY_STAGES : PRESET_ONLY_STAGES;
  const activeStageIndex = useMemo(() => {
    const stageId = progress?.stage;
    if (stageId) {
      const idx = stages.findIndex((s) => s.id === stageId);
      if (idx >= 0) return idx;
    }
    if (mode === "deploy_version") {
      if (progressPct >= 95) return 3;
      if (progressPct >= 60) return 2;
      if (progressPct >= 36) return 1;
      return 0;
    }
    if (progressPct >= 95) return 2;
    if (progressPct >= 56) return 1;
    return 0;
  }, [mode, progress?.stage, progressPct, stages]);

  const effectiveStartMs = progressStartedAt ?? installStartedAt;
  const elapsedSecs =
    importing && effectiveStartMs !== null
      ? Math.max(0, Math.floor((nowTick - effectiveStartMs) / 1000))
      : 0;
  const silentSecs =
    importing && progressLastUpdatedAt !== null
      ? Math.max(0, Math.floor((nowTick - progressLastUpdatedAt) / 1000))
      : 0;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="import-modal-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !importing) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-xl">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div
              className={`modal-icon ${
                resultOutcome
                  ? resultOutcome.outcome === "success"
                    ? "bg-emerald-500/12 text-emerald-500"
                    : resultOutcome.outcome === "failed"
                      ? "bg-rose-500/12 text-[var(--danger)]"
                      : "bg-amber-500/12 text-amber-600 dark:text-amber-400"
                  : "bg-emerald-500/12 text-emerald-500"
              }`}
            >
              {resultOutcome ? (
                resultOutcome.outcome === "success" ? (
                  <CheckCircle2 className="w-4 h-4" />
                ) : (
                  <AlertTriangle className="w-4 h-4" />
                )
              ) : (
                <FolderUp className="w-4 h-4" />
              )}
            </div>
            <div className="min-w-0">
              <h2 id="import-modal-title" className="modal-title flex items-center gap-2">
                <span className="truncate">
                  {resultOutcome
                    ? resultOutcome.outcome === "success"
                      ? "整合包部署完成"
                      : resultOutcome.outcome === "failed"
                        ? "整合包部署失败"
                        : resultOutcome.outcome === "partial_success"
                          ? "整合包部分部署完成"
                          : resultOutcome.outcome === "cancelled"
                            ? "已取消整合包部署"
                            : "整合包待手动补齐"
                    : "导入整合包"}
                </span>
                <span className="badge badge-accent text-[10px] shrink-0">
                  {preview.formatLabel}
                </span>
              </h2>
              <Tooltip content={preview.filePath} side="bottom">
                <p className="modal-subtitle font-mono truncate">{preview.filePath}</p>
              </Tooltip>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button
              type="button"
              disabled={importing}
              className="modal-close"
              aria-label="关闭"
              onClick={onClose}
            >
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Stage 3: Result View */}
        {result && resultOutcome ? (
          <>
            <div className="modal-body space-y-4">
              <div
                role={resultOutcome.outcome === "success" ? "status" : "alert"}
                className={`p-3.5 rounded-xl border space-y-1.5 ${
                  resultOutcome.outcome === "success"
                    ? "bg-emerald-500/10 border-emerald-500/25"
                    : resultOutcome.outcome === "failed"
                      ? "bg-rose-500/10 border-rose-500/30"
                      : "bg-amber-500/10 border-amber-500/30"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span
                    className={`font-semibold flex items-center gap-1.5 ${
                      resultOutcome.outcome === "success"
                        ? "text-[var(--accent-text)]"
                        : resultOutcome.outcome === "failed"
                          ? "text-[var(--danger)]"
                          : "text-amber-700 dark:text-amber-300"
                    }`}
                  >
                    {resultOutcome.outcome === "success" ? (
                      <CheckCircle2 className="w-4 h-4 shrink-0" />
                    ) : (
                      <AlertTriangle className="w-4 h-4 shrink-0" />
                    )}
                    {resultOutcome.title}
                  </span>
                  <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                    耗时 {(result.elapsedMs / 1000).toFixed(1)}s
                  </span>
                </div>
                {resultOutcome.outcome !== "success" && (
                  <p className="text-xs text-[var(--text-secondary)] leading-relaxed">
                    {resultOutcome.description}
                  </p>
                )}
                <p className="text-xs text-[var(--text-secondary)]">
                  内置 JAR 入库 <strong className="text-[var(--text-primary)]">{result.bundledModsInstalled}</strong> ·
                  本地复用 <strong className="text-[var(--text-primary)]">{result.reusedFromLibrary}</strong> ·
                  联网补齐 <strong className="text-[var(--text-primary)]">{result.downloadedMods}</strong>
                  {result.overridesExtracted > 0 && (
                    <>
                      {" "}· 覆盖配置/资源{" "}
                      <strong className="text-[var(--text-primary)]">{result.overridesExtracted}</strong> 项
                    </>
                  )}
                </p>
                {result.versionDir && (
                  <p className="font-mono text-[11px] text-[var(--text-muted)] truncate">
                    {result.versionDir}
                  </p>
                )}
              </div>

              {/* Java compatibility warning */}
              {result.javaCompat && result.javaCompat.status === "missing" && (
                <div className="callout callout-warning flex items-center justify-between gap-3">
                  <div className="flex items-start gap-2 min-w-0">
                    <AlertTriangle className="shrink-0 mt-0.5" />
                    <div className="min-w-0">
                      <div className="font-medium">缺少兼容的 Java {result.javaCompat.recommendedMajor}</div>
                      <p className="text-[11px] opacity-90">{result.javaCompat.message}</p>
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() =>
                      openInstallJavaModal(
                        resolveInstallableJavaMajor(result.javaCompat!.recommendedMajor),
                      )
                    }
                    className="btn btn-sm btn-secondary shrink-0"
                  >
                    <Wrench className="w-3.5 h-3.5" />
                    安装 Java {resolveInstallableJavaMajor(result.javaCompat.recommendedMajor)}
                  </button>
                </div>
              )}

              {/* Notes */}
              {result.notes.length > 0 && (
                <div className="well p-3 space-y-1 text-xs text-[var(--text-secondary)]">
                  {result.notes.map((n, i) => (
                    <div key={i} className="flex items-start gap-1.5">
                      <span className="text-[var(--text-muted)]">•</span>
                      <span>{n}</span>
                    </div>
                  ))}
                </div>
              )}

              {/* Manual required CurseForge mods */}
              {result.manualRequiredMods.length > 0 && (
                <div className="space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <span
                      className={`font-semibold flex items-center gap-1.5 text-xs ${
                        remainingManualCount === 0
                          ? "text-[var(--accent-text)]"
                          : "text-amber-600 dark:text-amber-400"
                      }`}
                    >
                      {remainingManualCount === 0 ? (
                        <CheckCircle2 className="w-3.5 h-3.5" />
                      ) : (
                        <AlertTriangle className="w-3.5 h-3.5" />
                      )}
                      {remainingManualCount === 0
                        ? `全部 ${result.manualRequiredMods.length} 个受限模组已补齐`
                        : matchedManualCount > 0
                          ? `剩余 ${remainingManualCount} 个受限模组待手动下载补齐`
                          : `以下 ${result.manualRequiredMods.length} 个受限模组需手动下载补齐`}
                      {matchedManualCount > 0 && remainingManualCount > 0 && (
                        <span className="badge badge-accent">
                          已补齐 {matchedManualCount} / {result.manualRequiredMods.length}
                        </span>
                      )}
                    </span>
                    {result.versionDir && (
                      <Tooltip
                        content={
                          migrationPendingRestart
                            ? "数据目录已迁移，请先重启应用后再执行写入操作"
                            : null
                        }
                      >
                        <span className="inline-flex">
                          <button
                            type="button"
                            disabled={completingManual || Boolean(migrationPendingRestart)}
                            onClick={() => void handleCompleteManualPick()}
                            className="btn btn-sm btn-soft"
                          >
                            {completingManual ? (
                              <Loader2 className="w-3.5 h-3.5 animate-spin" />
                            ) : (
                              <FolderUp className="w-3.5 h-3.5" />
                            )}
                            选择已下载 .jar 补齐
                          </button>
                        </span>
                      </Tooltip>
                    )}
                  </div>
                  <div className="well max-h-40 overflow-y-auto divide-y divide-[var(--border-subtle)]">
                    {result.manualRequiredMods.map((m, idx) => {
                      const modKey = getManualModKey(m, idx);
                      const isCompleted = completedManualKeys.has(modKey);
                      return (
                        <div
                          key={modKey}
                          className="px-3 py-2 flex items-center justify-between gap-2 text-xs"
                        >
                          <div className="min-w-0">
                            <div className="font-medium text-[var(--text-primary)] truncate flex items-center gap-1.5">
                              <span className="truncate">{m.name}</span>
                              {isCompleted && (
                                <span className="badge badge-accent text-[10px] shrink-0">
                                  <Check className="w-2.5 h-2.5" />
                                  已补齐
                                </span>
                              )}
                            </div>
                            <div className="text-[11px] text-[var(--text-muted)] truncate">
                              {m.fileName} · {m.reason}
                            </div>
                          </div>
                          {!isCompleted && (
                            <button
                              type="button"
                              onClick={() => void api.openExternalUrl(m.downloadPageUrl)}
                              className="btn btn-sm btn-ghost shrink-0"
                            >
                              <ExternalLink className="w-3.5 h-3.5" />
                              去下载
                            </button>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </div>
              )}

              {/* Failed files */}
              {result.failedFiles.length > 0 && (
                <div className="callout callout-danger space-y-1" role="alert">
                  <div className="font-medium">
                    {result.failedFiles.length} 个文件未能自动拉取：
                  </div>
                  <div className="max-h-24 overflow-y-auto text-[11px] font-mono space-y-0.5">
                    {result.failedFiles.map((f, i) => (
                      <div key={i} className="truncate">
                        {f}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {/* Explicit confirmation before launching with unresolved issues */}
              {needsLaunchConfirmation &&
                resultOutcome.outcome !== "failed" &&
                result.mode === "deploy_version" &&
                result.versionId &&
                result.rootPath && (
                  <label className="well px-3 py-2.5 flex items-start gap-2.5 cursor-pointer text-xs border-amber-500/35 bg-amber-500/5">
                    <input
                      type="checkbox"
                      checked={confirmLaunchWithIssues}
                      onChange={(e) => setConfirmLaunchWithIssues(e.target.checked)}
                      className="mt-0.5 accent-amber-500 shrink-0"
                    />
                    <span className="text-[var(--text-secondary)] leading-relaxed">
                      我已了解仍有{" "}
                      {resultOutcome.failedCount > 0 && (
                        <strong className="text-[var(--danger)]">
                          {resultOutcome.failedCount} 个失败文件
                        </strong>
                      )}
                      {resultOutcome.failedCount > 0 && resultOutcome.manualRequiredCount > 0 && "、"}
                      {resultOutcome.manualRequiredCount > 0 && (
                        <strong className="text-amber-600 dark:text-amber-400">
                          {resultOutcome.manualRequiredCount} 个待手动补齐模组
                        </strong>
                      )}
                      ，仍确认忽略风险并直接启动游戏
                    </span>
                  </label>
                )}
            </div>

            <div className="modal-footer">
              <button type="button" onClick={onClose} className="btn btn-ghost">
                关闭
              </button>
              {result.mode === "deploy_version" && result.versionId && result.rootPath ? (
                <>
                  <button
                    type="button"
                    onClick={() => {
                      setActiveView("versions");
                      onClose();
                    }}
                    className={needsLaunchConfirmation ? "btn btn-primary" : "btn btn-secondary"}
                  >
                    <Gamepad2 className="w-3.5 h-3.5" />
                    {needsLaunchConfirmation ? "前往处理游戏版本" : "查看游戏版本"}
                  </button>
                  {resultOutcome.outcome !== "failed" && (
                    <Tooltip
                      content={
                        needsLaunchConfirmation && !confirmLaunchWithIssues
                          ? "请先勾选上方风险确认框后再启动"
                          : null
                      }
                    >
                      <span className="inline-flex">
                        <button
                          type="button"
                          disabled={needsLaunchConfirmation && !confirmLaunchWithIssues}
                          onClick={() => void handleLaunchNow()}
                          className={needsLaunchConfirmation ? "btn btn-secondary" : "btn btn-primary"}
                        >
                          <Play className="w-3.5 h-3.5" />
                          {needsLaunchConfirmation ? "仍要启动" : "立即启动游玩"}
                        </button>
                      </span>
                    </Tooltip>
                  )}
                </>
              ) : result.preset ? (
                <button
                  type="button"
                  onClick={() => {
                    void selectPreset(result.preset!.id);
                    onClose();
                  }}
                  className="btn btn-primary"
                >
                  <Layers className="w-3.5 h-3.5" />
                  查看已导入预设
                </button>
              ) : null}
            </div>
          </>
        ) : importing ? (
          /* Stage 2: Installing Progress View */
          <>
            <div className="modal-body py-6 space-y-5">
              {/* Stage Stepper */}
              <ol
                aria-label="部署阶段"
                className="flex items-center gap-2"
              >
                {stages.map((st, idx) => {
                  const isDone = idx < activeStageIndex || progressPct >= 100;
                  const isCurrent = idx === activeStageIndex && progressPct < 100;
                  const isLast = idx === stages.length - 1;
                  return (
                    <li
                      key={st.id}
                      className={`flex items-center gap-2 min-w-0 ${
                        isLast ? "flex-initial" : "flex-auto"
                      }`}
                    >
                      <div className="flex items-center gap-1.5 min-w-0">
                        <span
                          className={`w-5 h-5 rounded-full grid place-items-center text-[10px] font-semibold shrink-0 transition-colors ${
                            isDone
                              ? "bg-emerald-500 text-white"
                              : isCurrent
                                ? "bg-emerald-500/15 text-[var(--accent-text)] ring-2 ring-emerald-500/40"
                                : "bg-[var(--bg-elevated)] text-[var(--text-muted)] border border-[var(--border-subtle)]"
                          }`}
                        >
                          {isDone ? (
                            <Check className="w-3 h-3" />
                          ) : isCurrent ? (
                            <span className="w-1.5 h-1.5 rounded-full bg-emerald-500 animate-pulse" />
                          ) : (
                            idx + 1
                          )}
                        </span>
                        <span
                          className={`text-[11px] truncate ${
                            isCurrent
                              ? "font-semibold text-[var(--text-primary)]"
                              : isDone
                                ? "text-[var(--text-secondary)]"
                                : "text-[var(--text-muted)]"
                          }`}
                        >
                          {st.label}
                        </span>
                      </div>
                      {!isLast && (
                        <div
                          aria-hidden="true"
                          className={`h-px flex-1 min-w-2 transition-colors ${
                            idx < activeStageIndex
                              ? "bg-emerald-500/60"
                              : "bg-[var(--border-subtle)]"
                          }`}
                        />
                      )}
                    </li>
                  );
                })}
              </ol>

              {/* Active Step Summary */}
              <div className="flex flex-col items-center text-center gap-2">
                <div className="w-12 h-12 rounded-2xl bg-emerald-500/12 text-emerald-500 flex items-center justify-center">
                  <Loader2 className="w-6 h-6 animate-spin" />
                </div>
                <div className="font-semibold text-sm text-[var(--text-primary)]">
                  {mode === "deploy_version"
                    ? `正在部署整合包「${versionName || preview.name}」...`
                    : `正在导入预设「${versionName || preview.name}」...`}
                </div>
                <p className="text-xs text-[var(--text-secondary)] max-w-md leading-relaxed line-clamp-2 break-words">
                  {progress?.label || "正在准备安装环境，优先使用整合包内置 JAR..."}
                </p>
                {progress?.detail && progress.detail !== progress.label && (
                  <p className="text-[11px] font-mono text-[var(--text-muted)] max-w-md truncate">
                    {progress.detail}
                  </p>
                )}
              </div>

              {/* Progress Bar + Live Activity Metadata */}
              <div className="space-y-2">
                <div
                  className="h-2 rounded-full bg-[var(--bg-elevated)] overflow-hidden border border-[var(--border-subtle)]"
                  role="progressbar"
                  aria-label={progress?.label || "部署进度"}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={progressPct}
                >
                  <div
                    className="relative h-full bg-gradient-to-r from-emerald-500 to-teal-400 transition-[width] duration-300 ease-out overflow-hidden"
                    style={{ width: `${Math.max(progressPct, 4)}%` }}
                  >
                    {progressPct < 100 && (
                      <div className="absolute inset-0 w-1/2 bg-gradient-to-r from-transparent via-white/30 to-transparent motion-safe:animate-[progressShimmer_1.6s_ease-in-out_infinite]" />
                    )}
                  </div>
                </div>
                <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)] tabular-nums">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="inline-flex items-center gap-1.5 shrink-0">
                      <span
                        className={`w-1.5 h-1.5 rounded-full animate-pulse ${
                          silentSecs >= 10 ? "bg-amber-500" : "bg-emerald-500"
                        }`}
                      />
                      <span className="text-[var(--text-secondary)]">
                        {cancelling
                          ? "正在中止..."
                          : silentSecs >= 10
                            ? `后台耗时处理中（已等待 ${silentSecs}s）`
                            : "运行中"}
                      </span>
                    </span>
                    <span className="opacity-40">·</span>
                    <span className="inline-flex items-center gap-1 shrink-0">
                      <Clock className="w-3 h-3" />
                      已用时 {formatElapsedClock(elapsedSecs)}
                    </span>
                  </div>
                  <span className="font-mono font-semibold text-[var(--accent-text)] shrink-0">
                    {progressPct}%
                  </span>
                </div>
              </div>

              {/* Collapsible Live Log Panel */}
              <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)]/60 overflow-hidden">
                <button
                  type="button"
                  onClick={() => setShowLogs((v) => !v)}
                  aria-expanded={showLogs}
                  className="w-full px-3 py-2 flex items-center justify-between gap-2 text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors cursor-pointer"
                >
                  <span className="inline-flex items-center gap-1.5 font-medium">
                    <Terminal className="w-3.5 h-3.5 text-[var(--text-muted)]" />
                    查看实时日志
                    {progressLogs.length > 0 && (
                      <span className="px-1.5 py-0.5 rounded-md bg-[var(--bg-surface)] text-[10px] font-mono text-[var(--text-muted)] tabular-nums">
                        {progressLogs.length}
                      </span>
                    )}
                  </span>
                  {showLogs ? (
                    <ChevronUp className="w-3.5 h-3.5 text-[var(--text-muted)]" />
                  ) : (
                    <ChevronDown className="w-3.5 h-3.5 text-[var(--text-muted)]" />
                  )}
                </button>
                {showLogs && (
                  <div className="border-t border-[var(--border-subtle)] bg-[var(--bg-base)]/80 px-3 py-2 max-h-40 overflow-y-auto font-mono text-[11px] leading-relaxed space-y-0.5">
                    {progressLogs.length === 0 ? (
                      <div className="text-[var(--text-muted)]">等待后台输出进度信息...</div>
                    ) : (
                      progressLogs.map((entry) => (
                        <div
                          key={entry.id}
                          className="flex items-start gap-2 text-[var(--text-secondary)]"
                        >
                          <span className="text-[var(--text-muted)] shrink-0 select-none tabular-nums">
                            {entry.time}
                          </span>
                          <span className="break-all">{entry.message}</span>
                        </div>
                      ))
                    )}
                    <div ref={logEndRef} />
                  </div>
                )}
              </div>
            </div>
            <div className="modal-footer">
              <span className="mr-auto text-[11px] text-[var(--text-muted)]">
                优先使用内置 JAR，仅联网补齐缺失文件
              </span>
              <button
                type="button"
                disabled={cancelling}
                onClick={() => void handleCancelInstall()}
                className="btn btn-secondary"
              >
                {cancelling ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <X className="w-3.5 h-3.5" />}
                {cancelling ? "正在中止安装..." : "取消安装"}
              </button>
            </div>
          </>
        ) : (
          /* Stage 1: Preview & Configuration */
          <>
            <div className="modal-body space-y-4">
              {/* Mode Switcher */}
              <div
                role="tablist"
                aria-label="导入方式"
                className={`grid gap-1 p-1 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs ${
                  hasCompatibleMatch ? "grid-cols-3" : "grid-cols-2"
                }`}
              >
                {hasCompatibleMatch && (
                  <button
                    type="button"
                    role="tab"
                    aria-selected={mode === "sync_upgrade"}
                    onClick={() => setMode("sync_upgrade")}
                    className={`flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-lg font-medium transition-colors ${
                      mode === "sync_upgrade"
                        ? "bg-[var(--bg-surface)] text-[var(--accent-text)] shadow-xs"
                        : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    <RefreshCw className="w-3.5 h-3.5 shrink-0" />
                    <span className="truncate">同步更新已有（推荐）</span>
                  </button>
                )}
                <button
                  type="button"
                  role="tab"
                  aria-selected={mode === "deploy_version"}
                  onClick={() => setMode("deploy_version")}
                  className={`flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-lg font-medium transition-colors ${
                    mode === "deploy_version"
                      ? "bg-[var(--bg-surface)] text-[var(--accent-text)] shadow-xs"
                      : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  <Gamepad2 className="w-3.5 h-3.5 shrink-0" />
                  <span className="truncate">
                    {hasCompatibleMatch ? "新建独立版本" : "一键部署游玩（推荐）"}
                  </span>
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={mode === "preset_only"}
                  onClick={() => setMode("preset_only")}
                  className={`flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-lg font-medium transition-colors ${
                    mode === "preset_only"
                      ? "bg-[var(--bg-surface)] text-[var(--accent-text)] shadow-xs"
                      : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  <Layers className="w-3.5 h-3.5 shrink-0" />
                  <span className="truncate">
                    {hasCompatibleMatch ? "仅导入为新预设" : "仅导入为模组预设"}
                  </span>
                </button>
              </div>

              {/* Sync Upgrade Mode Panel */}
              {mode === "sync_upgrade" && selectedSyncCandidate ? (
                <div className="space-y-3">
                  <div className="p-3.5 rounded-xl bg-emerald-500/10 border border-emerald-500/25 space-y-2.5">
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-start gap-2 min-w-0">
                        <ArrowUpCircle className="w-4 h-4 text-emerald-500 shrink-0 mt-0.5" />
                        <div className="min-w-0">
                          <div className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-1.5 flex-wrap">
                            <span>检测到已安装的同名整合包</span>
                            <span className="badge badge-accent text-[10px]">
                              {getMatchReasonLabel(selectedSyncCandidate.matchReason)}
                            </span>
                          </div>
                          <p className="text-[11px] text-[var(--text-secondary)] mt-0.5">
                            将对比新旧基线与当前本地文件，原地同步新增、更新与移除的模组及配置。
                          </p>
                        </div>
                      </div>
                    </div>

                    {compatibleMatches.length > 1 && (
                      <div className="field">
                        <label htmlFor="import-sync-target" className="field-label text-[11px]">
                          选择要同步更新的已安装实例（共 {compatibleMatches.length} 个匹配）
                        </label>
                        <select
                          id="import-sync-target"
                          value={selectedSyncCandidate.installedId}
                          onChange={(e) => setSelectedSyncId(e.target.value)}
                          className="input input-sm"
                        >
                          {compatibleMatches.map((c) => (
                            <option key={c.installedId} value={c.installedId}>
                              {c.packName} · {c.packVersion || "未知版本"} ·{" "}
                              {c.versionName ?? c.presetName ?? c.installedId}
                            </option>
                          ))}
                        </select>
                      </div>
                    )}

                    <div className="rounded-lg bg-[var(--bg-surface)]/85 border border-[var(--border-subtle)] px-3 py-2.5 space-y-1 text-xs">
                      <div className="flex items-center justify-between gap-2 flex-wrap">
                        <span className="font-semibold text-[var(--text-primary)] truncate">
                          {selectedSyncCandidate.packName}
                        </span>
                        <span className="badge font-mono text-[10px] shrink-0">
                          {
                            formatVersionTransition(
                              selectedSyncCandidate.packVersion,
                              preview.packVersion,
                            ).label
                          }
                        </span>
                      </div>
                      <div className="flex items-center gap-1.5 flex-wrap text-[11px] text-[var(--text-secondary)]">
                        <span>MC {selectedSyncCandidate.mcVersion || "未知"}</span>
                        <span className="opacity-40">·</span>
                        <span>{selectedSyncCandidate.loader || "原版"}</span>
                        {selectedSyncCandidate.presetName && (
                          <>
                            <span className="opacity-40">·</span>
                            <span>预设：{selectedSyncCandidate.presetName}</span>
                          </>
                        )}
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)] truncate">
                        {selectedSyncCandidate.versionDir ?? "仅同步关联预设（无绑定独立版本目录）"}
                      </div>
                    </div>
                  </div>

                  <div className="well px-3 py-2.5 space-y-1.5 text-[11px] text-[var(--text-secondary)]">
                    <div className="flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
                      <ShieldCheck className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
                      安全同步保障
                    </div>
                    <p>• 自动保留你手动添加的自装模组与自行修改的本地配置</p>
                    <p>• 若本地配置与新版整合包冲突，将在下一步逐项确认并在覆盖前备份为 .bak</p>
                    <p>• 应用更新前自动创建预设快照，可随时一键回滚；游戏本体与加载器保持不变</p>
                  </div>
                </div>
              ) : (
                <>
                  {/* Incompatible same-name matches notice */}
                  {incompatibleMatches.length > 0 && (
                    <div className="callout callout-warning space-y-1 text-xs">
                      <div className="flex items-start gap-2">
                        <AlertTriangle className="shrink-0 mt-0.5" />
                        <div className="space-y-1 min-w-0">
                          <div className="font-medium">
                            检测到同名已安装整合包，但运行环境不同，无法原地同步更新
                          </div>
                          {incompatibleMatches.slice(0, 2).map((item) => (
                            <p key={item.installedId} className="text-[11px] opacity-90">
                              「{item.versionName ?? item.packName}」（
                              {item.incompatibilityReason ?? "游戏版本或加载器不兼容"}）
                            </p>
                          ))}
                          <p className="text-[11px] opacity-90">
                            建议修改下方版本名称后作为新独立版本并行部署。
                          </p>
                        </div>
                      </div>
                    </div>
                  )}

                  {/* Name & Target Root */}
                  <div
                    className={
                      mode === "deploy_version"
                        ? "grid grid-cols-1 sm:grid-cols-2 gap-3"
                        : "grid grid-cols-1 gap-3"
                    }
                  >
                    <div className="field">
                      <label htmlFor="import-pack-name" className="field-label">
                        {mode === "deploy_version" ? "独立版本名称" : "预设名称"}
                      </label>
                      <input
                        id="import-pack-name"
                        type="text"
                        value={versionName}
                        onChange={(e) => setVersionName(e.target.value)}
                        placeholder={preview.name}
                        className="input"
                      />
                      {mode === "deploy_version" && versionNameConflict && (
                        <div className="mt-1.5 flex items-center gap-2 flex-wrap text-[11px] text-amber-600 dark:text-amber-400">
                          <span>已存在同名版本目录</span>
                          {suggestedFreshVersionName !== versionName.trim() && (
                            <button
                              type="button"
                              onClick={() => setVersionName(suggestedFreshVersionName)}
                              className="underline font-medium hover:opacity-80 cursor-pointer"
                            >
                              改名为「{suggestedFreshVersionName}」
                            </button>
                          )}
                          {hasCompatibleMatch && (
                            <button
                              type="button"
                              onClick={() => setMode("sync_upgrade")}
                              className="underline font-medium text-[var(--accent-text)] hover:opacity-80 cursor-pointer"
                            >
                              改为同步更新
                            </button>
                          )}
                        </div>
                      )}
                    </div>

                    {mode === "deploy_version" && (
                      <div className="field">
                        <label htmlFor="import-game-root" className="field-label">
                          目标游戏根目录 (.minecraft)
                        </label>
                        {gameRoots.length > 0 ? (
                          <select
                            id="import-game-root"
                            value={selectedRootPath}
                            onChange={(e) => setSelectedRootPath(e.target.value)}
                            className="input"
                          >
                            {gameRoots.map((r) => (
                              <option key={r.id} value={r.path}>
                                {r.name}
                              </option>
                            ))}
                          </select>
                        ) : (
                          <div className="flex items-center gap-1.5">
                            <button
                              type="button"
                              onClick={() => void handlePickGameRoot()}
                              className="btn btn-sm btn-secondary flex-1"
                            >
                              <FolderPlus className="w-3.5 h-3.5" />
                              选择目录
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleCreatePortableRoot()}
                              className="btn btn-sm btn-soft flex-1"
                            >
                              <FolderOpen className="w-3.5 h-3.5" />
                              便携目录
                            </button>
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                </>
              )}

              {/* Environment Summary & Optional Editor */}
              <div className="well p-3 space-y-2.5">
                <div className="flex items-center justify-between gap-2 flex-wrap">
                  <div className="flex items-center gap-1.5 flex-wrap">
                    {mode === "sync_upgrade" && !displayMcVersion && !displayLoaderKind ? (
                      <span className="badge text-[11px]">目标包未标注环境（沿用已装实例）</span>
                    ) : (
                      <>
                        <span className="badge font-mono">
                          MC {displayMcVersion || "未指定"}
                        </span>
                        <span className={`badge ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}>
                          {displayLoaderKind ? loaderStyle.label : "原版"}
                          {displayLoaderVersion
                            ? ` ${displayLoaderVersion}`
                            : displayLoaderKind
                              ? mode === "sync_upgrade"
                                ? ""
                                : " (自动选推荐)"
                              : ""}
                        </span>
                      </>
                    )}
                    {optifineVersion && (
                      <span className="badge bg-emerald-500/10 text-emerald-600 dark:text-emerald-300 border-emerald-500/20">
                        OptiFine {optifineVersion}
                      </span>
                    )}
                    {preview.author && (
                      <span className="text-[11px] text-[var(--text-muted)]">
                        作者：{preview.author}
                      </span>
                    )}
                  </div>
                  {mode !== "sync_upgrade" && (
                    <button
                      type="button"
                      onClick={() => setShowEnvEditor((v) => !v)}
                      className="btn btn-sm btn-ghost text-[11px]"
                    >
                      <SlidersHorizontal className="w-3 h-3" />
                      {showEnvEditor ? "收起环境配置" : "调整版本/加载器"}
                    </button>
                  )}
                </div>

                {mode !== "sync_upgrade" && showEnvEditor && (
                  <div className="grid grid-cols-3 gap-2 pt-2 border-t border-[var(--border-subtle)]">
                    <div className="field">
                      <label htmlFor="import-mc-ver" className="field-label text-[11px]">
                        Minecraft 版本
                      </label>
                      <input
                        id="import-mc-ver"
                        list="modpack-mc-versions"
                        value={mcVersion}
                        onChange={(e) => setMcVersion(e.target.value)}
                        placeholder="如 1.21.1"
                        className="input input-sm font-mono"
                      />
                      <datalist id="modpack-mc-versions">
                        {remoteMcList.map((v) => (
                          <option key={v.id} value={v.id} />
                        ))}
                      </datalist>
                    </div>
                    <div className="field">
                      <label htmlFor="import-loader-kind" className="field-label text-[11px]">
                        模组加载器
                      </label>
                      <select
                        id="import-loader-kind"
                        value={loaderKind}
                        onChange={(e) => {
                          setLoaderKind(e.target.value);
                          setLoaderVersion("");
                        }}
                        className="input input-sm"
                      >
                        {LOADER_OPTIONS.map((o) => (
                          <option key={o.value} value={o.value}>
                            {o.label}
                          </option>
                        ))}
                      </select>
                    </div>
                    <div className="field">
                      <label htmlFor="import-loader-ver" className="field-label text-[11px]">
                        加载器版本 {loadingAddons ? "…" : ""}
                      </label>
                      {loaderVersionOptions.length > 0 ? (
                        <select
                          id="import-loader-ver"
                          value={loaderVersion}
                          onChange={(e) => setLoaderVersion(e.target.value)}
                          className="input input-sm font-mono"
                        >
                          <option value="">自动选择推荐版本</option>
                          {loaderVersion &&
                            !loaderVersionOptions.some((o) => o.version === loaderVersion) && (
                              <option value={loaderVersion}>{loaderVersion} (包内指定)</option>
                            )}
                          {loaderVersionOptions.slice(0, 30).map((o) => (
                            <option key={o.version} value={o.version}>
                              {o.version}
                              {o.recommended ? " (推荐)" : ""}
                            </option>
                          ))}
                        </select>
                      ) : (
                        <input
                          id="import-loader-ver"
                          value={loaderVersion}
                          onChange={(e) => setLoaderVersion(e.target.value)}
                          placeholder="留空自动匹配"
                          disabled={!loaderKind}
                          className="input input-sm font-mono"
                        />
                      )}
                    </div>
                  </div>
                )}

                {preview.description && (
                  <p className="text-xs leading-relaxed text-[var(--text-secondary)] whitespace-pre-line break-words line-clamp-3">
                    {preview.description}
                  </p>
                )}
              </div>

              {/* 4-column Stats */}
              <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
                <div className="p-2.5 rounded-xl bg-emerald-500/10 border border-emerald-500/25">
                  <div className="flex items-center gap-1.5 text-[11px] text-[var(--accent-text)] font-medium">
                    <HardDrive className="w-3.5 h-3.5" />
                    内置 JAR
                  </div>
                  <div className="mt-0.5 text-sm font-semibold text-[var(--text-primary)] tabular-nums">
                    {preview.bundledModCount} 个
                  </div>
                </div>
                <div className="p-2.5 rounded-xl bg-sky-500/10 border border-sky-500/25">
                  <div className="flex items-center gap-1.5 text-[11px] text-sky-600 dark:text-sky-400 font-medium">
                    <Sparkles className="w-3.5 h-3.5" />
                    本地复用
                  </div>
                  <div className="mt-0.5 text-sm font-semibold text-[var(--text-primary)] tabular-nums">
                    {preview.alreadyInLibrary} 个
                  </div>
                </div>
                <div className="p-2.5 rounded-xl bg-violet-500/10 border border-violet-500/25">
                  <div className="flex items-center gap-1.5 text-[11px] text-violet-600 dark:text-violet-400 font-medium">
                    <Download className="w-3.5 h-3.5" />
                    联网补齐
                  </div>
                  <div className="mt-0.5 text-sm font-semibold text-[var(--text-primary)] tabular-nums">
                    {preview.remoteModCount} 项
                  </div>
                </div>
                <div className="p-2.5 rounded-xl bg-amber-500/10 border border-amber-500/25">
                  <div className="flex items-center gap-1.5 text-[11px] text-amber-600 dark:text-amber-400 font-medium">
                    <FolderOpen className="w-3.5 h-3.5" />
                    覆盖配置
                  </div>
                  <div className="mt-0.5 text-sm font-semibold text-[var(--text-primary)] tabular-nums">
                    {preview.overrideFileCount} 项
                  </div>
                </div>
              </div>

              {/* Warnings & CurseForge Key Callout */}
              {preview.warnings.length > 0 && (
                <div className="callout callout-warning space-y-1.5">
                  <div className="flex items-start gap-2">
                    <AlertTriangle className="shrink-0 mt-0.5" />
                    <div className="space-y-1 text-xs min-w-0">
                      {preview.warnings.map((w, i) => (
                        <p key={i}>{w}</p>
                      ))}
                    </div>
                  </div>
                  {preview.needsCurseforgeKey && (
                    <div className="pl-6">
                      <button
                        type="button"
                        onClick={() => openSettings("downloads")}
                        className="btn btn-sm btn-secondary"
                      >
                        <KeyRound className="w-3.5 h-3.5" />
                        前往设置配置 CurseForge API Key
                      </button>
                    </div>
                  )}
                </div>
              )}

              {/* Mode options */}
              {mode === "deploy_version" ? (
                <label className="well flex items-center justify-between gap-3 px-3 py-2.5 cursor-pointer">
                  <div className="min-w-0">
                    <div className="text-xs font-medium text-[var(--text-primary)]">
                      同时创建并绑定 CraftShelf 模组预设
                    </div>
                    <div className="text-[11px] text-[var(--text-muted)]">
                      后续可在左侧预设栏管理、启停或更新该整合包的模组
                    </div>
                  </div>
                  <input
                    type="checkbox"
                    checked={createPreset}
                    onChange={(e) => setCreatePreset(e.target.checked)}
                    className="w-4 h-4 shrink-0 accent-emerald-500"
                  />
                </label>
              ) : mode === "preset_only" ? (
                preview.remoteModCount > 0 && (
                  <label className="well flex items-center justify-between gap-3 px-3 py-2.5 cursor-pointer">
                    <div className="min-w-0">
                      <div className="text-xs font-medium text-[var(--text-primary)]">
                        联网下载清单中缺失的远程模组（优先采用内置 JAR）
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        取消勾选则仅导入压缩包内自带的 JAR 文件
                      </div>
                    </div>
                    <input
                      type="checkbox"
                      checked={downloadRemoteInPreset}
                      onChange={(e) => setDownloadRemoteInPreset(e.target.checked)}
                      className="w-4 h-4 shrink-0 accent-emerald-500"
                    />
                  </label>
                )
              ) : null}

              {/* Mod list preview */}
              <div className="space-y-1.5">
                <div className="flex items-center justify-between text-xs">
                  <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                    <Package className="w-3.5 h-3.5 text-[var(--text-muted)]" />
                    整合包模组清单
                  </span>
                  <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                    {preview.mods.length} 项 · {formatBytes(preview.totalSize)}
                  </span>
                </div>
                <div className="well max-h-40 overflow-y-auto divide-y divide-[var(--border-subtle)]">
                  {preview.mods.length === 0 ? (
                    <div className="py-5 text-center text-[11px] text-[var(--text-muted)]">
                      该整合包不包含模组文件（仅含覆盖配置/资源）
                    </div>
                  ) : (
                    preview.mods.slice(0, 200).map((m, idx) => (
                      <div
                        key={`${m.fileName}-${idx}`}
                        className="px-3 py-1.5 flex items-center justify-between gap-2 text-xs"
                      >
                        <div className="min-w-0 flex items-baseline gap-1.5">
                          <span className="font-medium text-[var(--text-primary)] truncate">
                            {m.name}
                          </span>
                          {m.version && (
                            <span className="font-mono text-[11px] text-[var(--text-muted)] truncate shrink-0 max-w-[35%]">
                              {m.version}
                            </span>
                          )}
                        </div>
                        <div className="flex items-center gap-1 shrink-0">
                          <span
                            className={`badge text-[10px] ${
                              m.sourceKind === "bundled"
                                ? "badge-accent"
                                : m.sourceKind === "modrinth"
                                  ? "bg-emerald-500/10 text-emerald-600 dark:text-emerald-300"
                                  : "bg-orange-500/10 text-orange-600 dark:text-orange-300"
                            }`}
                          >
                            {m.sourceKind === "bundled"
                              ? "内置"
                              : m.sourceKind === "modrinth"
                                ? "Modrinth"
                                : "CurseForge"}
                          </span>
                          {!m.enabled && <span className="badge text-[10px]">禁用</span>}
                        </div>
                      </div>
                    ))
                  )}
                  {preview.mods.length > 200 && (
                    <div className="px-3 py-2 text-center text-[11px] text-[var(--text-muted)]">
                      仅预览前 200 项，导入时将处理全部 {preview.mods.length} 项
                    </div>
                  )}
                </div>
              </div>
            </div>

            {/* Footer */}
            <div className="modal-footer">
              {!hasCompatibleMatch && hasAnyInstalledModpacks && (
                <button
                  type="button"
                  disabled={Boolean(migrationPendingRestart)}
                  onClick={handleOpenManualUpgrade}
                  className="btn btn-ghost mr-auto text-xs"
                >
                  <ArrowUpCircle className="w-3.5 h-3.5" />
                  用于升级已有整合包
                </button>
              )}
              <button type="button" onClick={onClose} className="btn btn-ghost">
                取消
              </button>
              <button
                type="button"
                disabled={mode === "sync_upgrade" && Boolean(migrationPendingRestart)}
                onClick={() => void handleStartInstall()}
                className="btn btn-primary"
              >
                {mode === "sync_upgrade" ? (
                  <RefreshCw className="w-3.5 h-3.5" />
                ) : mode === "deploy_version" ? (
                  <Gamepad2 className="w-3.5 h-3.5" />
                ) : (
                  <FolderUp className="w-3.5 h-3.5" />
                )}
                {mode === "sync_upgrade"
                  ? "对比差异并同步更新"
                  : mode === "deploy_version"
                    ? "开始部署并安装游玩"
                    : "确认导入为新预设"}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
