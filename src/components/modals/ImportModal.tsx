import { CheckCircle2, FolderUp, Package, Sparkles, X } from "lucide-react";
import { useState } from "react";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { ImportPreview } from "../../types";
import { formatBytes, getLoaderStyle } from "../../utils/format";

interface ImportModalProps {
  preview: ImportPreview;
  onClose: () => void;
}

export function ImportModal({ preview, onClose }: ImportModalProps) {
  const confirmImportZip = useAppStore((s) => s.confirmImportZip);
  const [customName, setCustomName] = useState(preview.name);
  const [importing, setImporting] = useState(false);

  useEscapeKey(onClose, importing);

  const loaderStyle = getLoaderStyle(preview.loader);

  const handleImport = async () => {
    setImporting(true);
    try {
      await confirmImportZip(preview.zipPath, customName.trim() || null);
    } finally {
      setImporting(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !importing) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/50 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-lg max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between">
          <div className="flex items-center gap-2">
            <FolderUp className="w-4 h-4 text-sky-500" />
            <h2 className="text-sm font-bold text-[var(--text-primary)]">导入预设分享包</h2>
          </div>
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
          <div className="space-y-1.5">
            <label className="font-medium text-[var(--text-secondary)]">导入后的预设名称</label>
            <input
              type="text"
              value={customName}
              onChange={(e) => setCustomName(e.target.value)}
              className="w-full px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500"
            />
          </div>

          <div className="flex items-center gap-2 flex-wrap">
            {preview.mcVersion && (
              <span className="px-2 py-0.5 rounded-md font-mono bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)]">
                MC {preview.mcVersion}
              </span>
            )}
            <span
              className={`px-2 py-0.5 rounded-md font-medium border ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
            >
              {loaderStyle.label}
            </span>
            <span className="text-[var(--text-muted)]">
              共 {preview.totalMods} 个模组（{preview.enabledMods} 启用）· {formatBytes(preview.totalSize)}
            </span>
          </div>

          {preview.description && (
            <p className="p-3 rounded-xl bg-[var(--bg-elevated)] text-[var(--text-secondary)]">
              {preview.description}
            </p>
          )}

          {/* Dedup summary */}
          <div className="grid grid-cols-2 gap-2.5">
            <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/25 flex items-center gap-2.5">
              <Sparkles className="w-4 h-4 text-emerald-500 shrink-0" />
              <div>
                <div className="font-bold text-emerald-500">{preview.newToLibrary} 个新增</div>
                <div className="text-[11px] text-[var(--text-secondary)]">将解压入库</div>
              </div>
            </div>
            <div className="p-3 rounded-xl bg-sky-500/10 border border-sky-500/25 flex items-center gap-2.5">
              <CheckCircle2 className="w-4 h-4 text-sky-500 shrink-0" />
              <div>
                <div className="font-bold text-sky-500">{preview.alreadyInLibrary} 个复用</div>
                <div className="text-[11px] text-[var(--text-secondary)]">本地已有秒级去重</div>
              </div>
            </div>
          </div>

          {/* Mod list preview */}
          <div className="space-y-1.5">
            <div className="font-medium text-[var(--text-secondary)] flex items-center gap-1.5">
              <Package className="w-3.5 h-3.5" />
              包含模组列表
            </div>
            <div className="max-h-44 overflow-y-auto rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] divide-y divide-[var(--border-subtle)]">
              {preview.mods.map((m) => (
                <div key={m.hash} className="px-3 py-2 flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <span className="font-medium text-[var(--text-primary)]">{m.name}</span>
                    <span className="ml-1.5 font-mono text-[11px] text-[var(--text-muted)]">
                      {m.version}
                    </span>
                  </div>
                  <span
                    className={`text-[10px] px-1.5 py-0.5 rounded shrink-0 ${
                      m.enabled
                        ? "bg-emerald-500/15 text-emerald-500"
                        : "bg-slate-500/15 text-[var(--text-muted)]"
                    }`}
                  >
                    {m.enabled ? "启用" : "禁用"}
                  </span>
                </div>
              ))}
            </div>
          </div>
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
            disabled={importing}
            onClick={() => void handleImport()}
            className="px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-50 transition-colors"
          >
            {importing ? "正在校验导入..." : "确认导入为新预设"}
          </button>
        </div>
      </div>
    </div>
  );
}
