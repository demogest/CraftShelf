import {
  AlertTriangle,
  ArrowRight,
  Check,
  CheckCircle2,
  Download,
  Loader2,
  RefreshCw,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { ModUpdateItem, PresetSummary } from "../../types";
import { formatBytes } from "../../utils/format";
import {
  createCheckingState,
  resolveUpdateCheckError,
  resolveUpdateCheckSuccess,
  type UpdateCheckState,
} from "../../utils/updateCheckState";
import { Tooltip } from "../ui/Tooltip";

interface UpdateModsModalProps {
  preset: PresetSummary;
  onClose: () => void;
}

export function UpdateModsModal({ preset, onClose }: UpdateModsModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);

  const [checkState, setCheckState] = useState<UpdateCheckState<ModUpdateItem>>(() =>
    createCheckingState<ModUpdateItem>(),
  );
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [applying, setApplying] = useState(false);
  const [failedWarnings, setFailedWarnings] = useState<string[]>([]);
  const [checkNonce, setCheckNonce] = useState(0);
  const mountedRef = useRef(true);

  const checking = checkState.status === "checking";
  const updates = checkState.updates;

  useEscapeKey(onClose, applying);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    setCheckState(createCheckingState<ModUpdateItem>());
    setSelected(new Set());
    setFailedWarnings([]);
    api
      .checkPresetUpdates(preset.id)
      .then((list) => {
        if (cancelled) return;
        const resolved = resolveUpdateCheckSuccess(list);
        setCheckState(resolved);
        setSelected(new Set(resolved.updates.map((u) => u.modHash)));
      })
      .catch((e) => {
        if (cancelled) return;
        const resolved = resolveUpdateCheckError<ModUpdateItem>(e);
        setCheckState(resolved);
        setSelected(new Set());
        pushToast("error", `检查更新失败: ${resolved.error}`);
      });
    return () => {
      cancelled = true;
    };
  }, [preset.id, checkNonce, pushToast]);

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
    const picked = updates
      .filter((u) => selected.has(u.modHash))
      .map((u) => ({
        oldModHash: u.modHash,
        fileName: u.latestFileName,
        downloadUrl: u.downloadUrl,
      }));
    if (picked.length === 0) return;

    setApplying(true);
    setFailedWarnings([]);
    try {
      const res = await api.applyPresetUpdates(preset.id, picked);
      setProgress(null);
      await refreshAll(preset.id);
      const failed = res.failedItems ?? [];
      if (res.updatedCount === 0 && failed.length > 0) {
        if (mountedRef.current) setFailedWarnings(failed);
        pushToast("error", `模组升级全部失败（${failed.length} 项）：${failed.join("、")}`);
        return;
      }
      if (failed.length > 0) {
        if (mountedRef.current) setFailedWarnings(failed);
        pushToast(
          "info",
          `已升级 ${res.updatedCount} 个模组，另有 ${failed.length} 项失败（耗时 ${(res.elapsedMs / 1000).toFixed(1)}s）`,
        );
        pushToast("error", `升级失败项：${failed.join("、")}`);
        return;
      }
      pushToast(
        "success",
        `已成功升级 ${res.updatedCount} 个模组（耗时 ${(res.elapsedMs / 1000).toFixed(1)}s）`,
      );
      onClose();
    } catch (e) {
      setProgress(null);
      pushToast("error", `升级失败: ${String(e)}`);
    } finally {
      if (mountedRef.current) setApplying(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="update-mods-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !applying) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-lg">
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
                基于 Modrinth SHA-512 文件指纹精准匹配（MC {preset.mcVersion || "全部"} · {preset.loader}）
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" aria-label="关闭" onClick={onClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        <div className="modal-body">
          {checkState.status === "checking" ? (
            <div className="empty-state py-12" role="status">
              <Loader2 className="w-6 h-6 animate-spin text-[var(--accent)]" />
              <span>正在计算本地模组 SHA-512 并查询最新版本...</span>
            </div>
          ) : checkState.status === "error" ? (
            <div className="empty-state py-10" role="alert">
              <div className="empty-state-icon bg-rose-500/12 border-rose-500/25 text-[var(--danger)]">
                <AlertTriangle />
              </div>
              <div className="empty-state-title">检查模组更新失败</div>
              <p className="text-[11px] max-w-md text-[var(--text-secondary)] break-words leading-relaxed">
                {checkState.error}
              </p>
              <button
                type="button"
                onClick={() => setCheckNonce((n) => n + 1)}
                className="btn btn-primary mt-1"
              >
                <RefreshCw />
                重试检查
              </button>
            </div>
          ) : checkState.status === "up_to_date" ? (
            <div className="empty-state">
              <div className="empty-state-icon bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]">
                <CheckCircle2 />
              </div>
              <div className="empty-state-title">当前预设中的 Modrinth 模组均已是最新版本！</div>
              <p className="text-[11px]">注：未上架 Modrinth 的第三方独占模组暂不参与自动比对。</p>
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
              {failedWarnings.length > 0 && (
                <div className="callout callout-danger" role="alert">
                  <AlertTriangle />
                  <div className="min-w-0 space-y-0.5">
                    <div className="font-semibold text-[var(--danger)]">
                      以下 {failedWarnings.length} 个模组升级失败
                    </div>
                    <div className="text-[11px] leading-relaxed break-all">{failedWarnings.join("、")}</div>
                  </div>
                </div>
              )}
              <div className="flex items-center justify-between gap-3 text-[var(--text-secondary)]">
                <span className="min-w-0">
                  发现 <strong className="text-[var(--text-primary)] tabular-nums">{updates.length}</strong>{" "}
                  个可升级模组
                  <span className="text-[var(--text-muted)]">（旧版文件仍保留在中央仓库）</span>
                </span>
                <Tooltip content="重新查询 Modrinth 最新版本">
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
                          <span className="font-semibold text-[var(--text-primary)] truncate" title={u.modName}>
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
          {checkState.status === "has_updates" && !checking && (
            <span className="mr-auto text-[11px] text-[var(--text-muted)] tabular-nums">
              已选 {selected.size} 项 · 可升级 {updates.length} 项
            </span>
          )}
          <button type="button" onClick={onClose} className="btn btn-ghost">
            关闭
          </button>
          {checkState.status === "has_updates" && (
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
                  disabled={applying || selected.size === 0 || Boolean(migrationPendingRestart)}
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
