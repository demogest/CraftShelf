import { AlertCircle, CheckCircle2, Info, ListChecks, Loader2, Pause, X } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "../i18n/useTranslation";
import { useAppStore, type ToastItem } from "../store/useAppStore";
import { useTaskStore } from "../store/useTaskStore";
import type { ProgressEvent } from "../types";
import { isActiveTask, TaskActionButton, useTaskErrorToast } from "./TaskCenterDrawer";

/** Must match the auto-dismiss timeout in useAppStore.pushToast. */
const TOAST_LIFETIME_MS = 4200;
const EXIT_MS = 180;

type RenderedToast = ToastItem & { leaving?: boolean };

const VARIANTS: Record<
  ToastItem["type"],
  { icon: typeof Info; tile: string; bar: string }
> = {
  success: {
    icon: CheckCircle2,
    tile: "bg-emerald-500/15 text-emerald-500",
    bar: "bg-emerald-500",
  },
  error: {
    icon: AlertCircle,
    tile: "bg-rose-500/15 text-rose-500",
    bar: "bg-rose-500",
  },
  info: {
    icon: Info,
    tile: "bg-sky-500/15 text-sky-500",
    bar: "bg-sky-500",
  },
};

export function CancelInstallButton({ cancel }: { cancel: () => Promise<boolean> }) {
  const { t } = useTranslation();
  const [cancelling, setCancelling] = useState(false);
  const reportError = useTaskErrorToast();

  const requestCancel = async () => {
    if (cancelling) return;
    setCancelling(true);
    try {
      // Only the install promise can confirm cancellation and cleanup.
      if (!(await cancel())) setCancelling(false);
    } catch (error) {
      setCancelling(false);
      reportError(error);
    }
  };

  return (
    <button
      type="button"
      className="btn btn-danger-soft shrink-0"
      disabled={cancelling}
      onClick={() => void requestCancel()}
    >
      {cancelling ? <Loader2 className="animate-spin" /> : <X />}
      {cancelling ? t("taskCenter.cancelling") : t("taskCenter.cancel")}
    </button>
  );
}

type ProgressEntry = { event: ProgressEvent; startedAt: number };

// Subscribe synchronously so React batching cannot lose interleaved events.
// The undefined key represents the original single-progress slot.
function useProgressEntries() {
  const [entries, setEntries] = useState(new Map<string | undefined, ProgressEntry>());
  useEffect(() => {
    const active = new Map<string | undefined, ProgressEntry>();
    const timers = new Map<string | undefined, number>();
    const update = (event: ProgressEvent | null, startedAt: number | null) => {
      const key = event?.taskId;
      window.clearTimeout(timers.get(key));
      timers.delete(key);
      // Task snapshots own live cards. Keep short-lived legacy failure notices.
      const tracked = key && useTaskStore.getState().tasks[key];
      const terminalNotice = event?.status === "failed" || event?.status === "cancelled";
      if (!event || event.status === "completed" || (tracked && !terminalNotice)) {
        if (!active.has(key)) return;
        active.delete(key);
      } else {
        const previous = active.get(key);
        active.set(key, {
          event,
          startedAt: previous?.event.task === event.task
            ? previous.startedAt
            : key ? Date.now() : startedAt ?? Date.now(),
        });
        const reachedTotal = key && !event.status && event.total > 0 && event.current >= event.total;
        if (reachedTotal || terminalNotice) {
          timers.set(key, window.setTimeout(() => {
            active.delete(key);
            timers.delete(key);
            setEntries(new Map(active));
          }, TOAST_LIFETIME_MS));
        }
      }
      setEntries(new Map(active));
    };
    const initial = useAppStore.getState();
    update(initial.progress, initial.progressStartedAt);
    const unsubscribe = useAppStore.subscribe((state, previous) => {
      if (state.progress !== previous.progress) update(state.progress, state.progressStartedAt);
    });
    return () => {
      unsubscribe();
      timers.forEach((timer) => window.clearTimeout(timer));
    };
  }, []);
  return Array.from(entries.values());
}

