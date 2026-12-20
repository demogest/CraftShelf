import { ClipboardCopy, FileDown, FileWarning, X } from "lucide-react";
import { useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import type { CrashAnalysisReport } from "../../types";

interface CrashReportModalProps {
  report: CrashAnalysisReport;
  onClose: () => void;
}

const confidenceBadges = {
  high: ["高", "bg-emerald-500/15 text-emerald-700 dark:text-emerald-400"],
  medium: ["中", "bg-amber-500/15 text-amber-700 dark:text-amber-400"],
  low: ["低", "bg-[var(--bg-surface)] text-[var(--text-secondary)]"],
};

export function CrashReportModal({ report, onClose }: CrashReportModalProps) {
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [level, badge] = confidenceBadges[report.confidence];
  useEscapeKey(onClose, busy);

  async function share(action: "copy" | "save") {
    setBusy(true);
    setStatus("");
    try {
      if (action === "copy") {
        await navigator.clipboard.writeText(report.sanitizedMarkdown);
        setStatus("已复制脱敏报告");
      } else {
        const path = await api.pickCrashReportPath();
        if (!path) return;
        await api.exportSanitizedCrashReport(report, path);
        setStatus("报告已保存");
      }
    } catch {
      setStatus(action === "copy" ? "复制失败，请在预览中手动复制。" : "保存失败，请检查文件路径和写入权限。");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="crash-report-title"
      className="modal-backdrop"
      onClick={(event) => {
        if (!busy && event.target === event.currentTarget) onClose();
      }}
    >
      <div className="modal-panel max-w-2xl">
        <div className="modal-header">
          <div className="flex min-w-0 items-center gap-3">
            <div className="modal-icon !bg-amber-500/15 !text-amber-500"><FileWarning /></div>
            <div className="min-w-0">
              <h2 id="crash-report-title" className="modal-title">游戏崩溃诊断</h2>
              <p className="modal-subtitle truncate">{report.versionId || "本次启动"} · 本地分析</p>
            </div>
          </div>
          <button type="button" autoFocus aria-label="关闭" className="modal-close" disabled={busy} onClick={onClose}>
            <X />
          </button>
        </div>

        <div className="modal-body space-y-4 text-[var(--text-primary)]">
          <section className="space-y-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-sm font-semibold">{report.title}</h3>
              <span className={`rounded-full px-2 py-0.5 text-xs font-medium ${badge}`}>{level}可信度</span>
            </div>
            <p className="text-[var(--text-secondary)]">{report.summary}</p>
            {report.suspectMods.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[var(--text-muted)]">嫌疑模组</span>
                {report.suspectMods.map((mod) => (
                  <code key={mod} className="break-all rounded-md border border-[var(--accent-border)] px-2 text-[var(--accent-text)]">
                    {mod}
                  </code>
                ))}
              </div>
            )}
          </section>

          {report.evidenceLines.length > 0 && (
            <section className="space-y-2">
              <h3 className="font-semibold">关键证据</h3>
              {report.evidenceLines.map((line) => (
                <code key={line} className="block select-text whitespace-pre-wrap break-all rounded-r-md border-l-2 border-amber-500 bg-amber-500/10 px-3 py-1.5">
                  {line}
                </code>
              ))}
            </section>
          )}

          <section className="space-y-2">
            <h3 className="font-semibold">修复建议</h3>
            <ol className="list-decimal space-y-1 pl-5 text-[var(--text-secondary)] marker:text-[var(--accent-text)]">
              {report.suggestions.map((item) => <li key={item}>{item}</li>)}
            </ol>
          </section>

          <details className="rounded-xl border border-[var(--border-subtle)] p-3">
            <summary className="cursor-pointer font-medium">脱敏诊断报告预览 · Markdown</summary>
            <pre className="mt-2 max-h-56 select-text overflow-y-auto whitespace-pre-wrap break-all text-[var(--text-secondary)]">
              {report.sanitizedMarkdown}
            </pre>
          </details>
          <p role="status" className="text-[var(--text-muted)]">
            {status || "分享前请检查预览，确认没有需要保密的内容。"}
          </p>
        </div>

        <div className="modal-footer">
          <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void share("save")}>
            <FileDown /> 保存为文件
          </button>
          <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void share("copy")}>
            <ClipboardCopy /> 一键复制脱敏报告
          </button>
        </div>
      </div>
    </div>
  );
}
