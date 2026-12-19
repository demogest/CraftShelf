import { FolderPlus, Loader2, PencilLine, X } from "lucide-react";
import { useState } from "react";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import type { CreatePresetInput, PresetSummary } from "../../types";
import { PRESET_ACCENT_COLORS } from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";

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
      aria-labelledby="preset-form-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !submitting) onClose();
      }}
      className="modal-backdrop"
    >
      <form onSubmit={handleSubmit} className="modal-panel">
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">{initial ? <PencilLine /> : <FolderPlus />}</div>
            <div className="min-w-0">
              <h2 id="preset-form-title" className="modal-title">
                <span className="truncate">{initial ? "编辑预设信息" : "新建模组预设"}</span>
              </h2>
              <p className="modal-subtitle">
                {initial
                  ? "修改名称、版本与标识色，不会影响已收录的模组"
                  : "为一套模组组合命名，并指定目标游戏版本与加载器"}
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
          <div className="field">
            <label htmlFor="preset-name" className="field-label">
              预设名称 <span className="text-rose-500">*</span>
            </label>
            <input
              id="preset-name"
              type="text"
              required
              autoFocus
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如：1.21.1 原版光影优化 / 科技空岛整合"
              className="input"
            />
          </div>

          <div className="field">
            <label htmlFor="preset-mc-version" className="field-label">
              Minecraft 版本
            </label>
            <input
              id="preset-mc-version"
              type="text"
              value={mcVersion}
              onChange={(e) => setMcVersion(e.target.value)}
              placeholder="例如：1.21.1"
              className="input font-mono"
            />
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="field-hint mr-0.5">常用：</span>
              {QUICK_MC_VERSIONS.map((v) => (
                <button
                  key={v}
                  type="button"
                  onClick={() => setMcVersion(v)}
                  aria-pressed={mcVersion === v}
                  className={`h-6 px-2 rounded-md font-mono text-[11px] border transition-colors ${
                    mcVersion === v
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)]"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  {v}
                </button>
              ))}
            </div>
          </div>

          <div className="field">
            <span id="preset-loader-label" className="field-label">
              模组加载器
            </span>
            <div role="group" aria-labelledby="preset-loader-label" className="grid grid-cols-5 gap-1.5">
              {LOADERS.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  onClick={() => setLoader(l.id)}
                  aria-pressed={loader === l.id}
                  className={`h-8 px-1 rounded-xl text-xs font-medium border truncate transition-colors ${
                    loader === l.id
                      ? "bg-[var(--accent)] text-white border-[var(--accent)] shadow-sm"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  {l.label}
                </button>
              ))}
            </div>
          </div>

          <div className="field">
            <span id="preset-accent-label" className="field-label">
              标识色
            </span>
            <div
              role="group"
              aria-labelledby="preset-accent-label"
              className="flex flex-wrap items-center gap-2.5 py-0.5"
            >
              {PRESET_ACCENT_COLORS.map((color) => (
                <button
                  key={color}
                  type="button"
                  onClick={() => setAccentColor(color)}
                  aria-label={`标识色 ${color}`}
                  aria-pressed={accentColor === color}
                  className={`w-6 h-6 rounded-full border border-black/10 transition-transform ${
                    accentColor === color
                      ? "scale-110 ring-2 ring-offset-2 ring-offset-[var(--bg-surface)] ring-[var(--accent)]"
                      : "hover:scale-110"
                  }`}
                  style={{ backgroundColor: color }}
                />
              ))}
            </div>
            <span className="field-hint">用于侧边栏与预设头部的色彩标记，便于快速区分。</span>
          </div>

          <div className="field">
            <label htmlFor="preset-description" className="field-label flex items-baseline justify-between">
              预设简介
              <span className="field-hint">选填</span>
            </label>
            <textarea
              id="preset-description"
              rows={3}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="备注这套预设的用途、光影推荐或服务器地址..."
              className="input"
            />
          </div>
        </div>

        <div className="modal-footer">
          <button type="button" onClick={onClose} className="btn btn-ghost">
            取消
          </button>
          <Tooltip content={!name.trim() ? "请先填写预设名称" : null}>
            <span className="inline-flex">
              <button type="submit" disabled={submitting || !name.trim()} className="btn btn-primary">
                {submitting && <Loader2 className="animate-spin" />}
                {submitting ? "保存中..." : initial ? "保存修改" : "创建预设"}
              </button>
            </span>
          </Tooltip>
        </div>
      </form>
    </div>
  );
}
