import {
  AlertTriangle,
  Ban,
  CheckCircle2,
  CircleHelp,
  CircleX,
  Copy,
  FolderOpen,
  GitFork,
  Info,
  Link2,
  Loader2,
  Play,
  RefreshCw,
  Search,
  ShieldCheck,
  Trash2,
  Undo2,
  X,
} from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import {
  disableBisectCulprits,
  finishModBisectSession,
  getModBisectSession,
  recordModBisectVerdict,
  startModBisect,
  undoModBisectStep,
} from "../../api/bisect";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { tBisect } from "../../i18n/domains/bisect";
import { useTranslation } from "../../i18n/useTranslation";
import type { BisectModSummary, BisectSessionState, BisectVerdict } from "../../types/bisect";
import { getErrorMessage } from "../../utils/errors";

export interface ModBisectModalProps {
  presetId: string;
  presetName: string;
  enabledMods: BisectModSummary[];
  versionDir?: string | null;
  onClose: () => void;
  onPresetChanged?: () => void;
}

const verdicts = [
  { value: "good", label: "verdictGood", hint: "verdictGoodHint", icon: CheckCircle2, style: "btn-primary" },
  { value: "bad", label: "verdictBad", hint: "verdictBadHint", icon: CircleX, style: "btn-danger" },
  { value: "skip", label: "verdictSkip", hint: "verdictSkipHint", icon: CircleHelp, style: "btn-secondary" },
] as const;

const outcomes = {
  culprit_found: {
    title: "resultCulpritTitle", description: "resultCulpritDesc", icon: CircleX, style: "callout-danger",
  },
  interaction_conflict: {
    title: "resultInteractionTitle", description: "resultInteractionDesc", icon: AlertTriangle, style: "callout-warning",
  },
  no_culprit: {
    title: "resultNoCulpritTitle", description: "resultNoCulpritDesc", icon: Info, style: "callout-info",
  },
} as const;

function ModLabel({ mod }: { mod: BisectModSummary }) {
  return (
    <span className="min-w-0 flex-1" title={mod.fileName}>
      <span className="block truncate font-medium text-[var(--text-primary)]">
        {mod.name || mod.modId || mod.fileName}
        <span className="ml-2 font-normal text-[var(--text-secondary)]">{mod.version}</span>
      </span>
      <span className="block truncate text-[11px] text-[var(--text-muted)]">
        {[mod.modId, mod.fileName].filter(Boolean).join(" · ")}
      </span>
    </span>
  );
}

interface ModChecklistProps {
  mods: BisectModSummary[];
  checked: ReadonlySet<string>;
  onToggle: (hash: string) => void;
  disabled: boolean;
}

function ModChecklist({ mods, checked, onToggle, disabled }: ModChecklistProps) {
  return (
    <ul className="well max-h-64 divide-y divide-[var(--border-subtle)] overflow-y-auto">
      {mods.map((mod) => (
        <li key={mod.modHash}>
          <label className="flex cursor-pointer items-center gap-3 px-3 py-1.5 hover:bg-[var(--bg-hover)]">
            <input
              type="checkbox"
              className="size-4 shrink-0"
              disabled={disabled}
              checked={checked.has(mod.modHash)}
              onChange={() => onToggle(mod.modHash)}
            />
            <ModLabel mod={mod} />
          </label>
        </li>
      ))}
    </ul>
  );
}

function Setup({ mods, ...selection }: ModChecklistProps) {
  const { locale, t: translate } = useTranslation();
  const t = tBisect.bind(null, locale);
  const [query, setQuery] = useState("");
  const search = query.trim().toLowerCase();
  const matches = !search ? mods : mods.filter((mod) =>
    [mod.name, mod.modId, mod.version, mod.fileName].some((value) => value.toLowerCase().includes(search)),
  );

  return (
    <>
      <p>{t("setupIntro")}</p>
      <p className="callout callout-success"><ShieldCheck />{t("safetyNotice")}</p>
      <section className="space-y-2">
        <h3 className="font-semibold">{t("pinnedTitle")}</h3>
        <p className="text-[var(--text-secondary)]">{t("pinnedHint")}</p>
        <div className="relative">
          <Search className="pointer-events-none absolute left-3 top-2.5 size-4 text-[var(--text-muted)]" />
          <input
            type="search"
            className="input pl-9"
            aria-label={translate("mods.toolbar.searchAriaLabel")}
            placeholder={translate("common.search")}
            disabled={selection.disabled}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>
        {matches.length > 0 ? (
          <ModChecklist mods={matches} {...selection} />
        ) : mods.length > 0 && (
          <p role="status" className="well p-3 text-center">{translate("mods.empty.noMatchTitle")}</p>
        )}
        <p className="text-[var(--text-muted)]">{t("selectCoreHint")}</p>
      </section>
    </>
  );
}

