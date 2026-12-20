import { AlertCircle, CheckCircle2, Info, Loader2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { useAppStore, type ToastItem } from "../store/useAppStore";

/** Must match the auto-dismiss timeout in useAppStore.pushToast. */
const TOAST_LIFETIME_MS = 4200;
const EXIT_MS = 180;

type RenderedToast = ToastItem & { leaving?: boolean };

const VARIANTS: Record<
  ToastItem["type"],
  { icon: typeof Info; tile: string; bar: string; label: string }
> = {
  success: {
    icon: CheckCircle2,
    tile: "bg-emerald-500/15 text-emerald-500",
    bar: "bg-emerald-500",
    label: "成功",
  },
  error: {
    icon: AlertCircle,
    tile: "bg-rose-500/15 text-rose-500",
    bar: "bg-rose-500",
    label: "错误",
  },
  info: {
    icon: Info,
    tile: "bg-sky-500/15 text-sky-500",
    bar: "bg-sky-500",
    label: "提示",
  },
};

export function ProgressToast() {
  const progress = useAppStore((s) => s.progress);
  const progressStartedAt = useAppStore((s) => s.progressStartedAt);
  const pendingModpackPreview = useAppStore((s) => s.pendingModpackPreview);
  const toasts = useAppStore((s) => s.toasts);
  const dismissToast = useAppStore((s) => s.dismissToast);
  const hasRunningGames = useAppStore((s) => s.runningGames.length > 0);
  const hasGameLogs = useAppStore((s) => s.gameLogs.length > 0);
  const showConsole = useAppStore((s) => s.showConsole);

  // Keep removed toasts mounted briefly so they can animate out.
  const [rendered, setRendered] = useState<RenderedToast[]>(toasts);
  const [nowTick, setNowTick] = useState<number>(() => Date.now());

  const hideProgressForModal =
    progress?.task === "install-modpack" && pendingModpackPreview !== null;
  const visibleProgress = hideProgressForModal ? null : progress;

  useEffect(() => {
    if (!visibleProgress) return;
    setNowTick(Date.now());
    const timer = window.setInterval(() => setNowTick(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [visibleProgress?.task]);

  useEffect(() => {
    setRendered((prev) => {
      const liveIds = new Set(toasts.map((t) => t.id));
      const next: RenderedToast[] = prev.map((t) =>
        liveIds.has(t.id) || t.leaving ? t : { ...t, leaving: true },
      );
      for (const t of toasts) {
        if (!prev.some((p) => p.id === t.id)) next.push(t);
      }
      return next;
    });
  }, [toasts]);

  const hasLeaving = rendered.some((t) => t.leaving);
  useEffect(() => {
    if (!hasLeaving) return;
    const timer = window.setTimeout(() => {
      setRendered((prev) => prev.filter((t) => !t.leaving));
    }, EXIT_MS);
    return () => window.clearTimeout(timer);
  }, [hasLeaving, rendered]);

  const hasConsoleBar = hasRunningGames || hasGameLogs;
  const bottomOffsetClass = !hasConsoleBar
    ? "bottom-4"
    : showConsole
      ? "bottom-[244px]"
      : "bottom-14";

  const hasTotal = Boolean(visibleProgress && visibleProgress.total > 0);
  const isPercentScaledTask =
    visibleProgress?.task === "market-download" ||
    visibleProgress?.task === "install-java" ||
    visibleProgress?.task === "install-version" ||
    visibleProgress?.task === "install-modpack" ||
    visibleProgress?.task === "export-modpack" ||
    (visibleProgress?.task === "launch-game" && visibleProgress.total === 100);
  const pct =
    visibleProgress && visibleProgress.total > 0
      ? Math.min(100, Math.round((visibleProgress.current / visibleProgress.total) * 100))
      : 0;
  const elapsedSecs =
    visibleProgress && progressStartedAt !== null
      ? Math.max(0, Math.floor((nowTick - progressStartedAt) / 1000))
      : 0;
  const elapsedText =
    elapsedSecs >= 60
      ? `${Math.floor(elapsedSecs / 60)}m ${String(elapsedSecs % 60).padStart(2, "0")}s`
      : `${elapsedSecs}s`;

  if (!visibleProgress && rendered.length === 0) return null;

  return (
    <div
      className={`fixed ${bottomOffsetClass} right-4 z-50 flex flex-col items-end gap-2 pointer-events-none w-[340px] max-w-[calc(100vw-2rem)] transition-[bottom] duration-200`}
    >
      {visibleProgress && (
        <div
          className="pointer-events-auto w-full rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-[var(--shadow-lg)] px-3.5 py-3 space-y-2 animate-toast-in"
        >
          <div className="flex items-center gap-2.5 text-xs">
            <span className="w-7 h-7 rounded-lg bg-emerald-500/15 text-emerald-500 grid place-items-center shrink-0">
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            </span>
            <div className="flex-1 min-w-0">
              <div className="font-medium text-[var(--text-primary)] truncate">
                {visibleProgress.label || "正在处理..."}
              </div>
              {visibleProgress.detail && visibleProgress.detail !== visibleProgress.label && (
                <div className="text-[10px] font-mono text-[var(--text-muted)] truncate mt-0.5">
                  {visibleProgress.detail}
                </div>
              )}
            </div>
            {hasTotal && (
              <span className="font-mono text-[11px] text-[var(--text-muted)] shrink-0 tabular-nums text-right">
                <span className="text-[var(--accent-text)] font-semibold">{pct}%</span>
                {!isPercentScaledTask && (
                  <>
                    <span className="mx-1 opacity-50">·</span>
                    {visibleProgress.current}/{visibleProgress.total}
                  </>
                )}
                {elapsedSecs >= 3 && (
                  <div className="text-[10px] text-[var(--text-muted)] opacity-80">
                    {elapsedText}
                  </div>
                )}
              </span>
            )}
          </div>
          <div
            className="h-1.5 rounded-full bg-[var(--bg-elevated)] overflow-hidden"
            role="progressbar"
            aria-label={visibleProgress.label || "正在处理"}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={hasTotal ? pct : undefined}
          >
            {hasTotal ? (
              <div
                className="relative h-full rounded-full bg-gradient-to-r from-emerald-500 to-teal-400 transition-[width] duration-200 ease-out overflow-hidden"
                style={{ width: `${pct}%` }}
              >
                {pct > 0 && pct < 100 && (
                  <div className="absolute inset-0 w-1/2 bg-gradient-to-r from-transparent via-white/30 to-transparent motion-safe:animate-[progressShimmer_1.6s_ease-in-out_infinite]" />
                )}
              </div>
            ) : (
              <div className="h-full w-2/5 rounded-full bg-gradient-to-r from-emerald-500/0 via-emerald-500 to-emerald-500/0 motion-safe:animate-[progressIndeterminate_1.2s_ease-in-out_infinite]" />
            )}
          </div>
        </div>
      )}

      {rendered.map((t) => {
        const v = VARIANTS[t.type] ?? VARIANTS.info;
        const Icon = v.icon;
        return (
          <div
            key={t.id}
            role={t.type === "error" ? "alert" : "status"}
            aria-live={t.type === "error" ? "assertive" : "polite"}
            className={`pointer-events-auto relative w-full flex items-start gap-2.5 pl-3 pr-2 py-2.5 rounded-xl border border-[var(--border-strong)] bg-[var(--bg-surface)] shadow-[var(--shadow-lg)] text-xs overflow-hidden ${
              t.leaving ? "animate-toast-out" : "animate-toast-in"
            }`}
          >
            <span
              className={`w-6 h-6 rounded-lg grid place-items-center shrink-0 ${v.tile}`}
              aria-hidden="true"
            >
              <Icon className="w-3.5 h-3.5" />
            </span>
            <span className="sr-only">{v.label}：</span>
            <div className="flex-1 min-w-0 py-0.5 space-y-1.5">
              <div className="leading-5 text-[var(--text-primary)] break-words">{t.message}</div>
              {t.action && (
                <div>
                  <button
                    type="button"
                    onClick={() => {
                      t.action?.onClick();
                      dismissToast(t.id);
                    }}
                    className="text-[11px] font-semibold text-[var(--accent-text)] hover:underline cursor-pointer"
                  >
                    {t.action.label} →
                  </button>
                </div>
              )}
            </div>
            <button
              type="button"
              aria-label="关闭通知"
              onClick={() => dismissToast(t.id)}
              className="btn-icon btn-icon-sm -my-0.5"
            >
              <X />
            </button>
            {!t.leaving && (
              <span
                aria-hidden="true"
                className={`absolute left-0 bottom-0 h-0.5 w-full origin-left opacity-60 ${v.bar}`}
                style={{
                  animation: `toastCountdown ${t.durationMs ?? TOAST_LIFETIME_MS}ms linear both`,
                }}
              />
            )}
          </div>
        );
      })}
    </div>
  );
}
