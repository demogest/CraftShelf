import { Check, Copy, Download, FileText, Package, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { PresetSummary } from "../../types";
import { formatBytes } from "../../utils/format";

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

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !exporting) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/50 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-lg max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between">
          <div>
            <h2 className="text-sm font-bold text-[var(--text-primary)]">
              导出与分享 · {preset.name}
            </h2>
            <p className="text-[11px] text-[var(--text-muted)] mt-0.5">
              打包完整预设发给好友，或一键复制文本模组清单
            </p>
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

        {/* Tabs */}
        <div className="shrink-0 px-5 pt-4">
          <div className="grid grid-cols-2 p-1 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs">
            <button
              type="button"
              onClick={() => setTab("zip")}
              className={`flex items-center justify-center gap-1.5 py-2 rounded-lg font-medium transition-colors ${
                tab === "zip"
                  ? "bg-[var(--bg-surface)] text-emerald-500 shadow-xs"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <Package className="w-3.5 h-3.5" />
              完整预设包 (.mcpreset.zip)
            </button>
            <button
              type="button"
              onClick={() => setTab("text")}
              className={`flex items-center justify-center gap-1.5 py-2 rounded-lg font-medium transition-colors ${
                tab === "text"
                  ? "bg-[var(--bg-surface)] text-emerald-500 shadow-xs"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <FileText className="w-3.5 h-3.5" />
              文本 / Markdown 清单
            </button>
          </div>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto p-5 text-xs">
          {tab === "zip" ? (
            <div className="space-y-4">
              <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2 leading-relaxed text-[var(--text-secondary)]">
                <div className="font-semibold text-[var(--text-primary)]">分享包包含内容：</div>
                <ul className="list-disc pl-4 space-y-1">
                  <li>
                    <code className="text-emerald-500">mods/*.jar</code> — 预设中的全部模组实体文件（零重压缩极速流式打包）
                  </li>
                  <li>
                    <code className="text-sky-500">manifest.json</code> — 预设元数据、启用状态与 SHA-256 校验值（支持好友拖入 CraftShelf 一键还原）
                  </li>
                  <li>
                    <code className="text-amber-500">README.txt</code> — 中文使用说明与完整清单（即使好友没装本工具，也能直接解压游玩）
                  </li>
                </ul>
              </div>

              <label className="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] cursor-pointer">
                <div>
                  <div className="font-medium text-[var(--text-primary)]">
                    同时打包当前已禁用的模组
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)]">
                    当前共 {preset.totalMods} 个模组（其中 {preset.enabledMods} 个启用，
                    {preset.totalMods - preset.enabledMods} 个禁用）
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={includeDisabled}
                  onChange={(e) => setIncludeDisabled(e.target.checked)}
                  className="w-4 h-4 accent-emerald-500"
                />
              </label>

              <button
                type="button"
                disabled={exporting || preset.totalMods === 0}
                onClick={() => void handleExportZip()}
                className="w-full py-2.5 rounded-xl font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-md shadow-emerald-500/20 disabled:opacity-50 flex items-center justify-center gap-2 transition-colors"
              >
                <Download className="w-4 h-4" />
                {exporting ? "正在流式打包..." : "选择保存位置并导出完整预设包"}
              </button>
            </div>
          ) : (
            <div className="space-y-3">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => setTextFormat("markdown")}
                    className={`px-2.5 py-1 rounded-lg font-medium border ${
                      textFormat === "markdown"
                        ? "bg-emerald-500/15 border-emerald-500/40 text-emerald-500"
                        : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)]"
                    }`}
                  >
                    Markdown 表格
                  </button>
                  <button
                    type="button"
                    onClick={() => setTextFormat("text")}
                    className={`px-2.5 py-1 rounded-lg font-medium border ${
                      textFormat === "text"
                        ? "bg-emerald-500/15 border-emerald-500/40 text-emerald-500"
                        : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)]"
                    }`}
                  >
                    纯文本清单
                  </button>
                </div>

                <button
                  type="button"
                  onClick={handleCopyText}
                  className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg font-medium bg-emerald-500 hover:bg-emerald-400 text-white"
                >
                  {copied ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                  {copied ? "已复制" : "一键复制"}
                </button>
              </div>

              <textarea
                readOnly
                value={previewText}
                rows={11}
                className="w-full p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[11px] text-[var(--text-primary)] resize-none focus:outline-none"
              />
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
