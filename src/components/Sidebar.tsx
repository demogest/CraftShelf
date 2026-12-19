import {
  CheckCircle2,
  Compass,
  Copy,
  ExternalLink,
  FolderUp,
  Gamepad2,
  Layers,
  Package,
  Plus,
  Radar,
  Share2,
} from "lucide-react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import type { PresetSummary } from "../types";
import { getLoaderStyle } from "../utils/format";

interface SidebarProps {
  onCreatePreset: () => void;
  onExportPreset: (preset: PresetSummary) => void;
  onImportPresetClick: () => void;
}

export function Sidebar({
  onCreatePreset,
  onExportPreset,
  onImportPresetClick,
}: SidebarProps) {
  const config = useAppStore((s) => s.config);
  const presets = useAppStore((s) => s.presets);
  const selectedPresetId = useAppStore((s) => s.selectedPresetId);
  const activeView = useAppStore((s) => s.activeView);
  const libraryCount = useAppStore((s) => s.libraryMods.length);
  const versionCount = useAppStore((s) => s.installedVersions.length);
  const javaCount = useAppStore((s) => s.javaRuntimes.length);
  const selectPreset = useAppStore((s) => s.selectPreset);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const clonePreset = useAppStore((s) => s.clonePreset);
  const pushToast = useAppStore((s) => s.pushToast);

  const handleOpenGameDir = async () => {
    if (!config?.gameModsDir) {
      pushToast("info", "请先绑定游戏 mods 目录");
      return;
    }
    try {
      await api.openFolderInExplorer(config.gameModsDir);
    } catch (e) {
      pushToast("error", `打开目录失败: ${String(e)}`);
    }
  };

  return (
    <aside className="w-60 xl:w-64 shrink-0 flex flex-col bg-[var(--bg-sidebar)] border-r border-[var(--border-subtle)] select-none">
      {/* Primary Module Switcher */}
      <div className="p-2.5 border-b border-[var(--border-subtle)] space-y-1">
        <button
          type="button"
          onClick={() => setActiveView("discover")}
          className={`w-full flex items-center justify-between px-3 py-2 rounded-xl text-xs font-medium transition-colors border ${
            activeView === "discover"
              ? "bg-emerald-500/12 border-emerald-500/45 text-emerald-700 dark:text-emerald-300 shadow-xs"
              : "border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          }`}
        >
          <span className="flex items-center gap-2">
            <Compass className="w-4 h-4 text-emerald-500" />
            在线模组市场
          </span>
          <span className="px-1.5 py-0.5 rounded-md bg-emerald-500/15 text-[10px] font-semibold text-emerald-700 dark:text-emerald-300">
            下载
          </span>
        </button>

        <button
          type="button"
          onClick={() => setActiveView("versions")}
          className={`w-full flex items-center justify-between px-3 py-2 rounded-xl text-xs font-medium transition-colors border ${
            activeView === "versions"
              ? "bg-[var(--bg-surface)] border-emerald-500/40 text-[var(--text-primary)] shadow-sm"
              : "border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          }`}
        >
          <span className="flex items-center gap-2">
            <Gamepad2 className="w-4 h-4 text-emerald-500" />
            游戏版本管理
          </span>
          <span className="px-1.5 py-0.5 rounded-md bg-[var(--bg-elevated)] text-[11px] tabular-nums text-[var(--text-muted)]">
            {versionCount}
          </span>
        </button>

        <button
          type="button"
          onClick={() => setActiveView("environment")}
          className={`w-full flex items-center justify-between px-3 py-2 rounded-xl text-xs font-medium transition-colors border ${
            activeView === "environment"
              ? "bg-[var(--bg-surface)] border-emerald-500/40 text-[var(--text-primary)] shadow-sm"
              : "border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          }`}
        >
          <span className="flex items-center gap-2">
            <Radar className="w-4 h-4 text-sky-500" />
            运行环境与目录
          </span>
          <span className="px-1.5 py-0.5 rounded-md bg-[var(--bg-elevated)] text-[11px] tabular-nums text-[var(--text-muted)]">
            {javaCount} Java
          </span>
        </button>
      </div>

      {/* Presets Section Header */}
      <div className="px-3.5 pt-3 pb-2 flex items-center justify-between">
        <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
          <Layers className="w-3.5 h-3.5" />
          <span>模组预设 ({presets.length})</span>
        </div>
        <button
          type="button"
          onClick={onCreatePreset}
          title="新建预设"
          className="w-6 h-6 rounded-md flex items-center justify-center bg-emerald-500/15 text-emerald-500 hover:bg-emerald-500 hover:text-white transition-colors"
        >
          <Plus className="w-3.5 h-3.5 stroke-[2.5]" />
        </button>
      </div>

      {/* Presets List */}
      <div className="flex-1 overflow-y-auto px-2.5 space-y-1.5 pb-3">
        {presets.length === 0 ? (
          <div className="mx-1 mt-1 p-3.5 rounded-xl border border-dashed border-[var(--border-strong)] text-center space-y-2">
            <p className="text-xs text-[var(--text-secondary)]">还没有任何模组预设</p>
            <button
              type="button"
              onClick={onCreatePreset}
              className="px-3 py-1.5 rounded-lg text-xs font-medium bg-emerald-500 hover:bg-emerald-400 text-white transition-colors"
            >
              创建第一个预设
            </button>
          </div>
        ) : (
          presets.map((preset) => {
            const isSelected = activeView === "preset" && selectedPresetId === preset.id;
            const isActiveInGame = config?.activePresetId === preset.id;
            const loaderStyle = getLoaderStyle(preset.loader);

            return (
              <div
                key={preset.id}
                role="button"
                tabIndex={0}
                onClick={() => void selectPreset(preset.id)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    void selectPreset(preset.id);
                  }
                }}
                className={`group relative rounded-xl p-2.5 cursor-pointer transition-all border ${
                  isSelected
                    ? "bg-[var(--bg-surface)] border-emerald-500/45 shadow-xs"
                    : "bg-transparent border-transparent hover:bg-[var(--bg-hover)]"
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <span
                      className="w-2.5 h-2.5 rounded-full shrink-0 ring-2 ring-black/10 dark:ring-white/10"
                      style={{ backgroundColor: preset.accentColor || "#10B981" }}
                    />
                    <span className="text-sm font-medium text-[var(--text-primary)] truncate">
                      {preset.name}
                    </span>
                  </div>
                  {isActiveInGame && (
                    <span
                      title="当前已应用到游戏目录"
                      className="shrink-0 flex items-center gap-0.5 text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-emerald-500/15 text-emerald-700 dark:text-emerald-300"
                    >
                      <CheckCircle2 className="w-3 h-3" />
                      生效
                    </span>
                  )}
                </div>

                <div className="mt-1.5 flex items-center justify-between gap-1.5 text-[11px] text-[var(--text-muted)] pl-4 min-h-[20px]">
                  <div className="flex items-center gap-1.5 min-w-0 truncate">
                    {preset.mcVersion && (
                      <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] text-[var(--text-secondary)] shrink-0">
                        {preset.mcVersion}
                      </span>
                    )}
                    <span className={`${loaderStyle.text} truncate`}>{loaderStyle.label}</span>
                  </div>
                  <div className="relative shrink-0 flex items-center justify-end">
                    <span className="tabular-nums transition-opacity group-hover:opacity-0 group-focus-within:opacity-0">
                      {preset.enabledMods}/{preset.totalMods}
                    </span>
                    <div
                      className="absolute right-0 top-1/2 -translate-y-1/2 flex items-center gap-0.5 opacity-0 pointer-events-none group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto transition-opacity bg-[var(--bg-surface)] border border-[var(--border-subtle)] rounded-lg p-0.5 shadow-xs"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <button
                        type="button"
                        title="克隆预设"
                        aria-label={`克隆预设 ${preset.name}`}
                        onClick={() => void clonePreset(preset.id, `${preset.name} (副本)`)}
                        className="p-1 rounded hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                      >
                        <Copy className="w-3 h-3" />
                      </button>
                      <button
                        type="button"
                        title="导出分享此预设"
                        aria-label={`导出预设 ${preset.name}`}
                        onClick={() => onExportPreset(preset)}
                        className="p-1 rounded hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-emerald-600 dark:hover:text-emerald-400"
                      >
                        <Share2 className="w-3 h-3" />
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            );
          })
        )}
      </div>

      {/* Bottom Actions */}
      <div className="p-2.5 border-t border-[var(--border-subtle)] space-y-1.5">
        <button
          type="button"
          onClick={() => setActiveView("library")}
          className={`w-full flex items-center justify-between px-3 py-2 rounded-xl text-xs font-medium transition-colors border ${
            activeView === "library"
              ? "bg-[var(--bg-surface)] border-emerald-500/40 text-[var(--text-primary)] shadow-sm"
              : "border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          }`}
        >
          <span className="flex items-center gap-2">
            <Package className="w-4 h-4 text-violet-600 dark:text-violet-400" />
            中央模组库
          </span>
          <span className="px-1.5 py-0.5 rounded-md bg-[var(--bg-elevated)] text-[11px] tabular-nums text-[var(--text-muted)]">
            {libraryCount}
          </span>
        </button>

        <div className="grid grid-cols-2 gap-1.5">
          <button
            type="button"
            onClick={onImportPresetClick}
            className="flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-xl text-xs font-medium bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] transition-colors"
          >
            <FolderUp className="w-3.5 h-3.5 text-sky-500" />
            导入分享包
          </button>

          <button
            type="button"
            onClick={() => void handleOpenGameDir()}
            title="在资源管理器中打开游戏 mods 目录"
            className="flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-xl text-xs font-medium bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
          >
            <ExternalLink className="w-3.5 h-3.5" />
            打开目录
          </button>
        </div>
      </div>
    </aside>
  );
}
