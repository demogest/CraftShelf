import {
  AlertTriangle,
  ArrowDownToLine,
  ChevronDown,
  ChevronRight,
  CircleCheck,
  CircleX,
  Loader2,
  RefreshCw,
  ShieldCheck,
  SkipForward,
} from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { applyInstanceAssetUpdates, checkInstanceAssetUpdates } from "../../api/assetUpdates";
import type { Locale } from "../../i18n";
import { tAssetUpdates } from "../../i18n/domains/assetUpdates";
import { useTranslation } from "../../i18n/useTranslation";
import type {
  ApplyAssetUpdateItem,
  ApplyAssetUpdatesResult,
  AssetUpdateCheckReport,
  AssetUpdateEntry,
  AssetUpdateKind,
} from "../../types/assetUpdates";
import { getErrorMessage, isGameRunningError } from "../../utils/errors";
import { formatBytes } from "../../utils/format";

export interface AssetUpdatesPanelProps {
  gameDir: string;
  kind: AssetUpdateKind;
  saveName?: string | null;
  mcVersion?: string | null;
  isGameRunning?: boolean;
  onUpdated?: () => void;
}

function isSelectable(entry: AssetUpdateEntry): entry is AssetUpdateEntry & {
  source: ApplyAssetUpdateItem["source"];
  projectId: string;
  latestVersionId: string;
} {
  return (
    entry.status === "update_available" &&
    entry.canAutoUpdate &&
    Boolean(entry.source && entry.projectId && entry.latestVersionId)
  );
}

export function AssetUpdatesPanel(props: AssetUpdatesPanelProps) {
  // Remount before rendering another target so even a rapid A → B → A starts clean.
  const key = JSON.stringify([props.gameDir, props.kind, props.saveName, props.mcVersion]);
  return <AssetUpdatesForTarget key={key} {...props} />;
}

