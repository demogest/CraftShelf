import { ClipboardCopy, FileDown, FileWarning, History, RotateCcw, X } from "lucide-react";
import { useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { tCrashRecovery } from "../../i18n/domains/crashRecovery";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type { PresetSummary } from "../../types";
import type { CrashAnalysisReport, ModChangeEntry, RecentChangesSummary } from "../../types/crash";
import { getErrorMessage } from "../../utils/errors";

interface CrashReportModalProps {
  report: CrashAnalysisReport;
  onClose: () => void;
  onRestoreSnapshot?: (snapshotId: string, label: string) => void | Promise<void>;
}

const confidenceBadges = {
  high: "bg-emerald-500/15 text-emerald-700 dark:text-emerald-400",
  medium: "bg-amber-500/15 text-amber-700 dark:text-amber-400",
  low: "bg-[var(--bg-surface)] text-[var(--text-secondary)]",
};

const changeGroups = ["addedMods", "updatedMods", "removedMods", "toggledMods", "changedConfigs"] as const;
const previewLimit = 5;

function describeChange(group: typeof changeGroups[number], entry: ModChangeEntry | string) {
  if (typeof entry === "string") return entry;
  const name = entry.name || entry.modId;
  if (group === "addedMods") return `+ ${name}`;
  if (group === "removedMods") return `− ${name}`;
  if (group === "updatedMods") {
    const from = entry.oldVersion || entry.oldHash?.slice(0, 8) || "?";
    const to = entry.newVersion || entry.newHash?.slice(0, 8) || "?";
    return `${name} ${from} → ${to}`;
  }
  return name;
}

// Reports identify a snapshot, not its owner. The selected preset can change after launch.
async function findSnapshotPreset(snapshotId: string) {
  for (const preset of await api.listPresets()) {
    const snapshots = await api.listPresetSnapshots(preset.id);
    if (snapshots.some((snapshot) => snapshot.id === snapshotId)) return preset;
  }
  return null;
}

interface RollbackProps extends Pick<CrashReportModalProps, "onRestoreSnapshot"> {
  snapshotId: string;
  label: string;
  busy: boolean;
  setBusy: (busy: boolean) => void;
}

type RollbackState =
  | { step: "ready"; error?: string }
  | { step: "confirm"; preset?: PresetSummary }
  | { step: "checking" | "restoring" | "restored" | "restoredSynced" };

function SnapshotRollback({ snapshotId, label, busy, setBusy, onRestoreSnapshot }: RollbackProps) {
  const { t, locale } = useTranslation();
  const tr = tCrashRecovery.bind(null, locale);
  const locked = useAppStore((s) => !!s.migrationPendingRestart);
  const [state, setState] = useState<RollbackState>({ step: "ready" });

  async function handleRollback() {
    if (busy || locked || (state.step !== "ready" && state.step !== "confirm")) return;
    setBusy(true);
    try {
      if (state.step === "ready") {
        if (onRestoreSnapshot) {
          setState({ step: "confirm" });
          return;
        }
        setState({ step: "checking" });
        const preset = await findSnapshotPreset(snapshotId);
        setState(preset ? { step: "confirm", preset } : { step: "ready", error: tr("unavailable") });
        return;
      }

      setState({ step: "restoring" });
      if (state.preset) {
        const synced = await api.restorePresetSnapshot(state.preset.id, snapshotId);
        setState({ step: synced ? "restoredSynced" : "restored" });
      } else if (onRestoreSnapshot) {
        await onRestoreSnapshot(snapshotId, label);
        setState({ step: "restored" });
      } else {
        setState({ step: "ready", error: tr("unavailable") });
      }
    } catch (e) {
      setState({ step: "ready", error: tr("failed", { error: getErrorMessage(e) }) });
    } finally {
      setBusy(false);
      // The preset may have changed even if syncing its game directory failed.
      if (state.step === "confirm" && state.preset) {
        const { refreshAll, pushToast } = useAppStore.getState();
        void refreshAll().catch(() => pushToast("error", tr("refreshFailed")));
      }
    }
  }

  let heading = tr("snapshot", { label });
  if (state.step === "confirm") {
    heading = state.preset
      ? tr("confirmPreset", { preset: state.preset.name, label })
      : tr("confirmSnapshot", { label });
  }

  return (
    <div className="space-y-2 rounded-lg bg-[var(--bg-elevated)] p-3">
      <p className="break-words font-semibold">{heading}</p>
      <p className="text-[var(--text-secondary)]">{tr("scope")}</p>
      {locked ? (
        <p role="status">{tr("locked")}</p>
      ) : state.step === "ready" ? (
        <>
          <button type="button" className="btn btn-primary !h-auto !whitespace-normal py-2" disabled={busy} onClick={handleRollback}>
            <RotateCcw /> {tr("rollback")}
          </button>
          {state.error && <p role="alert" className="break-words text-red-600 dark:text-red-400">{state.error}</p>}
        </>
      ) : state.step === "confirm" ? (
        <div className="flex flex-wrap gap-2">
          <button type="button" autoFocus className="btn btn-secondary" disabled={busy} onClick={() => setState({ step: "ready" })}>
            {t("common.cancel")}
          </button>
          <button type="button" className="btn btn-primary" disabled={busy} onClick={handleRollback}>
            {tr("confirm")}
          </button>
        </div>
      ) : (
        <p role="status" className="font-medium text-[var(--accent-text)]">{tr(state.step)}</p>
      )}
    </div>
  );
}

interface RecentChangesProps extends Omit<RollbackProps, "snapshotId" | "label"> {
  changes: RecentChangesSummary;
}

function RecentChanges({ changes, ...rollbackProps }: RecentChangesProps) {
  const { t, locale } = useTranslation();
  const tr = tCrashRecovery.bind(null, locale);
  const snapshotId = changes.recommendedSnapshotId;
  const groups = changeGroups.filter((group) => changes[group].length);
  if (!groups.length && !snapshotId) return null;

  const date = new Date(changes.lastGoodAt);
  const time = Number.isNaN(date.getTime())
    ? changes.lastGoodAt || t("common.unknown")
    : date.toLocaleString(locale, { dateStyle: "medium", timeStyle: "short" });

  return (
    <section className="space-y-3 rounded-xl border border-[var(--border-subtle)] p-4">
      <div>
        <h3 className="flex items-center gap-2 text-sm font-semibold">
          <History className="size-4 shrink-0" /> {tr("recentChanges")}
        </h3>
        <p className="text-[var(--text-muted)]">{tr("lastGoodAt", { time })}</p>
      </div>
      <dl className="space-y-2">
        {groups.map((group) => {
          const entries = changes[group];
          return (
            <div key={group} className="flex flex-wrap items-baseline gap-2">
              <dt className="font-medium">{tr(group)} ({entries.length})</dt>
              <dd className="flex min-w-0 flex-wrap gap-1">
                {entries.slice(0, previewLimit).map((entry, i) => (
                  <code key={i} className="break-all rounded-md bg-[var(--bg-surface)] px-2 py-0.5">
                    {describeChange(group, entry)}
                  </code>
                ))}
                {entries.length > previewLimit && (
                  <span className="text-[var(--text-muted)]">{tr("more", { count: entries.length - previewLimit })}</span>
                )}
              </dd>
            </div>
          );
        })}
      </dl>
      {snapshotId && (
        <SnapshotRollback
          key={snapshotId}
          snapshotId={snapshotId}
          label={changes.recommendedSnapshotLabel?.trim() || snapshotId}
          {...rollbackProps}
        />
      )}
    </section>
  );
}

export function CrashReportModal({ report, onClose, onRestoreSnapshot }: CrashReportModalProps) {
  const { t, locale } = useTranslation();
  const tr = tCrashRecovery.bind(null, locale);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const badge = confidenceBadges[report.confidence];
  useEscapeKey(onClose, busy);

  async function share(action: "copy" | "save") {
    setBusy(true);
    setStatus("");
    try {
      if (action === "copy") {
        await navigator.clipboard.writeText(report.sanitizedMarkdown);
        setStatus(tr("copied"));
      } else {
        const path = await api.pickCrashReportPath();
        if (!path) return;
        await api.exportSanitizedCrashReport(report, path);
        setStatus(tr("saved"));
      }
    } catch {
      setStatus(tr(action === "copy" ? "copyFailed" : "saveFailed"));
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
              <h2 id="crash-report-title" className="modal-title">{t("crash.title")}</h2>
              <p className="modal-subtitle truncate">{report.versionId || tr("thisLaunch")} · {tr("localAnalysis")}</p>
            </div>
          </div>
          <button type="button" autoFocus aria-label={t("common.close")} className="modal-close" disabled={busy} onClick={onClose}>
            <X />
          </button>
        </div>

        <div className="modal-body space-y-4 text-[var(--text-primary)]">
          <section className="space-y-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-sm font-semibold">{report.title}</h3>
              {report.category === "mod_conflict" && (
                <span className="rounded-full bg-rose-500/15 px-2 py-0.5 text-xs font-medium text-rose-700 dark:text-rose-400">
                  {t("crash.categories.modConflict")}
                </span>
              )}
              <span className={`rounded-full px-2 py-0.5 text-xs font-medium ${badge}`}>{t(`crash.confidence.${report.confidence}`)}</span>
            </div>
            <p className="text-[var(--text-secondary)]">{report.summary}</p>
            {report.suspectMods.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[var(--text-muted)]">{t("crash.affectedMods")}</span>
                {report.suspectMods.map((mod) => (
                  <code key={mod} className="break-all rounded-md border border-[var(--accent-border)] px-2 text-[var(--accent-text)]">
                    {mod}
                  </code>
                ))}
              </div>
            )}
          </section>

          {report.recentChanges && (
            <RecentChanges
              changes={report.recentChanges}
              busy={busy}
              setBusy={setBusy}
              onRestoreSnapshot={onRestoreSnapshot}
            />
          )}

          {report.evidenceLines.length > 0 && (
            <section className="space-y-2">
              <h3 className="font-semibold">{tr("evidence")}</h3>
              {report.evidenceLines.map((line) => (
                <code key={line} className="block select-text whitespace-pre-wrap break-all rounded-r-md border-l-2 border-amber-500 bg-amber-500/10 px-3 py-1.5">
                  {line}
                </code>
              ))}
            </section>
          )}

          <section className="space-y-2">
            <h3 className="font-semibold">{t("crash.suggestionsTitle")}</h3>
            <ol className="list-decimal space-y-1 pl-5 text-[var(--text-secondary)] marker:text-[var(--accent-text)]">
              {report.suggestions.map((item) => <li key={item}>{item}</li>)}
            </ol>
          </section>

          <details className="rounded-xl border border-[var(--border-subtle)] p-3">
            <summary className="cursor-pointer font-medium">{tr("preview")}</summary>
            <pre className="mt-2 max-h-56 select-text overflow-y-auto whitespace-pre-wrap break-all text-[var(--text-secondary)]">
              {report.sanitizedMarkdown}
            </pre>
          </details>
          <p role="status" className="text-[var(--text-muted)]">
            {status || tr("review")}
          </p>
        </div>

        <div className="modal-footer">
          <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void share("save")}>
            <FileDown /> {tr("save")}
          </button>
          <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void share("copy")}>
            <ClipboardCopy /> {tr("copy")}
          </button>
        </div>
      </div>
    </div>
  );
}
