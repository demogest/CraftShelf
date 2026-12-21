import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Box,
  Compass,
  HelpCircle,
  ListChecks,
  Loader2,
  Maximize2,
  Minimize2,
  Minus,
  Settings,
  Wand2,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { TOUR_ANCHORS } from "../config/onboarding";
import { useTranslation } from "../i18n/useTranslation";
import { useAppStore } from "../store/useAppStore";
import { useTaskStore } from "../store/useTaskStore";
import { isActiveTask, TaskCenterDrawer } from "./TaskCenterDrawer";
import { Tooltip } from "./ui/Tooltip";

const toolBtn =
  "w-7 h-7 rounded-md flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors";
const winBtn =
  "h-full w-11 flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors focus-visible:outline-offset-[-2px]";

export function TitleBar() {
  return (
    <>
      <WindowHeader />
      <TaskCenterDrawer />
    </>
  );
}

function TaskCenterButton() {
  const { t } = useTranslation();
  const toggleTaskCenter = useTaskStore((s) => s.toggleTaskCenter);
  const open = useTaskStore((s) => s.showTaskCenter);
  const count = useTaskStore((s) => s.taskOrder.filter((id) => isActiveTask(s.tasks[id])).length);
  const hasFailures = useTaskStore((s) =>
    s.failedDownloads.length > 0 ||
    s.taskOrder.some((id) => s.tasks[id].status === "failed" || s.tasks[id].failedItems.length > 0),
  );
  const tooltip = count > 0 ? t("taskCenter.openTooltip", { count }) : t("taskCenter.openIdleTooltip");

  return (
    <Tooltip side="bottom" content={tooltip}>
      <button type="button" onClick={toggleTaskCenter} aria-expanded={open}
        aria-label={hasFailures && !count ? `${tooltip} · ${t("taskCenter.statuses.failed")}` : tooltip}
        className={`${toolBtn} relative ${open ? "bg-[var(--bg-hover)] text-[var(--text-primary)]" : ""}`}>
        {count > 0 ? (
          <>
            <Loader2 className="size-4 motion-safe:animate-spin text-[var(--accent-text)]" />
            <span aria-hidden="true" className="absolute -right-0.5 -top-0.5 min-w-3.5 rounded-full bg-[var(--accent-text)] px-0.5 text-[10px] leading-3.5 font-semibold tabular-nums text-[var(--bg-surface)]">
              {count > 99 ? "99+" : count}
            </span>
          </>
        ) : (
          <>
            <ListChecks className="size-4" />
            {hasFailures && <span aria-hidden="true" className="absolute right-0.5 top-0.5 size-1.5 rounded-full bg-[var(--warning)]" />}
          </>
        )}
      </button>
    </Tooltip>
  );
}

