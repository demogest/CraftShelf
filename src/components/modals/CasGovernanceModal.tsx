import {
  Activity,
  AlertTriangle,
  Archive,
  CheckCircle2,
  Download,
  HardDrive,
  Info,
  Loader2,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  auditCasIntegrity,
  executeCasGc,
  previewCasGc,
  quarantineCorruptedBlobs,
  repairCorruptedBlobs,
  retryFailedCasDeletions,
} from "../../api/cas";
import type { Locale } from "../../i18n";
import { tCas } from "../../i18n/domains/cas";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type {
  CasAuditReport,
  CasBlobIssue,
  CasGcPreview,
  CasGcResult,
  CasQuarantineResult,
  CasRepairResult,
} from "../../types/cas";
import { getErrorMessage } from "../../utils/errors";
import { formatBytes } from "../../utils/format";

type Tab = "audit" | "gc";
type Mutation = "quarantine" | "gc" | "retry";
type MutationResult = CasQuarantineResult | CasRepairResult | CasGcResult;

interface CasGovernanceModalProps {
  initialTab?: Tab;
  onClose: () => void;
  onMutated?: () => void;
}

function Errors({ errors, locale }: { errors: string[]; locale: Locale }) {
  if (!errors.length) return null;
  return (
    <details open className="well p-3 text-[var(--danger)]">
      <summary className="cursor-pointer font-medium">{tCas(locale, "errors", { count: errors.length })}</summary>
      <ul className="mt-1 break-all">
        {errors.map((error, i) => <li key={i}>{error}</li>)}
      </ul>
    </details>
  );
}

function Outcome({ result, locale }: { result: MutationResult; locale: Locale }) {
  const summary = "quarantined" in result
    ? tCas(locale, "quarantineResult", {
        count: result.quarantined.length,
        skipped: result.skippedHealthy.length,
      })
    : "repaired" in result
      ? tCas(locale, "repairResult", {
          count: result.repaired.length,
          skipped: result.skippedHealthy.length,
        })
      : tCas(locale, "gcResult", {
          removed: result.removedMods,
          deleted: result.deletedBlobs,
          pending: result.pendingRetryDeletions,
        });

  const quarantinedPaths = "quarantined" in result
    ? result.quarantined.map(({ hash, path }) => ({ hash, path }))
    : "repaired" in result
      ? result.repaired
          .filter((item): item is typeof item & { quarantinedPath: string } => Boolean(item.quarantinedPath))
          .map(({ hash, quarantinedPath }) => ({ hash, path: quarantinedPath }))
      : [];

  return (
    <div className="space-y-2">
      <p role="status" className={result.errors.length ? "callout callout-warning" : "callout callout-success"}>
        {result.errors.length ? <AlertTriangle /> : <CheckCircle2 />}
        {summary}
      </p>
      {quarantinedPaths.length > 0 && (
        <details className="well p-3">
          <summary className="cursor-pointer font-medium">{tCas(locale, "quarantinePaths")}</summary>
          {quarantinedPaths.map(({ hash, path }) => (
            <code key={hash} className="mt-1 block break-all select-text">{path}</code>
          ))}
        </details>
      )}
      <Errors errors={result.errors} locale={locale} />
    </div>
  );
}

function Metric({ label, value, color = "text-[var(--text-primary)]" }: {
  label: string;
  value: string | number;
  color?: string;
}) {
  return (
    <div className="well px-3 py-2.5">
      <dt className="text-[11px] text-[var(--text-secondary)]">{label}</dt>
      <dd className={`text-lg font-semibold tabular-nums ${color}`}>{value}</dd>
    </div>
  );
}