function AssetUpdatesForTarget({
  gameDir,
  kind,
  saveName = null,
  mcVersion = null,
  isGameRunning = false,
  onUpdated,
}: AssetUpdatesPanelProps) {
  const { locale } = useTranslation();
  const [report, setReport] = useState<AssetUpdateCheckReport | null>(null);
  const [selected, setSelected] = useState(() => new Set<string>());
  const [result, setResult] = useState<ApplyAssetUpdatesResult | null>(null);
  const [error, setError] = useState<{
    key: "checkFailed" | "applyFailed" | "runningBlocked";
    detail?: string;
  } | null>(null);
  const [phase, setPhase] = useState<"idle" | "checking" | "applying">("idle");
  const [expanded, setExpanded] = useState(true);
  const requestId = useRef(0);
  useLayoutEffect(() => {
    return () => { requestId.current++; };
  }, []);

  const isDatapack = kind === "datapacks";
  const world = isDatapack && saveName ? saveName : null;
  const busy = phase !== "idle";
  const selectable = report?.entries.filter(isSelectable) ?? [];
  const title = tAssetUpdates(locale, `title.${kind}`);

  async function check(outcome: ApplyAssetUpdatesResult | null = null) {
    const id = ++requestId.current;
    setPhase("checking");
    setExpanded(true);
    setError(null);
    setResult(outcome);
    setReport(null);
    setSelected(new Set());
    try {
      const next = await checkInstanceAssetUpdates({ gameDir, kind, saveName: world, mcVersion });
      if (requestId.current !== id) return;
      setReport(next);
      if (!isDatapack) {
        setSelected(new Set(next.entries.filter(isSelectable).map((entry) => entry.fileName)));
      }
    } catch (err) {
      if (requestId.current === id) {
        setError({ key: "checkFailed", detail: getErrorMessage(err) });
      }
    } finally {
      if (requestId.current === id) setPhase("idle");
    }
  }

  async function apply() {
    if (busy || isGameRunning) return;
    const items: ApplyAssetUpdateItem[] = selectable
      .filter((entry) => selected.has(entry.fileName))
      .map((entry) => ({
        fileName: entry.fileName,
        expectedCurrentSha256: entry.currentSha256,
        source: entry.source,
        projectId: entry.projectId,
        targetVersionId: entry.latestVersionId,
      }));
    if (!items.length) return;

    const id = ++requestId.current;
    setPhase("applying");
    setError(null);
    setResult(null);
    try {
      const outcome = await applyInstanceAssetUpdates({
        gameDir,
        kind,
        saveName: world,
        items,
        backupWorldFirst: Boolean(world),
      });
      if (requestId.current !== id) return;
      void check(outcome);
    } catch (err) {
      if (requestId.current !== id) return;
      setError(isGameRunningError(err)
        ? { key: "runningBlocked" }
        : { key: "applyFailed", detail: getErrorMessage(err) });
      setExpanded(true);
      setPhase("idle");
      return;
    }
    onUpdated?.();
  }

  function toggle(fileName: string) {
    setSelected((previous) => {
      const next = new Set(previous);
      if (next.has(fileName)) next.delete(fileName);
      else next.add(fileName);
      return next;
    });
  }

  return (
    <section
      aria-label={title}
      className="flex max-h-[50%] shrink-0 flex-col overflow-hidden rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] text-xs text-[var(--text-secondary)]"
    >
      <div className="flex flex-wrap items-center gap-2 px-3 py-1.5">
        <h3 className="font-semibold text-[var(--text-primary)]">{title}</h3>
        {report && (
          <div role="status" className="flex flex-wrap items-center gap-1.5 tabular-nums">
            {!report.warnings.length && report.entries.every((entry) => entry.status === "up_to_date") ? (
              <span className="badge badge-accent">
                <CircleCheck />{tAssetUpdates(locale, "summary.allUpToDate")}
              </span>
            ) : (
              <span className="badge badge-info">
                {tAssetUpdates(locale, "summary.updatesAvailable", { count: report.updateAvailableCount })}
              </span>
            )}
            {report.locallyModifiedCount > 0 && (
              <span className="badge badge-warning">
                {tAssetUpdates(locale, "summary.locallyModified", { count: report.locallyModifiedCount })}
              </span>
            )}
            {report.untrackedCount > 0 && (
              <span className="badge">
                {tAssetUpdates(locale, "summary.untracked", { count: report.untrackedCount })}
              </span>
            )}
          </div>
        )}
        <button
          type="button"
          className="btn btn-sm btn-soft ml-auto"
          disabled={busy || !gameDir}
          onClick={() => void check()}
        >
          {phase === "checking" ? <Loader2 className="animate-spin" /> : <RefreshCw />}
          {tAssetUpdates(locale, phase === "checking" ? "checking" : report ? "recheckButton" : "checkButton")}
        </button>
        {(report || result) && (
          <button
            type="button"
            className="btn btn-sm btn-ghost px-1.5"
            aria-expanded={expanded}
            aria-label={tAssetUpdates(locale, expanded ? "collapse" : "expand")}
            onClick={() => setExpanded(!expanded)}
          >
            {expanded ? <ChevronDown /> : <ChevronRight />}
          </button>
        )}
      </div>

      <div
        key={error ? "error" : result ? "outcome" : "entries"}
        className="min-h-0 overflow-y-auto overscroll-contain [overflow-wrap:anywhere]"
      >
        {(isGameRunning || error?.key === "runningBlocked") && (
          <div role="alert" className="callout callout-danger mx-2 mb-2 py-1.5">
            <AlertTriangle />{tAssetUpdates(locale, "runningBlocked")}
          </div>
        )}
        {error && error.key !== "runningBlocked" && (
          <p role="alert" className="px-3 pb-2 text-[var(--danger)]">
            <strong>{tAssetUpdates(locale, error.key)}</strong> {error.detail}
          </p>
        )}
        {expanded && result && <UpdateOutcomes result={result} />}
        {isDatapack && expanded && (
          <div className="callout callout-warning mx-2 mb-2 py-1.5">
            <AlertTriangle />
            <div>
              <strong>{tAssetUpdates(locale, "datapackWarning")}</strong>
              <p className="flex items-center gap-1">
                {world && <ShieldCheck className="size-3.5 shrink-0" />}
                {tAssetUpdates(locale, world ? "datapackBackupRequired" : "globalDatapackNotice")}
              </p>
            </div>
          </div>
        )}
        {expanded && report && (
          <>
            {report.warnings.map((warning, index) => (
              <div key={index} className="callout callout-warning mx-2 mb-2 py-1.5">
                <AlertTriangle />{warning}
              </div>
            ))}
            {report.entries.map((entry) => (
              <AssetUpdateRow
                key={entry.fileName}
                entry={entry}
                locale={locale}
                checked={selected.has(entry.fileName)}
                disabled={busy}
                onToggle={toggle}
              />
            ))}
          </>
        )}
      </div>

      {expanded && selectable.length > 0 && (
        <div className="flex flex-wrap items-center gap-1 border-t border-[var(--border-subtle)] px-2 py-1.5">
          {!isDatapack && (
            <button
              type="button"
              className="btn btn-sm btn-ghost"
              disabled={busy || selected.size === selectable.length}
              onClick={() => setSelected(new Set(selectable.map((entry) => entry.fileName)))}
            >
              {tAssetUpdates(locale, "selectAllAuto")}
            </button>
          )}
          <button
            type="button"
            className="btn btn-sm btn-ghost"
            disabled={busy || !selected.size}
            onClick={() => setSelected(new Set())}
          >
            {tAssetUpdates(locale, "clearSelection")}
          </button>
          <button
            type="button"
            className="btn btn-sm btn-primary ml-auto"
            disabled={busy || isGameRunning || !selected.size}
            onClick={() => void apply()}
          >
            {phase === "applying" ? <Loader2 className="animate-spin" /> : <ArrowDownToLine />}
            {tAssetUpdates(locale, phase === "applying" ? "applying" : "applySelected", { count: selected.size })}
          </button>
        </div>
      )}
    </section>
  );
}

