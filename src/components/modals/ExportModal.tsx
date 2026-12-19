import { AlertTriangle, Check, Copy, Download, FileText, Loader2, Package, Share2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { PresetSummary } from "../../types";
import { formatBytes } from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";

interface ExportModalProps {
  preset: PresetSummary;
  onClose: () => void;
}

export function ExportModal({ preset, onClose }: ExportModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);

  const [tab, setTab] = useState<"zip" | "text">("zip");
  const [includeDisabled, setIncludeDisabled] = useState(true);
  const [exporting, setExporting] = useState(false);

  useEscapeKey(onClose, exporting);

  const [textFormat, setTextFormat] = useState<"markdown" | "text">("markdown");
  const [previewText, setPreviewText] = useState("");
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (tab !== "text") return;
    let cancelled = false;
    api
      .exportPresetText(preset.id, textFormat)
      .then((text) => {
        if (!cancelled) setPreviewText(text);
      })
      .catch((e) => {
        if (!cancelled) setPreviewText(`生成失败: ${String(e)}`);
      });
    return () => {
      cancelled = true;
    };
  }, [tab, textFormat, preset.id]);

  const handleExportZip = async () => {
    const outPath = await api.pickExportZipPath(preset.name);
    if (!outPath) return;
    setExporting(true);
    try {
      const res = await api.exportPresetZip(preset.id, outPath, includeDisabled);
      setProgress(null);
      pushToast(
        "success",
        `已导出完整分享包（${res.modCount} 个模组，${formatBytes(res.totalBytes)}，耗时 ${res.elapsedMs}ms）`,
      );
      onClose();
    } catch (e) {
      setProgress(null);
      pushToast("error", `导出失败: ${String(e)}`);
    } finally {
      setExporting(false);
    }
  };

  const handleCopyText = () => {
    navigator.clipboard
      .writeText(previewText)
      .then(() => {
        setCopied(true);
        pushToast("success", "已复制模组清单到剪贴板");
        if (copyTimerRef.current !== null) {
          window.clearTimeout(copyTimerRef.current);
        }
        copyTimerRef.current = window.setTimeout(() => {
          setCopied(false);
          copyTimerRef.current = null;
        }, 1800);
      })
      .catch((e) => {
        pushToast("error", `复制失败: ${String(e)}`);
      });
  };

  const tabBtnClass = (active: boolean) =>
    `flex items-center justify-center gap-1.5 min-w-0 px-2 py-2 rounded-lg font-medium transition-colors ${
      active
        ? "bg-[var(--bg-surface)] text-[var(--accent-text)] shadow-xs"
        : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
    }`;

  const formatBtnClass = (active: boolean) =>
    `px-2.5 py-1 rounded-lg text-[11px] font-medium border transition-colors ${
      active
        ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)]"
        : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
    }`;

  const disabledCount = preset.totalMods - preset.enabledMods;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="export-modal-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !exporting) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-lg">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Share2 className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <h2 id="export-modal-title" className="modal-title">
                <span className="truncate">导出与分享 · {preset.name}</span>
              </h2>
              <p className="modal-subtitle">
                打包完整预设发给好友，或一键复制文本模组清单
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" className="modal-close" aria-label="关闭" onClick={onClose}>
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Tabs */}
        <div className="shrink-0 px-5 pt-4">
          <div
            role="tablist"
            aria-label="导出方式"
            className="grid grid-cols-2 gap-1 p-1 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs"
          >
            <button
              type="button"
              role="tab"
              aria-selected={tab === "zip"}
              onClick={() => setTab("zip")}
              className={tabBtnClass(tab === "zip")}
            >
              <Package className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">完整预设包 (.mcpreset.zip)</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "text"}
              onClick={() => setTab("text")}
              className={tabBtnClass(tab === "text")}
            >
              <FileText className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">文本 / Markdown 清单</span>
            </button>
          </div>
        </div>

        {/* Body */}
        <div role="tabpanel" className="modal-body">
          {tab === "zip" ? (
            <div className="space-y-3">
              <div className="well p-3.5 space-y-2 leading-relaxed text-[var(--text-secondary)]">
                <div className="font-semibold text-[var(--text-primary)]">分享包包含内容</div>
                <ul className="space-y-1.5">
                  <li className="flex gap-2">
                    <code className="shrink-0 h-fit px-1.5 py-px rounded bg-emerald-500/12 text-[var(--accent-text)] font-mono text-[11px]">
                      mods/*.jar
                    </code>
                    <span>预设中的全部模组实体文件（零重压缩极速流式打包）</span>
                  </li>
                  <li className="flex gap-2">
                    <code className="shrink-0 h-fit px-1.5 py-px rounded bg-sky-500/12 text-sky-600 dark:text-sky-400 font-mono text-[11px]">
                      manifest.json
                    </code>
                    <span>预设元数据、启用状态与 SHA-256 校验值（支持好友拖入 CraftShelf 一键还原）</span>
                  </li>
                  <li className="flex gap-2">
                    <code className="shrink-0 h-fit px-1.5 py-px rounded bg-amber-500/12 text-amber-600 dark:text-amber-400 font-mono text-[11px]">
                      README.txt
                    </code>
                    <span>中文使用说明与完整清单（即使好友没装本工具，也能直接解压游玩）</span>
                  </li>
                </ul>
              </div>

              <label className="well flex items-center justify-between gap-3 p-3 hover:border-[var(--border-strong)] transition-colors cursor-pointer">
                <div className="min-w-0">
                  <div className="font-medium text-[var(--text-primary)]">同时打包当前已禁用的模组</div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-muted)] tabular-nums">
                    当前共 {preset.totalMods} 个模组（其中 {preset.enabledMods} 个启用，{disabledCount} 个禁用）
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={includeDisabled}
                  onChange={(e) => setIncludeDisabled(e.target.checked)}
                  className="w-4 h-4 shrink-0 accent-emerald-500"
                />
              </label>

              {preset.totalMods === 0 && (
                <div className="callout callout-warning">
                  <AlertTriangle />
                  <span>当前预设还没有任何模组，暂无可导出的内容。</span>
                </div>
              )}
            </div>
          ) : (
            <div className="space-y-3">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-[var(--text-primary)]">清单格式</span>
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    aria-pressed={textFormat === "markdown"}
                    onClick={() => setTextFormat("markdown")}
                    className={formatBtnClass(textFormat === "markdown")}
                  >
                    Markdown 表格
                  </button>
                  <button
                    type="button"
                    aria-pressed={textFormat === "text"}
                    onClick={() => setTextFormat("text")}
                    className={formatBtnClass(textFormat === "text")}
                  >
                    纯文本清单
                  </button>
                </div>
              </div>

              <textarea
                readOnly
                value={previewText}
                rows={12}
                placeholder="正在生成清单..."
                aria-label="模组清单预览"
                className="input p-3 font-mono text-[11px] leading-relaxed"
              />
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="modal-footer">
          <button type="button" onClick={onClose} disabled={exporting} className="btn btn-ghost">
            关闭
          </button>
          {tab === "zip" ? (
            <button
              type="button"
              disabled={exporting || preset.totalMods === 0}
              onClick={() => void handleExportZip()}
              className="btn btn-primary"
            >
              {exporting ? <Loader2 className="animate-spin" /> : <Download />}
              {exporting ? "正在流式打包..." : "选择保存位置并导出"}
            </button>
          ) : (
            <button
              type="button"
              onClick={handleCopyText}
              className="btn btn-primary"
            >
              {copied ? <Check /> : <Copy />}
              {copied ? "已复制" : "一键复制"}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
