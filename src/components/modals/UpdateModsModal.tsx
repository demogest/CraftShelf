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

interface UpdateModsModalProps {
  preset: PresetSummary;
  onClose: () => void;
}

export function UpdateModsModal({ preset, onClose }: UpdateModsModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshAll = useAppStore((s) => s.refreshAll);

  const [checking, setChecking] = useState(true);
  const [updates, setUpdates] = useState<ModUpdateItem[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [applying, setApplying] = useState(false);
  const [failedWarnings, setFailedWarnings] = useState<string[]>([]);
  const [checkNonce, setCheckNonce] = useState(0);
  const mountedRef = useRef(true);

  useEscapeKey(onClose, applying);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    setChecking(true);
    setFailedWarnings([]);
    api
      .checkPresetUpdates(preset.id)
      .then((list) => {
        if (cancelled) return;
        setUpdates(list);
        setSelected(new Set(list.map((u) => u.modHash)));
      })
      .catch((e) => {
        if (!cancelled) pushToast("error", `检查更新失败: ${String(e)}`);
      })
      .finally(() => {
        if (!cancelled) setChecking(false);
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
      onClick={(e) => {
        if (e.target === e.currentTarget && !applying) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/55 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-lg max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2">
          <div className="min-w-0">
            <h2 className="text-sm font-bold text-[var(--text-primary)] truncate">
              检查模组更新 · {preset.name}
            </h2>
            <p className="text-[11px] text-[var(--text-muted)]">
              基于 Modrinth SHA-512 文件指纹精准匹配（MC {preset.mcVersion || "全部"} · {preset.loader}）
            </p>
          </div>
          <button
            type="button"
            aria-label="关闭"
            onClick={onClose}
            className="p-1 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] shrink-0"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto p-5 text-xs">
          {checking ? (
            <div className="py-12 flex flex-col items-center gap-2.5 text-[var(--text-muted)]">
              <Loader2 className="w-6 h-6 animate-spin text-emerald-500" />
              <span>正在计算本地模组 SHA-512 并查询最新版本...</span>
            </div>
          ) : updates.length === 0 ? (
            <div className="py-10 text-center space-y-2">
              <CheckCircle2 className="w-10 h-10 text-emerald-500 mx-auto" />
              <div className="text-sm font-semibold text-[var(--text-primary)]">
                当前预设中的 Modrinth 模组均已是最新版本！
              </div>
              <p className="text-[11px] text-[var(--text-muted)]">
                注：未上架 Modrinth 的第三方独占模组暂不参与自动比对。
              </p>
            </div>
          ) : (
            <div className="space-y-2.5">
              {failedWarnings.length > 0 && (
                <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 text-rose-500 dark:text-rose-300 space-y-1">
                  <div className="font-semibold flex items-center gap-1.5">
                    <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                    以下 {failedWarnings.length} 个模组升级失败
                  </div>
                  <div className="text-[11px] break-all">{failedWarnings.join("、")}</div>
                </div>
              )}
              <div className="flex items-center justify-between text-[var(--text-secondary)]">
                <span>发现 {updates.length} 个可升级模组（旧版文件仍保留在中央仓库）：</span>
                <button
                  type="button"
                  onClick={() => setCheckNonce((n) => n + 1)}
                  className="flex items-center gap-1 text-emerald-500 hover:underline"
                >
                  <RefreshCw className="w-3 h-3" />
                  重检
                </button>
              </div>
              <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] divide-y divide-[var(--border-subtle)]">
                {updates.map((u) => {
                  const checked = selected.has(u.modHash);
                  return (
                    <div
                      key={u.modHash}
                      onClick={() => toggle(u.modHash)}
                      className={`p-3 flex items-start gap-3 cursor-pointer transition-colors ${
                        checked ? "bg-emerald-500/8" : "hover:bg-[var(--bg-hover)]"
                      }`}
                    >
                      <div
                        className={`mt-0.5 w-4 h-4 rounded flex items-center justify-center border shrink-0 ${
                          checked
                            ? "bg-emerald-500 border-emerald-500 text-white"
                            : "border-[var(--border-strong)]"
                        }`}
                      >
                        {checked && <Check className="w-3 h-3 stroke-[3]" />}
                      </div>
                      <div className="min-w-0 flex-1 space-y-1">
                        <div className="flex items-center justify-between gap-2">
                          <span className="font-semibold text-[var(--text-primary)] truncate">
                            {u.modName}
                          </span>
                          <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                            {formatBytes(u.fileSize)}
                          </span>
                        </div>
                        <div className="flex items-center gap-1.5 font-mono text-[11px]">
                          <span className="text-[var(--text-muted)]">{u.currentVersion}</span>
                          <ArrowRight className="w-3 h-3 text-emerald-500 shrink-0" />
                          <span className="text-emerald-500 font-semibold">{u.latestVersion}</span>
                        </div>
                        {u.changelogPreview && (
                          <p className="text-[11px] text-[var(--text-muted)] line-clamp-2">
                            {u.changelogPreview}
                          </p>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        <div className="shrink-0 px-5 py-3.5 border-t border-[var(--border-subtle)] flex items-center justify-end gap-2 bg-[var(--bg-elevated)]">
          <button
            type="button"
            onClick={onClose}
            className="px-3.5 py-2 rounded-xl text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
          >
            关闭
          </button>
          {updates.length > 0 && (
            <button
              type="button"
              disabled={applying || selected.size === 0}
              onClick={() => void handleApply()}
              className="flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-45"
            >
              {applying ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Download className="w-3.5 h-3.5" />
              )}
              {applying ? "升级中..." : `一键升级选中模组 (${selected.size})`}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
