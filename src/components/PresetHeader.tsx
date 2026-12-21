import {
  AlertTriangle,
  ArrowUpCircle,
  CheckCircle2,
  Copy,
  Edit3,
  FolderOpen,
  Gamepad2,
  GitBranch,
  Loader2,
  MoreHorizontal,
  Play,
  RefreshCw,
  Share2,
  SlidersHorizontal,
  Sparkles,
  Stethoscope,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { useState } from "react";
import { checkInstanceHealth } from "../api/health";
import { api } from "../api/tauri";
import { useEscapeKey } from "../hooks/useEscapeKey";
import { tBisect } from "../i18n/domains/bisect";
import { issueBadge, tConflicts } from "../i18n/domains/conflicts";
import { tHealth } from "../i18n/domains/health";
import { useTranslation } from "../i18n/useTranslation";
import { useAppStore } from "../store/useAppStore";
import type { InstalledVersion, PresetDetail } from "../types";
import type { InstanceHealthReport } from "../types/health";
import {
  CONNECTOR_BRIDGE_STYLE,
  formatBytes,
  getLoaderStyle,
  normalizePathForCompare,
} from "../utils/format";
import { shouldOpenPreLaunchHealthModal } from "../utils/preLaunchGate";
import {
  allowsFabricBridge,
  countEnabledBridgedMods,
  hasSinytraConnector,
} from "../utils/modLoader";
import { isMigrationLocked, MIGRATION_LOCK_MESSAGE } from "../utils/migrationGuards";
import { PageHeader } from "./layout/PageHeader";
import { ModBisectModal } from "./modals/ModBisectModal";
import { ActionMenu, type ActionMenuItem } from "./ui/ActionMenu";
import { Tooltip } from "./ui/Tooltip";

export interface PresetHealthCheckOpenOptions {
  gameRootId?: string | null;
  version?: InstalledVersion | null;
  initialReport?: InstanceHealthReport | null;
  launchOnProceed?: boolean;
}

interface PresetHeaderProps {
  detail: PresetDetail;
  onEditPreset: () => void;
  onOpenSwitchModal: () => void;
  onOpenExportModal: () => void;
  onOpenAddFromLibrary?: () => void;
  onOpenSettings: () => void;
  onOpenUpdateModal: () => void;
  onOpenMissingDepsModal: () => void;
  onOpenHealthCheck?: (options?: PresetHealthCheckOpenOptions) => void;
}

export function PresetHeader({
  detail,
  onEditPreset,
  onOpenSwitchModal,
  onOpenExportModal,
  onOpenSettings,
  onOpenUpdateModal,
  onOpenMissingDepsModal,
  onOpenHealthCheck,
}: PresetHeaderProps) {
  const { t, locale } = useTranslation();
  const { preset, issues } = detail;
  const config = useAppStore((s) => s.config);
  const syncPreview = useAppStore((s) => s.syncPreview);
  const deletePreset = useAppStore((s) => s.deletePreset);
  const clonePreset = useAppStore((s) => s.clonePreset);
  const refreshSyncStatus = useAppStore((s) => s.refreshSyncStatus);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const pushToast = useAppStore((s) => s.pushToast);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const launchProfile = useAppStore((s) => s.launchProfile);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const launchingVersionId = useAppStore((s) => s.launchingVersionId);
  const runningGames = useAppStore((s) => s.runningGames);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);
  const migrationLocked = isMigrationLocked(migrationPendingRestart);
  const setShowConsole = useAppStore((s) => s.setShowConsole);

  const [issuesExpanded, setIssuesExpanded] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [showBisectModal, setShowBisectModal] = useState(false);
  const [checkingPreLaunch, setCheckingPreLaunch] = useState(false);

  useEscapeKey(() => setConfirmDelete(false), !confirmDelete);

  const isVersionCompatible = (v: InstalledVersion) => {
    if (preset.mcVersion && v.mcVersion.toLowerCase() !== preset.mcVersion.toLowerCase()) {
      return false;
    }
    const presetLoader = preset.loader.toLowerCase();
    if (presetLoader && presetLoader !== "mixed" && presetLoader !== "unknown") {
      const expectedLoader = presetLoader === "forge-legacy" ? "forge" : presetLoader;
      const hasLoader = v.addons.some((a) => a.kind.toLowerCase() === expectedLoader);
      if (!hasLoader) return false;
    }
    return true;
  };

  const matchedVersion =
    (config?.gameModsDir
      ? installedVersions.find(
          (v) =>
            normalizePathForCompare(v.modsDir) === normalizePathForCompare(config.gameModsDir!) &&
            isVersionCompatible(v),
        )
      : undefined) ??
    installedVersions.find(
      (v) => v.id.toLowerCase() === preset.name.toLowerCase() && isVersionCompatible(v),
    ) ??
    null;

  const matchedRootId = matchedVersion
    ? (gameRoots.find(
        (r) => normalizePathForCompare(r.path) === normalizePathForCompare(matchedVersion.rootPath),
      )?.id ?? config?.activeGameRootId ?? null)
    : (config?.activeGameRootId ?? null);

  const handleLaunchMatched = async (version: InstalledVersion) => {
    if (launchingVersionId || checkingPreLaunch || migrationLocked) return;
    if (!launchProfile?.preLaunchHealthCheck) {
      void launchGameVersion({
        rootPath: version.rootPath,
        versionId: version.id,
        syncPresetId: preset.id,
      });
      return;
    }
    setCheckingPreLaunch(true);
    try {
      const report = await checkInstanceHealth(preset.id, matchedRootId, version.id);
      if (shouldOpenPreLaunchHealthModal(report, { autoSyncPreset: true })) {
        onOpenHealthCheck?.({
          gameRootId: matchedRootId,
          version,
          initialReport: report,
          launchOnProceed: true,
        });
        return;
      }
      void launchGameVersion({
        rootPath: version.rootPath,
        versionId: version.id,
        syncPresetId: preset.id,
      });
    } catch {
      pushToast("info", tHealth(locale, "preLaunchCheckFailed"));
      onOpenHealthCheck?.({
        gameRootId: matchedRootId,
        version,
        launchOnProceed: true,
      });
    } finally {
      setCheckingPreLaunch(false);
    }
  };

  const isMatchedLaunching = matchedVersion != null && launchingVersionId === matchedVersion.id;
  const isMatchedRunning =
    matchedVersion != null &&
    runningGames.some(
      (g) =>
        g.versionId === matchedVersion.id &&
        normalizePathForCompare(g.rootPath) === normalizePathForCompare(matchedVersion.rootPath),
    );

  const loaderStyle = getLoaderStyle(preset.loader);
  const hasConnector = hasSinytraConnector(detail.mods);
  const connectorBridgeActive = allowsFabricBridge(preset.loader, hasConnector);
  const bridgedModCount = countEnabledBridgedMods(detail.mods, preset.loader, hasConnector);
  const isActive = config?.activePresetId === preset.id;
  const matchedSyncPreview = syncPreview?.presetId === preset.id ? syncPreview : null;
  const isInSync = isActive && matchedSyncPreview?.isInSync === true;
  const hasGameDir = Boolean(config?.gameModsDir);
  const errorCount = issues.filter((i) => i.severity === "error").length;
  const hasMissingDeps = issues.some((i) => i.kind === "missing_dependency");

  const overflowItems: ActionMenuItem[] = [
    {
      id: "check-updates",
      label: t("presets.header.checkUpdates"),
      icon: <ArrowUpCircle className="w-3.5 h-3.5" />,
      disabled: preset.totalMods === 0,
      onSelect: onOpenUpdateModal,
    },
    {
      id: "bisect-conflicts",
      label: tBisect(locale, "entryButton"),
      icon: <GitBranch className="w-3.5 h-3.5" />,
      disabled: preset.enabledMods === 0,
      onSelect: () => setShowBisectModal(true),
    },
    ...(hasGameDir
      ? [
          {
            id: "open-dir",
            label: t("presets.header.openSyncDir"),
            icon: <FolderOpen className="w-3.5 h-3.5" />,
            onSelect: () => {
              void api
                .openFolderInExplorer(config!.gameModsDir!)
                .catch((e) => pushToast("error", t("errors.generic", { error: String(e) })));
            },
          },
        ]
      : []),
    {
      id: "change-dir",
      label: t("presets.header.changeSyncDir"),
      icon: <SlidersHorizontal className="w-3.5 h-3.5" />,
      onSelect: onOpenSettings,
    },
    {
      id: "edit-preset",
      label: t("presets.contextMenu.edit"),
      icon: <Edit3 className="w-3.5 h-3.5" />,
      dividerBefore: true,
      onSelect: onEditPreset,
    },
    {
      id: "clone-preset",
      label: t("presets.contextMenu.clone"),
      icon: <Copy className="w-3.5 h-3.5" />,
      onSelect: () => {
        void clonePreset(preset.id, `${preset.name} (${t("presets.cloneSuffix")})`);
      },
    },
    {
      id: "export-preset",
      label: t("presets.header.exportSharePack"),
      icon: <Share2 className="w-3.5 h-3.5" />,
      onSelect: onOpenExportModal,
    },
    {
      id: "delete-preset",
      label: t("presets.contextMenu.delete"),
      icon: <Trash2 className="w-3.5 h-3.5" />,
      dividerBefore: true,
      danger: true,
      onSelect: () => setConfirmDelete(true),
    },
  ];

  const renderPrimaryActions = () => {
    if (!hasGameDir && !matchedVersion) {
      return (
        <Tooltip content={t("presets.header.bindDirTooltip")}>
          <button type="button" onClick={onOpenSettings} className="btn btn-primary">
            <FolderOpen />
            {t("presets.header.bindDir")}
          </button>
        </Tooltip>
      );
    }

    if (matchedVersion && isMatchedRunning) {
      return (
        <Tooltip content={t("presets.header.runningTooltip", { versionId: matchedVersion.id })}>
          <button
            type="button"
            onClick={() => setShowConsole(true)}
            className="btn btn-secondary"
          >
            <span
              className="w-1.5 h-1.5 rounded-full bg-[var(--accent)] animate-pulse"
              aria-hidden="true"
            />
            <Terminal />
            {t("presets.header.viewLogs")}
          </button>
        </Tooltip>
      );
    }

    if (matchedVersion && isMatchedLaunching) {
      return (
        <Tooltip content={t("presets.header.launchingTooltip", { versionId: matchedVersion.id })}>
          <span className="inline-flex">
            <button type="button" disabled className="btn btn-primary">
              <Loader2 className="animate-spin" />
              {t("presets.header.launching")}
            </button>
          </span>
        </Tooltip>
      );
    }

    if (matchedVersion && !isInSync) {
      return (
        <>
          {hasGameDir && (
            <Tooltip content={t("presets.header.syncOnlyTooltip")}>
              <button type="button" onClick={onOpenSwitchModal} className="btn btn-secondary">
                {t("presets.header.syncOnly")}
              </button>
            </Tooltip>
          )}
          <Tooltip
            content={
              migrationLocked
                ? MIGRATION_LOCK_MESSAGE
                : launchingVersionId
                  ? t("presets.header.launchBusyTooltip")
                  : t("presets.header.syncAndLaunchTooltip", { versionId: matchedVersion.id })
            }
          >
            <span className="inline-flex">
              <button
                type="button"
                disabled={Boolean(launchingVersionId) || checkingPreLaunch || migrationLocked}
                onClick={() => void handleLaunchMatched(matchedVersion)}
                className="btn btn-primary"
              >
                {checkingPreLaunch ? (
                  <Loader2 className="animate-spin" />
                ) : (
                  <Play className="fill-current" />
                )}
                {t("presets.header.syncAndLaunch")}
              </button>
            </span>
          </Tooltip>
        </>
      );
    }

    if (matchedVersion && isInSync) {
      return (
        <Tooltip
          content={
            migrationLocked
              ? MIGRATION_LOCK_MESSAGE
              : launchingVersionId
                ? t("presets.header.launchBusyTooltip")
                : t("presets.header.launchTooltip", { versionId: matchedVersion.id })
          }
        >
          <span className="inline-flex">
            <button
              type="button"
              disabled={Boolean(launchingVersionId) || checkingPreLaunch || migrationLocked}
              onClick={() => void handleLaunchMatched(matchedVersion)}
              className="btn btn-primary"
            >
              {checkingPreLaunch ? <Loader2 className="animate-spin" /> : <Gamepad2 />}
              {t("presets.header.launchGame")}
            </button>
          </span>
        </Tooltip>
      );
    }

    if (!isInSync) {
      return (
        <Tooltip
          content={
            isActive
              ? t("presets.header.syncMismatchTooltip")
              : t("presets.header.syncSwitchTooltip")
          }
        >
          <button type="button" onClick={onOpenSwitchModal} className="btn btn-primary">
            <RefreshCw />
            {t("presets.header.syncPreset")}
          </button>
        </Tooltip>
      );
    }

    return (
      <div role="status" className="inline-flex items-center gap-0.5 text-xs text-[var(--text-muted)]">
        <span className="inline-flex items-center gap-1.5 px-2 h-8 text-[var(--text-secondary)]">
          <CheckCircle2 className="w-3.5 h-3.5 text-[var(--accent)]" />
          {t("presets.header.inSync")}
        </span>
        <Tooltip content={t("presets.header.recheckSync")}>
          <button
            type="button"
            aria-label={t("presets.header.recheckSync")}
            onClick={() => void refreshSyncStatus(preset.id)}
            className="btn-icon"
          >
            <RefreshCw />
          </button>
        </Tooltip>
      </div>
    );
  };

  return (
    <>
      <PageHeader
        title={
          <span className="inline-flex items-center gap-2 min-w-0 max-w-full">
            <span
              className="w-1.5 h-1.5 rounded-full shrink-0"
              style={{ backgroundColor: preset.accentColor || "#10B981" }}
              aria-hidden="true"
            />
            <span
              className="truncate text-[18px] font-semibold tracking-tight leading-6"
              title={preset.name}
            >
              {preset.name}
            </span>
          </span>
        }
        meta={
          <div className="flex items-center gap-1.5 text-xs text-[var(--text-muted)] min-w-0 overflow-hidden whitespace-nowrap">
            {preset.mcVersion && (
              <>
                <span className="font-mono shrink-0">MC {preset.mcVersion}</span>
                <span aria-hidden="true" className="opacity-45">
                  ·
                </span>
              </>
            )}
            <span className="shrink-0">{loaderStyle.label}</span>
            {connectorBridgeActive && (
              <Tooltip
                content={
                  bridgedModCount > 0
                    ? t("presets.header.connectorBridgeTooltipWithCount", {
                        loader: loaderStyle.label,
                        count: bridgedModCount,
                      })
                    : t("presets.header.connectorBridgeTooltip", {
                        loader: loaderStyle.label,
                      })
                }
              >
                <span
                  className={`badge shrink-0 cursor-help ${CONNECTOR_BRIDGE_STYLE.bg} ${CONNECTOR_BRIDGE_STYLE.text} ${CONNECTOR_BRIDGE_STYLE.border}`}
                >
                  {t("presets.header.connectorBridgeLabel")}
                </span>
              </Tooltip>
            )}
            <span aria-hidden="true" className="opacity-45">
              ·
            </span>
            <span className="tabular-nums shrink-0">
              {t("presets.metaEnabled", { enabled: preset.enabledMods, total: preset.totalMods })}
            </span>
            <span aria-hidden="true" className="opacity-45">
              ·
            </span>
            <span className="tabular-nums shrink-0">{formatBytes(preset.totalSize)}</span>

            {hasGameDir && !isInSync && matchedSyncPreview && !matchedSyncPreview.isInSync && (
              <>
                <span aria-hidden="true" className="opacity-45">
                  ·
                </span>
                <span
                  className="tabular-nums shrink-0 text-[var(--text-secondary)]"
                  title={t("presets.header.pendingSyncTooltip", {
                    add: matchedSyncPreview.toAdd.length,
                    remove: matchedSyncPreview.toRemove.length,
                  })}
                >
                  {t("presets.header.pendingSync", {
                    add: matchedSyncPreview.toAdd.length,
                    remove: matchedSyncPreview.toRemove.length,
                  })}
                </span>
              </>
            )}

            {issues.length > 0 && (
              <>
                <span aria-hidden="true" className="opacity-45">
                  ·
                </span>
                <button
                  type="button"
                  onClick={() => setIssuesExpanded((v) => !v)}
                  aria-expanded={issuesExpanded}
                  className={`inline-flex items-center gap-1 px-1.5 py-0.5 -my-0.5 rounded-[var(--radius-sm)] font-medium transition-colors shrink-0 ${
                    errorCount > 0
                      ? "text-[var(--danger)] hover:bg-rose-500/10"
                      : "text-[var(--warning)] hover:bg-amber-500/10"
                  }`}
                >
                  <AlertTriangle className="w-3 h-3 shrink-0" aria-hidden="true" />
                  <span className="tabular-nums">
                    {t("presets.header.issueCount", { count: issues.length })}
                  </span>
                </button>
              </>
            )}
          </div>
        }
        actions={
          <div className="flex items-center gap-1.5 shrink-0">
            {onOpenHealthCheck && (
              <button
                type="button"
                onClick={() =>
                  onOpenHealthCheck({
                    gameRootId: matchedRootId,
                    version: matchedVersion,
                    launchOnProceed: Boolean(matchedVersion),
                  })
                }
                className="btn btn-sm btn-secondary"
              >
                <Stethoscope aria-hidden="true" />
                {tConflicts(locale, "healthCheck")}
              </button>
            )}
            {renderPrimaryActions()}
            <ActionMenu
              align="right"
              trigger={<MoreHorizontal className="w-4 h-4" />}
              triggerLabel={t("presets.header.morePresetActions")}
              triggerTooltip={t("presets.header.morePresetActions")}
              triggerClassName="btn btn-secondary w-8 px-0 text-[var(--text-secondary)]"
              items={overflowItems}
            />
          </div>
        }
      >
        {issues.length > 0 && issuesExpanded && (
          <div
            className={`mx-5 mb-2.5 rounded-[var(--radius-lg)] border text-xs overflow-hidden animate-fade-in ${
              errorCount > 0
                ? "bg-rose-500/6 border-rose-500/25"
                : "bg-amber-500/6 border-amber-500/25"
            }`}
          >
            <div className="flex items-center justify-between gap-2 px-3 py-1.5 border-b border-[var(--border-subtle)]">
              <span
                className={`flex items-center gap-1.5 font-medium ${
                  errorCount > 0
                    ? "text-rose-700 dark:text-rose-300"
                    : "text-amber-700 dark:text-amber-300"
                }`}
              >
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                {t("presets.header.issuesHeader", { count: issues.length })}
                {errorCount > 0 && t("presets.header.issuesConflicts", { count: errorCount })}
              </span>
              <div className="flex items-center gap-1.5 shrink-0">
                {hasMissingDeps && (
                  <button
                    type="button"
                    onClick={onOpenMissingDepsModal}
                    className="btn btn-sm btn-soft"
                  >
                    <Sparkles />
                    {t("presets.header.fixMissingDeps")}
                  </button>
                )}
                <button
                  type="button"
                  aria-label={t("presets.header.collapseIssues")}
                  onClick={() => setIssuesExpanded(false)}
                  className="btn-icon btn-icon-sm"
                >
                  <X />
                </button>
              </div>
            </div>
            <ul className="px-3 py-2 space-y-1 max-h-40 overflow-y-auto text-[11px] leading-relaxed">
              {issues.map((issue, idx) => {
                const badge = issueBadge(locale, issue);
                return (
                  <li key={idx} className="flex items-start gap-2">
                    <span className={`badge rounded-full shrink-0 ${badge.danger ? "badge-danger" : "badge-warning"}`}>
                      {badge.label}
                    </span>
                    <span className="min-w-0 break-words text-[var(--text-secondary)]">
                      {issue.message}
                    </span>
                  </li>
                );
              })}
            </ul>
          </div>
        )}
      </PageHeader>

      {showBisectModal && (
        <ModBisectModal
          presetId={preset.id}
          presetName={preset.name}
          enabledMods={detail.mods
            .filter((item) => item.enabled)
            .map((item) => ({
              modHash: item.modHash,
              modId: item.modInfo.modId,
              name: item.modInfo.name,
              version: item.modInfo.version,
              fileName: item.fileName,
            }))}
          versionDir={matchedVersion?.versionDir ?? null}
          onClose={() => setShowBisectModal(false)}
          onPresetChanged={() => {
            void refreshAll();
          }}
        />
      )}

      {confirmDelete && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby="delete-preset-confirm-title"
          onClick={(e) => {
            if (e.target === e.currentTarget) setConfirmDelete(false);
          }}
          className="modal-backdrop"
        >
          <div className="modal-panel max-w-sm">
            <div className="modal-header">
              <div className="min-w-0">
                <h2 id="delete-preset-confirm-title" className="modal-title">
                  <Trash2 className="text-[var(--danger)]" />
                  {t("presets.deleteConfirm.title", { name: preset.name })}
                </h2>
              </div>
              <button
                type="button"
                aria-label={t("common.close")}
                onClick={() => setConfirmDelete(false)}
                className="modal-close"
              >
                <X />
              </button>
            </div>
            <div className="modal-body text-[var(--text-secondary)]">
              {t("presets.deleteConfirm.body")}
            </div>
            <div className="modal-footer">
              <button
                type="button"
                onClick={() => setConfirmDelete(false)}
                className="btn btn-ghost"
              >
                {t("common.cancel")}
              </button>
              <button
                type="button"
                onClick={() => {
                  setConfirmDelete(false);
                  void deletePreset(preset.id);
                }}
                className="btn btn-danger"
              >
                <Trash2 />
                {t("presets.deleteConfirm.confirm")}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
