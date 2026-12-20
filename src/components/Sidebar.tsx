import {
  Check,
  Compass,
  Copy,
  Edit3,
  FolderOpen,
  FolderUp,
  Gamepad2,
  Link2,
  Package,
  Plus,
  Radar,
  Share2,
  Trash2,
  X,
} from "lucide-react";
import { useState, type ReactNode } from "react";
import { TOUR_ANCHORS } from "../config/onboarding";
import { useAppStore } from "../store/useAppStore";
import type { PresetSummary } from "../types";
import { PlayerAvatar } from "./PlayerAvatar";
import { ActionMenu } from "./ui/ActionMenu";
import { openContextMenu } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";

interface SidebarProps {
  onCreatePreset: () => void;
  onImportPresetClick: () => void;
  onEditPreset: (preset: PresetSummary) => void;
  onExportPreset: (preset: PresetSummary) => void;
}

interface NavItemProps {
  active: boolean;
  onClick: () => void;
  icon: ReactNode;
  label: string;
  dataTour?: string;
}

function NavItem({ active, onClick, icon, label, dataTour }: NavItemProps) {
  return (
    <button
      type="button"
      data-tour={dataTour}
      onClick={onClick}
      aria-current={active ? "page" : undefined}
      className={`relative w-full flex items-center gap-2.5 h-8 px-2.5 rounded-md text-[13px] font-medium transition-colors border ${
        active
          ? "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-primary)]"
          : "border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
      }`}
    >
      <span
        aria-hidden="true"
        className={`absolute left-0 top-1.5 bottom-1.5 w-[3px] rounded-r-full bg-[var(--accent)] transition-opacity ${
          active ? "opacity-100" : "opacity-0"
        }`}
      />
      <span
        className={`shrink-0 flex ${
          active ? "text-[var(--text-primary)]" : "text-[var(--text-muted)]"
        }`}
      >
        {icon}
      </span>
      <span className="truncate">{label}</span>
    </button>
  );
}

