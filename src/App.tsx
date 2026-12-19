import { getCurrentWindow } from "@tauri-apps/api/window";
import { ArrowRight, Box, Compass, FolderUp, Gamepad2, Loader2, Plus, Sparkles, Wand2 } from "lucide-react";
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
import { PresetHeader } from "./components/PresetHeader";
import { ProgressToast } from "./components/ProgressToast";
import { Sidebar } from "./components/Sidebar";
import { TitleBar } from "./components/TitleBar";
import { VersionsView } from "./components/VersionsView";
import { AccountManagerModal } from "./components/modals/AccountManagerModal";
import { AddFromLibraryModal } from "./components/modals/AddFromLibraryModal";
import { AppUpdateModal } from "./components/modals/AppUpdateModal";
import { ExportModal } from "./components/modals/ExportModal";
import { ImportModal } from "./components/modals/ImportModal";
import { InstallJavaModal } from "./components/modals/InstallJavaModal";
import { MissingDepsModal } from "./components/modals/MissingDepsModal";
import { MissingJavaModal } from "./components/modals/MissingJavaModal";
import { PresetFormModal } from "./components/modals/PresetFormModal";
import { SettingsModal } from "./components/modals/SettingsModal";
import { SwitchConfirmModal } from "./components/modals/SwitchConfirmModal";
import { UpdateModsModal } from "./components/modals/UpdateModsModal";
import { FeatureTour } from "./components/onboarding/FeatureTour";
import { SetupWizardModal } from "./components/onboarding/SetupWizardModal";
import { useAppStore } from "./store/useAppStore";
import type { GameLogEvent, PresetSummary } from "./types";