function IssueRow({
  issue,
  locale,
  disabled,
  onRepair,
}: {
  issue: CasBlobIssue;
  locale: Locale;
  disabled: boolean;
  onRepair: (hash: string) => void;
}) {
  const { kind, affectedPresets, repairSources } = issue;
  const sources = (["modrinth", "curseforge"] as const).filter((source) =>
    repairSources.some((item) => item.source.toLowerCase() === source && item.canRedownload),
  );
  const canRepair = kind.type !== "unreadable" && sources.length > 0;

  return (
    <li className="space-y-2 p-3">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="font-semibold break-all">{issue.name}</span>
        <span className="badge badge-danger">{tCas(locale, kind.type)}</span>
        {sources.length ? sources.map((source) => (
          <span key={source} className="badge badge-accent">
            <ShieldCheck />{tCas(locale, "repair", { source: tCas(locale, source) })}
          </span>
        )) : <span className="badge">{tCas(locale, "noRepair")}</span>}
        {canRepair && (
          <button
            type="button"
            className="btn btn-sm btn-secondary ml-auto"
            disabled={disabled}
            onClick={() => onRepair(issue.hash)}
          >
            <Download />{tCas(locale, "repairAction")}
          </button>
        )}
      </div>
      <div className="text-[11px] text-[var(--text-muted)] break-all">
        {kind.type === "hashMismatch" ? (
          <>
            <p>{tCas(locale, "expected")} <code>{kind.expected}</code></p>
            <p>{tCas(locale, "actual")} <code>{kind.actual}</code></p>
          </>
        ) : <code>{issue.hash}</code>}
        {kind.type === "unreadable" && <p className="text-[var(--danger)]">{kind.error}</p>}
      </div>
      <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--text-secondary)]">
        {tCas(locale, affectedPresets.length ? "affected" : "unreferenced")}
        {affectedPresets.map((preset) => (
          <span key={preset.presetId} className="badge max-w-full" title={preset.presetName}>
            <span className="truncate">
              {preset.enabled ? preset.presetName : tCas(locale, "disabledPreset", { name: preset.presetName })}
            </span>
          </span>
        ))}
      </div>
    </li>
  );
}

function AuditResults({
  report,
  locale,
  disabled,
  onRepairOne,
}: {
  report: CasAuditReport;
  locale: Locale;
  disabled: boolean;
  onRepairOne: (hash: string) => void;
}) {
  return (
    <>
      <dl className="grid grid-cols-5 gap-2">
        <Metric label={tCas(locale, "total")} value={report.totalModsChecked} />
        <Metric label={tCas(locale, "healthy")} value={report.healthyCount} color="text-[var(--success)]" />
        <Metric label={tCas(locale, "corrupted")} value={report.corruptedCount} color={report.corruptedCount ? "text-[var(--danger)]" : undefined} />
        <Metric label={tCas(locale, "missing")} value={report.missingCount} color={report.missingCount ? "text-[var(--warning)]" : undefined} />
        <Metric label={tCas(locale, "dangling")} value={report.danglingCount} />
      </dl>
      <Errors errors={report.scanErrors} locale={locale} />
      {!report.issues.length && !report.danglingCount && !report.scanErrors.length && (
        <p className="callout callout-success"><CheckCircle2 />{tCas(locale, "clean")}</p>
      )}
      {report.issues.length > 0 && (
        <ul className="rounded-xl border border-[var(--border-subtle)] divide-y divide-[var(--border-subtle)]">
          {report.issues.map((issue) => (
            <IssueRow
              key={issue.hash}
              issue={issue}
              locale={locale}
              disabled={disabled}
              onRepair={onRepairOne}
            />
          ))}
        </ul>
      )}
      {report.danglingFiles.length > 0 && (
        <details className="well p-3">
          <summary className="cursor-pointer font-medium">
            {tCas(locale, "danglingFiles", { count: report.danglingCount })}
          </summary>
          {report.danglingFiles.map((file) => (
            <div key={file.path} className="mt-2 flex justify-between gap-3 text-[11px]">
              <code className="break-all">{file.path}</code>
              <span className="shrink-0 tabular-nums">{formatBytes(file.logicalBytes)}</span>
            </div>
          ))}
        </details>
      )}
    </>
  );
}