function StepMods({ session }: { session: BisectSessionState }) {
  const { locale, t: translate } = useTranslation();
  const t = tBisect.bind(null, locale);
  const dependencies = new Set(session.currentAutoDeps.map((mod) => mod.modHash));
  const groups = [
    ["currentTestListTitle", session.currentTestMods],
    ["autoDepsTitle", session.currentAutoDeps],
    ["pinnedModsTitle", session.pinnedGoodMods],
    ["excludedModsTitle", session.excludedMods],
  ] as const;

  return (
    <div className="well divide-y divide-[var(--border-subtle)]">
      {groups.map(([title, mods]) => (
        <details key={title} open={title === "currentTestListTitle"} className="px-3">
          <summary className="cursor-pointer py-2 font-semibold">
            {t(title, { count: mods.length })}
            {title === "autoDepsTitle" && mods.length > 0 && (
              <span className="badge badge-info ml-2"><Link2 />{translate("mods.drawer.dependencies")}</span>
            )}
          </summary>
          {title === "autoDepsTitle" && <p className="pb-2 text-[var(--text-secondary)]">{t("autoDepsHint")}</p>}
          {mods.length > 0 && (
            <ul className="mb-2 max-h-36 divide-y divide-[var(--border-subtle)] overflow-y-auto">
              {mods.map((mod) => (
                <li key={mod.modHash} className="flex items-center gap-2 py-1">
                  <ModLabel mod={mod} />
                  {dependencies.has(mod.modHash) && (
                    <span className="badge badge-info"><Link2 />{translate("mods.drawer.dependencies")}</span>
                  )}
                </li>
              ))}
            </ul>
          )}
        </details>
      ))}
    </div>
  );
}

