import { AlertCircle, CheckCircle2, Info, Loader2, X } from "lucide-react";
import { useAppStore } from "../store/useAppStore";

export function ProgressToast() {
  const progress = useAppStore((s) => s.progress);
  const toasts = useAppStore((s) => s.toasts);
  const dismissToast = useAppStore((s) => s.dismissToast);
  const hasRunningGames = useAppStore((s) => s.runningGames.length > 0);
  const hasGameLogs = useAppStore((s) => s.gameLogs.length > 0);
  const showConsole = useAppStore((s) => s.showConsole);

  const hasConsoleBar = hasRunningGames || hasGameLogs;
  const bottomOffsetClass = !hasConsoleBar
    ? "bottom-4"
    : showConsole
      ? "bottom-[244px]"
      : "bottom-14";

  const pct =
    progress && progress.total > 0
      ? Math.min(100, Math.round((progress.current / progress.total) * 100))
      : 0;

  if (!progress && toasts.length === 0) return null;

  return (
    <div
      className={`fixed ${bottomOffsetClass} right-4 z-50 flex flex-col items-end gap-2 pointer-events-none max-w-sm transition-[bottom] duration-200`}
    >
      {progress && (
        <div className="pointer-events-auto w-80 rounded-2xl bg-[var(--bg-surface)] border border-emerald-500/40 shadow-xl p-3.5 space-y-2 animate-fade-in">
          <div className="flex items-center justify-between gap-2 text-xs">
            <span className="flex items-center gap-2 font-medium text-[var(--text-primary)] truncate">
              <Loader2 className="w-3.5 h-3.5 animate-spin text-emerald-500 shrink-0" />
              <span className="truncate">{progress.label || "正在处理..."}</span>
            </span>
            <span className="font-mono text-[11px] text-emerald-600 dark:text-emerald-400 shrink-0 tabular-nums">
              {progress.current}/{progress.total}
            </span>
          </div>
          <div className="h-1.5 rounded-full bg-[var(--bg-elevated)] overflow-hidden">
            <div
              className="h-full bg-emerald-500 transition-all duration-150"
              style={{ width: `${pct}%` }}
            />
          </div>
        </div>
      )}

      {toasts.map((t) => (
        <div
          key={t.id}
          role="status"
          aria-live={t.type === "error" ? "assertive" : "polite"}
          className={`pointer-events-auto flex items-start gap-2.5 px-3.5 py-2.5 rounded-xl border shadow-lg text-xs max-w-sm animate-fade-in bg-[var(--bg-surface)] ${
            t.type === "success"
              ? "border-emerald-500/45 text-[var(--text-primary)]"
              : t.type === "error"
                ? "border-rose-500/45 text-rose-600 dark:text-rose-300"
                : "border-[var(--border-strong)] text-[var(--text-primary)]"
          }`}
        >
          {t.type === "success" ? (
            <CheckCircle2 className="w-4 h-4 text-emerald-500 shrink-0 mt-0.5" />
          ) : t.type === "error" ? (
            <AlertCircle className="w-4 h-4 text-rose-500 shrink-0 mt-0.5" />
          ) : (
            <Info className="w-4 h-4 text-sky-500 shrink-0 mt-0.5" />
          )}
          <span className="flex-1 leading-relaxed break-words">{t.message}</span>
          <button
            type="button"
            aria-label="关闭通知"
            onClick={() => dismissToast(t.id)}
            className="text-[var(--text-muted)] hover:text-[var(--text-primary)] shrink-0 rounded p-0.5"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
