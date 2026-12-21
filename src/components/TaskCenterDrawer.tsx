import {
  AlertCircle, CheckCircle2, ChevronDown, ChevronUp, ListChecks, Loader2, Lock,
  Pause, Play, RotateCw, Trash2, X, type LucideIcon,
} from "lucide-react";
import { memo, useCallback, useEffect, useRef, useState } from "react";
import { useEscapeKey } from "../hooks/useEscapeKey";
import { useTranslation } from "../i18n/useTranslation";
import { useAppStore } from "../store/useAppStore";
import { useTaskStore } from "../store/useTaskStore";
import type { FailedDownloadRecord, TaskItemFailure, TaskSnapshot } from "../types";
import { getErrorMessage as formatAppError } from "../utils/errors";
import { formatBytes } from "../utils/format";
import { Tooltip } from "./ui/Tooltip";

export function isActiveTask(task: TaskSnapshot) {
  return task.status !== "completed" && task.status !== "failed" && task.status !== "cancelled";
}

export function useTaskErrorToast() {
  const { t } = useTranslation();
  return useCallback((error: unknown) => {
    useAppStore.getState().pushToast("error", t("taskCenter.toasts.actionFailed", {
      error: formatAppError(error, t("common.unknown")),
    }));
  }, [t]);
}

interface ActionProps {
  label: string;
  icon: LucideIcon;
  action: () => Promise<void>;
  busyLabel?: string;
  className?: string;
}

export function TaskActionButton({
  label, icon: Icon, action, busyLabel, className = "btn-secondary",
}: ActionProps) {
  const [pending, setPending] = useState(false);
  const reportError = useTaskErrorToast();
  async function run() {
    setPending(true);
    try {
      await action();
    } catch (error) {
      reportError(error);
    } finally {
      setPending(false);
    }
  }

  return (
    <button type="button" className={`btn btn-sm ${className}`} disabled={pending} onClick={run}>
      {pending ? <Loader2 className="motion-safe:animate-spin" /> : <Icon />}
      {pending && busyLabel ? busyLabel : label}
    </button>
  );
}