export function ProgressToast() {
  const { t } = useTranslation();
  const legacyEntries = useProgressEntries();
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);
  const showTaskCenter = useTaskStore((s) => s.showTaskCenter);
  const pendingModpackPreview = useAppStore((s) => s.pendingModpackPreview);
  const toasts = useAppStore((s) => s.toasts);
  const dismissToast = useAppStore((s) => s.dismissToast);
  const hasRunningGames = useAppStore((s) => s.runningGames.length > 0);
  const hasGameLogs = useAppStore((s) => s.gameLogs.length > 0);
  const showConsole = useAppStore((s) => s.showConsole);

  // Keep removed toasts mounted briefly so they can animate out.
  const [rendered, setRendered] = useState<RenderedToast[]>(toasts);
  const [nowTick, setNowTick] = useState<number>(() => Date.now());

  const active = taskOrder.map((id) => tasks[id]).filter(isActiveTask);
  const visibleEntries: ProgressEntry[] = legacyEntries.filter(({ event }) => {
    if (event.task === "install-modpack" && pendingModpackPreview !== null) return false;
    const snapshot = event.taskId ? tasks[event.taskId] : undefined;
    if (snapshot && isActiveTask(snapshot)) return false;
    // The modal may already be showing the same cancellation or error.
    if (event.status === "cancelled" || event.status === "failed") {
      return !rendered.some((toast) => event.label && toast.message.endsWith(event.label));
    }
    if (showTaskCenter || snapshot) return false;
    return Boolean(event.taskId) || !active.some((task) => task.kind === event.task);
  });
  if (!showTaskCenter) {
    for (const task of active) {
      if (task.kind === "install-modpack" && pendingModpackPreview !== null) continue;
      visibleEntries.push({
        startedAt: Date.parse(task.createdAt),
        event: {
          task: task.kind,
          taskId: task.taskId,
          status: task.status,
          cancellable: task.cancellable,
          current: task.current,
          total: task.total,
          label: task.title || task.label,
          detail: task.label && task.label !== task.title ? task.label : task.detail ?? task.stage ?? undefined,
        },
      });
    }
  }

  useEffect(() => {
    if (!visibleEntries.length) return;
    setNowTick(Date.now());
    const timer = window.setInterval(() => setNowTick(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [visibleEntries.length]);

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

  if (!visibleEntries.length && rendered.length === 0) return null;

  return (
    <div
      className={`fixed ${bottomOffsetClass} right-4 z-50 flex flex-col items-end gap-2 pointer-events-none w-[340px] max-w-[calc(100vw-2rem)] transition-[bottom] duration-200`}
    >
      {visibleEntries.map((entry) => (
        <ProgressCard key={entry.event.taskId ? `task-${entry.event.taskId}` : "legacy"} {...entry} nowTick={nowTick} />
      ))}

      {rendered.map((toast) => {
        const v = VARIANTS[toast.type] ?? VARIANTS.info;
        const Icon = v.icon;
        return (
          <div
            key={toast.id}
            role={toast.type === "error" ? "alert" : "status"}
            aria-live={toast.type === "error" ? "assertive" : "polite"}
            className={`pointer-events-auto relative w-full flex items-start gap-2.5 pl-3 pr-2 py-2.5 rounded-xl border border-[var(--border-strong)] bg-[var(--bg-surface)] shadow-[var(--shadow-lg)] text-xs overflow-hidden ${
              toast.leaving ? "animate-toast-out" : "animate-toast-in"
            }`}
          >
            <span
              className={`w-6 h-6 rounded-lg grid place-items-center shrink-0 ${v.tile}`}
              aria-hidden="true"
            >
              <Icon className="w-3.5 h-3.5" />
            </span>
            <span className="sr-only">{t(`common.toast.${toast.type}`)} </span>
            <div className="flex-1 min-w-0 py-0.5 space-y-1.5">
              <div className="leading-5 text-[var(--text-primary)] break-words">{toast.message}</div>
              {toast.action && (
                <div>
                  <button
                    type="button"
                    onClick={() => {
                      toast.action?.onClick();
                      dismissToast(toast.id);
                    }}
                    className="text-[11px] font-semibold text-[var(--accent-text)] hover:underline cursor-pointer"
                  >
                    {toast.action.label} →
                  </button>
                </div>
              )}
            </div>
            <button
              type="button"
              aria-label={t("common.toast.dismiss")}
              onClick={() => dismissToast(toast.id)}
              className="btn-icon btn-icon-sm -my-0.5"
            >
              <X />
            </button>
            {!toast.leaving && (
              <span
                aria-hidden="true"
                className={`absolute left-0 bottom-0 h-0.5 w-full origin-left opacity-60 ${v.bar}`}
                style={{
                  animation: `toastCountdown ${toast.durationMs ?? TOAST_LIFETIME_MS}ms linear both`,
                }}
              />
            )}
          </div>
        );
      })}
    </div>
  );
}

function ProgressCard({ event: visibleProgress, startedAt, nowTick }: ProgressEntry & { nowTick: number }) {
  const { t } = useTranslation();
  const openTaskCenter = useTaskStore((s) => s.openTaskCenter);
  const cancelTask = useTaskStore((s) => s.cancelTask);
  const { status, taskId } = visibleProgress;
  const paused = status === "paused";
  if (visibleProgress.status === "cancelled" || visibleProgress.status === "failed") {
    const failed = visibleProgress.status === "failed";
    const variant = failed ? VARIANTS.error : VARIANTS.info;
    const Icon = variant.icon;
    return (
      <div
        role={failed ? "alert" : "status"}
        className="flex w-full items-center gap-2 rounded-xl border border-[var(--border-strong)] bg-[var(--bg-surface)] p-3 shadow-[var(--shadow-lg)] text-xs"
      >
        <Icon className={`w-4 h-4 shrink-0 rounded ${variant.tile}`} />
        <span className="break-words min-w-0">
          {t(`taskCenter.statuses.${visibleProgress.status}`)} · {visibleProgress.label}
        </span>
      </div>
    );
  }

  const hasTotal = visibleProgress.total > 0;
  const isPercentScaledTask =
    visibleProgress.task === "market-download" ||
    visibleProgress.task === "install-java" ||
    visibleProgress.task === "install-version" ||
    visibleProgress.task === "attach-addon" ||
    visibleProgress.task === "install-modpack" ||
    visibleProgress.task === "export-modpack" ||
    (visibleProgress.task === "launch-game" && visibleProgress.total === 100);
  const pct = hasTotal
    ? Math.min(100, Math.round((visibleProgress.current / visibleProgress.total) * 100))
    : 0;
  const elapsedSecs = Math.max(0, Math.floor((nowTick - startedAt) / 1000));
  const elapsedText =
    elapsedSecs >= 60
      ? `${Math.floor(elapsedSecs / 60)}m ${String(elapsedSecs % 60).padStart(2, "0")}s`
      : `${elapsedSecs}s`;

  return (
    <div
      className="pointer-events-auto relative w-full rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-[var(--shadow-lg)] px-3.5 py-3 space-y-2 animate-toast-in"
    >
      <div className="flex items-center gap-2.5 text-xs">
        <span className="w-7 h-7 rounded-lg bg-[var(--accent-soft)] text-[var(--accent-text)] grid place-items-center shrink-0">
          {paused ? <Pause className="size-3.5" /> : <Loader2 className="size-3.5 motion-safe:animate-spin" />}
        </span>
        <div className="flex-1 min-w-0">
          <div className="font-medium text-[var(--text-primary)] truncate">
            {visibleProgress.label || t("common.processing")}
          </div>
          {visibleProgress.detail && visibleProgress.detail !== visibleProgress.label && (
            <div className="text-[11px] font-mono text-[var(--text-secondary)] truncate mt-0.5">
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
              <div className="text-[10px] text-[var(--text-muted)]">
                {elapsedText}
              </div>
            )}
          </span>
        )}
      </div>
      <div
        className="h-1.5 rounded-full bg-[var(--bg-elevated)] overflow-hidden"
        role="progressbar"
        aria-label={visibleProgress.label || t("common.processing")}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={hasTotal ? pct : undefined}
      >
        {hasTotal ? (
          <div
            className="relative h-full rounded-full bg-[var(--accent-text)] motion-safe:transition-[width] duration-200 ease-out overflow-hidden"
            style={{ width: `${pct}%` }}
          >
            {!paused && pct > 0 && pct < 100 && (
              <div className="absolute inset-0 w-1/2 bg-gradient-to-r from-transparent via-white/30 to-transparent motion-safe:animate-[progressShimmer_1.6s_ease-in-out_infinite]" />
            )}
          </div>
        ) : !paused && (
          <div className="h-full w-2/5 rounded-full bg-[var(--accent-text)] motion-safe:animate-[progressIndeterminate_1.2s_ease-in-out_infinite]" />
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <button type="button" onClick={openTaskCenter}
          className="flex h-7 items-center gap-1 font-medium text-[var(--accent-text)] hover:underline after:absolute after:inset-0 after:rounded-2xl">
          <ListChecks className="size-3.5" />
          {t("taskCenter.openCenter")}
        </button>
        {status && <span className="text-[var(--text-secondary)]">{t(`taskCenter.statuses.${status}`)}</span>}
        {taskId && visibleProgress.cancellable && status !== "committing" && (
          <TaskActionButton icon={X} className="relative ml-auto btn-danger-soft"
            label={t("taskCenter.cancel")} busyLabel={t("taskCenter.cancelling")}
            action={() => cancelTask(taskId)} />
        )}
      </div>
    </div>
  );
}
