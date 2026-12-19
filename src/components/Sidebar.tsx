import {
  ArrowLeftRight,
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
import type { ReactNode } from "react";
import { api } from "../api/tauri";
import { TOUR_ANCHORS } from "../config/onboarding";
import { useAppStore } from "../store/useAppStore";
import type { PresetSummary } from "../types";
import { getLoaderStyle } from "../utils/format";
import { PlayerAvatar } from "./PlayerAvatar";
import { Tooltip } from "./ui/Tooltip";

interface SidebarProps {
  onCreatePreset: () => void;
  onExportPreset: (preset: PresetSummary) => void;
  onImportPresetClick: () => void;
}

interface NavItemProps {
  active: boolean;
  onClick: () => void;
  icon: ReactNode;
  label: string;
  trailing?: ReactNode;
  dataTour?: string;
}

function NavItem({ active, onClick, icon, label, trailing, dataTour }: NavItemProps) {
  return (
    <button
      type="button"
      data-tour={dataTour}
      onClick={onClick}
      aria-current={active ? "page" : undefined}
      className={`group/nav relative w-full flex items-center justify-between gap-2 h-9 pl-3 pr-2 rounded-xl text-xs font-medium transition-colors border ${
        active
          ? "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-primary)] shadow-[var(--shadow-sm)]"
          : "border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
      }`}
    >
      <span
        aria-hidden="true"
        className={`absolute left-0 top-2 bottom-2 w-[3px] rounded-r-full bg-emerald-500 transition-opacity ${
          active ? "opacity-100" : "opacity-0"
        }`}
      />
      <span className="flex items-center gap-2.5 min-w-0">
        <span className="shrink-0 flex">{icon}</span>
        <span className="truncate">{label}</span>
      </span>
      {trailing}
    </button>
  );
}

const countChip =
  "shrink-0 min-w-[22px] h-5 px-1.5 inline-flex items-center justify-center rounded-md bg-[var(--bg-elevated)] text-[10px] font-medium tabular-nums text-[var(--text-muted)]";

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
  const accounts = useAppStore((s) => s.accounts);
  const avatarVersion = useAppStore((s) => s.avatarVersion);
  const openAccountModal = useAppStore((s) => s.openAccountModal);
  const selectPreset = useAppStore((s) => s.selectPreset);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const clonePreset = useAppStore((s) => s.clonePreset);
  const pushToast = useAppStore((s) => s.pushToast);

  const activeAccount = accounts.find((a) => a.isActive) ?? accounts[0] ?? null;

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
      <nav aria-label="主导航" className="p-2.5 border-b border-[var(--border-subtle)] space-y-0.5">
        <NavItem
          active={activeView === "discover"}
          onClick={() => setActiveView("discover")}
          icon={<Compass className="w-4 h-4 text-emerald-500" />}
          label="在线模组市场"
          dataTour={TOUR_ANCHORS.navDiscover}
          trailing={
            <span className="shrink-0 h-5 px-1.5 inline-flex items-center rounded-md bg-emerald-500/15 text-[10px] font-semibold text-[var(--accent-text)]">
              下载
            </span>
          }
        />
        <NavItem
          active={activeView === "versions"}
          onClick={() => setActiveView("versions")}
          icon={<Gamepad2 className="w-4 h-4 text-emerald-500" />}
          label="游戏版本管理"
          dataTour={TOUR_ANCHORS.navVersions}
          trailing={<span className={countChip}>{versionCount}</span>}
        />
        <NavItem
          active={activeView === "environment"}
          onClick={() => setActiveView("environment")}
          icon={<Radar className="w-4 h-4 text-sky-500" />}
          label="运行环境与目录"
          dataTour={TOUR_ANCHORS.navEnvironment}
          trailing={<span className={countChip}>{javaCount} Java</span>}
        />
      </nav>

      {/* Presets Section (Header + List wrapped for spotlight tour anchor) */}
      <div data-tour={TOUR_ANCHORS.sidebarPresets} className="flex-1 min-h-0 flex flex-col">
        {/* Presets Section Header */}
        <div className="pl-4 pr-2.5 pt-3.5 pb-2 flex items-center justify-between">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold tracking-wide text-[var(--text-muted)]">
          <Layers className="w-3.5 h-3.5" />
          <span>模组预设</span>
          <span className="tabular-nums font-medium text-[var(--text-faint)]">{presets.length}</span>
        </div>
        <Tooltip content="新建预设">
          <button
            type="button"
            onClick={onCreatePreset}
            aria-label="新建预设"
            className="w-6 h-6 rounded-md flex items-center justify-center bg-emerald-500/15 text-emerald-600 dark:text-emerald-400 hover:bg-emerald-500 hover:text-white transition-colors"
          >
            <Plus className="w-3.5 h-3.5 stroke-[2.5]" />
          </button>
        </Tooltip>
      </div>

      {/* Presets List */}
      <div className="flex-1 min-h-0 overflow-y-auto px-2.5 space-y-1 pb-3">
        {presets.length === 0 ? (
          <div className="mx-0.5 mt-1 px-3 py-5 rounded-xl border border-dashed border-[var(--border-strong)] text-center flex flex-col items-center gap-2.5">
            <div className="w-9 h-9 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] grid place-items-center text-[var(--text-muted)]">
              <Layers className="w-4 h-4" />
            </div>
            <div className="space-y-0.5">
              <p className="text-xs font-medium text-[var(--text-primary)]">还没有任何模组预设</p>
              <p className="text-[11px] text-[var(--text-muted)]">预设 = 一套可一键切换的模组组合</p>
            </div>
            <button type="button" onClick={onCreatePreset} className="btn btn-primary btn-sm">
              <Plus />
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
                aria-current={isSelected ? "page" : undefined}
                onClick={() => void selectPreset(preset.id)}
                onKeyDown={(e) => {
                  // Ignore keys from the inner clone/export buttons so they activate normally.
                  if (e.target !== e.currentTarget) return;
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    void selectPreset(preset.id);
                  }
                }}
                className={`group relative rounded-xl px-2.5 py-2 cursor-pointer transition-colors border ${
                  isSelected
                    ? "bg-[var(--bg-surface)] border-[var(--border-subtle)] shadow-[var(--shadow-sm)]"
                    : "bg-transparent border-transparent hover:bg-[var(--bg-hover)]"
                }`}
              >
                {isSelected && (
                  <span
                    aria-hidden="true"
                    className="absolute left-0 top-2.5 bottom-2.5 w-[3px] rounded-r-full"
                    style={{ backgroundColor: preset.accentColor || "#10B981" }}
                  />
                )}
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <span
                      className="w-2.5 h-2.5 rounded-full shrink-0 ring-2 ring-black/10 dark:ring-white/10"
                      style={{ backgroundColor: preset.accentColor || "#10B981" }}
                    />
                    <span
                      className={`text-[13px] truncate ${
                        isSelected
                          ? "font-semibold text-[var(--text-primary)]"
                          : "font-medium text-[var(--text-primary)]"
                      }`}
                    >
                      {preset.name}
                    </span>
                  </div>
                  {isActiveInGame && (
                    <Tooltip content="当前已应用到游戏目录">
                      <span className="shrink-0 flex items-center gap-0.5 h-[18px] text-[10px] font-semibold px-1.5 rounded-full bg-emerald-500/15 text-[var(--accent-text)]">
                        <CheckCircle2 className="w-3 h-3" />
                        生效
                      </span>
                    </Tooltip>
                  )}
                </div>

                <div className="mt-1 flex items-center justify-between gap-1.5 text-[11px] text-[var(--text-muted)] pl-[18px] min-h-[22px]">
                  <div className="flex items-center gap-1.5 min-w-0 truncate">
                    {preset.mcVersion && (
                      <span className="font-mono text-[10px] leading-4 px-1.5 rounded bg-[var(--bg-elevated)] text-[var(--text-secondary)] shrink-0">
                        {preset.mcVersion}
                      </span>
                    )}
                    <span className={`${loaderStyle.text} truncate`}>{loaderStyle.label}</span>
                  </div>
                  <div className="relative shrink-0 flex items-center justify-end">
                    <span
                      className="tabular-nums transition-opacity group-hover:opacity-0 group-focus-within:opacity-0"
                      aria-label={`已启用 ${preset.enabledMods} / 共 ${preset.totalMods} 个模组`}
                    >
                      <span className="text-[var(--text-secondary)]">{preset.enabledMods}</span>
                      <span className="opacity-60">/{preset.totalMods}</span>
                    </span>
                    <div
                      className="absolute right-0 top-1/2 -translate-y-1/2 flex items-center gap-0.5 opacity-0 pointer-events-none group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto transition-opacity bg-[var(--bg-surface)] border border-[var(--border-subtle)] rounded-lg p-0.5 shadow-[var(--shadow-sm)]"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <Tooltip content="克隆预设">
                        <button
                          type="button"
                          aria-label={`克隆预设 ${preset.name}`}
                          onClick={() => void clonePreset(preset.id, `${preset.name} (副本)`)}
                          className="p-1 rounded-md hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
                        >
                          <Copy className="w-3 h-3" />
                        </button>
                      </Tooltip>
                      <Tooltip content="导出分享此预设">
                        <button
                          type="button"
                          aria-label={`导出预设 ${preset.name}`}
                          onClick={() => onExportPreset(preset)}
                          className="p-1 rounded-md hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-emerald-600 dark:hover:text-emerald-400 transition-colors"
                        >
                          <Share2 className="w-3 h-3" />
                        </button>
                      </Tooltip>
                    </div>
                  </div>
                </div>
              </div>
            );
          })
        )}
      </div>
      </div>

      {/* Bottom Actions */}
      <div className="p-2.5 border-t border-[var(--border-subtle)] space-y-2">
        {/* Current Account Card */}
        <Tooltip
          content={
            activeAccount
              ? `当前账号：${activeAccount.username}\n点击管理多账号或登录微软正版`
              : "点击登录微软正版或配置离线账号"
          }
          side="right"
        >
          <button
            type="button"
            onClick={() => openAccountModal()}
            className="w-full p-2 rounded-xl bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] hover:border-[var(--border-strong)] transition-colors flex items-center justify-between gap-2 text-left"
          >
            <div className="flex items-center gap-2.5 min-w-0">
              <PlayerAvatar
                uuid={activeAccount?.uuid ?? ""}
                username={activeAccount?.username ?? "Player"}
                accountType={activeAccount?.accountType ?? "offline"}
                hasAvatar={activeAccount?.hasAvatar ?? false}
                size="sm"
                cacheKey={avatarVersion}
              />
              <div className="min-w-0">
                <div className="text-xs font-semibold text-[var(--text-primary)] truncate">
                  {activeAccount?.username ?? "未配置账号"}
                </div>
                <div className="flex items-center gap-1 text-[10px]">
                  <span
                    className={
                      activeAccount?.accountType === "microsoft"
                        ? activeAccount.tokenStatus === "relogin_required"
                          ? "text-amber-600 dark:text-amber-300 font-medium"
                          : "text-[var(--accent-text)] font-medium"
                        : "text-[var(--text-muted)]"
                    }
                  >
                    {activeAccount?.accountType === "microsoft"
                      ? activeAccount.tokenStatus === "relogin_required"
                        ? "微软正版 · 需重登"
                        : "微软正版"
                      : "离线模式"}
                  </span>
                </div>
              </div>
            </div>
            <ArrowLeftRight className="w-3.5 h-3.5 text-[var(--text-muted)] shrink-0" />
          </button>
        </Tooltip>

        <NavItem
          active={activeView === "library"}
          onClick={() => setActiveView("library")}
          icon={<Package className="w-4 h-4 text-violet-600 dark:text-violet-400" />}
          label="中央模组库"
          dataTour={TOUR_ANCHORS.navLibrary}
          trailing={<span className={countChip}>{libraryCount}</span>}
        />

        <div className="grid grid-cols-2 gap-1.5">
          <Tooltip content="选择 .mcpreset.zip 分享包导入为新预设">
            <button
              type="button"
              onClick={onImportPresetClick}
              className="btn btn-secondary bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] px-2"
            >
              <FolderUp className="text-sky-500" />
              导入分享包
            </button>
          </Tooltip>

          <Tooltip
            content={
              config?.gameModsDir
                ? `在资源管理器中打开\n${config.gameModsDir}`
                : "在资源管理器中打开游戏 mods 目录"
            }
          >
            <button
              type="button"
              onClick={() => void handleOpenGameDir()}
              className="btn btn-secondary bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] px-2 text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            >
              <ExternalLink />
              打开目录
            </button>
          </Tooltip>
        </div>
      </div>
    </aside>
  );
}
