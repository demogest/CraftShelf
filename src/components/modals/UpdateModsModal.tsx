import {
  AlertTriangle,
  ArrowRight,
  Check,
  CheckCircle2,
  Download,
  History,
  Loader2,
  RefreshCw,
  RotateCw,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";
import type {
  ModUpdateV2, PresetSummary, ApplyUpdatesResultV2, PresetUpdateCheckResult, ReleaseChannel,
} from "../../types";
import { SnapshotModal } from "./SnapshotModal";
import { ModpackUpgradeModal } from "./ModpackUpgradeModal";
import { formatBytes } from "../../utils/format";
import {
  createCheckingState,
  describeUpdateCheckStage,
  isCancelledUpdateCheckError,
  mergeRetryPresetUpdateReport,
  normalizeUpdateCheckError,
  resolveUpdateCheckError,
  resolveUpdateCheckSuccess,
  type UpdateCheckState,
} from "../../utils/updateCheckState";
import { Tooltip } from "../ui/Tooltip";

const CHECK_STEPS = [
  { step: 1, label: "本地指纹" },
  { step: 2, label: "Modrinth" },
  { step: 3, label: "CurseForge" },
] as const;

interface UpdateModsModalProps {
  preset: PresetSummary;
  onClose: () => void;
}

export function UpdateModsModal({ preset, onClose }: UpdateModsModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const currentDetail = useAppStore((s) => s.currentDetail);
  const presetMods = currentDetail?.preset.id === preset.id ? currentDetail.mods : [];
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);
  const cancelTask = useTaskStore((s) => s.cancelTask);

  const [checkState, setCheckState] = useState<UpdateCheckState<ModUpdateV2>>(() =>
    createCheckingState<ModUpdateV2>(),
  );
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [applying, setApplying] = useState(false);
  const [retryingFailed, setRetryingFailed] = useState(false);
  const [cancellingCheck, setCancellingCheck] = useState(false);
  const [cancelledNotice, setCancelledNotice] = useState(false);
  const [channel, setChannel] = useState<ReleaseChannel>("release");
  const [report, setReport] = useState<PresetUpdateCheckResult>();
  const [result, setResult] = useState<ApplyUpdatesResultV2>();
  const [autoSnapshot, setAutoSnapshot] = useState(true);
  const [history, setHistory] = useState(false);
  const [upgrade, setUpgrade] = useState(false);
  const [checkNonce, setCheckNonce] = useState(0);
  const [elapsedSec, setElapsedSec] = useState(0);
  const mountedRef = useRef(true);

  const checking = checkState.status === "checking";
  const busyChecking = checking || retryingFailed;
  const updates = checkState.updates;

  const activeCheckTask = useMemo(() => {
    for (const id of taskOrder) {
      const task = tasks[id];
      if (
        task
        && task.kind === "check-mod-updates"
        && task.status !== "completed"
        && task.status !== "cancelled"
        && task.status !== "failed"
      ) {
        return task;
      }
    }
    return null;
  }, [taskOrder, tasks]);

  const activeCheckTaskIdRef = useRef<string | null>(null);
  activeCheckTaskIdRef.current = activeCheckTask?.taskId ?? null;

  const stageInfo = describeUpdateCheckStage(activeCheckTask?.stage);
  const progressPercent = activeCheckTask && activeCheckTask.total > 0
    ? Math.min(100, Math.round((activeCheckTask.current / activeCheckTask.total) * 100))
    : null;

  const handleClose = () => {
    if (applying) return;
    const taskId = activeCheckTaskIdRef.current;
    if (taskId) {
      void cancelTask(taskId).catch(() => {});
    }
    onClose();
  };

  useEscapeKey(handleClose, applying || history || upgrade);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      const taskId = activeCheckTaskIdRef.current;
      if (taskId) {
        void cancelTask(taskId).catch(() => {});
      }
    };
  }, [cancelTask]);

  useEffect(() => {
    if (!busyChecking) {
      setElapsedSec(0);
      return;
    }
    const startedAt = Date.now();
    setElapsedSec(0);
    const timer = window.setInterval(() => {
      setElapsedSec(Math.floor((Date.now() - startedAt) / 1000));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [busyChecking, checkNonce, channel]);

  useEffect(() => {
    let cancelled = false;
    setCheckState(createCheckingState<ModUpdateV2>());
    setSelected(new Set());
    setReport(undefined);
    setResult(undefined);
    setCancelledNotice(false);
    setCancellingCheck(false);
    api
      .checkPresetUpdatesV2(preset.id, channel)
      .then((data) => {
        if (cancelled) return;
        setReport(data);
        const resolved = resolveUpdateCheckSuccess(data.updates);
        setCheckState(resolved);
        setSelected(new Set(resolved.updates.map((u) => u.modHash)));
      })
      .catch((e) => {
        if (cancelled) return;
        if (isCancelledUpdateCheckError(e)) {
          setCancelledNotice(true);
          setCheckState(resolveUpdateCheckError<ModUpdateV2>("已取消模组更新检查"));
          setSelected(new Set());
          return;
        }
        const resolved = resolveUpdateCheckError<ModUpdateV2>(e);
        setCheckState(resolved);
        setSelected(new Set());
        pushToast("error", `检查更新失败: ${resolved.error}`);
      })
      .finally(() => {
        if (!cancelled) setCancellingCheck(false);
      });
    return () => {
      cancelled = true;
      const taskId = activeCheckTaskIdRef.current;
      if (taskId) {
        void cancelTask(taskId).catch(() => {});
      }
    };
  }, [preset.id, checkNonce, channel, pushToast, cancelTask]);

  const handleCancelCheck = async () => {
    const taskId = activeCheckTaskIdRef.current;
    if (!taskId || cancellingCheck) return;
    setCancellingCheck(true);
    try {
      await cancelTask(taskId);
    } catch (e) {
      if (mountedRef.current) {
        setCancellingCheck(false);
        pushToast("error", `取消检查失败: ${normalizeUpdateCheckError(e)}`);
      }
    }
  };

  const handleRetryFailed = async () => {
    if (!report || report.failedModHashes.length === 0 || retryingFailed || checking || applying) {
      return;
    }
    const targetHashes = [...report.failedModHashes];
    const hashSet = new Set(targetHashes);
    const targetFileNames = presetMods
      .filter((m) => hashSet.has(m.modHash))
      .map((m) => m.fileName);

    setRetryingFailed(true);
    setCancellingCheck(false);
    try {
      const retryData = await api.checkPresetUpdatesV2(preset.id, channel, targetHashes);
      if (!mountedRef.current) return;
      const merged = mergeRetryPresetUpdateReport(report, retryData, targetHashes, targetFileNames);
      setReport(merged);
      const resolved = resolveUpdateCheckSuccess(merged.updates);
      setCheckState(resolved);
      setSelected((prev) => {
        const next = new Set(prev);
        for (const u of retryData.updates) next.add(u.modHash);
        return next;
      });
      if (retryData.failedModHashes.length === 0 && retryData.warnings.length === 0) {
        pushToast("success", `失败项重试完成（共重新检查 ${targetHashes.length} 项）`);
      } else {
        pushToast("info", `已完成重试，仍有 ${retryData.failedModHashes.length} 项查询失败`);
      }
    } catch (e) {
      if (!mountedRef.current) return;
      if (!isCancelledUpdateCheckError(e)) {
        pushToast("error", `重试失败项出错: ${normalizeUpdateCheckError(e)}`);
      }
    } finally {
      if (mountedRef.current) {
        setRetryingFailed(false);
        setCancellingCheck(false);
      }
    }
  };

  const toggle = (hash: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(hash)) next.delete(hash);
      else next.add(hash);
      return next;
    });
  };

  const handleApply = async () => {
    if (migrationPendingRestart) {
      pushToast("info", "数据目录已迁移，请先重启应用后再升级模组");
      return;
    }
    const picked = updates.filter((u) => selected.has(u.modHash));
    if (!picked.length) return;
    setApplying(true);
    try {
      const res = await api.applyPresetUpdatesV2(preset.id, picked, autoSnapshot);
      if (mountedRef.current) setResult(res);
      try {
        await refreshAll(preset.id);
      } catch (e) {
        pushToast("error", `已升级 ${res.updatedCount} 项，但预设列表刷新失败：${String(e)}`);
      }
    } catch (e) {
      pushToast("error", `升级失败: ${String(e)}`);
    } finally {
      if (mountedRef.current) setApplying(false);
    }
  };

  if (upgrade) {
    return <ModpackUpgradeModal presetId={preset.id} onClose={onClose} />;
  }

  if (history) {
    return <SnapshotModal preset={preset} initialId={result?.snapshotId ?? undefined}
      onClose={() => setHistory(false)}
      onRestored={() => { setHistory(false); setCheckNonce((n) => n + 1); }} />;
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="update-mods-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !applying) handleClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-xl">
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <RefreshCw />
            </div>
            <div className="min-w-0">
              <h2 id="update-mods-title" className="modal-title">
                <span className="truncate">检查模组更新 · {preset.name}</span>
              </h2>
              <p className="modal-subtitle">
                Modrinth / CurseForge （MC {preset.mcVersion || "全部"} · {preset.loader}）
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" aria-label="关闭" disabled={applying} onClick={handleClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        <div className="modal-body space-y-3">
          <div className="flex items-center justify-between gap-2">
            <label className="flex items-center gap-2">
              发布通道
              <select className="input" value={channel} disabled={applying || retryingFailed}
                onChange={(e) => setChannel(e.target.value as ReleaseChannel)}>
                <option value="release">Release · 正式版</option>
                <option value="beta">Beta · 含测试版</option>
                <option value="alpha">Alpha · 全部</option>
              </select>
            </label>
            <button className="btn btn-secondary" disabled={applying} onClick={() => setUpgrade(true)}>
              整合包升级
            </button>
            <button className="btn btn-secondary" disabled={applying} onClick={() => setHistory(true)}>
              <History />{result?.snapshotId ? "查看 / 回滚快照" : "预设快照"}
            </button>
          </div>
          {retryingFailed && (
            <div className="well p-3 space-y-2" role="status" aria-live="polite">
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="flex items-center gap-2 font-medium text-[var(--text-primary)] min-w-0">
                  <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)] shrink-0" />
                  <span className="truncate">{activeCheckTask?.label || "正在重试失败项…"}</span>
                </span>
                <span className="text-[var(--text-muted)] tabular-nums shrink-0">
                  {progressPercent !== null ? `${progressPercent}% · ` : ""}
                  {elapsedSec}s
                </span>
              </div>
              <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                <div
                  className="h-full rounded-full bg-[var(--accent)] transition-all duration-200"
                  style={{ width: `${progressPercent ?? 25}%` }}
                />
              </div>
              <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                <span className="truncate">{activeCheckTask?.detail || "正在重新查询失败模组…"}</span>
                {activeCheckTask && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm text-[var(--danger)]"
                    disabled={cancellingCheck}
                    onClick={() => void handleCancelCheck()}
                  >
                    {cancellingCheck ? "取消中…" : "取消"}
                  </button>
                )}
              </div>
            </div>
          )}
          {report && !result && <>
            <div className="flex items-center justify-between gap-2 text-xs text-[var(--text-muted)]">
              <span>
                已匹配 <strong className="text-[var(--text-primary)] tabular-nums">{report.checkedCount}</strong> 项
                · Modrinth 查询 {report.modrinthChecked} 项
                · CurseForge 查询 {report.curseforgeChecked} 项
              </span>
              {!retryingFailed && !checking && (
                <button
                  type="button"
                  disabled={applying}
                  onClick={() => setCheckNonce((n) => n + 1)}
                  className="btn btn-ghost btn-sm text-[var(--accent-text)] shrink-0"
                >
                  <RefreshCw />
                  全部重检
                </button>
              )}
            </div>
            {(report.warnings.length > 0 || report.failedModHashes.length > 0) && (
              <div className="callout callout-danger" role="alert">
                <AlertTriangle className="shrink-0" />
                <div className="min-w-0 flex-1 space-y-2">
                  <div className="space-y-1">
                    <p className="font-medium">
                      {report.failedModHashes.length > 0
                        ? `有 ${report.failedModHashes.length} 个模组查询失败（已自动重试），可点击下方按钮单独重试`
                        : "查询过程中部分平台出现网络异常（已自动回退/重试）"}
                    </p>
                    <div className="break-words text-[11px] opacity-90 space-y-0.5">
                      {report.warnings.map((w, i) => <p key={i}>{w}</p>)}
                    </div>
                  </div>
                  <div className="flex flex-wrap items-center gap-2 pt-0.5">
                    {report.failedModHashes.length > 0 && (
                      <button
                        type="button"
                        disabled={applying || retryingFailed}
                        onClick={() => void handleRetryFailed()}
                        className="btn btn-primary btn-sm"
                      >
                        {retryingFailed ? <Loader2 className="animate-spin" /> : <RotateCw />}
                        {retryingFailed
                          ? "重试中…"
                          : `重试失败项 (${report.failedModHashes.length})`}
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={applying || retryingFailed}
                      onClick={() => setCheckNonce((n) => n + 1)}
                      className="btn btn-secondary btn-sm"
                    >
                      <RefreshCw />
                      重新检查全部
                    </button>
                  </div>
                </div>
              </div>
            )}
            {report.skippedMods.length > 0 && <details className="well p-2 text-xs">
              <summary className="cursor-pointer">跳过 {report.skippedMods.length} 项 · 查看原因</summary>
              {report.skippedMods.map((s, i) => <p key={i} className="break-all mt-1">{s}</p>)}
            </details>}
          </>}
          {result ? (
            <div className="well p-4 space-y-3" role="status">
              <strong>已升级 {result.updatedCount} 项 · 失败 {result.failedItems.length} 项</strong>
              {result.syncedToGame && <p>已同步到游戏目录</p>}
              {result.syncError && <p className="text-[var(--danger)]">同步失败 · {result.syncError}</p>}
              {result.snapshotId && <p>已保存升级前的快照，可随时查看差异或回滚。</p>}
              {result.failedItems.map((item, i) => <p className="text-[var(--danger)] break-all" key={i}>{item}</p>)}
              <button className="btn btn-secondary" onClick={() => setCheckNonce((n) => n + 1)}><RefreshCw />重新检查</button>
            </div>
          ) : checkState.status === "checking" ? (
            <div className="well p-5 space-y-4" role="status" aria-live="polite">
              <div className="flex items-center justify-between gap-2">
                {CHECK_STEPS.map(({ step, label }) => {
                  const done = stageInfo.step > step;
                  const current = stageInfo.step === step;
                  return (
                    <div
                      key={step}
                      className={`flex items-center gap-1.5 text-xs font-medium ${
                        current
                          ? "text-[var(--accent-text)]"
                          : done
                            ? "text-emerald-500"
                            : "text-[var(--text-muted)]"
                      }`}
                    >
                      <span
                        className={`w-5 h-5 rounded-full flex items-center justify-center text-[10px] border shrink-0 ${
                          current
                            ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent-text)]"
                            : done
                              ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-500"
                              : "border-[var(--border-subtle)] bg-[var(--bg-surface)]"
                        }`}
                      >
                        {done ? <Check className="w-3 h-3" /> : step}
                      </span>
                      <span>{label}</span>
                    </div>
                  );
                })}
              </div>

              <div className="space-y-2">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="flex items-center gap-2 font-medium text-[var(--text-primary)] min-w-0">
                    <Loader2 className="w-4 h-4 animate-spin text-[var(--accent)] shrink-0" />
                    <span className="truncate">
                      {activeCheckTask?.label || "正在匹配文件指纹并查询兼容版本…"}
                    </span>
                  </span>
                  <span className="text-[var(--text-muted)] tabular-nums shrink-0">
                    {progressPercent !== null
                      ? `${progressPercent}% · ${activeCheckTask?.current ?? 0}/${activeCheckTask?.total ?? 0}`
                      : stageInfo.title}
                    {` · ${elapsedSec}s`}
                  </span>
                </div>

                <div className="h-2 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                  <div
                    className={`h-full rounded-full bg-[var(--accent)] transition-all duration-200 ${
                      progressPercent === null ? "animate-pulse" : ""
                    }`}
                    style={{ width: `${progressPercent !== null ? Math.max(progressPercent, 4) : 30}%` }}
                  />
                </div>

                <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                  <span className="truncate">
                    {activeCheckTask?.detail || "已启用并发批量查询与自动重试，请稍候…"}
                  </span>
                  {activeCheckTask && (
                    <button
                      type="button"
                      disabled={cancellingCheck}
                      onClick={() => void handleCancelCheck()}
                      className="btn btn-danger-soft btn-sm shrink-0"
                    >
                      {cancellingCheck ? <Loader2 className="animate-spin" /> : <X />}
                      {cancellingCheck ? "取消中…" : "取消检查"}
                    </button>
                  )}
                </div>
              </div>
            </div>
          ) : checkState.status === "error" ? (
            <div className="empty-state py-10" role="alert">
              <div className={`empty-state-icon ${
                cancelledNotice
                  ? "bg-[var(--bg-subtle)] border-[var(--border-subtle)] text-[var(--text-secondary)]"
                  : "bg-rose-500/12 border-rose-500/25 text-[var(--danger)]"
              }`}>
                {cancelledNotice ? <X /> : <AlertTriangle />}
              </div>
              <div className="empty-state-title">
                {cancelledNotice ? "已取消模组更新检查" : "检查模组更新失败"}
              </div>
              <p className="text-[11px] max-w-md text-[var(--text-secondary)] break-words leading-relaxed">
                {cancelledNotice
                  ? "你可以随时重新发起检查，或切换发布通道后再试。"
                  : checkState.error}
              </p>
              <button
                type="button"
                onClick={() => setCheckNonce((n) => n + 1)}
                className="btn btn-primary mt-1"
              >
                <RefreshCw />
                {cancelledNotice ? "重新检查" : "重试检查"}
              </button>
            </div>
          ) : checkState.status === "up_to_date" ? (
            <div className="empty-state">
              <div className="empty-state-icon bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]">
                <CheckCircle2 />
              </div>
              <div className="empty-state-title">当前通道未发现可用更新</div>
              <button
                type="button"
                onClick={() => setCheckNonce((n) => n + 1)}
                className="btn btn-secondary mt-1"
              >
                <RefreshCw />
                重新检查
              </button>
            </div>
          ) : (
            <div className="space-y-3">
              <label className="flex items-center gap-2">
                <input type="checkbox" checked={autoSnapshot} disabled={applying}
                  onChange={(e) => setAutoSnapshot(e.target.checked)} />
                升级前自动创建回滚快照
              </label>
              <div className="flex items-center justify-between gap-3 text-[var(--text-secondary)]">
                <span className="min-w-0">
                  发现 <strong className="text-[var(--text-primary)] tabular-nums">{updates.length}</strong>{" "}
                  个可升级模组
                  <span className="text-[var(--text-muted)]">（旧版文件仍保留在中央仓库）</span>
                </span>
                <Tooltip content="重新查询兼容版本">
                  <button
                    type="button"
                    disabled={applying}
                    onClick={() => setCheckNonce((n) => n + 1)}
                    className="btn btn-ghost btn-sm -mr-2 text-[var(--accent-text)]"
                  >
                    <RefreshCw />
                    重检
                  </button>
                </Tooltip>
              </div>
              <div className="well divide-y divide-[var(--border-subtle)] overflow-hidden">
                {updates.map((u) => {
                  const checked = selected.has(u.modHash);
                  return (
                    <button
                      key={u.modHash}
                      type="button"
                      disabled={applying}
                      role="checkbox"
                      aria-checked={checked}
                      onClick={() => toggle(u.modHash)}
                      className={`w-full p-3 text-left flex items-start gap-3 transition-colors focus-visible:-outline-offset-2 ${
                        checked ? "bg-[var(--accent-soft)] hover:bg-[var(--accent-soft-hover)]" : "hover:bg-[var(--bg-hover)]"
                      }`}
                    >
                      <span
                        aria-hidden="true"
                        className={`mt-0.5 w-4 h-4 rounded flex items-center justify-center border shrink-0 transition-colors ${
                          checked
                            ? "bg-[var(--accent)] border-[var(--accent)] text-white"
                            : "border-[var(--border-strong)] bg-[var(--bg-surface)]"
                        }`}
                      >
                        {checked && <Check className="w-3 h-3 stroke-[3]" />}
                      </span>
                      <span className="block min-w-0 flex-1 space-y-1">
                        <span className="flex items-center justify-between gap-2">
                          <span className={`rounded px-1.5 py-0.5 text-[10px] font-semibold ${u.source === "modrinth"
                            ? "bg-emerald-500/15 text-emerald-500" : "bg-orange-500/15 text-orange-500"}`}>
                            {u.source === "modrinth" ? "Modrinth" : "CurseForge"}
                          </span>
                          <span className="font-semibold text-[var(--text-primary)] truncate mr-auto" title={u.modName}>
                            {u.modName}
                          </span>
                          <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                            {formatBytes(u.fileSize)}
                          </span>
                        </span>
                        <span className="flex items-center gap-1.5 font-mono text-[11px] min-w-0">
                          <span className="text-[var(--text-muted)] truncate" title={u.currentVersion}>
                            {u.currentVersion}
                          </span>
                          <ArrowRight className="w-3 h-3 text-[var(--accent)] shrink-0" />
                          <span className="text-[var(--accent-text)] font-semibold truncate" title={u.latestVersion}>
                            {u.latestVersion}
                          </span>
                        </span>
                        {u.changelogPreview && (
                          <span className="block text-[11px] leading-relaxed text-[var(--text-muted)] line-clamp-2">
                            {u.changelogPreview}
                          </span>
                        )}
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        <div className="modal-footer">
          {!result && checkState.status === "has_updates" && !checking && (
            <span className="mr-auto text-[11px] text-[var(--text-muted)] tabular-nums">
              已选 {selected.size} 项 · 可升级 {updates.length} 项
            </span>
          )}
          <button type="button" disabled={applying} onClick={handleClose} className="btn btn-ghost">
            关闭
          </button>
          {!result && checkState.status === "has_updates" && (
            <Tooltip
              content={
                migrationPendingRestart
                  ? "数据目录已迁移，请先重启应用后再执行写入操作"
                  : selected.size === 0 && !applying
                    ? "请至少勾选一个模组"
                    : null
              }
            >
              <span className="inline-flex">
                <button
                  type="button"
                  disabled={applying || retryingFailed || selected.size === 0 || Boolean(migrationPendingRestart)}
                  onClick={() => void handleApply()}
                  className="btn btn-primary"
                >
                  {applying ? <Loader2 className="animate-spin" /> : <Download />}
                  {applying ? "升级中..." : `一键升级选中模组 (${selected.size})`}
                </button>
              </span>
            </Tooltip>
          )}
        </div>
      </div>
    </div>
  );
}
