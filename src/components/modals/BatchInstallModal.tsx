import {
  AlertTriangle,
  CheckCircle2,
  Download,
  Loader2,
  Package,
  RefreshCw,
  Trash2,
  X,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { tConflicts } from "../../i18n/domains/conflicts";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type { MarketProject, MarketVersionFile } from "../../types";
import { canBatchInstall, effectiveMarketLoader, marketProjectModes, matchesMarketFileMode } from "../../types";
import { analyzeBatchIncompatibilities } from "../../utils/batchConflicts";
import { formatBytes } from "../../utils/format";
import type { InstallTargetOption } from "../DiscoverView";
import { Tooltip } from "../ui/Tooltip";

export function projectQueueKey(project: Pick<MarketProject, "source" | "id">): string {
  return `${project.source}:${project.id}`;
}

type ItemPhase = "resolving" | "ready" | "unavailable" | "installing" | "done" | "error" | "cancelled";

interface QueueRowState {
  key: string;
  project: MarketProject;
  phase: ItemPhase;
  versions: MarketVersionFile[];
  selectedVersionId: string | null;
  note: string | null;
  error: string | null;
}

interface BatchInstallModalProps {
  projects: MarketProject[];
  target: InstallTargetOption;
  mcVersion: string;
  loader: string;
  onRemoveFromQueue: (key: string) => void;
  onCompletedKeys: (keys: string[]) => void;
  onClose: () => void;
}

export function BatchInstallModal({
  projects,
  target,
  mcVersion,
  loader,
  onRemoveFromQueue,
  onCompletedKeys,
  onClose,
}: BatchInstallModalProps) {
  const { locale } = useTranslation();
  const presets = useAppStore((s) => s.presets);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const applyPresetNow = useAppStore((s) => s.applyPresetNow);
  const pushToast = useAppStore((s) => s.pushToast);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);

  const [rows, setRows] = useState<QueueRowState[]>(() =>
    projects.map((project) => ({
      key: projectQueueKey(project),
      project,
      phase: "resolving",
      versions: [],
      selectedVersionId: null,
      note: null,
      error: null,
    })),
  );

  const [installDeps, setInstallDeps] = useState(true);
  const [autoSync, setAutoSync] = useState(true);
  const [running, setRunning] = useState(false);
  const [finishedRun, setFinishedRun] = useState(false);
  const cancelRef = useRef(false);
  const runNonceRef = useRef(0);

  useEscapeKey(onClose, running);

  const isTargetPresetActive =
    target.kind === "preset" &&
    presets.find((p) => p.id === target.presetId)?.isActiveInDir === true;

  const resolveAllVersions = useCallback(async () => {
    const nonce = ++runNonceRef.current;
    const trimmedMc = mcVersion.trim() || null;

    setRows((prev) =>
      prev.map((row) =>
        row.phase === "done"
          ? row
          : {
              ...row,
              phase: "resolving",
              versions: [],
              selectedVersionId: null,
              note: null,
              error: null,
            },
      ),
    );

    const pending = projects.map((project) => ({ key: projectQueueKey(project), project }));
    let cursor = 0;
    const workerCount = Math.min(4, Math.max(1, pending.length));

    const runWorker = async () => {
      while (cursor < pending.length) {
        if (runNonceRef.current !== nonce) return;
        const current = pending[cursor++];
        const { key, project } = current;
        const isPack = project.projectType === "shader" || project.projectType === "resourcepack";
        if (!canBatchInstall(project.projectType) || (isPack && !target.versionDir)) {
          setRows((prev) =>
            prev.map((r) =>
              r.key === key
                ? {
                    ...r,
                    phase: "unavailable",
                    error: project.projectType === "modpack"
                      ? "请在详情页下载并导入整合包"
                      : project.projectType === "datapack"
                        ? "请在详情页选择目标存档或全局目录"
                        : "安装光影/材质需将安装目标切换为具体游戏版本",
                  }
                : r,
            ),
          );
          continue;
        }

        try {
          const list = await api.getMarketProjectVersions({
            source: project.source,
            projectId: project.id,
            mcVersion: trimmedMc,
            loader: project.projectType !== "mod" || loader === "all" ? null : loader,
            targetPresetId: target.presetId,
          });
          if (runNonceRef.current !== nonce) return;

          const { supportsDatapackMode } = marketProjectModes(project);
          const downloadable = list.filter(
            (v) => v.downloadUrl && (!supportsDatapackMode || matchesMarketFileMode(project.projectType, v.fileName)),
          );
          const preferred =
            downloadable.find((v) => v.releaseType === "release") ?? downloadable[0] ?? null;

          setRows((prev) =>
            prev.map((r) => {
              if (r.key !== key) return r;
              if (!preferred) {
                return {
                  ...r,
                  phase: "unavailable",
                  versions: [],
                  selectedVersionId: null,
                  error:
                    list.length > 0
                      ? "没有可直接下载的匹配文件"
                      : "未找到匹配当前 MC 版本/加载器的文件",
                };
              }
              return {
                ...r,
                phase: "ready",
                versions: downloadable,
                selectedVersionId: preferred.versionId,
                error: null,
              };
            }),
          );
        } catch (e) {
          if (runNonceRef.current !== nonce) return;
          setRows((prev) =>
            prev.map((r) =>
              r.key === key
                ? {
                    ...r,
                    phase: "unavailable",
                    error: `版本查询失败：${String(e)}`,
                  }
                : r,
            ),
          );
        }
      }
    };

    await Promise.all(Array.from({ length: workerCount }, () => runWorker()));
  }, [projects, mcVersion, loader, target.presetId, target.versionDir]);

  useEffect(() => {
    void resolveAllVersions();
    return () => {
      runNonceRef.current++;
    };
  }, [resolveAllVersions]);

  const resolvingCount = useMemo(
    () => rows.filter((r) => r.phase === "resolving").length,
    [rows],
  );
  const readyRows = useMemo(
    () => rows.filter((r) => r.phase === "ready" || r.phase === "error" || r.phase === "cancelled"),
    [rows],
  );
  const installableRows = useMemo(
    () =>
      readyRows.filter((r) => {
        if (!canBatchInstall(r.project.projectType)) return false;
        const chosen =
          r.versions.find((v) => v.versionId === r.selectedVersionId) ?? r.versions[0] ?? null;
        return Boolean(chosen?.downloadUrl);
      }),
    [readyRows],
  );
  const doneCount = useMemo(() => rows.filter((r) => r.phase === "done").length, [rows]);
  const unavailableCount = useMemo(
    () => rows.filter((r) => r.phase === "unavailable").length,
    [rows],
  );
  const totalBytes = useMemo(
    () =>
      installableRows.reduce((sum, r) => {
        const chosen =
          r.versions.find((v) => v.versionId === r.selectedVersionId) ?? r.versions[0];
        return sum + (chosen?.fileSize ?? 0);
      }, 0),
    [installableRows],
  );
  const incompatibilities = useMemo(() => analyzeBatchIncompatibilities(rows), [rows]);

  const handleRemoveRow = (key: string) => {
    if (running) return;
    setRows((prev) => prev.filter((r) => r.key !== key));
    onRemoveFromQueue(key);
    if (rows.length <= 1) {
      onClose();
    }
  };

  const handleStartBatch = async () => {
    if (migrationPendingRestart) {
      pushToast("info", "数据目录已迁移，请先重启应用后再批量安装");
      return;
    }
    if (running || installableRows.length === 0) return;
    cancelRef.current = false;
    setRunning(true);
    setFinishedRun(false);

    const trimmedMc = mcVersion.trim();
    const succeededKeys: string[] = [];
    let totalDepsInstalled = 0;
    let failedCount = 0;

    try {
      for (const row of installableRows) {
        if (cancelRef.current) {
          setRows((prev) =>
            prev.map((r) =>
              r.key === row.key && r.phase !== "done"
                ? { ...r, phase: "cancelled", note: "已取消" }
                : r,
            ),
          );
          continue;
        }

        const chosen =
          row.versions.find((v) => v.versionId === row.selectedVersionId) ?? row.versions[0];
        if (!chosen || !chosen.downloadUrl) {
          continue;
        }

        const effectiveMc =
          trimmedMc && chosen.gameVersions.includes(trimmedMc)
            ? trimmedMc
            : chosen.gameVersions[0] || null;
        const effectiveLoader = row.project.projectType === "mod"
          ? effectiveMarketLoader("mod", chosen.loaders, loader)
          : null;

        setRows((prev) =>
          prev.map((r) =>
            r.key === row.key ? { ...r, phase: "installing", error: null, note: "下载安装中..." } : r,
          ),
        );

        try {
          const res = await api.installMarketItem({
            source: row.project.source,
            projectId: row.project.id,
            projectType: row.project.projectType,
            versionId: chosen.versionId,
            fileName: chosen.fileName,
            downloadUrl: chosen.downloadUrl,
            iconUrl: row.project.iconUrl,
            targetKind: target.kind,
            targetPresetId: target.presetId,
            targetVersionDir: target.versionDir,
            targetModsDir: target.modsDir,
            autoSyncPreset: false,
            installDependencies: installDeps && row.project.projectType === "mod",
            selectedDependencies: null,
            mcVersion: effectiveMc,
            loader: effectiveLoader,
          });
          succeededKeys.push(row.key);
          totalDepsInstalled += res.dependenciesInstalled;

          const notes: string[] = [];
          if (res.dependenciesInstalled > 0) notes.push(`含 ${res.dependenciesInstalled} 前置`);
          if (res.reusedFromLibrary > 0) notes.push(`复用 ${res.reusedFromLibrary}`);
          if (res.skippedExisting > 0 && res.installedFiles.length === 0) notes.push("已存在");
          setRows((prev) =>
            prev.map((r) =>
              r.key === row.key
                ? {
                    ...r,
                    phase: "done",
                    note: notes.length > 0 ? `已安装（${notes.join("，")}）` : "已安装",
                    error: null,
                  }
                : r,
            ),
          );
        } catch (e) {
          failedCount++;
          setRows((prev) =>
            prev.map((r) =>
              r.key === row.key
                ? { ...r, phase: "error", error: String(e), note: null }
                : r,
            ),
          );
        }
      }

      setProgress(null);

      if (succeededKeys.length > 0) {
        if (isTargetPresetActive && autoSync && target.presetId) {
          await applyPresetNow(target.presetId);
        } else {
          await refreshAll();
        }
        if (target.kind === "version") {
          await refreshInstalledVersions();
        }
        onCompletedKeys(succeededKeys);
      }

      const parts: string[] = [`成功 ${succeededKeys.length} 项`];
      if (totalDepsInstalled > 0) parts.push(`补全 ${totalDepsInstalled} 个前置`);
      if (failedCount > 0) parts.push(`失败 ${failedCount} 项`);
      if (cancelRef.current) parts.push("其余已取消");

      pushToast(
        failedCount > 0 ? "info" : "success",
        `批量安装完成：${parts.join("，")}`,
      );
      setFinishedRun(true);

      if (failedCount === 0 && unavailableCount === 0 && !cancelRef.current) {
        onClose();
      }
    } finally {
      setProgress(null);
      setRunning(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="batch-install-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !running) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-2xl">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Download />
            </div>
            <div className="min-w-0">
              <h2 id="batch-install-title" className="modal-title">
                批量安装资源
                <span className="badge tabular-nums">{rows.length} 项</span>
              </h2>
              <p className="modal-subtitle truncate" title={target.label}>
                目标：{target.label}
                {mcVersion ? ` · MC ${mcVersion}` : ""}
                {loader !== "all" ? ` · ${loader}` : ""}
              </p>
            </div>
          </div>
          <Tooltip content={running ? "安装进行中" : "关闭 (Esc)"} side="bottom">
            <button
              type="button"
              disabled={running}
              onClick={onClose}
              aria-label="关闭"
              className="modal-close"
            >
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div className="modal-body p-0 flex flex-col">
          {/* Options Strip */}
          <div className="shrink-0 px-5 py-2.5 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)]/60 flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex flex-wrap items-center gap-4">
              <label className="inline-flex items-center gap-1.5 text-[var(--text-secondary)] select-none">
                <input
                  type="checkbox"
                  checked={installDeps}
                  disabled={running}
                  onChange={(e) => setInstallDeps(e.target.checked)}
                />
                <span>自动补全必需前置依赖</span>
              </label>

              {isTargetPresetActive && (
                <label className="inline-flex items-center gap-1.5 text-[var(--text-secondary)] select-none">
                  <input
                    type="checkbox"
                    checked={autoSync}
                    disabled={running}
                    onChange={(e) => setAutoSync(e.target.checked)}
                  />
                  <span>全部完成后同步到游戏目录</span>
                </label>
              )}
            </div>

            <button
              type="button"
              disabled={running || resolvingCount > 0}
              onClick={() => void resolveAllVersions()}
              className="btn btn-sm btn-ghost"
            >
              <RefreshCw className={resolvingCount > 0 ? "animate-spin" : ""} />
              重新匹配版本
            </button>
          </div>

          {/* Pre-install incompatibility summary banner */}
          {incompatibilities.activeConflictRowCount > 0 && (
            <div
              role="alert"
              className="shrink-0 mx-5 mt-3 callout callout-danger ring-1 ring-rose-500/50"
            >
              <AlertTriangle aria-hidden="true" />
              <span>
                {tConflicts(locale, "batchConflictSummary", {
                  count: incompatibilities.activeConflictRowCount,
                })}
              </span>
            </div>
          )}

          {/* Queue List */}
          <div className="divide-y divide-[var(--border-subtle)] max-h-[46vh] overflow-y-auto">
            {rows.map((row) => {
              const chosen =
                row.versions.find((v) => v.versionId === row.selectedVersionId) ??
                row.versions[0] ??
                null;
              const rowConflict = incompatibilities.byRowKey.get(row.key);
              const hasActiveRowConflict = Boolean(
                rowConflict && (rowConflict.hasInstalledConflict || rowConflict.hasInBatchConflict),
              );
              return (
                <div
                  key={row.key}
                  className="px-5 py-2.5 flex items-center gap-3 hover:bg-[var(--bg-hover)]/40 transition-colors"
                >
                  {row.project.iconUrl ? (
                    <img
                      src={row.project.iconUrl}
                      alt=""
                      className="w-8 h-8 rounded-md object-cover shrink-0 bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
                    />
                  ) : (
                    <div
                      aria-hidden="true"
                      className="w-8 h-8 rounded-md shrink-0 bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)] text-[11px] font-semibold flex items-center justify-center"
                    >
                      {(row.project.name.trim().slice(0, 2) || "M").toUpperCase()}
                    </div>
                  )}

                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5 min-w-0">
                      <span className="text-[13px] font-medium text-[var(--text-primary)] truncate">
                        {row.project.name}
                      </span>
                      <span className="badge shrink-0">
                        {row.project.source === "modrinth" ? "Modrinth" : "CurseForge"}
                      </span>
                    </div>

                    {row.phase === "resolving" ? (
                      <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
                        <Loader2 className="w-3 h-3 animate-spin" />
                        <span>正在匹配兼容版本...</span>
                      </div>
                    ) : row.phase === "unavailable" ? (
                      <div className="mt-0.5 flex items-center gap-1 text-[11px] text-[var(--warning)] truncate">
                        <AlertTriangle className="w-3 h-3 shrink-0" />
                        <span className="truncate" title={row.error ?? undefined}>
                          {row.error || "无兼容版本"}
                        </span>
                      </div>
                    ) : row.phase === "error" ? (
                      <div className="mt-0.5 flex items-center gap-1 text-[11px] text-[var(--danger)] truncate">
                        <XCircle className="w-3 h-3 shrink-0" />
                        <span className="truncate" title={row.error ?? undefined}>
                          {row.error}
                        </span>
                      </div>
                    ) : row.phase === "done" ? (
                      <div className="mt-0.5 flex items-center gap-1 text-[11px] text-[var(--accent-text)]">
                        <CheckCircle2 className="w-3 h-3 shrink-0" />
                        <span>{row.note || "已安装"}</span>
                      </div>
                    ) : row.phase === "installing" ? (
                      <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-[var(--accent-text)]">
                        <Loader2 className="w-3 h-3 animate-spin shrink-0" />
                        <span>{row.note || "正在下载安装..."}</span>
                      </div>
                    ) : (
                      <div className="mt-0.5 flex items-center gap-2 text-[11px] text-[var(--text-muted)]">
                        {chosen && (
                          <span className="tabular-nums shrink-0">
                            {formatBytes(chosen.fileSize)}
                          </span>
                        )}
                        {row.note && <span className="text-[var(--warning)]">{row.note}</span>}
                      </div>
                    )}

                    {rowConflict && rowConflict.entries.length > 0 && (
                      <div
                        role={hasActiveRowConflict ? "alert" : "status"}
                        className={`mt-1.5 rounded-lg border px-2 py-1 text-[11px] space-y-1 ${
                          hasActiveRowConflict
                            ? "bg-rose-500/8 border-rose-500/35 text-[var(--danger)]"
                            : "bg-amber-500/6 border-amber-500/25 text-[var(--warning)]"
                        }`}
                      >
                        <div className="flex items-center gap-1 font-medium">
                          <AlertTriangle className="w-3 h-3 shrink-0" aria-hidden="true" />
                          <span>
                            {tConflicts(
                              locale,
                              rowConflict.hasInstalledConflict
                                ? "installedConflict"
                                : "incompatibleMods",
                            )}
                          </span>
                        </div>
                        <ul className="flex flex-wrap gap-1">
                          {rowConflict.entries.map((entry, idx) => (
                            <li
                              key={`${entry.dep.source}:${entry.dep.projectId}:${idx}`}
                              className={`badge h-auto py-0.5 whitespace-normal ${
                                entry.alreadyInstalled || entry.inBatch
                                  ? "badge-danger ring-1 ring-current"
                                  : "badge-warning"
                              }`}
                            >
                              <span className="break-all">
                                {entry.alreadyInstalled
                                  ? tConflicts(locale, "installedMod", { name: entry.displayName })
                                  : entry.inBatch
                                    ? tConflicts(locale, "inBatchMod", { name: entry.displayName })
                                    : entry.displayName}
                              </span>
                            </li>
                          ))}
                        </ul>
                      </div>
                    )}
                  </div>

                  {/* Version Selector when ready */}
                  {row.versions.length > 0 && row.phase !== "done" && (
                    <select
                      value={row.selectedVersionId ?? ""}
                      disabled={running}
                      aria-label={`${row.project.name} 目标版本`}
                      onChange={(e) => {
                        const nextId = e.target.value;
                        setRows((prev) =>
                          prev.map((r) =>
                            r.key === row.key ? { ...r, selectedVersionId: nextId } : r,
                          ),
                        );
                      }}
                      className="input input-sm w-40 font-mono text-[11px] bg-[var(--bg-surface)] shrink-0"
                    >
                      {row.versions.slice(0, 20).map((v) => (
                        <option key={v.versionId} value={v.versionId}>
                          {v.versionNumber}
                          {v.releaseType !== "release" ? ` (${v.releaseType})` : ""}
                        </option>
                      ))}
                    </select>
                  )}

                  {!running && row.phase !== "done" && (
                    <Tooltip content="移出队列">
                      <button
                        type="button"
                        aria-label={`移出 ${row.project.name}`}
                        onClick={() => handleRemoveRow(row.key)}
                        className="btn-icon btn-icon-sm hover:text-[var(--danger)]"
                      >
                        <Trash2 />
                      </button>
                    </Tooltip>
                  )}
                </div>
              );
            })}
          </div>
        </div>

        {/* Footer */}
        <div className="modal-footer">
          <div className="mr-auto flex items-center gap-2 text-[11px] text-[var(--text-muted)] tabular-nums min-w-0 truncate">
            <Package className="w-3.5 h-3.5 shrink-0" />
            {resolvingCount > 0 ? (
              <span>正在解析剩余 {resolvingCount} 项版本...</span>
            ) : (
              <span>
                可安装 {installableRows.length} 项
                {totalBytes > 0 ? ` · ${formatBytes(totalBytes)}` : ""}
                {unavailableCount > 0 ? ` · ${unavailableCount} 项无兼容版本` : ""}
                {doneCount > 0 ? ` · 已完成 ${doneCount} 项` : ""}
              </span>
            )}
          </div>

          {running ? (
            <button
              type="button"
              onClick={() => {
                cancelRef.current = true;
              }}
              className="btn btn-secondary"
            >
              取消后续
            </button>
          ) : (
            <>
              <button type="button" onClick={onClose} className="btn btn-ghost">
                {finishedRun ? "关闭" : "取消"}
              </button>
              <button
                type="button"
                disabled={resolvingCount > 0 || installableRows.length === 0 || Boolean(migrationPendingRestart)}
                onClick={() => void handleStartBatch()}
                className="btn btn-primary"
              >
                <Download />
                {finishedRun
                  ? `重试剩余 (${installableRows.length})`
                  : `开始批量安装 (${installableRows.length})`}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
