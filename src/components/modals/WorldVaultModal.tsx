import { open } from "@tauri-apps/plugin-dialog";
import { Archive, FolderOpen, Info, Loader2, RotateCcw, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import {
  deleteVaultWorldBackup,
  getWorldBackupVaultConfig,
  listVaultWorldBackups,
  restoreVaultWorldBackup,
  setWorldBackupVaultDir,
} from "../../api/saveVault";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { tSaveVault } from "../../i18n/domains/saveVault";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type { VaultWorldBackup, WorldVaultConfig } from "../../types/saveVault";
import { getErrorMessage } from "../../utils/errors";
import { formatBytes } from "../../utils/format";

interface Props {
  open: boolean;
  onClose: () => void;
  versions: Array<{ id: string; gameDir: string }>;
  onRestored?: () => void;
}

type Selection = { action: "restore" | "delete"; backup: VaultWorldBackup };

export function WorldVaultModal({ open, ...props }: Props) {
  return open ? <VaultDialog {...props} /> : null;
}

function VaultDialog({ versions, onClose, onRestored }: Omit<Props, "open">) {
  const { locale } = useTranslation();
  const t = tSaveVault.bind(null, locale);
  const pushToast = useAppStore((s) => s.pushToast);
  const [vault, setVault] = useState<{ config: WorldVaultConfig; backups: VaultWorldBackup[] }>();
  const [loadError, setLoadError] = useState("");
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false);
  const [selection, setSelection] = useState<Selection>();
  const [targetId, setTargetId] = useState("");
  const [folder, setFolder] = useState("");
  const target = versions.find((v) => v.id === targetId);
  const restoring = selection?.action === "restore";
  const loading = !vault && !loadError;

  useEffect(() => {
    let active = true;
    Promise.all([getWorldBackupVaultConfig(), listVaultWorldBackups()])
      .then(([config, backups]) => {
        if (active) setVault({ config, backups });
      })
      .catch((error) => {
        if (active) setLoadError(getErrorMessage(error));
      });
    return () => { active = false; };
  }, [revision]);

  function reload() {
    setVault(undefined);
    setLoadError("");
    setRevision((n) => n + 1);
  }

  function cancel() {
    if (selection) setSelection(undefined);
    else onClose();
  }
  useEscapeKey(cancel, busy);

  async function changeFolder(reset: boolean) {
    setBusy(true);
    try {
      const dir = reset ? null : await open({
        directory: true,
        multiple: false,
        title: t("chooseDir"),
      });
      if (!reset && !dir) return;
      await setWorldBackupVaultDir(dir);
      pushToast("success", t("dirChanged"));
      reload();
    } catch (error) {
      pushToast("error", t("failed", { error: getErrorMessage(error) }));
    } finally {
      setBusy(false);
    }
  }

  async function confirm() {
    if (busy || !selection) return;
    const { backup, action } = selection;
    setBusy(true);
    try {
      if (action === "restore") {
        if (!target) return;
        const name = folder.trim() || null;
        await restoreVaultWorldBackup(target.gameDir, backup.fileName, name);
        pushToast("success", t("restored", { world: name ?? backup.worldName, version: target.id }));
        onRestored?.();
      } else {
        await deleteVaultWorldBackup(backup.fileName);
        pushToast("success", t("backupDeleted", { world: backup.worldName }));
        reload();
      }
      setSelection(undefined);
    } catch (error) {
      pushToast("error", t("failed", { error: getErrorMessage(error) }));
    } finally {
      setBusy(false);
    }
  }

  function describe(backup: VaultWorldBackup) {
    const date = new Date(backup.createdAt);
    return (
      <div className="min-w-0 space-y-1 wrap-anywhere">
        <div className="flex items-center flex-wrap gap-2">
          <strong className="text-[var(--text-primary)]">{backup.worldName}</strong>
          <span className="rounded bg-[var(--accent-soft)] px-1.5 text-[11px] text-[var(--accent)]">
            {backup.sourceVersionId ? t("source", { version: backup.sourceVersionId }) : t("unknownSource")}
          </span>
        </div>
        <div className="tabular-nums text-[var(--text-muted)]">
          {Number.isNaN(date.getTime()) ? backup.createdAt : date.toLocaleString(locale)}
          {" · "}{formatBytes(backup.size)}
        </div>
        {backup.notes && <p className="whitespace-pre-wrap">{backup.notes}</p>}
      </div>
    );
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="vault-title"
      className="modal-backdrop"
      onClick={(event) => { if (!busy && event.target === event.currentTarget) cancel(); }}
    >
      <div className="modal-panel max-w-2xl">
        <div className="modal-header">
          <h2 className="modal-title" id="vault-title">
            <Archive className="text-[var(--accent)]" />
            {selection ? t(restoring ? "restore" : "deleteBackup") : t("title")}
          </h2>
          <button type="button" className="modal-close" disabled={busy} aria-label={t("close")} onClick={onClose}>
            <X />
          </button>
        </div>
        {selection ? (
          <div className="modal-body space-y-4 text-[var(--text-secondary)]">
            <div>
              {describe(selection.backup)}
              <p className="font-mono text-[11px] break-all">{selection.backup.fileName}</p>
            </div>
            {restoring && (
              <div className="grid gap-3 sm:grid-cols-2">
                <label className="space-y-1 min-w-0">
                  <span>{t("target")}</span>
                  <select
                    className="input w-full"
                    autoFocus
                    disabled={busy}
                    value={target?.id ?? ""}
                    onChange={(e) => setTargetId(e.target.value)}
                  >
                    <option value="" disabled>{t("selectVersion")}</option>
                    {versions.map((v) => <option key={v.id} value={v.id}>{v.id}</option>)}
                  </select>
                </label>
                <label className="space-y-1 min-w-0">
                  <span>{t("folder")}</span>
                  <input
                    className="input w-full"
                    disabled={busy}
                    placeholder={selection.backup.worldName}
                    value={folder}
                    onChange={(e) => setFolder(e.target.value)}
                  />
                </label>
              </div>
            )}
            <p role="alert" className="rounded-lg bg-amber-500/10 p-3 text-amber-800 dark:text-amber-200 wrap-anywhere">
              {restoring
                ? t("overwrite", { world: folder.trim() || selection.backup.worldName })
                : t("deleteWarning")}
            </p>
          </div>
        ) : (
          <div className="modal-body space-y-4 text-[var(--text-secondary)]">
            <div className="flex items-start gap-2 rounded-lg bg-[var(--accent-soft)] p-3">
              <Info className="size-4 shrink-0 mt-0.5 text-[var(--accent)]" />
              <div>
                <p className="font-medium text-[var(--text-primary)]">{t("worldBackups")}</p>
                <p>{t("otherBackups")}</p>
              </div>
            </div>
            <section className="space-y-2">
              {vault && (
                <>
                  <div className="flex justify-between gap-2 font-medium text-[var(--text-primary)]">
                    <span>{t(vault.config.isCustom ? "customDir" : "defaultDir")}</span>
                    <span className="tabular-nums">
                      {t("summary", { count: vault.config.backupCount, size: formatBytes(vault.config.totalBytes) })}
                    </span>
                  </div>
                  <p className="font-mono break-all select-text">{vault.config.vaultDir}</p>
                </>
              )}
              <div className="flex flex-wrap gap-2">
                <button type="button" className="btn btn-sm btn-secondary" disabled={busy || loading} onClick={() => void changeFolder(false)}>
                  <FolderOpen />{t("chooseDir")}
                </button>
                <button type="button" className="btn btn-sm btn-ghost" disabled={busy || loading || vault?.config.isCustom === false} onClick={() => void changeFolder(true)}>
                  <RotateCcw />{t("resetDir")}
                </button>
              </div>
              <p className="text-[11px] text-[var(--text-muted)]">{t("dirHint")}</p>
            </section>
            {loading && <p role="status" className="flex items-center gap-2"><Loader2 className="size-4 animate-spin" />{t("loading")}</p>}
            {loadError && (
              <div role="alert" className="space-y-2 text-[var(--danger)] break-all">
                <p>{t("loadFailed", { error: loadError })}</p>
                <button type="button" className="btn btn-secondary" disabled={busy} onClick={reload}>{t("retry")}</button>
              </div>
            )}
            {vault && (vault.backups.length === 0 ? (
              <div className="empty-state">
                <Archive className="size-6 text-[var(--text-muted)]" />
                <strong>{t("empty")}</strong>
                <p>{t("emptyHint")}</p>
              </div>
            ) : (
              <>
                {!versions.length && <p>{t("noVersions")}</p>}
                <ul className="divide-y divide-[var(--border-subtle)] border-t border-[var(--border-subtle)]">
                  {vault.backups.map((backup) => (
                    <li key={backup.fileName} className="flex flex-wrap items-center justify-between gap-2 py-3">
                      {describe(backup)}
                      <div className="flex gap-1">
                        <button
                          type="button"
                          className="btn btn-sm btn-secondary"
                          disabled={busy || !versions.length}
                          onClick={() => {
                            setTargetId("");
                            setFolder("");
                            setSelection({ action: "restore", backup });
                          }}
                        >
                          <RotateCcw />{t("restore")}
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm btn-ghost text-[var(--danger)]"
                          disabled={busy}
                          onClick={() => setSelection({ action: "delete", backup })}
                        >
                          <Trash2 />{t("deleteBackup")}
                        </button>
                      </div>
                    </li>
                  ))}
                </ul>
              </>
            ))}
          </div>
        )}
        <div className="modal-footer">
          <button type="button" className="btn btn-ghost" disabled={busy} onClick={cancel}>
            {t(selection ? "cancel" : "close")}
          </button>
          {selection && (
            <button
              type="button"
              className={restoring ? "btn btn-primary" : "btn btn-danger"}
              disabled={busy || (restoring && !target)}
              onClick={() => void confirm()}
            >
              {busy && <Loader2 className="animate-spin" />}
              {t(restoring ? "confirmRestore" : "confirmDelete")}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
