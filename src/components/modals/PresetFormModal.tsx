import { X } from "lucide-react";
import { useState } from "react";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import type { CreatePresetInput, PresetSummary } from "../../types";
import { PRESET_ACCENT_COLORS } from "../../utils/format";

interface PresetFormModalProps {
  initial?: PresetSummary | null;
  onClose: () => void;
  onSubmit: (data: CreatePresetInput) => Promise<boolean>;
}

const QUICK_MC_VERSIONS = ["1.21.4", "1.21.1", "1.20.4", "1.20.1", "1.19.2", "1.12.2"];
const LOADERS = [
  { id: "fabric", label: "Fabric" },
  { id: "neoforge", label: "NeoForge" },
  { id: "forge", label: "Forge" },
  { id: "quilt", label: "Quilt" },
  { id: "mixed", label: "混合/通用" },
];

export function PresetFormModal({ initial, onClose, onSubmit }: PresetFormModalProps) {
  const [name, setName] = useState(initial?.name ?? "");
  const [mcVersion, setMcVersion] = useState(initial?.mcVersion ?? "1.21.1");
  const [loader, setLoader] = useState(initial?.loader ?? "fabric");
  const [description, setDescription] = useState(initial?.description ?? "");
  const [accentColor, setAccentColor] = useState(initial?.accentColor ?? PRESET_ACCENT_COLORS[0]);
  const [submitting, setSubmitting] = useState(false);

  useEscapeKey(onClose, submitting);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    setSubmitting(true);
    try {
      const ok = await onSubmit({
        name: name.trim(),
        mcVersion: mcVersion.trim(),
        loader,
        description: description.trim(),
        accentColor,
      });
      if (ok) onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !submitting) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/50 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <form
        onSubmit={handleSubmit}
        className="w-full max-w-md max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in"
      >
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between">
          <h2 className="text-sm font-bold text-[var(--text-primary)]">
            {initial ? "编辑预设信息" : "新建模组预设"}
          </h2>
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
            <label className="font-medium text-[var(--text-secondary)]">预设名称 *</label>
            <input
              type="text"
              required
              autoFocus
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如：1.21.1 原版光影优化 / 科技空岛整合"
              className="w-full px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500"
            />
          </div>

          <div className="space-y-1.5">
            <label className="font-medium text-[var(--text-secondary)]">Minecraft 版本</label>
            <input
              type="text"
              value={mcVersion}
              onChange={(e) => setMcVersion(e.target.value)}
              placeholder="例如：1.21.1"
              className="w-full px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-mono focus:outline-none focus:border-emerald-500"
            />
            <div className="flex flex-wrap gap-1.5 pt-0.5">
              {QUICK_MC_VERSIONS.map((v) => (
                <button
                  key={v}
                  type="button"
                  onClick={() => setMcVersion(v)}
                  className={`px-2 py-0.5 rounded-md font-mono text-[11px] border transition-colors ${
                    mcVersion === v
                      ? "bg-emerald-500/15 border-emerald-500/40 text-emerald-500"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {v}
                </button>
              ))}
            </div>
          </div>

          <div className="space-y-1.5">
            <label className="font-medium text-[var(--text-secondary)]">模组加载器</label>
            <div className="grid grid-cols-5 gap-1.5">
              {LOADERS.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  onClick={() => setLoader(l.id)}
                  className={`py-1.5 rounded-xl font-medium border transition-colors ${
                    loader === l.id
                      ? "bg-emerald-500 text-white border-emerald-500"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {l.label}
                </button>
              ))}
            </div>
          </div>

          <div className="space-y-1.5">
            <label className="font-medium text-[var(--text-secondary)]">标识色</label>
            <div className="flex items-center gap-2">
              {PRESET_ACCENT_COLORS.map((color) => (
                <button
                  key={color}
                  type="button"
                  onClick={() => setAccentColor(color)}
                  className={`w-6 h-6 rounded-full transition-transform ${
                    accentColor === color
                      ? "scale-115 ring-2 ring-offset-2 ring-offset-[var(--bg-surface)] ring-emerald-500"
                      : ""
                  }`}
                  style={{ backgroundColor: color }}
                />
              ))}
            </div>
          </div>

          <div className="space-y-1.5">
            <label className="font-medium text-[var(--text-secondary)]">预设简介</label>
            <textarea
              rows={2}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="备注这套预设的用途、光影推荐或服务器地址..."
              className="w-full px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500 resize-none"
            />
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
            type="submit"
            disabled={submitting || !name.trim()}
            className="px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-50 transition-colors"
          >
            {submitting ? "保存中..." : initial ? "保存修改" : "创建预设"}
          </button>
        </div>
      </form>
    </div>
  );
}