export function Sidebar({
  onCreatePreset,
  onImportPresetClick,
  onEditPreset,
  onExportPreset,
}: SidebarProps) {
  const config = useAppStore((s) => s.config);
  const presets = useAppStore((s) => s.presets);
  const selectedPresetId = useAppStore((s) => s.selectedPresetId);
  const openLinkImportModal = useAppStore((s) => s.openLinkImportModal);
  const activeView = useAppStore((s) => s.activeView);
  const accounts = useAppStore((s) => s.accounts);
  const avatarVersion = useAppStore((s) => s.avatarVersion);
  const openAccountModal = useAppStore((s) => s.openAccountModal);
  const selectPreset = useAppStore((s) => s.selectPreset);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const clonePreset = useAppStore((s) => s.clonePreset);
  const deletePreset = useAppStore((s) => s.deletePreset);
  const [deletingPreset, setDeletingPreset] = useState<PresetSummary | null>(null);

  const activeAccount = accounts.find((a) => a.isActive) ?? accounts[0] ?? null;

  const accountStatusDot =
    activeAccount?.accountType === "microsoft"
      ? activeAccount.tokenStatus === "relogin_required"
        ? "bg-amber-500"
        : "bg-emerald-500"
      : "bg-[var(--text-faint)]";

  const accountStatusLabel =
    activeAccount?.accountType === "microsoft"
      ? activeAccount.tokenStatus === "relogin_required"
        ? "微软正版 · 需重登"
        : "微软正版"
      : activeAccount
        ? "离线模式"
        : "未配置账号";

  return (
    <aside className="w-[184px] lg:w-[208px] shrink-0 flex flex-col bg-[var(--bg-sidebar)] border-r border-[var(--border-subtle)] select-none">
      {/* Primary Global Navigation */}
      <nav aria-label="主导航" className="p-2 border-b border-[var(--border-subtle)] space-y-0.5">
        <NavItem
          active={activeView === "discover"}
          onClick={() => setActiveView("discover")}
          icon={<Compass className="w-4 h-4" />}
          label="资源市场"
          dataTour={TOUR_ANCHORS.navDiscover}
        />
        <NavItem
          active={activeView === "versions"}
          onClick={() => setActiveView("versions")}
          icon={<Gamepad2 className="w-4 h-4" />}
          label="游戏版本"
          dataTour={TOUR_ANCHORS.navVersions}
        />
        <NavItem
          active={activeView === "library"}
          onClick={() => setActiveView("library")}
          icon={<Package className="w-4 h-4" />}
          label="模组库"
          dataTour={TOUR_ANCHORS.navLibrary}
        />
        <NavItem
          active={activeView === "environment"}
          onClick={() => setActiveView("environment")}
          icon={<Radar className="w-4 h-4" />}
          label="运行环境"
          dataTour={TOUR_ANCHORS.navEnvironment}
        />
      </nav>

      {/* Presets Section */}
      <div data-tour={TOUR_ANCHORS.sidebarPresets} className="flex-1 min-h-0 flex flex-col">
        <div className="pl-3 pr-2 pt-3 pb-1.5 flex items-center justify-between">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold tracking-wide text-[var(--text-muted)]">
            <span>预设</span>
            {presets.length > 0 && (
              <span className="tabular-nums font-normal text-[var(--text-faint)]">
                {presets.length}
              </span>
            )}
          </div>
          <ActionMenu
            trigger={<Plus className="w-3.5 h-3.5 stroke-[2.25]" />}
            triggerLabel="新建或导入预设"
            triggerTooltip="新建或导入预设"
            triggerClassName="w-6 h-6 rounded-md flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
            align="left"
            widthClass="w-52"
            items={[
              {
                id: "create-preset",
                label: "新建空白预设",
                icon: <Plus className="w-3.5 h-3.5" />,
                onSelect: onCreatePreset,
              },
              {
                id: "import-preset",
                label: "导入整合包 (.mrpack / .zip)",
                icon: <FolderUp className="w-3.5 h-3.5" />,
                onSelect: onImportPresetClick,
              },
            ]}
          />
        </div>

        {/* Presets List */}
        <div className="flex-1 min-h-0 overflow-y-auto px-2 space-y-0.5 pb-2">
          {presets.length === 0 ? (
            <div className="mx-0.5 mt-1 px-2.5 py-4 rounded-lg border border-dashed border-[var(--border-strong)] text-center flex flex-col items-center gap-2">
              <p className="text-xs font-medium text-[var(--text-secondary)]">暂无预设</p>
              <button type="button" onClick={onCreatePreset} className="btn btn-secondary btn-sm">
                <Plus />
                新建预设
              </button>
            </div>
          ) : (
            presets.map((preset) => {
              const isSelected = activeView === "preset" && selectedPresetId === preset.id;
              const isActiveInGame = config?.activePresetId === preset.id;
              const metaLine = preset.mcVersion
                ? `${preset.mcVersion} · ${preset.enabledMods}/${preset.totalMods}`
                : `${preset.enabledMods}/${preset.totalMods}`;

              return (
                <button
                  key={preset.id}
                  type="button"
                  aria-current={isSelected ? "page" : undefined}
                  onClick={() => void selectPreset(preset.id)}
                  onContextMenu={(e) => {
                    openContextMenu(
                      e,
                      [
                        {
                          id: "preset-open",
                          label: "查看预设",
                          icon: <FolderOpen className="w-3.5 h-3.5" />,
                          onSelect: () => void selectPreset(preset.id),
                        },
                        {
                          id: "preset-edit",
                          label: "编辑预设",
                          icon: <Edit3 className="w-3.5 h-3.5" />,
                          dividerBefore: true,
                          onSelect: () => onEditPreset(preset),
                        },
                        {
                          id: "preset-clone",
                          label: "克隆预设",
                          icon: <Copy className="w-3.5 h-3.5" />,
                          onSelect: () => void clonePreset(preset.id, `${preset.name} (副本)`),
                        },
                        {
                          id: "preset-export",
                          label: "导出整合包 / 分享包",
                          icon: <Share2 className="w-3.5 h-3.5" />,
                          onSelect: () => onExportPreset(preset),
                        },
                        {
                          id: "preset-delete",
                          label: "删除预设",
                          icon: <Trash2 className="w-3.5 h-3.5" />,
                          dividerBefore: true,
                          danger: true,
                          onSelect: () => setDeletingPreset(preset),
                        },
                      ],
                      `预设「${preset.name}」操作`,
                    );
                  }}
                  className={`relative w-full text-left rounded-md px-2.5 py-1.5 transition-colors border ${
                    isSelected
                      ? "bg-[var(--bg-surface)] border-[var(--border-subtle)]"
                      : "bg-transparent border-transparent hover:bg-[var(--bg-hover)]"
                  }`}
                >
                  {isSelected && (
                    <span
                      aria-hidden="true"
                      className="absolute left-0 top-1.5 bottom-1.5 w-[3px] rounded-r-full"
                      style={{ backgroundColor: preset.accentColor || "#10B981" }}
                    />
                  )}
                  <div className="flex items-center justify-between gap-1.5 min-w-0">
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className="w-1.5 h-1.5 rounded-full shrink-0"
                        style={{ backgroundColor: preset.accentColor || "#10B981" }}
                        aria-hidden="true"
                      />
                      <span
                        className={`text-[13px] leading-4 truncate ${
                          isSelected
                            ? "font-semibold text-[var(--text-primary)]"
                            : "font-medium text-[var(--text-primary)]"
                        }`}
                        title={preset.name}
                      >
                        {preset.name}
                      </span>
                    </div>
                    {isActiveInGame && (
                      <Tooltip content="当前已应用到游戏目录" side="right">
                        <span
                          className="shrink-0 inline-flex text-emerald-500"
                          aria-label="当前已应用到游戏目录"
                        >
                          <Check className="w-3.5 h-3.5 stroke-[2.5]" />
                        </span>
                      </Tooltip>
                    )}
                  </div>
                  <div className="mt-0.5 text-[11px] leading-4 text-[var(--text-muted)] tabular-nums truncate pl-3.5">
                    {metaLine}
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>

      <button type="button" className="btn btn-ghost mx-2 my-1 shrink-0 justify-start" onClick={openLinkImportModal}>
        <Link2 /> 链接导入
      </button>

      {/* Bottom: Compact 48px Account Row */}
      <div className="h-12 shrink-0 px-2 border-t border-[var(--border-subtle)] flex items-center">
        <Tooltip
          content={
            activeAccount
              ? `${activeAccount.username}（${accountStatusLabel}）\n点击切换或管理启动账号`
              : "点击管理或新建启动账号"
          }
          side="right"
        >
          <button
            type="button"
            onClick={() => openAccountModal()}
            className="w-full h-9 px-2 rounded-md hover:bg-[var(--bg-hover)] transition-colors flex items-center justify-between gap-2 text-left min-w-0"
          >
            <div className="flex items-center gap-2 min-w-0">
              <PlayerAvatar
                uuid={activeAccount?.uuid ?? ""}
                username={activeAccount?.username ?? "Player"}
                accountType={activeAccount?.accountType ?? "offline"}
                hasAvatar={activeAccount?.hasAvatar ?? false}
                size="sm"
                cacheKey={avatarVersion}
              />
              <span className="text-xs font-medium text-[var(--text-primary)] truncate">
                {activeAccount?.username ?? "未配置账号"}
              </span>
            </div>
            <span
              className={`w-1.5 h-1.5 rounded-full shrink-0 ${accountStatusDot}`}
              aria-hidden="true"
            />
          </button>
        </Tooltip>
      </div>

      {deletingPreset && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby="sidebar-delete-preset-title"
          className="modal-backdrop"
          onClick={(e) => {
            if (e.target === e.currentTarget) setDeletingPreset(null);
          }}
        >
          <div className="modal-panel max-w-sm">
            <div className="modal-header">
              <div className="min-w-0">
                <h2 id="sidebar-delete-preset-title" className="modal-title">
                  删除预设「{deletingPreset.name}」？
                </h2>
                <p className="modal-subtitle">仅删除预设清单，中央模组库中的文件会保留。</p>
              </div>
              <button
                type="button"
                aria-label="关闭"
                onClick={() => setDeletingPreset(null)}
                className="modal-close"
              >
                <X />
              </button>
            </div>
            <div className="modal-footer">
              <button
                type="button"
                autoFocus
                onClick={() => setDeletingPreset(null)}
                className="btn btn-ghost"
              >
                取消
              </button>
              <button
                type="button"
                onClick={() => {
                  const id = deletingPreset.id;
                  setDeletingPreset(null);
                  void deletePreset(id);
                }}
                className="btn btn-danger"
              >
                <Trash2 />
                确认删除
              </button>
            </div>
          </div>
        </div>
      )}
    </aside>
  );
}
