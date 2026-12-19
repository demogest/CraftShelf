import {
  AlertTriangle,
  CheckCircle2,
  Loader2,
  MinusCircle,
  PlusCircle,
  RefreshCw,
  ShieldCheck,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { SyncPreview } from "../../types";

interface SwitchConfirmModalProps {
  presetId: string;
  onClose: () => void;
}

export function SwitchConfirmModal({ presetId, onClose }: SwitchConfirmModalProps) {
  const applyPresetNow = useAppStore((s) => s.applyPresetNow);

  const [preview, setPreview] = useState<SyncPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [retryNonce, setRetryNonce] = useState(0);
  const [loading, setLoading] = useState(true);
  const [applying, setApplying] = useState(false);

  useEscapeKey(onClose, applying);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setPreview(null);
    setPreviewError(null);
    api
      .previewSwitchPreset(presetId)
      .then((res) => {
        if (!cancelled) setPreview(res);
      })
      .catch((e) => {
        if (!cancelled) setPreviewError(String(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [presetId, retryNonce]);

  const handleConfirm = async () => {
    if (!preview) return;
    setApplying(true);
    try {
      const ok = await applyPresetNow(presetId);
      if (ok) {
        onClose();
      }
    } finally {
      setApplying(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !applying) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/50 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-lg max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between">
          <h2 className="text-sm font-bold text-[var(--text-primary)]">切换预设 · 同步差异预览</h2>
          <button
            type="button"
            aria-label="关闭"
            onClick={onClose}
            className="p-1 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto p-5 space-y-4 text-xs">
          {loading ? (
            <div className="py-10 flex flex-col items-center gap-2 text-[var(--text-muted)]">
              <Loader2 className="w-6 h-6 animate-spin text-emerald-500" />
              <span>正在比对游戏 mods 目录文件哈希...</span>
            </div>
          ) : !preview ? (
            <div className="py-8 flex flex-col items-center gap-3 text-center">
              <AlertTriangle className="w-8 h-8 text-rose-500" />
              <div className="space-y-1 max-w-sm">
                <div className="font-semibold text-[var(--text-primary)]">
                  无法生成同步差异预览
                </div>
                <p className="text-[11px] text-rose-500 dark:text-rose-300 break-all">
                  {previewError || "请检查目标游戏 mods 目录是否已正确绑定且具备读写权限。"}
                </p>
              </div>
              <button
                type="button"
                onClick={() => setRetryNonce((n) => n + 1)}
                className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-medium"
              >
                <RefreshCw className="w-3.5 h-3.5" />
                重新比对
              </button>
            </div>
          ) : (
            <>
              <div className="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-1">
                <div className="font-semibold text-[var(--text-primary)]">
                  目标预设：{preview.presetName}
                </div>
                <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">
                  游戏目录：{preview.gameModsDir}
                </div>
              </div>

              {/* Stats Row */}
              <div className="grid grid-cols-3 gap-2.5 text-center">
                <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/25">
                  <div className="text-lg font-bold text-emerald-500 tabular-nums">
                    +{preview.toAdd.length}
                  </div>
                  <div className="text-[11px] text-[var(--text-secondary)]">将写入 / 启用</div>
                </div>
                <div className="p-3 rounded-xl bg-rose-500/10 border border-rose-500/25">
                  <div className="text-lg font-bold text-rose-500 tabular-nums">
                    -{preview.toRemove.length}
                  </div>
                  <div className="text-[11px] text-[var(--text-secondary)]">将移出目录</div>
                </div>
                <div className="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                  <div className="text-lg font-bold text-[var(--text-primary)] tabular-nums">
                    {preview.toKeep.length}
                  </div>
                  <div className="text-[11px] text-[var(--text-secondary)]">保持不变</div>
                </div>
              </div>

              {/* Untracked File Protection Notice */}
              {preview.untrackedFiles.length > 0 && (
                <div className="p-3 rounded-xl bg-sky-500/10 border border-sky-500/30 text-sky-600 dark:text-sky-300 space-y-1.5">
                  <div className="flex items-center gap-1.5 font-semibold">
                    <ShieldCheck className="w-4 h-4 shrink-0" />
                    自动防丢保护：发现 {preview.untrackedFiles.length} 个未收录的本地 .jar
                  </div>
                  <p className="text-[11px] opacity-90">
                    切换前系统将自动把它们收入中央模组库备份，绝不会丢失你的手动文件：
                  </p>
                  <div className="max-h-20 overflow-y-auto font-mono text-[11px] space-y-0.5 pl-1">
                    {preview.untrackedFiles.map((f) => (
                      <div key={f} className="truncate">
                        • {f}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {preview.toAdd.length > 0 && (
                <div className="space-y-1.5">
                  <div className="font-semibold text-emerald-500 flex items-center gap-1">
                    <PlusCircle className="w-3.5 h-3.5" />
                    即将写入 ({preview.toAdd.length})
                  </div>
                  <div className="max-h-28 overflow-y-auto rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] p-2 space-y-1 font-mono text-[11px]">
                    {preview.toAdd.map((f) => (
                      <div key={f.fileName} className="truncate text-[var(--text-primary)]">
                        + {f.fileName}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {preview.toRemove.length > 0 && (
                <div className="space-y-1.5">
                  <div className="font-semibold text-rose-500 flex items-center gap-1">
                    <MinusCircle className="w-3.5 h-3.5" />
                    即将从目录移出 ({preview.toRemove.length})
                  </div>
                  <div className="max-h-28 overflow-y-auto rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] p-2 space-y-1 font-mono text-[11px]">
                    {preview.toRemove.map((f) => (
                      <div key={f} className="truncate text-[var(--text-secondary)]">
                        - {f}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {preview.isInSync && (
                <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/25 text-emerald-500 flex items-center gap-2">
                  <CheckCircle2 className="w-4 h-4" />
                  游戏目录已与该预设完全一致，无需改动文件。
                </div>
              )}
            </>
          )}
        </div>

        <div className="shrink-0 px-5 py-3.5 border-t border-[var(--border-subtle)] flex items-center justify-end gap-2 bg-[var(--bg-elevated)]">
          <button
            type="button"
            onClick={onClose}
            className="px-3.5 py-2 rounded-xl text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
          >
            取消
          </button>
          <button
            type="button"
            disabled={loading || applying || !preview}
            onClick={() => void handleConfirm()}
            className="px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-50 transition-colors"
          >
            {applying ? "同步中..." : "立即应用切换"}
          </button>
        </div>
      </div>
    </div>
  );
}
