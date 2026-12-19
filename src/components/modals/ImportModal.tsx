import { CheckCircle2, FolderUp, Loader2, Package, Sparkles, X } from "lucide-react";
import { useState } from "react";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { ImportPreview } from "../../types";
import { formatBytes, getLoaderStyle } from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";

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
      aria-labelledby="import-modal-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !importing) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-lg">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon bg-sky-500/12 text-sky-500">
              <FolderUp className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <h2 id="import-modal-title" className="modal-title">
                <span className="truncate">导入预设分享包</span>
              </h2>
              <Tooltip content={preview.zipPath} side="bottom">
                <p className="modal-subtitle font-mono truncate">{preview.zipPath}</p>
              </Tooltip>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" className="modal-close" aria-label="关闭" onClick={onClose}>
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div className="modal-body space-y-4">
          <div className="field">
            <label htmlFor="import-preset-name" className="field-label">
              导入后的预设名称
            </label>
            <input
              id="import-preset-name"
              type="text"
              value={customName}
              onChange={(e) => setCustomName(e.target.value)}
              placeholder={preview.name}
              className="input"
            />
            <p className="field-hint">留空则沿用分享包中的原名称</p>
          </div>

          <div className="flex items-center gap-2 flex-wrap">
            {preview.mcVersion && (
              <span className="badge font-mono">MC {preview.mcVersion}</span>
            )}
            <span className={`badge ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}>
              {loaderStyle.label}
            </span>
            <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
              共 {preview.totalMods} 个模组（{preview.enabledMods} 启用）· {formatBytes(preview.totalSize)}
            </span>
          </div>

          {preview.description && (
            <p className="well p-3 leading-relaxed text-[var(--text-secondary)] whitespace-pre-line break-words">
              {preview.description}
            </p>
          )}

          {/* Dedup summary */}
          <div className="grid grid-cols-2 gap-2.5">
            <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/25 flex items-center gap-2.5">
              <Sparkles className="w-4 h-4 text-emerald-500 shrink-0" />
              <div className="min-w-0">
                <div className="font-semibold text-[var(--accent-text)] tabular-nums">
                  {preview.newToLibrary} 个新增
                </div>
                <div className="text-[11px] text-[var(--text-secondary)]">将解压入库</div>
              </div>
            </div>
            <div className="p-3 rounded-xl bg-sky-500/10 border border-sky-500/25 flex items-center gap-2.5">
              <CheckCircle2 className="w-4 h-4 text-sky-500 shrink-0" />
              <div className="min-w-0">
                <div className="font-semibold text-sky-600 dark:text-sky-400 tabular-nums">
                  {preview.alreadyInLibrary} 个复用
                </div>
                <div className="text-[11px] text-[var(--text-secondary)]">本地已有，秒级去重</div>
              </div>
            </div>
          </div>

          {/* Mod list preview */}
          <div className="space-y-1.5">
            <div className="flex items-center justify-between">
              <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                <Package className="w-3.5 h-3.5 text-[var(--text-muted)]" />
                包含模组列表
              </span>
              <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                {preview.mods.length} 项
              </span>
            </div>
            <div className="well max-h-48 overflow-y-auto divide-y divide-[var(--border-subtle)]">
              {preview.mods.length === 0 ? (
                <div className="py-6 text-center text-[11px] text-[var(--text-muted)]">
                  分享包中没有模组文件
                </div>
              ) : (
                preview.mods.map((m) => (
                  <div key={m.hash} className="px-3 py-2 flex items-center justify-between gap-2">
                    <div className="min-w-0 flex items-baseline gap-1.5">
                      <Tooltip content={m.name} delay={700}>
                        <span className="font-medium text-[var(--text-primary)] truncate">{m.name}</span>
                      </Tooltip>
                      <span className="font-mono text-[11px] text-[var(--text-muted)] truncate shrink-0 max-w-[40%]">
                        {m.version}
                      </span>
                    </div>
                    <span className={`badge shrink-0 ${m.enabled ? "badge-accent" : ""}`}>
                      {m.enabled ? "启用" : "禁用"}
                    </span>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>

        {/* Footer */}
        <div className="modal-footer">
          <button
            type="button"
            onClick={onClose}
            className="btn btn-ghost"
          >
            取消
          </button>
          <button
            type="button"
            disabled={importing}
            onClick={() => void handleImport()}
            className="btn btn-primary"
          >
            {importing ? <Loader2 className="animate-spin" /> : <FolderUp />}
            {importing ? "正在校验导入..." : "确认导入为新预设"}
          </button>
        </div>
      </div>
    </div>
  );
}