function WindowHeader() {
  const { t } = useTranslation();
  const openSettings = useAppStore((s) => s.openSettings);
  const startFeatureTour = useAppStore((s) => s.startFeatureTour);
  const startSetupWizard = useAppStore((s) => s.startSetupWizard);
  const appUpdateInfo = useAppStore((s) => s.appUpdateInfo);
  const updatingApp = useAppStore((s) => s.updatingApp);
  const appUpdateProgress = useAppStore((s) => s.appUpdateProgress);
  const openAppUpdateModal = useAppStore((s) => s.openAppUpdateModal);

  const [maximized, setMaximized] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const helpMenuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!helpOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      if (helpMenuRef.current && !helpMenuRef.current.contains(e.target as Node)) {
        setHelpOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setHelpOpen(false);
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [helpOpen]);

  useEffect(() => {
    let disposed = false;
    const win = getCurrentWindow();
    win
      .isMaximized()
      .then((val) => {
        if (!disposed) setMaximized(val);
      })
      .catch(() => {});
    let unlisten: (() => void) | undefined;
    win
      .onResized(() => {
        if (disposed) return;
        win
          .isMaximized()
          .then((val) => {
            if (!disposed) setMaximized(val);
          })
          .catch(() => {});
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
  }, []);

  const win = getCurrentWindow();

  const showUpdateBadge =
    Boolean(appUpdateInfo?.hasUpdate) && (!appUpdateInfo?.isIgnored || updatingApp);
  const updatePct =
    updatingApp && appUpdateProgress
      ? appUpdateProgress.stage === "downloading"
        ? appUpdateProgress.totalBytes > 0
          ? Math.min(
              100,
              Math.round((appUpdateProgress.downloadedBytes / appUpdateProgress.totalBytes) * 100),
            )
          : null
        : 100
      : null;

  return (
    <header
      data-tauri-drag-region
      className="h-9 shrink-0 flex items-center justify-between pl-3 bg-[var(--bg-sidebar)] border-b border-[var(--border-subtle)] select-none"
    >
      {/* Left: Compact Brand */}
      <div data-tauri-drag-region className="flex items-center gap-2 shrink-0">
        <div className="w-5 h-5 rounded-md bg-gradient-to-br from-emerald-400 to-emerald-600 flex items-center justify-center shrink-0 pointer-events-none">
          <Box className="w-3 h-3 text-white stroke-[2.5]" />
        </div>
        <span
          data-tauri-drag-region
          className="font-semibold text-[13px] tracking-tight text-[var(--text-primary)]"
        >
          {t("titleBar.appName")}
        </span>
      </div>

      {/* Center: Empty Window Drag Region */}
      <div data-tauri-drag-region className="flex-1 h-full min-w-[24px]" />

      {/* Right: Compact Update Indicator + Help + Settings + Native Window Controls */}
      <div data-tauri-drag-region className="h-full flex items-center justify-end gap-0.5 shrink-0">
        {showUpdateBadge && appUpdateInfo && (
          <Tooltip
            side="bottom"
            content={
              updatingApp
                ? t("titleBar.updatingTooltip", { version: appUpdateInfo.latestVersion })
                : t("titleBar.updateAvailableTooltip", { version: appUpdateInfo.latestVersion })
            }
          >
            <button
              type="button"
              onClick={openAppUpdateModal}
              className="mr-1 h-6 px-2 rounded-full flex items-center gap-1.5 text-[11px] font-medium bg-emerald-500/12 hover:bg-emerald-500/20 border border-emerald-500/35 text-[var(--accent-text)] transition-colors shrink-0"
            >
              {updatingApp ? (
                <>
                  <Loader2 className="w-3 h-3 animate-spin shrink-0" />
                  <span className="tabular-nums font-mono">
                    {updatePct !== null ? `${updatePct}%` : t("titleBar.updatingLabel")}
                  </span>
                </>
              ) : (
                <>
                  <span className="relative flex h-1.5 w-1.5 shrink-0" aria-hidden="true">
                    <span className="animate-ping absolute inline-flex h-full w-full rounded-full bg-emerald-400 opacity-75" />
                    <span className="relative inline-flex rounded-full h-1.5 w-1.5 bg-emerald-500" />
                  </span>
                  <span className="truncate max-w-[100px] font-mono">
                    v{appUpdateInfo.latestVersion}
                  </span>
                </>
              )}
            </button>
          </Tooltip>
        )}

        <TaskCenterButton />

        <div ref={helpMenuRef} className="relative">
          <Tooltip side="bottom" content={helpOpen ? null : t("titleBar.helpTooltip")}>
            <button
              type="button"
              data-tour={TOUR_ANCHORS.titlebarHelp}
              aria-label={t("titleBar.helpTooltip")}
              aria-expanded={helpOpen}
              aria-haspopup="menu"
              onClick={() => setHelpOpen((v) => !v)}
              className={`${toolBtn} ${helpOpen ? "bg-[var(--bg-hover)] text-[var(--text-primary)]" : ""}`}
            >
              <HelpCircle className="w-4 h-4" />
            </button>
          </Tooltip>

          {helpOpen && (
            <div
              role="menu"
              aria-label={t("titleBar.helpMenuLabel")}
              className="absolute right-0 top-full mt-1 w-56 p-1 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-[var(--shadow-xl)] z-50 animate-fade-in"
            >
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setHelpOpen(false);
                  startFeatureTour();
                }}
                className="w-full px-2.5 py-2 rounded-md text-left hover:bg-[var(--bg-hover)] transition-colors flex items-start gap-2.5"
              >
                <span className="w-6 h-6 rounded-md bg-[var(--accent-soft)] text-[var(--accent-text)] grid place-items-center shrink-0 mt-0.5">
                  <Compass className="w-3.5 h-3.5" />
                </span>
                <span className="min-w-0 space-y-0.5">
                  <span className="block text-xs font-medium text-[var(--text-primary)]">
                    {t("titleBar.featureTourTitle")}
                  </span>
                  <span className="block text-[11px] leading-snug text-[var(--text-muted)]">
                    {t("titleBar.featureTourDesc")}
                  </span>
                </span>
              </button>

              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setHelpOpen(false);
                  startSetupWizard();
                }}
                className="w-full px-2.5 py-2 rounded-md text-left hover:bg-[var(--bg-hover)] transition-colors flex items-start gap-2.5 mt-0.5"
              >
                <span className="w-6 h-6 rounded-md bg-sky-500/12 text-sky-500 grid place-items-center shrink-0 mt-0.5">
                  <Wand2 className="w-3.5 h-3.5" />
                </span>
                <span className="min-w-0 space-y-0.5">
                  <span className="block text-xs font-medium text-[var(--text-primary)]">
                    {t("titleBar.setupWizardTitle")}
                  </span>
                  <span className="block text-[11px] leading-snug text-[var(--text-muted)]">
                    {t("titleBar.setupWizardDesc")}
                  </span>
                </span>
              </button>
            </div>
          )}
        </div>

        <Tooltip side="bottom" content={t("titleBar.settingsTooltip")}>
          <button
            type="button"
            data-tour={TOUR_ANCHORS.titlebarSettings}
            onClick={() => openSettings("appearance")}
            aria-label={t("titleBar.settingsTooltip")}
            className={toolBtn}
          >
            <Settings className="w-4 h-4" />
          </button>
        </Tooltip>

        <div data-tauri-drag-region className="w-px h-3.5 bg-[var(--border-strong)] mx-1.5 shrink-0" />

        <div className="h-full flex items-stretch shrink-0">
          <button
            type="button"
            onClick={() => void win.minimize()}
            aria-label={t("titleBar.minimize")}
            className={winBtn}
          >
            <Minus className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={() => void win.toggleMaximize()}
            aria-label={maximized ? t("titleBar.restore") : t("titleBar.maximize")}
            className={winBtn}
          >
            {maximized ? <Minimize2 className="w-3 h-3" /> : <Maximize2 className="w-3 h-3" />}
          </button>
          <button
            type="button"
            onClick={() => void win.close()}
            aria-label={t("titleBar.close")}
            className="h-full w-11 flex items-center justify-center text-[var(--text-secondary)] hover:text-white hover:bg-rose-600 active:bg-rose-700 transition-colors focus-visible:outline-offset-[-2px]"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>
    </header>
  );
}
