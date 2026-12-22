import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  Loader2,
  Play,
  RefreshCw,
  ShieldCheck,
  Wrench,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { applyHealthFixPlan, checkInstanceHealth, repairVersionAssets } from "../../api/health";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import type { Locale } from "../../i18n";
import { healthIssueTitle, tHealth } from "../../i18n/domains/health";
import { useTranslation } from "../../i18n/useTranslation";
import type {
  ApplyFixPlanResult,
  FixAction,
  FixActionKind,
  InstanceHealthReport,
} from "../../types/health";
import { getErrorMessage } from "../../utils/errors";
import { PreLaunchCheckToggle } from "../ui/PreLaunchCheckToggle";
import { Tooltip } from "../ui/Tooltip";

export interface HealthCheckModalProps {
  open: boolean;
  presetId?: string | null;
  gameRootId?: string | null;
  versionId?: string | null;
  versionLabel?: string;
  initialReport?: InstanceHealthReport | null;
  onClose: () => void;
  onProceedLaunch?: () => void;
  onOpenMissingDeps?: (presetId: string) => void;
  onOpenInstallJava?: (recommendedMajor: number) => void;
  onOpenInstallVersion?: () => void;
  onRefreshAfterFix?: () => void;
}

const severities = [
  { key: "blocking", badge: "badge-danger", color: "text-[var(--danger)]" },
  { key: "warning", badge: "badge-warning", color: "text-[var(--warning)]" },
  { key: "suggestion", badge: "badge-info", color: "text-[var(--info)]" },
] as const;