function FailureRow({ item, retry }: {
  item: TaskItemFailure | FailedDownloadRecord;
  retry: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const code = "errorCode" in item ? item.errorCode : item.errorKind;
  return (
    <li className="flex items-start gap-3 py-2">
      <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
        <p className="font-medium">{item.label || item.destPath || item.id}</p>
        <p className="mt-0.5 text-[var(--text-secondary)]">
          {code && <code className="mr-1.5">{code}</code>}
          {item.errorMessage}
        </p>
      </div>
      {item.retryable && (
        <TaskActionButton icon={RotateCw} label={t("taskCenter.retryItem")}
          busyLabel={t("taskCenter.retrying")} action={retry} />
      )}
    </li>
  );
}

function TaskProgress({ task }: { task: TaskSnapshot }) {
  const { t } = useTranslation();
  const { current, total, speedBps, status } = task;
  const percent = total > 0 ? Math.min(100, Math.round(current / total * 100)) : undefined;
  return (
    <div className="space-y-1.5">
      <div className="flex items-center gap-2 tabular-nums text-[var(--text-secondary)]">
        <span>{current}/{total}</span>
        {percent != null && <strong className="text-[var(--accent-text)]">{percent}%</strong>}
        {speedBps != null && (
          <span className="ml-auto">{t("taskCenter.speedLabel", { speed: formatBytes(speedBps) })}</span>
        )}
      </div>
      <div role="progressbar" aria-label={task.title || task.label} aria-valuenow={percent}
        className="h-1.5 overflow-hidden rounded-full bg-[var(--bg-hover)]">
        {percent != null ? (
          <div className="h-full rounded-full bg-[var(--accent-text)] motion-safe:transition-[width]"
            style={{ width: `${percent}%` }} />
        ) : status !== "paused" && (
          <div className="h-full w-2/5 rounded-full bg-[var(--accent-text)] motion-safe:animate-[progressIndeterminate_1.2s_ease-in-out_infinite]" />
        )}
      </div>
    </div>
  );
}

const TaskCard = memo(function TaskCard({ task }: { task: TaskSnapshot }) {
  const { t } = useTranslation();
  const { taskId, status, title, label, stage, detail, failedItems } = task;
  const logs = useTaskStore((s) => s.taskLogs[taskId]);
  const [expanded, setExpanded] = useState(false);
  const active = isActiveTask(task);
  const locked = status === "committing";
  const badge = status === "failed" ? "bg-rose-500/15"
    : status === "paused" ? "bg-amber-500/15"
    : status === "cancelled" || status === "queued" ? "bg-[var(--bg-hover)]"
    : "bg-[var(--accent-soft)]";
  const { pauseTask, resumeTask, cancelTask, dismissTask, retryTaskFailedItem } = useTaskStore.getState();

  return (
    <article className="space-y-2.5 rounded-xl border border-[var(--border-strong)] bg-[var(--bg-surface)] p-3 [overflow-wrap:anywhere]">
      <div className="flex items-start gap-2">
        <h3 className="min-w-0 flex-1 text-[13px] font-semibold">{title || task.kind}</h3>
        <span className={`flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 font-medium ${badge}`}>
          {locked && <Lock className="size-3" />}
          {status === "completed" && <CheckCircle2 className="size-3.5" />}
          {status === "failed" && <AlertCircle className="size-3.5" />}
          {t(`taskCenter.statuses.${status}`)}
        </span>
      </div>
      {(stage || label || detail) && (
        <div className="space-y-1 text-[var(--text-secondary)]">
          {stage && <span className="mr-2 font-mono">{stage}</span>}
          {label !== title && label}
          {detail && detail !== label && <p>{detail}</p>}
        </div>
      )}
      {active && <TaskProgress task={task} />}
      {locked && <p className="text-[var(--text-secondary)]">{t("taskCenter.committingLockHint")}</p>}
      {(task.errorCode || task.errorMessage) && (
        <p className="rounded-md bg-rose-500/10 px-2 py-1.5">
          {task.errorCode && <code className="mr-1.5">{task.errorCode}</code>}
          {task.errorMessage}
        </p>
      )}
      {failedItems.length > 0 && (
        <div className="rounded-lg bg-[var(--bg-elevated)] px-2.5 pt-2">
          <p className="font-medium">{t("taskCenter.failedItemsCount", { count: failedItems.length })}</p>
          <ul className="divide-y divide-[var(--border-subtle)]">
            {failedItems.map((item) => (
              <FailureRow key={item.id} item={item} retry={() => retryTaskFailedItem(taskId, item.id)} />
            ))}
          </ul>
        </div>
      )}
      <div className="flex flex-wrap items-center justify-end gap-1.5">
        <button type="button" className="btn btn-sm btn-ghost mr-auto" disabled={!logs?.length}
          aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
          {expanded ? <ChevronUp /> : <ChevronDown />}
          {expanded ? t("taskCenter.hideLogs") : t("taskCenter.viewLogs", { count: logs?.length ?? 0 })}
        </button>
        {active && task.pausable && status !== "paused" && !locked && (
          <TaskActionButton icon={Pause} label={t("taskCenter.pause")} action={() => pauseTask(taskId)} />
        )}
        {status === "paused" && (
          <TaskActionButton icon={Play} label={t("taskCenter.resume")} action={() => resumeTask(taskId)} />
        )}
        {active && task.cancellable && !locked && (
          <TaskActionButton icon={X} className="btn-danger-soft" label={t("taskCenter.cancel")}
            busyLabel={t("taskCenter.cancelling")} action={() => cancelTask(taskId)} />
        )}
        {!active && (
          <TaskActionButton icon={Trash2} className="btn-ghost" label={t("taskCenter.dismiss")}
            action={() => dismissTask(taskId)} />
        )}
      </div>
      {expanded && (
        <ol className="max-h-48 space-y-1 overflow-auto rounded-md bg-[var(--bg-elevated)] p-2 font-mono text-[var(--text-secondary)] select-text">
          {logs?.map((entry) => (
            <li key={entry.id}>
              <time className="mr-2">{entry.time}</time>
              {entry.stage && <span className="mr-2">[{entry.stage}]</span>}
              {entry.message}
            </li>
          ))}
        </ol>
      )}
    </article>
  );
});

export function TaskCenterDrawer() {
  const showTaskCenter = useTaskStore((s) => s.showTaskCenter);
  return showTaskCenter ? <TaskPanel /> : null;
}

function TaskPanel() {
  const { t } = useTranslation();
  const {
    tasks, taskOrder, failedDownloads, closeTaskCenter, clearCompletedTasks,
    retryFailedDownload, clearFailedDownloads, refreshFailedDownloads,
  } = useTaskStore();
  const closeButton = useRef<HTMLButtonElement>(null);
  const reportError = useTaskErrorToast();
  useEscapeKey(closeTaskCenter);
  useEffect(() => {
    const previous = document.activeElement;
    closeButton.current?.focus();
    return () => {
      if (previous instanceof HTMLElement) previous.focus();
    };
  }, []);
  useEffect(() => {
    void refreshFailedDownloads().catch(reportError);
  }, [refreshFailedDownloads, reportError]);

  const active: TaskSnapshot[] = [];
  const history: TaskSnapshot[] = [];
  for (const id of taskOrder) {
    const task = tasks[id];
    (isActiveTask(task) ? active : history).push(task);
  }

  return (
    <aside aria-label={t("taskCenter.title")}
      className="fixed top-9 bottom-0 right-0 z-[45] flex w-[440px] max-w-full flex-col border-l border-[var(--border-strong)] bg-[var(--bg-surface)] text-xs text-[var(--text-primary)] shadow-[var(--shadow-drawer)] animate-slide-right">
      <div className="flex shrink-0 items-center gap-2 border-b border-[var(--border-subtle)] px-4 py-3">
        <ListChecks className="size-5 text-[var(--accent-text)]" />
        <h2 className="mr-auto text-sm font-semibold">{t("taskCenter.title")}</h2>
        {history.length > 0 && (
          <TaskActionButton icon={Trash2} className="btn-ghost" label={t("taskCenter.clearCompleted")}
            action={clearCompletedTasks} />
        )}
        <Tooltip content={t("common.closeWithEsc")}>
          <button ref={closeButton} type="button" className="btn-icon" onClick={closeTaskCenter}
            aria-label={t("common.closeWithEsc")}>
            <X />
          </button>
        </Tooltip>
      </div>
      <div className="min-h-0 flex-1 space-y-5 overflow-y-auto bg-[var(--bg-app)] p-4">
        {!taskOrder.length && !failedDownloads.length && (
          <div className="flex h-full flex-col items-center justify-center gap-2 px-6 text-center">
            <ListChecks className="mb-1 size-8 text-[var(--accent-text)]" />
            <p className="text-sm font-semibold">{t("taskCenter.emptyTitle")}</p>
            <p className="leading-5 text-[var(--text-secondary)]">{t("taskCenter.emptyDesc")}</p>
          </div>
        )}
        {active.length > 0 && (
          <section className="space-y-2">
            <h2 className="font-semibold">{t("taskCenter.activeSection", { count: active.length })}</h2>
            {active.map((task) => <TaskCard key={task.taskId} task={task} />)}
          </section>
        )}
        {failedDownloads.length > 0 && (
          <section className="space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-1">
              <h2 className="font-semibold">{t("taskCenter.failedDownloadsSection", { count: failedDownloads.length })}</h2>
              <TaskActionButton icon={Trash2} className="btn-ghost" label={t("taskCenter.clearFailed")}
                action={clearFailedDownloads} />
            </div>
            <ul className="divide-y divide-[var(--border-subtle)] rounded-xl border border-[var(--border-strong)] bg-[var(--bg-surface)] px-3 py-1">
              {failedDownloads.map((item) => (
                <FailureRow key={item.id} item={item} retry={() => retryFailedDownload(item.id)} />
              ))}
            </ul>
          </section>
        )}
        {history.length > 0 && (
          <section className="space-y-2">
            <h2 className="font-semibold">{t("taskCenter.historySection", { count: history.length })}</h2>
            {history.map((task) => <TaskCard key={task.taskId} task={task} />)}
          </section>
        )}
      </div>
    </aside>
  );
}