function History({ history }: Pick<BisectSessionState, "history">) {
  const { locale } = useTranslation();
  const t = tBisect.bind(null, locale);
  return (
    <section className="space-y-1">
      <h3 className="font-semibold">{t("historyTitle")}</h3>
      {history.length === 0 ? (
        <p className="text-[var(--text-muted)]">{t("historyEmpty")}</p>
      ) : (
        <ol className="max-h-24 overflow-y-auto text-[var(--text-secondary)] tabular-nums">
          {history.slice().reverse().map((entry) => (
            <li key={entry.stepNumber}>
              {t("historyStep", {
                step: entry.stepNumber,
                verdict: t(`verdictLabel.${entry.verdict}`),
                tested: entry.testedCount,
                remaining: entry.remainingSuspectCount,
              })}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

type Action = "start" | "open" | "copy" | "undo" | "finish" | "disable" | BisectVerdict;

function RunningStep({ session, busy, run }: {
  session: BisectSessionState;
  busy: boolean;
  run: (action: Action, task: () => Promise<void>) => Promise<void>;
}) {
  const { locale } = useTranslation();
  const t = tBisect.bind(null, locale);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 2000);
    return () => window.clearTimeout(timer);
  }, [copied]);

  return (
    <>
      <div role="status" className="flex flex-wrap items-center justify-between gap-2 tabular-nums">
        <h3 className="text-sm font-semibold">
          {t("stepProgress", { step: session.stepNumber, estimated: session.estimatedTotalSteps })}
        </h3>
        <span className="badge badge-accent">{t("remainingSuspects", { count: session.suspectPool.length })}</span>
      </div>
      <div className="well space-y-2 p-3">
        <p className="font-semibold">{t("tempDirLabel")}</p>
        <code className="block select-text break-all text-[var(--text-secondary)]">{session.tempModsDir}</code>
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            disabled={busy}
            onClick={() => void run("open", () => api.openFolderInExplorer(session.tempModsDir))}
          >
            <FolderOpen />{t("openTempModsDir")}
          </button>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            disabled={busy}
            onClick={() => void run("copy", async () => {
              await navigator.clipboard.writeText(session.tempModsDir);
              setCopied(true);
            })}
          >
            {copied ? <CheckCircle2 /> : <Copy />}
            <span aria-live="polite">{t(copied ? "copied" : "copyTempDir")}</span>
          </button>
        </div>
      </div>
      <p className="callout callout-info"><Info />{t("testInstructions")}</p>
      <StepMods session={session} />
    </>
  );
}

export function ModBisectModal(props: ModBisectModalProps) {
  return <BisectDialog key={props.presetId} {...props} />;
}

function BisectDialog({
  presetId, presetName, enabledMods, versionDir, onClose, onPresetChanged,
}: ModBisectModalProps) {
  const { locale, t: translate } = useTranslation();
  const t = tBisect.bind(null, locale);
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const body = useRef<HTMLDivElement>(null);
  // undefined until the lookup succeeds, null when there is no session to resume.
  const [session, setSession] = useState<BisectSessionState | null>();
  const [resumed, setResumed] = useState(false);
  const [checked, setChecked] = useState(new Set<string>());
  const [disabledCount, setDisabledCount] = useState<number>();
  const [pending, setPending] = useState<Action>();
  const [error, setError] = useState("");
  const loading = session === undefined && !error;
  const loadFailed = session === undefined && !!error;
  const busy = pending !== undefined;
  useEscapeKey(onClose, busy);

  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);

  function showSession(next: BisectSessionState, resume = false) {
    setSession(next);
    setResumed(resume);
    setChecked(new Set(next.status === "culprit_found" ? next.culpritMods.map((mod) => mod.modHash) : []));
    if (body.current) body.current.scrollTop = 0;
  }

  useEffect(() => {
    if (!loading) return;
    let active = true;
    getModBisectSession(presetId)
      .then((saved) => {
        if (!active) return;
        if (saved) showSession(saved, true);
        else setSession(null);
      })
      .catch((err) => {
        if (active) setError(getErrorMessage(err));
      });
    return () => { active = false; };
  }, [presetId, loading]);

  function toggle(hash: string) {
    setChecked((previous) => {
      const next = new Set(previous);
      if (next.has(hash)) next.delete(hash);
      else next.add(hash);
      return next;
    });
  }

  async function run(action: Action, task: () => Promise<void>) {
    if (busy) return;
    setPending(action);
    setError("");
    try {
      await task();
    } catch (err) {
      setError(getErrorMessage(err));
      if (body.current) body.current.scrollTop = 0;
    } finally {
      setPending(undefined);
    }
  }

  const pinnedGoodHashes = session === null
    ? enabledMods.filter((mod) => checked.has(mod.modHash)).map((mod) => mod.modHash)
    : [];
  const remaining = enabledMods.length - pinnedGoodHashes.length;
  const outcome = session && session.status !== "running" ? outcomes[session.status] : null;
  const hasCulprits =
    (session?.status === "culprit_found" || session?.status === "interaction_conflict") &&
    session.culpritMods.length > 0;

  return (
    <dialog
      ref={dialog}
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      className="modal-backdrop m-0 h-full max-h-none w-full max-w-none text-[var(--text-primary)] backdrop:bg-transparent"
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) onClose();
      }}
      onClick={(event) => {
        if (event.target === event.currentTarget && !busy) onClose();
      }}
    >
      <div className="modal-panel max-w-3xl">
        <div className="modal-header">
          <div className="flex min-w-0 items-start gap-3">
            <div className="modal-icon"><GitFork /></div>
            <div className="min-w-0">
              <h2 id={titleId} className="modal-title">
                {t("title")} <span className="badge min-w-0"><span className="truncate">{presetName}</span></span>
              </h2>
              <p className="modal-subtitle">{t("subtitle")}</p>
            </div>
          </div>
          <button
            type="button"
            className="modal-close"
            aria-label={t("close")}
            title={t("closeHint")}
            disabled={busy}
            onClick={onClose}
          >
            <X />
          </button>
        </div>

        <div ref={body} className="modal-body space-y-3" aria-busy={loading || busy}>
          {error && (
            <div role="alert" className="callout callout-danger">
              <AlertTriangle />
              <div className="min-w-0 [overflow-wrap:anywhere]">
                <p className="font-semibold">{t(loadFailed ? "loadError" : "actionError")}</p>
                {error}
              </div>
            </div>
          )}
          {loading && (
            <div role="status" className="empty-state">
              <Loader2 className="size-6 animate-spin text-[var(--accent)]" />{translate("common.loading")}
            </div>
          )}
          {session === null && (
            <>
              <Setup mods={enabledMods} checked={checked} onToggle={toggle} disabled={busy} />
              {remaining < 1 && (
                <p role="alert" className="callout callout-warning"><AlertTriangle />{t("notEnoughMods")}</p>
              )}
            </>
          )}
          {resumed && <p role="status" className="callout callout-info"><Info />{t("resumeNotice")}</p>}
          {session?.status === "running" && (
            <RunningStep key={session.stepNumber} session={session} busy={busy} run={run} />
          )}
          {session && outcome && (
            <>
              <div role="status" className={`callout ${outcome.style}`}>
                <outcome.icon />
                <div>
                  <h3 className="font-semibold text-[var(--text-primary)]">{t(outcome.title)}</h3>
                  <p>{t(outcome.description)}</p>
                </div>
              </div>
              {hasCulprits && (
                <>
                  <ModChecklist
                    mods={session.culpritMods}
                    checked={checked}
                    onToggle={toggle}
                    disabled={busy || disabledCount !== undefined}
                  />
                  {disabledCount !== undefined ? (
                    <p role="status" className="callout callout-success">
                      <CheckCircle2 />{t("disabledSuccess", { count: disabledCount })}
                    </p>
                  ) : (
                    <p className="text-[var(--text-secondary)]">{t("disableCulpritsHint")}</p>
                  )}
                </>
              )}
            </>
          )}
          {session && <History history={session.history} />}
        </div>

        <div className="modal-footer flex-wrap">
          {!session ? (
            <>
              {session === null && (
                <span className="badge mr-auto tabular-nums">{t("remainingSuspects", { count: remaining })}</span>
              )}
              <button type="button" className="btn btn-ghost" disabled={busy} onClick={onClose}>{t("close")}</button>
              {loadFailed ? (
                <button type="button" className="btn btn-secondary" onClick={() => setError("")}>
                  <RefreshCw />{translate("common.retry")}
                </button>
              ) : session === null && (
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busy || remaining < 1}
                  onClick={() => void run("start", async () => {
                    showSession(await startModBisect({ presetId, pinnedGoodHashes, versionDir }));
                  })}
                >
                  {pending === "start" ? <Loader2 className="animate-spin" /> : <Play />}
                  {t(pending === "start" ? "starting" : "startButton")}
                </button>
              )}
            </>
          ) : (
            <>
              {session.status === "running" && (
                <>
                  <div className="flex w-full flex-wrap gap-2">
                    {verdicts.map(({ value, label, hint, icon: Icon, style }) => (
                      <button
                        key={value}
                        type="button"
                        className={`btn flex-1 ${style}`}
                        title={t(hint)}
                        aria-description={t(hint)}
                        disabled={busy}
                        onClick={() => void run(value, async () => {
                          showSession(await recordModBisectVerdict(session.sessionId, value));
                        })}
                      >
                        {pending === value ? <Loader2 className="animate-spin" /> : <Icon />}
                        {t(pending === value ? "recording" : label)}
                      </button>
                    ))}
                  </div>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm mr-auto"
                    disabled={busy || !session.canUndo}
                    onClick={() => void run("undo", async () => {
                      showSession(await undoModBisectStep(session.sessionId));
                    })}
                  >
                    {pending === "undo" ? <Loader2 className="animate-spin" /> : <Undo2 />}{t("undo")}
                  </button>
                </>
              )}
              <button
                type="button"
                className={session.status === "running" ? "btn btn-danger-soft btn-sm" : "btn btn-secondary"}
                title={t("finishCleanup")}
                disabled={busy}
                onClick={() => void run("finish", async () => {
                  await finishModBisectSession(session.sessionId);
                  onClose();
                })}
              >
                {pending === "finish" ? <Loader2 className="animate-spin" /> : <Trash2 />}
                {session.status === "running" ? t(pending === "finish" ? "aborting" : "abort") : t("finishCleanup")}
              </button>
              {hasCulprits && disabledCount === undefined && (
                <button
                  type="button"
                  className="btn btn-danger"
                  disabled={busy || checked.size === 0}
                  onClick={() => void run("disable", async () => {
                    const result = await disableBisectCulprits(session.sessionId, [...checked]);
                    setDisabledCount(result.disabledHashes.length);
                    setChecked(new Set(result.disabledHashes));
                    onPresetChanged?.();
                  })}
                >
                  {pending === "disable" ? <Loader2 className="animate-spin" /> : <Ban />}
                  {pending === "disable" ? t("disabling") : t("disableCulpritsButton", { count: checked.size })}
                </button>
              )}
            </>
          )}
        </div>
      </div>
    </dialog>
  );
}
