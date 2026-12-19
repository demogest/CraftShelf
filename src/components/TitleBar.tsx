import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Box,
  FolderOpen,
  Maximize2,
  Minimize2,
  Minus,
  Moon,
  Settings,
  Sun,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import { useAppStore } from "../store/useAppStore";

interface TitleBarProps {
  onOpenSettings: () => void;
}

export function TitleBar({ onOpenSettings }: TitleBarProps) {
  const config = useAppStore((s) => s.config);
  const toggleTheme = useAppStore((s) => s.toggleTheme);
  const [maximized, setMaximized] = useState(false);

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

  return (
    <header
      data-tauri-drag-region
      className="h-11 shrink-0 flex items-center justify-between gap-2 px-3 bg-[var(--bg-sidebar)] border-b border-[var(--border-subtle)] select-none"
    >
      {/* Left: Brand */}
      <div data-tauri-drag-region className="flex items-center gap-2.5 pl-1 shrink-0">
        <div className="w-6 h-6 rounded-lg bg-gradient-to-br from-emerald-400 to-emerald-600 flex items-center justify-center shadow-sm shadow-emerald-500/30">
          <Box className="w-3.5 h-3.5 text-white stroke-[2.5]" />
        </div>
        <div data-tauri-drag-region className="flex items-baseline gap-2">
          <span className="font-semibold text-sm tracking-tight text-[var(--text-primary)]">
            CraftShelf
          </span>
          <span className="text-[11px] text-[var(--text-muted)] hidden lg:inline">
            我的世界本地 Mod 管理器
          </span>
        </div>
      </div>

      {/* Center: Bound Game Dir Pill */}
      <button
        type="button"
        onClick={onOpenSettings}
        title={config?.gameModsDir ?? "点击绑定 Minecraft mods 目录"}
        className="flex items-center gap-1.5 px-3 py-1 rounded-full text-xs bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors min-w-0 max-w-[320px] xl:max-w-[380px]"
      >
        <FolderOpen
          className={`w-3.5 h-3.5 shrink-0 ${
            shortDir ? "text-emerald-500" : "text-amber-500"
          }`}
        />
        <span className="truncate font-mono text-[11px]">
          {shortDir ? shortDir : "未绑定游戏 mods 目录 · 点击设置"}
        </span>
      </button>

      {/* Right: Theme + Settings + Native Window Controls */}
      <div className="flex items-center gap-1 shrink-0">
        <button
          type="button"
          onClick={() => void toggleTheme()}
          title={isDark ? "切换为浅色白桦主题" : "切换为暗黑曜石主题"}
          className="w-8 h-7 rounded-md flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
        >
          {isDark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
        </button>

        <button
          type="button"
          onClick={onOpenSettings}
          title="设置与目录管理"
          className="w-8 h-7 rounded-md flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
        >
          <Settings className="w-4 h-4" />
        </button>

        <div className="w-px h-4 bg-[var(--border-subtle)] mx-1" />

        <button
          type="button"
          onClick={() => void win.minimize()}
          aria-label="最小化"
          className="w-8 h-7 rounded-md flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
        >
          <Minus className="w-3.5 h-3.5" />
        </button>
        <button
          type="button"
          onClick={() => void win.toggleMaximize()}
          aria-label="最大化"
          className="w-8 h-7 rounded-md flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
        >
          {maximized ? <Minimize2 className="w-3.5 h-3.5" /> : <Maximize2 className="w-3.5 h-3.5" />}
        </button>
        <button
          type="button"
          onClick={() => void win.close()}
          aria-label="关闭"
          className="w-8 h-7 rounded-md flex items-center justify-center text-[var(--text-secondary)] hover:text-white hover:bg-rose-500 transition-colors"
        >
          <X className="w-4 h-4" />
        </button>
      </div>
    </header>
  );
}
