import { getCurrentWindow } from "@tauri-apps/api/window";
import { AlertTriangle, Box, Compass, FolderUp, Gamepad2, Link2, Loader2, Plus, RotateCcw, Wand2 } from "lucide-react";
import { AnimatePresence } from "motion/react";
import { useEffect, useMemo, useState } from "react";
import { api } from "./api/tauri";
import { DiscoverView } from "./components/DiscoverView";
import { DropOverlay } from "./components/DropOverlay";
import { EnvironmentView } from "./components/EnvironmentView";
import { GameConsoleDrawer } from "./components/GameConsoleDrawer";
import { LibraryView } from "./components/LibraryView";
import { ModDetailDrawer } from "./components/ModDetailDrawer";
import { ModList } from "./components/ModList";
import { PresetHeader, type PresetHealthCheckOpenOptions } from "./components/PresetHeader";
import { ProgressToast } from "./components/ProgressToast";
import { Sidebar } from "./components/Sidebar";
import { TitleBar } from "./components/TitleBar";
import { VersionsView } from "./components/VersionsView";
import { AccountManagerModal } from "./components/modals/AccountManagerModal";
import { AddFromLibraryModal } from "./components/modals/AddFromLibraryModal";
import { AppUpdateModal } from "./components/modals/AppUpdateModal";
import { CrashReportModal } from "./components/modals/CrashReportModal";
import { DataDirRecoveryModal } from "./components/modals/DataDirRecoveryModal";
import { ExportModal } from "./components/modals/ExportModal";
import { ExternalLinkModal } from "./components/modals/ExternalLinkModal";
import { HealthCheckModal } from "./components/modals/HealthCheckModal";
import { ImportModal } from "./components/modals/ImportModal";
import { LinkImportModal } from "./components/modals/LinkImportModal";
import { ModpackUpgradeModal } from "./components/modals/ModpackUpgradeModal";
import { ProtocolPromptModal } from "./components/modals/ProtocolPromptModal";
import { InstallJavaModal } from "./components/modals/InstallJavaModal";
import { MissingDepsModal } from "./components/modals/MissingDepsModal";
import { MissingJavaModal } from "./components/modals/MissingJavaModal";
import { PresetFormModal, type PresetFormDefaults } from "./components/modals/PresetFormModal";
import { SettingsModal } from "./components/modals/SettingsModal";
import { SwitchConfirmModal } from "./components/modals/SwitchConfirmModal";
import { UpdateModsModal } from "./components/modals/UpdateModsModal";
import { FeatureTour } from "./components/onboarding/FeatureTour";
import { SetupWizardModal } from "./components/onboarding/SetupWizardModal";
import { GlobalContextMenu } from "./components/ui/ContextMenu";
import { useTranslation } from "./i18n/useTranslation";
import { useAppStore } from "./store/useAppStore";
import type { GameLogEvent, PresetSummary } from "./types";
import { getErrorMessage } from "./utils/errors";

