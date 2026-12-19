import {
  AlertTriangle,
  ArrowLeftRight,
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
import { Tooltip } from "../ui/Tooltip";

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
      aria-labelledby="switch-confirm-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !applying) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-lg">
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <ArrowLeftRight />
            </div>
            <div className="min-w-0">
              <h2 id="switch-confirm-title" className="modal-title">
                <span className="truncate">切换预设 · 同步差异预览</span>
              </h2>
              <p className="modal-subtitle">
                确认后将按下列差异改写游戏 mods 目录，模组文件始终保留在中央仓库
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" aria-label="关闭" onClick={onClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        <div className="modal-body space-y-4">
          {loading ? (
            <div className="empty-state py-12" role="status">
              <Loader2 className="w-6 h-6 animate-spin text-[var(--accent)]" />
              <span>正在比对游戏 mods 目录文件哈希...</span>
            </div>
          ) : !preview ? (
            <div className="empty-state py-8" role="alert">
              <div className="empty-state-icon bg-rose-500/10 border-rose-500/25 text-[var(--danger)]">
                <AlertTriangle />
              </div>
              <div className="empty-state-title">无法生成同步差异预览</div>
              <p className="max-w-sm text-[11px] leading-relaxed text-[var(--danger)] break-all">
                {previewError || "请检查目标游戏 mods 目录是否已正确绑定且具备读写权限。"}
              </p>
              <button
                type="button"
                onClick={() => setRetryNonce((n) => n + 1)}
                className="btn btn-secondary mt-1"
              >
                <RefreshCw />
                重新比对
              </button>
            </div>
          ) : (
            <>
              <div className="well p-3 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 items-baseline">
                <span className="text-[11px] text-[var(--text-muted)]">目标预设</span>
                <span className="font-semibold text-[var(--text-primary)] break-words min-w-0">
                  {preview.presetName}
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">游戏目录</span>
                <span className="font-mono text-[11px] text-[var(--text-secondary)] break-all">
                  {preview.gameModsDir}
                </span>
              </div>

              {/* Stats Row */}
              <div className="grid grid-cols-3 gap-2.5 text-center">
                <div className="p-3 rounded-xl bg-[var(--accent-soft)] border border-[var(--accent-border)]">
                  <div className="text-lg font-bold leading-tight text-[var(--accent-text)] tabular-nums">
                    +{preview.toAdd.length}
                  </div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-secondary)]">将写入 / 启用</div>
                </div>
                <div className="p-3 rounded-xl bg-rose-500/10 border border-rose-500/25">
                  <div className="text-lg font-bold leading-tight text-[var(--danger)] tabular-nums">
                    -{preview.toRemove.length}
                  </div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-secondary)]">将移出目录</div>
                </div>
                <div className="well p-3">
                  <div className="text-lg font-bold leading-tight text-[var(--text-primary)] tabular-nums">
                    {preview.toKeep.length}
                  </div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-secondary)]">保持不变</div>
                </div>
              </div>

              {/* Untracked File Protection Notice */}
              {preview.untrackedFiles.length > 0 && (
                <div className="callout callout-info">
                  <ShieldCheck />
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="font-semibold text-[var(--text-primary)]">
                      自动防丢保护：发现 {preview.untrackedFiles.length} 个未收录的本地 .jar
                    </div>
                    <p className="text-[11px] leading-relaxed">
                      切换前系统将自动把它们收入中央模组库备份，绝不会丢失你的手动文件：
                    </p>
                    <div className="max-h-20 overflow-y-auto font-mono text-[11px] leading-4 space-y-0.5 text-[var(--text-muted)]">
                      {preview.untrackedFiles.map((f) => (
                        <div key={f} className="truncate" title={f}>
                          • {f}
                        </div>
                      ))}
                    </div>
                  </div>
                </div>
              )}

              {preview.toAdd.length > 0 && (
                <div className="space-y-1.5">
                  <div className="font-semibold text-[var(--accent-text)] flex items-center gap-1.5">
                    <PlusCircle className="w-3.5 h-3.5" />
                    即将写入
                    <span className="badge badge-accent tabular-nums">{preview.toAdd.length}</span>
                  </div>
                  <div className="well max-h-28 overflow-y-auto px-3 py-2 space-y-1 font-mono text-[11px] leading-4">
                    {preview.toAdd.map((f) => (
                      <div key={f.fileName} className="truncate text-[var(--text-primary)]" title={f.fileName}>
                        <span className="text-[var(--accent-text)]">+</span> {f.fileName}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {preview.toRemove.length > 0 && (
                <div className="space-y-1.5">
                  <div className="font-semibold text-[var(--danger)] flex items-center gap-1.5">
                    <MinusCircle className="w-3.5 h-3.5" />
                    即将从目录移出
                    <span className="badge badge-danger tabular-nums">{preview.toRemove.length}</span>
                  </div>
                  <div className="well max-h-28 overflow-y-auto px-3 py-2 space-y-1 font-mono text-[11px] leading-4">
                    {preview.toRemove.map((f) => (
                      <div key={f} className="truncate text-[var(--text-secondary)]" title={f}>
                        <span className="text-[var(--danger)]">-</span> {f}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {preview.isInSync && (
                <div className="callout callout-success text-[var(--accent-text)]">
                  <CheckCircle2 />
                  <span>游戏目录已与该预设完全一致，无需改动文件。</span>
                </div>
              )}
            </>
          )}
        </div>

        <div className="modal-footer">
          <button type="button" onClick={onClose} className="btn btn-ghost">
            取消
          </button>
          <button
            type="button"
            disabled={loading || applying || !preview}
            onClick={() => void handleConfirm()}
            className="btn btn-primary"
          >
            {applying ? <Loader2 className="animate-spin" /> : <ArrowLeftRight />}
            {applying ? "同步中..." : "立即应用切换"}
          </button>
        </div>
      </div>
    </div>
  );
}