function SpacePreview({ preview, locale, onRetry, disabled }: {
  preview: CasGcPreview;
  locale: Locale;
  onRetry: () => void;
  disabled: boolean;
}) {
  const mods = useAppStore((s) => s.libraryMods);
  const byHash = useMemo(() => new Map(mods.map((mod) => [mod.hash, mod])), [mods]);

  return (
    <>
      <dl className="grid grid-cols-2 gap-2">
        <Metric label={tCas(locale, "logical")} value={formatBytes(preview.logicalBytes)} />
        <Metric
          label={tCas(locale, "reclaimable")}
          value={formatBytes(preview.estimatedReclaimableBytes)}
          color="text-[var(--accent-text)]"
        />
      </dl>
      <p className="callout callout-info">
        <Info />{tCas(locale, "linksHint", { count: preview.hardlinkedElsewhereCount })}
      </p>
      <div className="flex flex-wrap gap-2">
        <span className="badge badge-info"><ShieldCheck />{tCas(locale, "snapshots")} · {preview.protectedBySnapshotsCount}</span>
        <span className="badge badge-info"><ShieldCheck />{tCas(locale, "rollbacks")} · {preview.protectedByRollbacksCount}</span>
      </div>
      <div className="well flex items-center justify-between gap-3 p-3">
        <span className="font-medium">
          {tCas(locale, "pending")} <span className={preview.pendingRetryDeletions ? "badge badge-warning" : "badge"}>{preview.pendingRetryDeletions}</span>
        </span>
        <button
          type="button"
          className="btn btn-secondary"
          disabled={disabled || !preview.pendingRetryDeletions}
          onClick={onRetry}
        >
          <RefreshCw />{tCas(locale, "retry")}
        </button>
      </div>
      {preview.orphanCount ? (
        <section className="space-y-2">
          <h3 className="font-semibold">{tCas(locale, "orphans", { count: preview.orphanCount })}</h3>
          <ul className="divide-y divide-[var(--border-subtle)]">
            {preview.orphans.map((orphan) => {
              const mod = byHash.get(orphan.hash);
              return (
                <li key={orphan.hash} className="flex items-center gap-3 py-2">
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-medium" title={orphan.hash}>{mod?.name ?? orphan.hash}</p>
                    {mod && <p className="truncate text-[11px] text-[var(--text-muted)]">{mod.defaultFileName}</p>}
                  </div>
                  <span className="badge">
                    {orphan.linkCount == null ? tCas(locale, "unknownLinks") : tCas(locale, "links", { count: orphan.linkCount })}
                  </span>
                  <span className="w-20 text-right tabular-nums">{formatBytes(orphan.logicalBytes)}</span>
                </li>
              );
            })}
          </ul>
        </section>
      ) : <p className="text-[var(--text-secondary)]">{tCas(locale, "noOrphans")}</p>}
    </>
  );
}