export default function App() {
  const { t } = useTranslation();
  const init = useAppStore((s) => s.init);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const selectPreset = useAppStore((s) => s.selectPreset);
  const preLaunchHealthPrompt = useAppStore((s) => s.preLaunchHealthPrompt);
  const dismissPreLaunchHealthPrompt = useAppStore((s) => s.dismissPreLaunchHealthPrompt);
  const initialized = useAppStore((s) => s.initialized);
  const activeView = useAppStore((s) => s.activeView);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const currentDetail = useAppStore((s) => s.currentDetail);
  const selectedPresetId = useAppStore((s) => s.selectedPresetId);
  const pendingModpackPreview = useAppStore((s) => s.pendingModpackPreview);
  const pendingModpackPreviewSeq = useAppStore((s) => s.pendingModpackPreviewSeq);
  const pendingModpackForceFresh = useAppStore((s) => s.pendingModpackForceFresh);
  const pendingModpackUpgrade = useAppStore((s) => s.pendingModpackUpgrade);
  const pendingModpackUpgradeSeq = useAppStore((s) => s.pendingModpackUpgradeSeq);
  const setProgress = useAppStore((s) => s.setProgress);
  const createPreset = useAppStore((s) => s.createPreset);
  const updatePreset = useAppStore((s) => s.updatePreset);
  const importJars = useAppStore((s) => s.importJars);
  const openModpackPreview = useAppStore((s) => s.openModpackPreview);
  const clearModpackPreview = useAppStore((s) => s.clearModpackPreview);
  const clearModpackUpgrade = useAppStore((s) => s.clearModpackUpgrade);
  const returnToModpackImport = useAppStore((s) => s.returnToModpackImport);
  const appendGameLogs = useAppStore((s) => s.appendGameLogs);
  const handleGameExit = useAppStore((s) => s.handleGameExit);
  const showInstallJavaModal = useAppStore((s) => s.showInstallJavaModal);
  const installJavaInitialMajor = useAppStore((s) => s.installJavaInitialMajor);
  const openInstallJavaModal = useAppStore((s) => s.openInstallJavaModal);
  const closeInstallJavaModal = useAppStore((s) => s.closeInstallJavaModal);
  const missingJavaPrompt = useAppStore((s) => s.missingJavaPrompt);
  const dismissMissingJavaPrompt = useAppStore((s) => s.dismissMissingJavaPrompt);
  const onboardingMode = useAppStore((s) => s.onboardingMode);
  const startFeatureTour = useAppStore((s) => s.startFeatureTour);
  const startSetupWizard = useAppStore((s) => s.startSetupWizard);
  const showAccountModal = useAppStore((s) => s.showAccountModal);
  const accountModalInitialTab = useAppStore((s) => s.accountModalInitialTab);
  const closeAccountModal = useAppStore((s) => s.closeAccountModal);
  const appUpdateInfo = useAppStore((s) => s.appUpdateInfo);
  const showAppUpdateModal = useAppStore((s) => s.showAppUpdateModal);
  const closeAppUpdateModal = useAppStore((s) => s.closeAppUpdateModal);
  const setAppUpdateProgress = useAppStore((s) => s.setAppUpdateProgress);
  const settingsTab = useAppStore((s) => s.settingsTab);
  const openSettings = useAppStore((s) => s.openSettings);
  const closeSettings = useAppStore((s) => s.closeSettings);
  const openLinkImportModal = useAppStore((s) => s.openLinkImportModal);
  const showLinkImportModal = useAppStore((s) => s.showLinkImportModal);
  const showProtocolPrompt = useAppStore((s) => s.showProtocolPrompt);
  const linkActive = useAppStore((s) => !!(s.activeExternalLink || s.resolvingExternalUrl));
  const linkDialogOpen = linkActive || showLinkImportModal || showProtocolPrompt;
  const promptChecked = useAppStore((s) => s.protocolPromptCheckedThisSession);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);
  const runningGames = useAppStore((s) => s.runningGames);
  const crashReport = useAppStore((s) => s.crashReport);
  const showCrashReportModal = useAppStore((s) => s.showCrashReportModal);
  const closeCrashReportModal = useAppStore((s) => s.closeCrashReportModal);
  const pushToast = useAppStore((s) => s.pushToast);
  const [confirmBannerRestart, setConfirmBannerRestart] = useState(false);
  const [deepLinks, setDeepLinks] = useState<string[]>([]);
  const [modpackFiles, setModpackFiles] = useState<string[]>([]);
  const [openingModpack, setOpeningModpack] = useState(false);
  const [linksReady, setLinksReady] = useState(false);

  const [dragging, setDragging] = useState(false);
  const [showCreateModal, setShowCreateModal] = useState(false);
  const [createPresetDefaults, setCreatePresetDefaults] = useState<PresetFormDefaults | null>(null);
  const openCreatePreset = (defaults?: PresetFormDefaults) => {
    setCreatePresetDefaults(defaults ?? null);
    setShowCreateModal(true);
  };
  const [editingPreset, setEditingPreset] = useState<PresetSummary | null>(null);
  const [exportingPreset, setExportingPreset] = useState<PresetSummary | null>(null);
  const [switchingPreset, setSwitchingPreset] = useState<PresetSummary | null>(null);
  const [showAddFromLib, setShowAddFromLib] = useState(false);
  const [showUpdateModal, setShowUpdateModal] = useState(false);
  const [showMissingDepsModal, setShowMissingDepsModal] = useState(false);
  const [healthCheckContext, setHealthCheckContext] = useState<PresetHealthCheckOpenOptions | null>(
    null,
  );

  useEffect(() => {
    void init();
  }, [init]);

  useEffect(() => {
    if (!initialized) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let unlistenModpack: (() => void) | undefined;
    const subscribe = async () => {
      try {
        unlisten = await api.onDeepLinkReceived((url) => {
          if (!disposed) setDeepLinks((queue) => [...queue, url]);
        });
        if (disposed) return unlisten();
        unlistenModpack = await api.onModpackFileReceived((filePath) => {
          if (!disposed) setModpackFiles((queue) => [...queue, filePath]);
        });
        if (disposed) {
          unlisten();
          return unlistenModpack();
        }
        // Draining switches Rust to live events. Keep earlier payloads ahead of any
        // events that arrived while the IPC responses were in flight.
        const [pendingLinks, pendingPacks] = await Promise.all([
          api.takePendingDeepLinks(),
          api.takePendingModpackFiles(),
        ]);
        if (!disposed) {
          setDeepLinks((queue) => [...pendingLinks, ...queue]);
          setModpackFiles((queue) => [...pendingPacks, ...queue]);
        }
      } catch (e) {
        if (!disposed) useAppStore.getState().pushToast("error", t("errors.deepLinkReceiveFailed", { error: getErrorMessage(e) }));
      } finally {
        if (!disposed) setLinksReady(true);
      }
    };
    void subscribe();
    return () => {
      disposed = true;
      unlisten?.();
      unlistenModpack?.();
    };
  }, [initialized]);

  useEffect(() => {
    if (!initialized || !linksReady || onboardingMode !== "idle" || linkActive ||
        pendingModpackPreview || pendingModpackUpgrade || openingModpack ||
        (!deepLinks.length && !modpackFiles.length && promptChecked)) return;
    // Some dialogs (including marketplace details) are owned by child views.
    // Wait for them to close so one Escape press never dismisses two dialogs.
    const processNext = () => {
      const state = useAppStore.getState();
      if (state.activeExternalLink || state.resolvingExternalUrl || state.pendingModpackPreview || state.pendingModpackUpgrade) return;
      if (deepLinks.length) {
        setDeepLinks((queue) => queue.slice(1));
        void state.handleExternalLink(deepLinks[0]);
      } else if (modpackFiles.length) {
        setModpackFiles((queue) => queue.slice(1));
        setOpeningModpack(true);
        void state.openModpackPreview(modpackFiles[0]).finally(() => setOpeningModpack(false));
      } else {
        state.checkStartupProtocolPrompt();
      }
    };
    if (!document.querySelector(".modal-backdrop")) return processNext();
    const observer = new MutationObserver(() => {
      if (document.querySelector(".modal-backdrop")) return;
      observer.disconnect();
      processNext();
    });
    observer.observe(document.body, { childList: true, subtree: true });
    return () => observer.disconnect();
  }, [initialized, linksReady, onboardingMode, linkActive, pendingModpackPreview, pendingModpackUpgrade, openingModpack, deepLinks, modpackFiles, promptChecked]);

  // Refresh mod lists when background startup metadata/icon cache upgrade finishes
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    api
      .onModsMetadataUpgraded(() => {
        if (!disposed) void refreshAll();
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [refreshAll]);

  // Listen to backend progress events
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    api
      .onProgress((evt) => {
        if (!disposed) setProgress(evt);
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [setProgress]);

  // Listen to app auto-updater download/apply progress events
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    api
      .onAppUpdateProgress((evt) => {
        if (!disposed) setAppUpdateProgress(evt);
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [setAppUpdateProgress]);

  // Listen to Minecraft stdout/stderr logs (batched via rAF) and exit events
  useEffect(() => {
    let disposed = false;
    let unLog: (() => void) | undefined;
    let unExit: (() => void) | undefined;
    let pendingLogs: GameLogEvent[] = [];
    let rafId: number | null = null;

    const flushLogs = () => {
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
        rafId = null;
      }
      if (pendingLogs.length > 0) {
        const batch = pendingLogs;
        pendingLogs = [];
        appendGameLogs(batch);
      }
    };

    api
      .onGameLog((evt) => {
        if (disposed) return;
        pendingLogs.push(evt);
        if (rafId === null) {
          rafId = window.requestAnimationFrame(flushLogs);
        }
      })
      .then((fn) => {
        if (disposed) fn();
        else unLog = fn;
      })
      .catch(() => {});

    api
      .onGameExit((evt) => {
        if (disposed) return;
        flushLogs();
        handleGameExit(evt);
      })
      .then((fn) => {
        if (disposed) fn();
        else unExit = fn;
      })
      .catch(() => {});

    return () => {
      disposed = true;
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
        rafId = null;
      }
      pendingLogs = [];
      unLog?.();
      unExit?.();
    };
  }, [appendGameLogs, handleGameExit]);

  // Listen to native OS file drag-and-drop events (zero-copy local paths)
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    getCurrentWindow()
      .onDragDropEvent((event) => {
        if (disposed) return;
        const payload = event.payload;
        if (payload.type === "over" || payload.type === "enter") {
          setDragging(true);
        } else if (payload.type === "leave") {
          setDragging(false);
        } else if (payload.type === "drop") {
          setDragging(false);
          const paths = payload.paths ?? [];
          const packFile = paths.find((p) => {
            const lower = p.toLowerCase();
            return lower.endsWith(".mrpack") || lower.endsWith(".zip");
          });
          const jarFiles = paths.filter((p) => {
            const lower = p.toLowerCase();
            return lower.endsWith(".jar") || lower.endsWith(".jar.disabled");
          });
          if (packFile) {
            const state = useAppStore.getState();
            if (state.installingModpack) {
              state.pushToast("info", "当前正在安装整合包，请等待安装完成或取消后再拖入新整合包");
              return;
            }
            if (
              state.pendingModpackUpgrade ||
              document.querySelector('[data-modpack-upgrade-modal="true"]')
            ) {
              state.pushToast("info", "当前正在进行整合包同步升级，请先关闭当前窗口后再拖入新整合包");
              return;
            }
            void openModpackPreview(packFile);
          } else if (jarFiles.length > 0) {
            const state = useAppStore.getState();
            const targetId = state.activeView === "preset" ? state.selectedPresetId : null;
            void importJars(jarFiles, targetId);
          }
        }
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [importJars, openModpackPreview]);

  const handleImportPresetClick = async () => {
    const packPath = await api.pickImportZip();
    if (packPath) {
      await openModpackPreview(packPath);
    }
  };

  const existingHashesInPreset = useMemo(
    () => new Set(currentDetail?.mods.map((m) => m.modHash) ?? []),
    [currentDetail],
  );

  const awaitingForceRestart = confirmBannerRestart && runningGames.length > 0;

  const handleRestartAfterMigration = async () => {
    if (runningGames.length > 0 && !confirmBannerRestart) {
      setConfirmBannerRestart(true);
      return;
    }
    try {
      await api.restartApp();
    } catch (e) {
      pushToast("error", `重启应用失败: ${String(e)}`);
    }
  };

  return (
    <div className="h-screen w-screen flex flex-col bg-[var(--bg-app)] text-[var(--text-primary)] overflow-hidden">
      <TitleBar />

      {migrationPendingRestart && (
        <div
          role="alert"
          className="shrink-0 px-4 py-2 bg-amber-500/12 border-b border-amber-500/35 flex items-center justify-between gap-3 text-xs"
        >
          <div className="flex items-center gap-2 min-w-0 text-[var(--text-primary)]">
            <AlertTriangle className="w-4 h-4 shrink-0 text-amber-600 dark:text-amber-400" />
            <span className="min-w-0 truncate">
              数据目录已迁至{" "}
              <span className="font-mono">{migrationPendingRestart.newDataDir}</span>
              ，为防止继续写入旧目录，当前会话已暂停写入操作。
              {awaitingForceRestart && (
                <span className="ml-1 text-amber-700 dark:text-amber-300 font-medium">
                  （仍有 {runningGames.length} 个游戏运行中，再次点击将强制重启）
                </span>
              )}
            </span>
          </div>
          <button
            type="button"
            onClick={() => void handleRestartAfterMigration()}
            className={`btn btn-sm shrink-0 ${
              awaitingForceRestart
                ? "text-white font-semibold bg-amber-500 hover:bg-amber-400"
                : "btn-primary"
            }`}
          >
            <RotateCcw className="w-3.5 h-3.5" />
            {awaitingForceRestart ? "确认强制重启" : "立即重启生效"}
          </button>
        </div>
      )}

      <div className="flex-1 flex min-h-0 overflow-hidden" inert={linkDialogOpen}>
        <Sidebar
          onCreatePreset={openCreatePreset}
          onImportPresetClick={() => void handleImportPresetClick()}
          onEditPreset={(preset) => setEditingPreset(preset)}
          onExportPreset={(preset) => setExportingPreset(preset)}
        />

        {/* Main Stage */}
        <main className="flex-1 flex flex-col min-w-0 min-h-0 relative overflow-hidden">
          {!initialized ? (
            <div
              role="status"
              className="flex-1 flex flex-col items-center justify-center gap-3 text-xs text-[var(--text-muted)] animate-fade-in"
            >
              <div className="w-10 h-10 rounded-xl bg-gradient-to-br from-emerald-400 to-emerald-600 flex items-center justify-center">
                <Box className="w-5 h-5 text-white" />
              </div>
              <span className="flex items-center gap-1.5">
                <Loader2 className="w-3.5 h-3.5 animate-spin text-emerald-500" />
                正在加载 CraftShelf...
              </span>
            </div>
          ) : activeView === "discover" ? (
            <DiscoverView />
          ) : activeView === "versions" ? (
            <VersionsView onCreatePresetForVersion={openCreatePreset} />
          ) : activeView === "environment" ? (
            <EnvironmentView />
          ) : activeView === "library" ? (
            <LibraryView />
          ) : currentDetail ? (
            <>
              <PresetHeader
                key={currentDetail.preset.id}
                detail={currentDetail}
                onEditPreset={() => setEditingPreset(currentDetail.preset)}
                onOpenSwitchModal={() => setSwitchingPreset(currentDetail.preset)}
                onOpenExportModal={() => setExportingPreset(currentDetail.preset)}
                onOpenAddFromLibrary={() => setShowAddFromLib(true)}
                onOpenUpdateModal={() => setShowUpdateModal(true)}
                onOpenMissingDepsModal={() => setShowMissingDepsModal(true)}
                onOpenHealthCheck={(opts) => setHealthCheckContext(opts ?? {})}
              />
              <ModList
                detail={currentDetail}
                onOpenAddFromLibrary={() => setShowAddFromLib(true)}
              />
            </>
          ) : (
            /* Simplified Welcome Empty State */
            <div className="flex-1 min-h-0 overflow-y-auto flex p-8">
              <div className="m-auto max-w-md w-full text-center animate-fade-in space-y-5">
                <div className="w-12 h-12 mx-auto rounded-xl bg-gradient-to-br from-emerald-400 to-emerald-600 flex items-center justify-center">
                  <Box className="w-6 h-6 text-white" />
                </div>
                <div className="space-y-1.5">
                  <h1 className="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
                    {t("presets.welcomeTitle")}
                  </h1>
                  <p className="text-xs text-[var(--text-secondary)] leading-relaxed">
                    {t("presets.welcomeDesc")}
                  </p>
                </div>

                <div className="flex items-center justify-center gap-2 flex-wrap">
                  <button
                    type="button"
                    onClick={() => setShowCreateModal(true)}
                    className="btn btn-primary"
                  >
                    <Plus />
                    {t("presets.createBlank")}
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleImportPresetClick()}
                    className="btn btn-secondary"
                  >
                    <FolderUp />
                    {t("presets.importModpack")}
                  </button>
                  <button
                    type="button"
                    onClick={() => startSetupWizard()}
                    className="btn btn-secondary"
                  >
                    <Wand2 />
                    {t("presets.setupWizard")}
                  </button>
                </div>

                <div className="pt-2 flex items-center justify-center gap-4 text-xs text-[var(--text-muted)]">
                  <button type="button" onClick={openLinkImportModal}
                    className="inline-flex items-center gap-1 hover:text-[var(--text-primary)] transition-colors">
                    <Link2 className="w-3.5 h-3.5" /> {t("presets.linkImport")}
                  </button>
                  <button
                    type="button"
                    onClick={() => setActiveView("versions")}
                    className="inline-flex items-center gap-1 hover:text-[var(--text-primary)] transition-colors"
                  >
                    <Gamepad2 className="w-3.5 h-3.5" />
                    {t("presets.manageVersions")}
                  </button>
                  <span aria-hidden="true" className="opacity-40">
                    ·
                  </span>
                  <button
                    type="button"
                    onClick={() => startFeatureTour()}
                    className="inline-flex items-center gap-1 hover:text-[var(--text-primary)] transition-colors"
                  >
                    <Compass className="w-3.5 h-3.5" />
                    {t("presets.tourCta")}
                  </button>
                </div>

                <p className="text-[11px] text-[var(--text-faint)]">
                  {t("presets.dragDropHint")}
                </p>
              </div>
            </div>
          )}
          <GameConsoleDrawer />
          <ModDetailDrawer />
        </main>
      </div>

      {/* Overlays & Modals */}
      <DropOverlay
        visible={dragging}
        targetPresetName={activeView === "preset" ? (currentDetail?.preset.name ?? null) : null}
      />

      <ProgressToast />

      {showCreateModal && (
        <PresetFormModal
          defaults={createPresetDefaults}
          onClose={() => {
            setShowCreateModal(false);
            setCreatePresetDefaults(null);
          }}
          onSubmit={async (data) => {
            const created = await createPreset(data);
            return created !== null;
          }}
        />
      )}

      {editingPreset && (
        <PresetFormModal
          initial={editingPreset}
          onClose={() => setEditingPreset(null)}
          onSubmit={async (data) => {
            return updatePreset({ ...data, id: editingPreset.id });
          }}
        />
      )}

      {switchingPreset && (
        <SwitchConfirmModal
          presetId={switchingPreset.id}
          initialTargetModsDir={switchingPreset.targetModsDir}
          onClose={() => setSwitchingPreset(null)}
        />
      )}

      {exportingPreset && (
        <ExportModal preset={exportingPreset} onClose={() => setExportingPreset(null)} />
      )}

      {pendingModpackPreview && (
        <ImportModal
          key={`${pendingModpackPreview.filePath}:${pendingModpackPreviewSeq}`}
          preview={pendingModpackPreview}
          forceFreshImport={pendingModpackForceFresh}
          onClose={clearModpackPreview}
        />
      )}

      {pendingModpackUpgrade && (
        <ModpackUpgradeModal
          key={`${pendingModpackUpgrade.installedId ?? "pick"}:${pendingModpackUpgrade.packPath}:${pendingModpackUpgradeSeq}`}
          initialInstalledId={pendingModpackUpgrade.installedId}
          initialPackPath={pendingModpackUpgrade.packPath}
          autoPreview={pendingModpackUpgrade.autoPreview}
          onSwitchToFreshImport={
            pendingModpackUpgrade.sourcePreview
              ? (currentPath) => void returnToModpackImport(currentPath)
              : undefined
          }
          onClose={clearModpackUpgrade}
        />
      )}

      {showAddFromLib && selectedPresetId && (
        <AddFromLibraryModal
          presetId={selectedPresetId}
          existingHashes={existingHashesInPreset}
          onClose={() => setShowAddFromLib(false)}
        />
      )}

      {settingsTab !== null && (
        <SettingsModal initialTab={settingsTab} onClose={closeSettings} />
      )}

      {showUpdateModal && currentDetail && (
        <UpdateModsModal
          preset={currentDetail.preset}
          onClose={() => setShowUpdateModal(false)}
        />
      )}

      {showMissingDepsModal && currentDetail && (
        <MissingDepsModal
          preset={currentDetail.preset}
          onClose={() => setShowMissingDepsModal(false)}
        />
      )}

      {healthCheckContext && currentDetail && (
        <HealthCheckModal
          open={Boolean(healthCheckContext)}
          presetId={currentDetail.preset.id}
          gameRootId={healthCheckContext.gameRootId ?? null}
          versionId={healthCheckContext.version?.id ?? null}
          versionLabel={healthCheckContext.version?.id}
          initialReport={healthCheckContext.initialReport ?? null}
          onClose={() => setHealthCheckContext(null)}
          onOpenMissingDeps={() => {
            setHealthCheckContext(null);
            setShowMissingDepsModal(true);
          }}
          onOpenInstallJava={(major) => {
            setHealthCheckContext(null);
            openInstallJavaModal(major);
          }}
          onOpenInstallVersion={() => {
            setHealthCheckContext(null);
            setActiveView("versions");
          }}
          onProceedLaunch={
            healthCheckContext.launchOnProceed && healthCheckContext.version
              ? () => {
                  const targetVersion = healthCheckContext.version!;
                  const pid = currentDetail.preset.id;
                  setHealthCheckContext(null);
                  void launchGameVersion(
                    {
                      rootPath: targetVersion.rootPath,
                      versionId: targetVersion.id,
                      syncPresetId: pid,
                    },
                    { skipHealthCheck: true },
                  );
                }
              : undefined
          }
          onRefreshAfterFix={() => {
            void refreshAll();
            void refreshEnvironment();
            if (healthCheckContext.version) {
              void refreshInstalledVersions(healthCheckContext.version.rootPath);
            }
          }}
        />
      )}

      {preLaunchHealthPrompt && (
        <HealthCheckModal
          open={Boolean(preLaunchHealthPrompt)}
          presetId={preLaunchHealthPrompt.presetId}
          gameRootId={preLaunchHealthPrompt.gameRootId}
          versionId={preLaunchHealthPrompt.versionId}
          versionLabel={preLaunchHealthPrompt.versionLabel}
          initialReport={preLaunchHealthPrompt.initialReport}
          onClose={dismissPreLaunchHealthPrompt}
          onOpenMissingDeps={(pid) => {
            dismissPreLaunchHealthPrompt();
            void selectPreset(pid);
            setActiveView("preset");
            setShowMissingDepsModal(true);
          }}
          onOpenInstallJava={(major) => {
            dismissPreLaunchHealthPrompt();
            openInstallJavaModal(major);
          }}
          onOpenInstallVersion={() => {
            dismissPreLaunchHealthPrompt();
            setActiveView("versions");
          }}
          onProceedLaunch={() => {
            const pending = preLaunchHealthPrompt.pendingLaunch;
            dismissPreLaunchHealthPrompt();
            void launchGameVersion(pending, { skipHealthCheck: true });
          }}
          onRefreshAfterFix={() => {
            void refreshAll();
            void refreshEnvironment();
            void refreshInstalledVersions(preLaunchHealthPrompt.pendingLaunch.rootPath);
          }}
        />
      )}

      {showInstallJavaModal && (
        <InstallJavaModal
          initialMajor={installJavaInitialMajor}
          onClose={closeInstallJavaModal}
        />
      )}

      {missingJavaPrompt && !linkDialogOpen && (
        <MissingJavaModal
          prompt={missingJavaPrompt}
          onClose={(suppress) => dismissMissingJavaPrompt(suppress)}
        />
      )}

      {showAccountModal && (
        <AccountManagerModal
          initialTab={accountModalInitialTab}
          onClose={closeAccountModal}
        />
      )}

      {showAppUpdateModal && appUpdateInfo && !linkDialogOpen && (
        <AppUpdateModal
          info={appUpdateInfo}
          onClose={closeAppUpdateModal}
          onOpenSettings={() => {
            closeAppUpdateModal();
            openSettings("updates");
          }}
        />
      )}

      {showLinkImportModal && <LinkImportModal />}
      {linkActive && <ExternalLinkModal />}
      {showProtocolPrompt && !linkActive && <ProtocolPromptModal />}

      {showCrashReportModal && crashReport && !linkDialogOpen && (
        <CrashReportModal report={crashReport} onClose={closeCrashReportModal} />
      )}

      <DataDirRecoveryModal />

      <GlobalContextMenu
        onCreatePreset={() => setShowCreateModal(true)}
        onImportPresetClick={() => void handleImportPresetClick()}
      />

      <FeatureTour />

      <AnimatePresence>
        {onboardingMode === "wizard" && <SetupWizardModal key="setup-wizard" />}
      </AnimatePresence>
    </div>
  );
}