function AssetUpdateRow({
  entry,
  locale,
  checked,
  disabled,
  onToggle,
}: {
  entry: AssetUpdateEntry;
  locale: Locale;
  checked: boolean;
  disabled: boolean;
  onToggle: (fileName: string) => void;
}) {
  const available = entry.status === "update_available";
  const protectedFile = !available && entry.status !== "up_to_date";

  return (
    <div
      className={`border-t border-[var(--border-subtle)] px-3 py-2 ${checked ? "bg-[var(--accent-soft)]" : ""}`}
    >
      <div className="flex flex-wrap items-center gap-1.5">
        <label className="flex min-w-0 items-center gap-2 font-medium text-[var(--text-primary)]">
          {isSelectable(entry) && (
            <input
              type="checkbox"
              className="size-3.5 shrink-0 cursor-pointer disabled:cursor-default"
              checked={checked}
              disabled={disabled}
              onChange={() => onToggle(entry.fileName)}
            />
          )}
          <span className="truncate" title={entry.fileName}>{entry.fileName}</span>
        </label>
        {entry.source && (
          <span className={`badge ${entry.source === "modrinth" ? "badge-accent" : "badge-warning"}`}>
            {tAssetUpdates(locale, `sourceLabel.${entry.source}`)}
          </span>
        )}
        {available && (
          <span className="font-mono text-[11px] text-[var(--accent-text)]">
            {tAssetUpdates(locale, "versionTransition", {
              current: entry.currentVersion || "—",
              latest: entry.latestVersion || "—",
            })}
          </span>
        )}
        {available && entry.fileSize != null && (
          <span className="text-[11px] tabular-nums text-[var(--text-muted)]">
            {formatBytes(entry.fileSize)}
          </span>
        )}
        <span className={`badge ml-auto ${protectedFile ? "badge-warning" : available ? "badge-info" : ""}`}>
          {tAssetUpdates(locale, `status.${entry.status}`)}
        </span>
      </div>
      {available && entry.changelogPreview && (
        <p className="mt-1 line-clamp-2 text-[11px] text-[var(--text-muted)]" title={entry.changelogPreview}>
          {entry.changelogPreview}
        </p>
      )}
      {entry.reason && <p className="mt-1">{entry.reason}</p>}
      {protectedFile && (
        <p className="mt-1 flex items-center gap-1 text-[11px] text-[var(--text-muted)]">
          <ShieldCheck className="size-3.5 shrink-0" />{tAssetUpdates(locale, "protectionNotice")}
        </p>
      )}
    </div>
  );
}

function UpdateOutcomes({ result }: { result: ApplyAssetUpdatesResult }) {
  const { locale } = useTranslation();
  return (
    <div className="space-y-1 px-3 pb-2">
      <p role="status" className="font-medium text-[var(--text-primary)]">
        {tAssetUpdates(locale, "outcomeSummary", {
          updated: result.updatedCount,
          skipped: result.skippedCount,
          failed: result.failedCount,
        })}
      </p>
      {result.worldBackupFile && (
        <p className="flex items-center gap-1 text-[var(--accent-text)]">
          <ShieldCheck className="size-3.5 shrink-0" />
          {tAssetUpdates(locale, "worldBackupCreated", { file: result.worldBackupFile })}
        </p>
      )}
      {result.items.map((item) => (
        <div key={item.fileName} className="flex items-start gap-1.5 text-[11px]">
          {item.status === "updated" ? (
            <CircleCheck className="size-3.5 shrink-0 text-[var(--accent-text)]" />
          ) : item.status === "failed" ? (
            <CircleX className="size-3.5 shrink-0 text-[var(--danger)]" />
          ) : (
            <SkipForward className="size-3.5 shrink-0 text-[var(--warning)]" />
          )}
          <span>
            <strong>{item.fileName}</strong>
            {item.newFileName && item.newFileName !== item.fileName && ` → ${item.newFileName}`}
            {" "}{item.message}
          </span>
        </div>
      ))}
    </div>
  );
}
