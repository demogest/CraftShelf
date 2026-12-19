import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Box,
  Compass,
  FolderOpen,
  HelpCircle,
  Loader2,
  Maximize2,
  Minimize2,
  Minus,
  Moon,
  Settings,
  Sun,
  Wand2,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { TOUR_ANCHORS } from "../config/onboarding";
import { useAppStore } from "../store/useAppStore";
import { Tooltip } from "./ui/Tooltip";

interface TitleBarProps {
  onOpenSettings: () => void;
}

const toolBtn =
  "w-8 h-8 rounded-lg flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors";
const winBtn =
  "h-full w-11 flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors focus-visible:outline-offset-[-2px]";

export function TitleBar({ onOpenSettings }: TitleBarProps) {
  const config = useAppStore((s) => s.config);
  const toggleTheme = useAppStore((s) => s.toggleTheme);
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
  const isDark = (config?.theme ?? "dark") !== "light";

  const shortDir = config?.gameModsDir
    ? config.gameModsDir.split(/[\\/]/).filter(Boolean).slice(-2).join("\\")
    : null;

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
      className="h-11 shrink-0 grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-3 pl-3 bg-[var(--bg-sidebar)] border-b border-[var(--border-subtle)] select-none"
    >
      {/* Left: Brand */}
      <div data-tauri-drag-region className="flex items-center gap-2.5 pl-1 min-w-0">
        <div className="w-6 h-6 rounded-lg bg-gradient-to-br from-emerald-400 to-emerald-600 flex items-center justify-center shadow-sm shadow-emerald-500/30 shrink-0 pointer-events-none">
          <Box className="w-3.5 h-3.5 text-white stroke-[2.5]" />
        </div>
        <div data-tauri-drag-region className="flex items-baseline gap-2 min-w-0">
          <span
            data-tauri-drag-region
            className="font-semibold text-[13px] tracking-tight text-[var(--text-primary)] shrink-0"
          >
            CraftShelf
          </span>
          <span
            data-tauri-drag-region
            className="text-[11px] text-[var(--text-muted)] hidden lg:inline truncate"
          >
            我的世界本地 Mod 管理器
          </span>
        </div>
      </div>

      {/* Center: Bound Game Dir Pill */}
      <Tooltip
        side="bottom"
        content={
          config?.gameModsDir ? `游戏 mods 目录\n${config.gameModsDir}` : "点击绑定 Minecraft mods 目录"
        }
      >
        <button
          type="button"
          data-tour={TOUR_ANCHORS.titlebarDir}
          onClick={onOpenSettings}
          className={`flex items-center gap-1.5 h-7 px-3 rounded-full text-xs border transition-colors min-w-0 max-w-[min(380px,38vw)] ${
            shortDir
              ? "bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border-[var(--border-subtle)] hover:border-[var(--border-strong)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              : "bg-amber-500/10 hover:bg-amber-500/15 border-amber-500/35 text-amber-700 dark:text-amber-300"
          }`}
        >
          <span
            className={`w-1.5 h-1.5 rounded-full shrink-0 ${
              shortDir ? "bg-emerald-500 shadow-[0_0_0_3px_rgba(16,185,129,0.18)]" : "bg-amber-500"
            }`}
            aria-hidden="true"
          />
          <FolderOpen className="w-3.5 h-3.5 shrink-0 opacity-70" />
          <span className="truncate font-mono text-[11px]">
            {shortDir ? shortDir : "未绑定游戏 mods 目录 · 点击设置"}
          </span>
        </button>
      </Tooltip>

      {/* Right: Update Pill + Guide Menu + Theme + Settings + Native Window Controls */}
      <div data-tauri-drag-region className="h-full flex items-center justify-end gap-0.5 min-w-0">
        {showUpdateBadge && appUpdateInfo && (
          <Tooltip
            side="bottom"
            content={
              updatingApp
                ? `正在更新至 CraftShelf v${appUpdateInfo.latestVersion}，点击查看详情`
                : `发现新版本 CraftShelf v${appUpdateInfo.latestVersion}，点击查看更新日志`
            }
          >
            <button
              type="button"
              onClick={openAppUpdateModal}
              className="mr-1 h-7 px-2.5 rounded-full flex items-center gap-1.5 text-[11px] font-medium bg-emerald-500/12 hover:bg-emerald-500/20 border border-emerald-500/35 text-emerald-700 dark:text-emerald-300 transition-colors shrink-0"
            >
              {updatingApp ? (
                <>
                  <Loader2 className="w-3 h-3 animate-spin shrink-0" />
                  <span className="tabular-nums font-mono">
                    {updatePct !== null ? `${updatePct}%` : "更新中"}
                  </span>
                </>
              ) : (
                <>
                  <span className="relative flex h-2 w-2 shrink-0" aria-hidden="true">
                    <span className="animate-ping absolute inline-flex h-full w-full rounded-full bg-emerald-400 opacity-75" />
                    <span className="relative inline-flex rounded-full h-2 w-2 bg-emerald-500" />
                  </span>
                  <span className="truncate max-w-[120px]">新版本 v{appUpdateInfo.latestVersion}</span>
                </>
              )}
            </button>
          </Tooltip>
        )}

        <div ref={helpMenuRef} className="relative">
          <Tooltip side="bottom" content={helpOpen ? null : "新手引导与配置向导"}>
            <button
              type="button"
              data-tour={TOUR_ANCHORS.titlebarHelp}
              aria-label="新手引导与配置向导"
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
              aria-label="新手引导菜单"
              className="absolute right-0 top-full mt-1.5 w-60 p-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-[var(--shadow-xl)] z-50 animate-fade-in"
            >
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setHelpOpen(false);
                  startFeatureTour();
                }}
                className="w-full px-2.5 py-2 rounded-lg text-left hover:bg-[var(--bg-hover)] transition-colors flex items-start gap-2.5"
              >
                <span className="w-7 h-7 rounded-lg bg-[var(--accent-soft)] text-[var(--accent-text)] grid place-items-center shrink-0 mt-0.5">
                  <Compass className="w-4 h-4" />
                </span>
                <span className="min-w-0 space-y-0.5">
                  <span className="block text-xs font-semibold text-[var(--text-primary)]">
                    快速功能导览
                  </span>
                  <span className="block text-[11px] leading-snug text-[var(--text-muted)]">
                    30 秒聚光灯漫游核心功能区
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
                className="w-full px-2.5 py-2 rounded-lg text-left hover:bg-[var(--bg-hover)] transition-colors flex items-start gap-2.5 mt-0.5"
              >
                <span className="w-7 h-7 rounded-lg bg-sky-500/12 text-sky-500 grid place-items-center shrink-0 mt-0.5">
                  <Wand2 className="w-4 h-4" />
                </span>
                <span className="min-w-0 space-y-0.5">
                  <span className="block text-xs font-semibold text-[var(--text-primary)]">
                    全套配置向导
                  </span>
                  <span className="block text-[11px] leading-snug text-[var(--text-muted)]">
                    分步配置 Java、游戏目录与首个预设
                  </span>
                </span>
              </button>
            </div>
          )}
        </div>

        <Tooltip side="bottom" content={isDark ? "切换为浅色白桦主题" : "切换为暗黑曜石主题"}>
          <button
            type="button"
            onClick={() => void toggleTheme()}
            aria-label={isDark ? "切换为浅色主题" : "切换为深色主题"}
            className={toolBtn}
          >
            {isDark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
          </button>
        </Tooltip>

        <Tooltip side="bottom" content="设置与目录管理">
          <button
            type="button"
            onClick={onOpenSettings}
            aria-label="设置与目录管理"
            className={toolBtn}
          >
            <Settings className="w-4 h-4" />
          </button>
        </Tooltip>

        <div data-tauri-drag-region className="w-px h-4 bg-[var(--border-strong)] mx-2 shrink-0" />

        <div className="h-full flex items-stretch shrink-0">
          <button
            type="button"
            onClick={() => void win.minimize()}
            aria-label="最小化"
            className={winBtn}
          >
            <Minus className="w-4 h-4" />
          </button>
          <button
            type="button"
            onClick={() => void win.toggleMaximize()}
            aria-label={maximized ? "向下还原" : "最大化"}
            className={winBtn}
          >
            {maximized ? <Minimize2 className="w-3.5 h-3.5" /> : <Maximize2 className="w-3.5 h-3.5" />}
          </button>
          <button
            type="button"
            onClick={() => void win.close()}
            aria-label="关闭"
            className="h-full w-11 flex items-center justify-center text-[var(--text-secondary)] hover:text-white hover:bg-rose-600 active:bg-rose-700 transition-colors focus-visible:outline-offset-[-2px]"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
      </div>
    </header>
  );
}