export function CasGovernanceModal({ initialTab = "audit", onClose, onMutated }: CasGovernanceModalProps) {
  const { locale } = useTranslation();
  const locked = useAppStore((s) => !!s.migrationPendingRestart);
  const dialog = useRef<HTMLDialogElement>(null);
  const [tab, setTab] = useState<Tab>(initialTab);
  const [report, setReport] = useState<CasAuditReport>();
  const [preview, setPreview] = useState<CasGcPreview>();
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState<"auditing" | "quarantining" | "repairing" | "cleaning" | "retrying">();
  const [confirm, setConfirm] = useState<"quarantine" | "gc">();
  const [result, setResult] = useState<MutationResult>();
  const [error, setError] = useState("");
  const [previewError, setPreviewError] = useState("");
  const mismatches = report?.issues.filter((issue) => issue.kind.type === "hashMismatch") ?? [];
  const repairable = report?.issues.filter(
    (issue) => issue.kind.type !== "unreadable" && issue.repairSources.some((src) => src.canRedownload),
  ) ?? [];
  const loadingPreview = tab === "gc" && !preview && !previewError;
  const disabled = !!busy || !!confirm;
  const writing = !!busy && busy !== "auditing";

  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);

  useEffect(() => {
    if (tab !== "gc") return;
    let active = true;
    previewCasGc()
      .then((data) => { if (active) setPreview(data); })
      .catch((err) => { if (active) setPreviewError(getErrorMessage(err)); });
    return () => { active = false; };
  }, [tab, revision]);

  const dismiss = () => {
    if (writing) return;
    if (confirm) setConfirm(undefined);
    else onClose();
  };

  const selectTab = (next: Tab) => {
    if (tab === next || disabled) return;
    setPreview(undefined);
    setPreviewError("");
    setError("");
    setResult(undefined);
    setTab(next);
  };

  const runAudit = async () => {
    setBusy("auditing");
    setResult(undefined);
    setError("");
    setReport(undefined);
    try {
      setReport(await auditCasIntegrity());
    } catch (err) {
      setError(getErrorMessage(err));
    } finally {
      setBusy(undefined);
    }
  };

  const mutate = async (action: Mutation) => {
    if (busy || locked) return;
    if (action === "quarantine" && (confirm !== action || !mismatches.length)) return;
    if (action === "gc" && (confirm !== action || !preview?.orphanCount)) return;
    if (action === "retry" && (confirm || !preview?.pendingRetryDeletions)) return;

    setConfirm(undefined);
    setError("");
    setResult(undefined);
    setBusy(action === "quarantine" ? "quarantining" : action === "gc" ? "cleaning" : "retrying");
    try {
      if (action === "quarantine") {
        setResult(await quarantineCorruptedBlobs(mismatches.map((issue) => issue.hash)));
      } else {
        setResult(await (action === "gc" ? executeCasGc() : retryFailedCasDeletions()));
      }
    } catch (err) {
      setError(getErrorMessage(err));
    } finally {
      // Cleanup can fail after records have changed. Never reuse an earlier preview.
      setReport(undefined);
      setBusy(undefined);
      if (action !== "quarantine") {
        setPreview(undefined);
        setRevision((n) => n + 1);
      }
      onMutated?.();
    }
  };

  const repairBlobs = async (hashes: string[]) => {
    if (busy || locked || !hashes.length) return;
    setConfirm(undefined);
    setError("");
    setResult(undefined);
    setBusy("repairing");
    try {
      setResult(await repairCorruptedBlobs(hashes));
      try {
        setReport(await auditCasIntegrity());
      } catch {
        setReport(undefined);
      }
    } catch (err) {
      setError(getErrorMessage(err));
      setReport(undefined);
    } finally {
      setBusy(undefined);
      onMutated?.();
    }
  };

  const status = busy ?? (loadingPreview ? "previewing" : null);

  return (
    <dialog
      ref={dialog}
      aria-labelledby="cas-title"
      className="modal-backdrop m-0 h-full w-full max-h-none max-w-none text-[var(--text-primary)] backdrop:bg-transparent"
      onCancel={(event) => { event.preventDefault(); dismiss(); }}
      onClick={(event) => { if (event.target === event.currentTarget) dismiss(); }}
    >
      <div className="modal-panel max-w-2xl">
        <div className="modal-header">
          <div className="flex items-center gap-3">
            <div className="modal-icon"><Activity /></div>
            <h2 className="modal-title" id="cas-title">{tCas(locale, "title")}</h2>
          </div>
          <button type="button" className="modal-close" aria-label={tCas(locale, "close")} disabled={writing} onClick={dismiss}>
            <X />
          </button>
        </div>
        <div role="tablist" aria-label={tCas(locale, "title")} className="flex shrink-0 gap-1 border-b border-[var(--border-subtle)] px-5">
          {(["audit", "gc"] as const).map((id) => (
            <button
              key={id}
              id={`cas-${id}`}
              type="button"
              role="tab"
              aria-selected={tab === id}
              aria-controls="cas-panel"
              tabIndex={tab === id ? 0 : -1}
              disabled={disabled}
              onClick={() => selectTab(id)}
              onKeyDown={(event) => {
                if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
                event.preventDefault();
                const next = tab === "audit" ? "gc" : "audit";
                selectTab(next);
                document.getElementById(`cas-${next}`)?.focus();
              }}
              className={`flex items-center justify-center gap-2 border-b-2 px-3 py-3 text-xs font-medium transition-colors ${
                tab === id
                  ? "border-[var(--accent)] text-[var(--accent-text)]"
                  : "border-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              }`}
            >
              {id === "audit" ? <ShieldCheck className="size-4" /> : <HardDrive className="size-4" />}
              {tCas(locale, id)}
            </button>
          ))}
        </div>

        <div key={tab} role="tabpanel" id="cas-panel" aria-labelledby={`cas-${tab}`} className="modal-body space-y-3">
          {locked && <p className="callout callout-warning"><AlertTriangle />{tCas(locale, "locked")}</p>}
          {error && <p role="alert" className="callout callout-danger break-all"><AlertTriangle />{tCas(locale, "failure", { error })}</p>}
          {result && <Outcome result={result} locale={locale} />}
          {previewError && (
            <p role="alert" className="callout callout-danger break-all">
              <AlertTriangle />{tCas(locale, "previewFailed", { error: previewError })}
            </p>
          )}
          {status && (
            <p role="status" className="flex items-center gap-2 text-[var(--text-secondary)]">
              <Loader2 className="size-4 animate-spin" />{tCas(locale, status)}
            </p>
          )}
          {tab === "audit" ? (
            <>
              <p className="text-[var(--text-secondary)]">{tCas(locale, "auditHint")}</p>
              {report && (
                <AuditResults
                  report={report}
                  locale={locale}
                  disabled={disabled || locked}
                  onRepairOne={(hash) => void repairBlobs([hash])}
                />
              )}
            </>
          ) : preview && (
            <SpacePreview preview={preview} locale={locale} disabled={disabled || locked} onRetry={() => void mutate("retry")} />
          )}
        </div>

        <div className="modal-footer flex-wrap">
          {confirm ? (
            <>
              <p role="alert" className="callout callout-warning w-full text-xs leading-relaxed">
                <AlertTriangle />
                {confirm === "quarantine"
                  ? tCas(locale, "quarantineWarning", { count: mismatches.length })
                  : tCas(locale, "gcWarning", { count: preview!.orphanCount, size: formatBytes(preview!.estimatedReclaimableBytes) })}
              </p>
              <button type="button" className="btn btn-danger mr-auto" disabled={locked} onClick={() => void mutate(confirm)}>
                {tCas(locale, confirm === "quarantine" ? "confirmQuarantine" : "confirmGc")}
              </button>
              <button key="cancel" type="button" autoFocus className="btn btn-secondary" onClick={dismiss}>
                {tCas(locale, "cancel")}
              </button>
            </>
          ) : tab === "audit" ? (
            <>
              {mismatches.length > 0 && (
                <button type="button" className="btn btn-danger-soft" disabled={disabled || locked} onClick={() => setConfirm("quarantine")}>
                  <Archive />{tCas(locale, "quarantine", { count: mismatches.length })}
                </button>
              )}
              {repairable.length > 0 && (
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={disabled || locked}
                  onClick={() => void repairBlobs(repairable.map((issue) => issue.hash))}
                >
                  <Download />{tCas(locale, "repairAll", { count: repairable.length })}
                </button>
              )}
              <button type="button" className="btn btn-primary" disabled={disabled} onClick={() => void runAudit()}>
                <ShieldCheck />{tCas(locale, "runAudit")}
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className="btn btn-secondary"
                disabled={disabled || loadingPreview}
                onClick={() => {
                  setError("");
                  setPreviewError("");
                  setResult(undefined);
                  setPreview(undefined);
                  setRevision((n) => n + 1);
                }}
              >
                <RefreshCw />{tCas(locale, "preview")}
              </button>
              <button type="button" className="btn btn-danger" disabled={disabled || locked || !preview?.orphanCount} onClick={() => setConfirm("gc")}>
                <Trash2 />{tCas(locale, "runGc")}
              </button>
            </>
          )}
        </div>
      </div>
    </dialog>
  );
}
