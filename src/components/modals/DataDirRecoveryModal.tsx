import { open } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, CheckCircle2, FolderOpen, Loader2, RefreshCw, RotateCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";
import type { DataDirRecoveryAction } from "../../types";
import { getErrorMessage as formatAppError, isCancelledError } from "../../utils/errors";

type Action = DataDirRecoveryAction | "restart";

export function DataDirRecoveryModal() {
  const { t } = useTranslation();
  const recovery = useTaskStore((s) => s.dataDirRecovery);
  const pushToast = useAppStore((s) => s.pushToast);
  const dialog = useRef<HTMLDialogElement>(null);
  const [pending, setPending] = useState<Action | null>(null);
  const [error, setError] = useState("");

  // Only retry and relocate leave a resolved custom directory pending restart.
  const visible = recovery && (recovery.needsRecovery || recovery.source !== "default");
  useEffect(() => {
    const element = dialog.current;
    if (!visible || !element) return;
    element.showModal();
    // Do not give the pointer-clearing action initial keyboard focus.
    element.querySelector<HTMLButtonElement>(".btn-primary")?.focus();
    return () => element.close();
  }, [visible]);

  if (!recovery || !visible) return null;
  const restartRequired = !recovery.needsRecovery;
  const busy = pending !== null;

  const run = async (action: Action) => {
    if (busy) return;
    setPending(action);
    setError("");
    try {
      if (action === "restart") {
        await api.restartApp();
        return;
      }
      let newPath: string | null = null;
      if (action === "relocate") {
        newPath = await open({
          directory: true,
          multiple: false,
          title: t("dataDirRecovery.pickDirTitle"),
        });
        if (!newPath) return;
      }
      await useTaskStore.getState().resolveDataDirRecovery(action, newPath);
      if (action === "use_default") {
        pushToast("success", t("dataDirRecovery.switchedToDefaultToast"));
      }
    } catch (e) {
      if (!isCancelledError(e)) setError(formatAppError(e, t("common.unknown")));
    } finally {
      setPending(null);
    }
  };

  return (
    <dialog
      ref={dialog}
      aria-labelledby="data-dir-recovery-title"
      aria-describedby="data-dir-recovery-description"
      aria-busy={busy}
      onCancel={(e) => e.preventDefault()}
      className="modal-panel m-auto max-w-2xl text-[var(--text-primary)] backdrop:bg-[var(--bg-overlay)] backdrop:backdrop-blur-sm"
    >
      <div className="modal-header">
        <div className="modal-icon">
          {restartRequired ? <CheckCircle2 /> : <AlertTriangle />}
        </div>
        <div className="flex-1">
          <h2 id="data-dir-recovery-title" className="modal-title" aria-live="polite">
            {restartRequired ? t("dataDirRecovery.restartingTitle") : t("dataDirRecovery.title")}
          </h2>
          <p id="data-dir-recovery-description" className="modal-subtitle">
            {restartRequired ? t("dataDirRecovery.restartingDesc") : t("dataDirRecovery.subtitle")}
          </p>
        </div>
      </div>
      <div className="modal-body space-y-3">
        {!restartRequired && <p>{t("dataDirRecovery.body")}</p>}
        <dl className="well grid grid-cols-[auto_1fr] items-baseline gap-x-4 gap-y-2 p-3">
          <dt className="text-[var(--text-muted)]">{t("dataDirRecovery.configuredPathLabel")}</dt>
          <dd className="break-all font-mono select-text">{recovery.configuredDir}</dd>
          {!restartRequired && (
            <>
              <dt className="text-[var(--text-muted)]">{t("dataDirRecovery.activePathLabel")}</dt>
              <dd className="break-all font-mono select-text">{recovery.activeDir}</dd>
              <dt className="text-[var(--text-muted)]">{t("dataDirRecovery.errorLabel")}</dt>
              <dd className="break-all select-text">{formatAppError(recovery.errorMessage, t("common.unknown"))}</dd>
            </>
          )}
        </dl>
        {error && (
          <p role="alert" className="break-all select-text text-[var(--danger)]">
            {restartRequired ? error : t("dataDirRecovery.actionFailedToast", { error })}
          </p>
        )}
      </div>
      <div className="modal-footer flex-wrap">
        {restartRequired ? (
          <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void run("restart")}>
            {busy ? <Loader2 className="animate-spin" /> : <RotateCw />}
            {t("dataDirRecovery.restartNowBtn")}
          </button>
        ) : (
          <>
            <button type="button" className="btn btn-ghost mr-auto" disabled={busy} onClick={() => void run("use_default")}>
              {pending === "use_default" && <Loader2 className="animate-spin" />}
              {t("dataDirRecovery.useDefaultBtn")}
            </button>
            <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void run("relocate")}>
              {pending === "relocate" ? <Loader2 className="animate-spin" /> : <FolderOpen />}
              {t("dataDirRecovery.relocateBtn")}
            </button>
            <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void run("retry")}>
              {pending === "retry" ? <Loader2 className="animate-spin" /> : <RefreshCw />}
              {t("dataDirRecovery.retryBtn")}
            </button>
          </>
        )}
      </div>
    </dialog>
  );
}