export default function App() {
  const init = useAppStore((s) => s.init);
  const initialized = useAppStore((s) => s.initialized);
  const activeView = useAppStore((s) => s.activeView);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const currentDetail = useAppStore((s) => s.currentDetail);
  const selectedPresetId = useAppStore((s) => s.selectedPresetId);
  const pendingImportPreview = useAppStore((s) => s.pendingImportPreview);
  const setProgress = useAppStore((s) => s.setProgress);
  const createPreset = useAppStore((s) => s.createPreset);
  const updatePreset = useAppStore((s) => s.updatePreset);
  const importJars = useAppStore((s) => s.importJars);
  const openImportPreview = useAppStore((s) => s.openImportPreview);
  const clearImportPreview = useAppStore((s) => s.clearImportPreview);
  const appendGameLogs = useAppStore((s) => s.appendGameLogs);
  const handleGameExit = useAppStore((s) => s.handleGameExit);
  const showInstallJavaModal = useAppStore((s) => s.showInstallJavaModal);
  const installJavaInitialMajor = useAppStore((s) => s.installJavaInitialMajor);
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

  const [dragging, setDragging] = useState(false);
  const [showCreateModal, setShowCreateModal] = useState(false);
  const [editingPreset, setEditingPreset] = useState<PresetSummary | null>(null);
  const [exportingPreset, setExportingPreset] = useState<PresetSummary | null>(null);
  const [showSwitchModal, setShowSwitchModal] = useState(false);
  const [showAddFromLib, setShowAddFromLib] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [showUpdateModal, setShowUpdateModal] = useState(false);
  const [showMissingDepsModal, setShowMissingDepsModal] = useState(false);

  useEffect(() => {
    void init();
  }, [init]);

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
          const zipFile = paths.find((p) => p.toLowerCase().endsWith(".zip"));
          const jarFiles = paths.filter((p) => {
            const lower = p.toLowerCase();
            return lower.endsWith(".jar") || lower.endsWith(".jar.disabled");
          });
          if (zipFile) {
            void openImportPreview(zipFile);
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
  }, [importJars, openImportPreview]);

  const handleImportPresetClick = async () => {
    const zipPath = await api.pickImportZip();
    if (zipPath) {
      await openImportPreview(zipPath);
    }
  };

  const existingHashesInPreset = useMemo(
    () => new Set(currentDetail?.mods.map((m) => m.modHash) ?? []),
    [currentDetail],
  );

  return (
    <div className="h-screen w-screen flex flex-col bg-[var(--bg-app)] text-[var(--text-primary)] overflow-hidden">
      <TitleBar onOpenSettings={() => setShowSettings(true)} />

      <div className="flex-1 flex min-h-0 overflow-hidden">
        <Sidebar
          onCreatePreset={() => setShowCreateModal(true)}
          onExportPreset={(preset) => setExportingPreset(preset)}
          onImportPresetClick={() => void handleImportPresetClick()}
        />

        {/* Main Stage */}
        <main className="flex-1 flex flex-col min-w-0 min-h-0 overflow-hidden">
          {!initialized ? (
            <div
              role="status"
              className="flex-1 flex flex-col items-center justify-center gap-3 text-xs text-[var(--text-muted)] animate-fade-in"
            >
              <div className="w-11 h-11 rounded-2xl bg-gradient-to-br from-emerald-400 to-emerald-600 flex items-center justify-center shadow-lg shadow-emerald-500/25">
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
            <VersionsView />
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
                onOpenSwitchModal={() => setShowSwitchModal(true)}
                onOpenExportModal={() => setExportingPreset(currentDetail.preset)}
                onOpenAddFromLibrary={() => setShowAddFromLib(true)}
                onOpenSettings={() => setShowSettings(true)}
                onOpenUpdateModal={() => setShowUpdateModal(true)}
                onOpenMissingDepsModal={() => setShowMissingDepsModal(true)}
              />
              <ModList key={currentDetail.preset.id} detail={currentDetail} />
            </>
          ) : (
            /* Welcome Onboarding View */
            <div className="flex-1 min-h-0 overflow-y-auto flex p-8">
              <div className="m-auto max-w-2xl w-full text-center animate-fade-in">
                <div className="relative w-16 h-16 mx-auto">
                  <div className="absolute inset-0 rounded-3xl bg-emerald-500/30 blur-xl" aria-hidden="true" />
                  <div className="relative w-16 h-16 rounded-3xl bg-gradient-to-br from-emerald-400 to-teal-600 flex items-center justify-center shadow-xl shadow-emerald-500/25 ring-1 ring-inset ring-white/20">
                    <Box className="w-8 h-8 text-white" />
                  </div>
                </div>
                <div className="mt-6 space-y-2">
                  <h1 className="text-2xl font-bold tracking-tight text-[var(--text-primary)]">
                    欢迎使用 CraftShelf
                  </h1>
                  <p className="max-w-md mx-auto text-sm text-[var(--text-secondary)] leading-relaxed">
                    极速、安全的 Minecraft 本地 Mod 管理器。按整合包构建多套预设，一键无损切换游戏目录，并可打包分享完整预设给好友。
                  </p>
                  <div className="pt-2 flex items-center justify-center gap-2 flex-wrap">
                    <button
                      type="button"
                      onClick={() => startSetupWizard()}
                      className="btn btn-primary"
                    >
                      <Wand2 />
                      进入全套配置向导
                    </button>
                    <button
                      type="button"
                      onClick={() => startFeatureTour()}
                      className="btn btn-secondary"
                    >
                      <Compass className="text-[var(--accent)]" />
                      30 秒功能导览
                    </button>
                  </div>
                </div>

                <div className="mt-8 grid grid-cols-1 sm:grid-cols-3 gap-3">
                  {[
                    {
                      step: 1,
                      title: "管理游戏版本",
                      desc: "自动识别已有版本，或安装 Forge / Fabric / OptiFine",
                      icon: <Gamepad2 className="w-4.5 h-4.5" />,
                      tile: "bg-emerald-500/12 text-emerald-500",
                      onClick: () => setActiveView("versions"),
                    },
                    {
                      step: 2,
                      title: "新建空白预设",
                      desc: "按游戏版本与加载器自由搭配模组",
                      icon: <Plus className="w-4.5 h-4.5" />,
                      tile: "bg-sky-500/12 text-sky-500",
                      onClick: () => setShowCreateModal(true),
                    },
                    {
                      step: 3,
                      title: "导入分享包",
                      desc: "选择或直接拖入 .mcpreset.zip 还原",
                      icon: <FolderUp className="w-4.5 h-4.5" />,
                      tile: "bg-violet-500/12 text-violet-500",
                      onClick: () => void handleImportPresetClick(),
                    },
                  ].map((card) => (
                    <button
                      key={card.step}
                      type="button"
                      onClick={card.onClick}
                      className="group card card-interactive p-4 text-left flex flex-col gap-3 hover:-translate-y-0.5"
                    >
                      <div className="flex items-center justify-between">
                        <span className={`w-9 h-9 rounded-xl grid place-items-center ${card.tile}`}>
                          {card.icon}
                        </span>
                        <span className="text-[10px] font-semibold tabular-nums text-[var(--text-faint)]">
                          STEP {card.step}
                        </span>
                      </div>
                      <div className="space-y-1">
                        <div className="flex items-center gap-1 text-[13px] font-semibold text-[var(--text-primary)]">
                          {card.title}
                          <ArrowRight className="w-3.5 h-3.5 text-[var(--text-faint)] opacity-0 -translate-x-1 group-hover:opacity-100 group-hover:translate-x-0 transition-all" />
                        </div>
                        <p className="text-[11px] leading-relaxed text-[var(--text-muted)]">{card.desc}</p>
                      </div>
                    </button>
                  ))}
                </div>

                <div className="mt-6 inline-flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] bg-[var(--bg-surface)] px-3 py-1.5 rounded-full border border-[var(--border-subtle)]">
                  <Sparkles className="w-3.5 h-3.5 text-emerald-500" />
                  提示：随时可以将 <code className="text-[var(--text-secondary)]">.jar</code> 或{" "}
                  <code className="text-[var(--text-secondary)]">.mcpreset.zip</code> 直接拖入窗口导入
                </div>
              </div>
            </div>
          )}
          <GameConsoleDrawer />
        </main>

        <ModDetailDrawer />
      </div>

      {/* Overlays & Modals */}
      <DropOverlay
        visible={dragging}
        targetPresetName={activeView === "preset" ? (currentDetail?.preset.name ?? null) : null}
      />

      <ProgressToast />

      {showCreateModal && (
        <PresetFormModal
          onClose={() => setShowCreateModal(false)}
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

      {showSwitchModal && selectedPresetId && (
        <SwitchConfirmModal
          presetId={selectedPresetId}
          onClose={() => setShowSwitchModal(false)}
        />
      )}

      {exportingPreset && (
        <ExportModal preset={exportingPreset} onClose={() => setExportingPreset(null)} />
      )}

      {pendingImportPreview && (
        <ImportModal
          key={pendingImportPreview.zipPath}
          preview={pendingImportPreview}
          onClose={clearImportPreview}
        />
      )}

      {showAddFromLib && selectedPresetId && (
        <AddFromLibraryModal
          presetId={selectedPresetId}
          existingHashes={existingHashesInPreset}
          onClose={() => setShowAddFromLib(false)}
        />
      )}

      {showSettings && <SettingsModal onClose={() => setShowSettings(false)} />}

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

      {showInstallJavaModal && (
        <InstallJavaModal
          initialMajor={installJavaInitialMajor}
          onClose={closeInstallJavaModal}
        />
      )}

      {missingJavaPrompt && (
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

      {showAppUpdateModal && appUpdateInfo && (
        <AppUpdateModal
          info={appUpdateInfo}
          onClose={closeAppUpdateModal}
          onOpenSettings={() => {
            closeAppUpdateModal();
            setShowSettings(true);
          }}
        />
      )}

      <FeatureTour />

      <AnimatePresence>
        {onboardingMode === "wizard" && <SetupWizardModal key="setup-wizard" />}
      </AnimatePresence>
    </div>
  );
}