function HealthSummary({ report, locale }: { report: InstanceHealthReport; locale: Locale }) {
  const t = tHealth.bind(null, locale);
  const ready = report.canLaunch && report.blockingCount === 0;
  return (
    <>
      <div role="status" className={`callout ${ready ? "callout-success" : "callout-danger"}`}>
        {ready ? <CheckCircle2 /> : <AlertTriangle />}
        <div className="flex flex-1 flex-wrap items-center justify-between gap-2">
          <span className="font-semibold text-[var(--text-primary)]">
            {t(ready ? "ready" : "blocked")}
          </span>
          <div className="flex flex-wrap gap-1.5">
            {severities.map(({ key, badge }) => (
              <span key={key} className={`badge tabular-nums ${badge}`}>
                {t(key)} {report[`${key}Count`]}
              </span>
            ))}
          </div>
        </div>
      </div>
      {ready && report.issues.length === 0 && (
        <p className="text-center text-[var(--text-secondary)]">{t("clean")}</p>
      )}
      {severities.map(({ key, color }) => {
        const issues = report.issues.filter((issue) => issue.severity === key);
        if (!issues.length) return null;
        return (
          <section key={key} className="space-y-1.5">
            <h3 className={`font-semibold ${color}`}>{t(key)}</h3>
            <ul className="well divide-y divide-[var(--border-subtle)]">
              {issues.map((issue) => (
                <li key={issue.id} className="space-y-1 px-3 py-2.5 [overflow-wrap:anywhere]">
                  <div className="flex items-start gap-2 font-semibold">
                    <span className="badge shrink-0">{t(issue.category)}</span>
                    {healthIssueTitle(locale, issue.code, issue.title)}
                  </div>
                  <p className="whitespace-pre-wrap text-[var(--text-secondary)]">{issue.detail}</p>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </>
  );
}

function previewFix(locale: Locale, kind: FixActionKind) {
  const t = tHealth.bind(null, locale);
  switch (kind.type) {
    case "disableMods": {
      const names = kind.modNames.length ? kind.modNames : kind.modHashes;
      return {
        label: t(kind.type),
        preview: t("disablePreview", { mods: new Intl.ListFormat(locale).format(names) }),
      };
    }
    case "syncPreset":
      return { label: t(kind.type), preview: t("syncPreview", { path: kind.gameModsDir }) };
    case "selectJava":
      return {
        label: t(kind.type, { major: kind.majorVersion }),
        preview: t("javaPreview", { path: kind.javaPath }),
      };
    case "openMissingDepsModal":
      return { label: t(kind.type), preview: t("depsPreview") };
    case "installJava":
      return {
        label: t(kind.type, { major: kind.recommendedMajor }),
        preview: t("installPreview"),
      };
    case "verifyVersionAssets":
      return { label: t(kind.type), preview: t("assetsPreview", { version: kind.versionId }) };
  }
}

interface FixRowProps
  extends Pick<
    HealthCheckModalProps,
    "onOpenMissingDeps" | "onOpenInstallJava" | "onOpenInstallVersion"
  > {
  action: FixAction;
  locale: Locale;
  selected: boolean;
  applying: boolean;
  repairingVersion: boolean;
  hasMissingOrInvalidVersionJson: boolean;
  repairFailed: boolean;
  onToggle: () => void;
  onRepairVersionAssets?: (versionId: string) => void;
}

function FixRow({
  action,
  locale,
  selected,
  applying,
  repairingVersion,
  hasMissingOrInvalidVersionJson,
  repairFailed,
  onToggle,
  onOpenMissingDeps,
  onOpenInstallJava,
  onOpenInstallVersion,
  onRepairVersionAssets,
}: FixRowProps) {
  const { kind, safeAutoApply } = action;
  const t = tHealth.bind(null, locale);
  const { label, preview } = previewFix(locale, kind);
  let guide: (() => void) | undefined;
  if (kind.type === "openMissingDepsModal" && onOpenMissingDeps) {
    guide = () => onOpenMissingDeps(kind.presetId);
  } else if (kind.type === "installJava" && onOpenInstallJava) {
    guide = () => onOpenInstallJava(kind.recommendedMajor);
  } else if (kind.type === "verifyVersionAssets" && onRepairVersionAssets) {
    guide = () => onRepairVersionAssets(kind.versionId);
  }
  const showReinstallFallback =
    kind.type === "verifyVersionAssets" &&
    Boolean(onOpenInstallVersion) &&
    (hasMissingOrInvalidVersionJson || repairFailed || !onRepairVersionAssets);

  return (
    <li className="space-y-1 px-3 py-2.5 [overflow-wrap:anywhere]">
      {safeAutoApply ? (
        <label className="flex items-start gap-2 cursor-pointer">
          <input
            type="checkbox"
            className="mt-0.5 size-4 shrink-0"
            checked={selected}
            disabled={applying}
            onChange={onToggle}
          />
          <span>
            <span className="block font-semibold">{label}</span>
            <span className="text-[var(--text-secondary)]">{preview}</span>
          </span>
        </label>
      ) : (
        <div className="flex flex-wrap items-center gap-2">
          <span className="badge">{t("manual")}</span>
          <p className="min-w-40 flex-1 text-[var(--text-secondary)]">{preview}</p>
          <div className="flex flex-wrap items-center gap-1.5">
            {guide ? (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={applying || repairingVersion}
                onClick={guide}
              >
                {kind.type === "verifyVersionAssets" && repairingVersion ? (
                  <Loader2 className="animate-spin" />
                ) : kind.type === "verifyVersionAssets" ? (
                  <Wrench />
                ) : null}
                {label}
                {kind.type !== "verifyVersionAssets" && <ExternalLink />}
              </button>
            ) : !showReinstallFallback ? (
              <span className="font-semibold">{label}</span>
            ) : null}
            {showReinstallFallback && onOpenInstallVersion && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={applying || repairingVersion}
                onClick={onOpenInstallVersion}
              >
                {t("reinstallVersion")}
                <ExternalLink />
              </button>
            )}
          </div>
        </div>
      )}
      {action.destructive && (
        <p className="flex items-center gap-1.5 font-medium text-[var(--warning)]">
          <AlertTriangle className="size-3.5 shrink-0" />
          {t(kind.type === "syncPreset" ? "removal" : "destructive")}
        </p>
      )}
      {/* The backend description also identifies mod versions or the Java settings scope. */}
      {(kind.type === "disableMods" || kind.type === "selectJava") && action.description && (
        <details className="ml-6 text-[11px] text-[var(--text-muted)]">
          <summary className="cursor-pointer">{t("details")}</summary>
          {action.description}
        </details>
      )}
    </li>
  );
}

export function HealthCheckModal(props: HealthCheckModalProps) {
  if (!props.open) return null;
  // Never carry readiness, pending checks or selections across instances.
  const target = JSON.stringify([props.presetId, props.gameRootId, props.versionId]);
  return <HealthDialog key={target} {...props} />;
}

function HealthDialog({
  presetId = null,
  gameRootId = null,
  versionId = null,
  versionLabel,
  initialReport = null,
  onClose,
  onProceedLaunch,
  onOpenMissingDeps,
  onOpenInstallJava,
  onOpenInstallVersion,
  onRefreshAfterFix,
}: HealthCheckModalProps) {
  const { locale } = useTranslation();
  const t = tHealth.bind(null, locale);
  const body = useRef<HTMLDivElement>(null);
  const [report, setReport] = useState<InstanceHealthReport | null>(initialReport);
  const [checking, setChecking] = useState(!initialReport);
  const [applying, setApplying] = useState(false);
  const [repairingVersionId, setRepairingVersionId] = useState<string | null>(null);
  const [repairFailed, setRepairFailed] = useState(false);
  const [excluded, setExcluded] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ApplyFixPlanResult | null>(null);

  const mutating = applying || Boolean(repairingVersionId);
  useEscapeKey(onClose, mutating);

  useEffect(() => {
    if (!checking) return;
    let cancelled = false;
    checkInstanceHealth(presetId, gameRootId, versionId)
      .then((next) => {
        if (!cancelled) setReport(next);
      })
      .catch((err) => {
        if (!cancelled) setError(getErrorMessage(err));
      })
      .finally(() => {
        if (!cancelled) setChecking(false);
      });
    return () => {
      cancelled = true;
    };
  }, [presetId, gameRootId, versionId, checking]);

  const safeActions = report?.fixPlan.filter((action) => action.safeAutoApply) ?? [];
  const actionIds = safeActions.filter(({ id }) => !excluded.has(id)).map(({ id }) => id);
  const ready = report?.canLaunch && report.blockingCount === 0;
  const busy = checking || mutating;
  const partial = result && (result.errors.length > 0 || result.skippedActions.length > 0);
  const hasMissingOrInvalidVersionJson = Boolean(
    report?.issues.some(
      (issue) => issue.code === "version_json_missing" || issue.code === "version_json_invalid",
    ),
  );

  function recheck() {
    setResult(null);
    setReport(null);
    setError(null);
    setRepairFailed(false);
    setExcluded(new Set());
    setChecking(true);
  }

  function toggle(id: string) {
    setExcluded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  async function applySelected() {
    if (busy || !actionIds.length) return;
    setApplying(true);
    setRepairFailed(false);
    setResult(null);
    setError(null);
    try {
      const outcome = await applyHealthFixPlan({ presetId, gameRootId, versionId, actionIds });
      setResult(outcome);
      setReport(outcome.refreshedReport);
      if (!outcome.refreshedReport) setChecking(true);
    } catch (err) {
      setError(getErrorMessage(err));
      return;
    } finally {
      setApplying(false);
      if (body.current) body.current.scrollTop = 0;
    }
    onRefreshAfterFix?.();
  }

  async function handleRepairVersionAssets(targetVersionId: string) {
    if (busy) return;
    setRepairingVersionId(targetVersionId);
    setRepairFailed(false);
    setResult(null);
    setError(null);
    try {
      await repairVersionAssets(gameRootId, targetVersionId);
      const next = await checkInstanceHealth(presetId, gameRootId, versionId);
      setReport(next);
      onRefreshAfterFix?.();
    } catch (err) {
      setRepairFailed(true);
      setError(getErrorMessage(err));
    } finally {
      setRepairingVersionId(null);
      if (body.current) body.current.scrollTop = 0;
    }
  }

  const version = versionLabel || versionId;
  let launchHint = ready ? null : t("blocked");
  if (!report) launchHint = t("needsCheck");
  if (busy) {
    launchHint = repairingVersionId
      ? t("repairingVersion", { version: repairingVersionId })
      : t(checking ? "checking" : "applying");
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="health-check-title"
      className="modal-backdrop"
      onClick={(event) => {
        if (event.target === event.currentTarget && !mutating) onClose();
      }}
    >
      <div className="modal-panel max-w-2xl">
        <div className="modal-header">
          <div className="flex min-w-0 items-start gap-3">
            <div className="modal-icon"><ShieldCheck /></div>
            <div className="min-w-0">
              <h2 id="health-check-title" className="modal-title">{t("title")}</h2>
              <p className="modal-subtitle truncate">
                {version ? t("versionLabel", { version }) : t("subtitle")}
              </p>
            </div>
          </div>
          <Tooltip content={t("closeHint")} side="bottom">
            <button
              type="button"
              className="modal-close"
              aria-label={t("close")}
              disabled={mutating}
              onClick={onClose}
            >
              <X />
            </button>
          </Tooltip>
        </div>

        <div ref={body} className="modal-body space-y-4">
          <PreLaunchCheckToggle variant="bar" disabled={mutating} />
          {result && (
            <div role="status" className={`callout ${partial ? "callout-warning" : "callout-success"}`}>
              {partial ? <AlertTriangle /> : <CheckCircle2 />}
              <div className="min-w-0 [overflow-wrap:anywhere]">
                <p className="font-semibold">
                  {t("outcome", {
                    applied: result.appliedActions.length,
                    skipped: result.skippedActions.length,
                    errors: result.errors.length,
                  })}
                </p>
                {result.errors.map((message, index) => (
                  <p key={index} className="text-[var(--danger)]">{message}</p>
                ))}
              </div>
            </div>
          )}
          {error && (
            <div role="alert" className="callout callout-danger">
              <AlertTriangle />
              <div className="min-w-0 [overflow-wrap:anywhere]">
                <p className="font-semibold">
                  {t(repairFailed ? "repairVersionFailed" : report ? "applyFailed" : "checkFailed")}
                </p>
                {error}
              </div>
            </div>
          )}
          {repairingVersionId && (
            <div role="status" className="callout callout-info">
              <Loader2 className="size-4 animate-spin text-[var(--accent)]" />
              <span>{t("repairingVersion", { version: repairingVersionId })}</span>
            </div>
          )}
          {checking && (
            <div role="status" className="empty-state py-12">
              <Loader2 className="size-6 animate-spin text-[var(--accent)]" />
              {t("checking")}
            </div>
          )}
          {report && <HealthSummary report={report} locale={locale} />}
          {report && report.fixPlan.length > 0 && (
            <section className="space-y-2">
              <h3 className="flex items-center gap-1.5 font-semibold">
                <Wrench className="size-3.5 text-[var(--accent)]" />
                {t("plan")}
              </h3>
              <ul className="divide-y divide-[var(--border-subtle)] rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface)]">
                {report.fixPlan.map((action) => (
                  <FixRow
                    key={action.id}
                    action={action}
                    locale={locale}
                    selected={!excluded.has(action.id)}
                    applying={mutating}
                    repairingVersion={Boolean(repairingVersionId)}
                    hasMissingOrInvalidVersionJson={hasMissingOrInvalidVersionJson}
                    repairFailed={repairFailed}
                    onToggle={() => toggle(action.id)}
                    onOpenMissingDeps={onOpenMissingDeps}
                    onOpenInstallJava={onOpenInstallJava}
                    onOpenInstallVersion={onOpenInstallVersion}
                    onRepairVersionAssets={(vid) => void handleRepairVersionAssets(vid)}
                  />
                ))}
              </ul>
              {safeActions.length > 0 && (
                <div className="flex justify-end">
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={busy || !actionIds.length}
                    onClick={() => void applySelected()}
                  >
                    {applying ? <Loader2 className="animate-spin" /> : <Wrench />}
                    {applying ? t("applying") : t("apply", { count: actionIds.length })}
                  </button>
                </div>
              )}
            </section>
          )}
        </div>

        <div className="modal-footer flex-wrap">
          <button type="button" className="btn btn-ghost" disabled={mutating} onClick={onClose}>
            {t("close")}
          </button>
          <button
            type="button"
            className="btn btn-secondary"
            disabled={busy}
            onClick={recheck}
          >
            <RefreshCw className={checking ? "animate-spin" : undefined} />
            {t("recheck")}
          </button>
          {onProceedLaunch && (
            <Tooltip content={launchHint}>
              <span className="inline-flex" tabIndex={launchHint ? 0 : undefined}>
                <button
                  type="button"
                  className="btn btn-primary disabled:pointer-events-none"
                  disabled={busy || !ready}
                  onClick={onProceedLaunch}
                >
                  <Play />
                  {t("launch")}
                </button>
              </span>
            </Tooltip>
          )}
        </div>
      </div>
    </div>
  );
}
