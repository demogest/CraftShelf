import {
  Check,
  ChevronDown,
  ChevronRight,
  Compass,
  Copy,
  Edit3,
  Folder,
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
import { useMemo, useState, type ReactNode } from "react";
import { TOUR_ANCHORS } from "../config/onboarding";
import { useTranslation } from "../i18n/useTranslation";
import { useAppStore } from "../store/useAppStore";
import type { InstalledVersion, PresetSummary } from "../types";
import { formatAccountProvider } from "../utils/format";
import { groupPresetsByTarget } from "../utils/presetGrouping";
import { PlayerAvatar } from "./PlayerAvatar";
import { getPrimaryLoader, type PresetFormDefaults } from "./modals/PresetFormModal";
import { ActionMenu } from "./ui/ActionMenu";
import { openContextMenu } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";

interface SidebarProps {
  onCreatePreset: (defaults?: PresetFormDefaults) => void;
  onImportPresetClick: () => void;
  onEditPreset: (preset: PresetSummary) => void;
  onExportPreset: (preset: PresetSummary) => void;
}

function inferPrimaryLoader(version: InstalledVersion | null, presets: PresetSummary[]) {
  const loader = version && getPrimaryLoader(version);
  return loader || presets[0]?.loader || "mixed";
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
  const { t } = useTranslation();
  const presets = useAppStore((s) => s.presets);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const groups = useMemo(
    () => groupPresetsByTarget(presets, installedVersions),
    [presets, installedVersions],
  );
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>({});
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

  const isExternal = activeAccount?.accountType === "yggdrasil";
  const isOnline = isExternal || activeAccount?.accountType === "microsoft";
  const needsLogin = isOnline && activeAccount?.tokenStatus === "relogin_required";
  const accountStatusDot = !isOnline
    ? "bg-[var(--text-faint)]"
    : needsLogin ? "bg-amber-500" : "bg-emerald-500";
  const provider = isOnline
    ? formatAccountProvider(activeAccount, t)
    : t("accounts.tabs.offline");
  const accountStatusLabel = needsLogin
    ? `${provider} · ${t("accounts.status.reloginRequired")}`
    : provider;

  const renderPreset = (preset: PresetSummary) => {
    const isSelected = activeView === "preset" && selectedPresetId === preset.id;
    const isActiveInGame = preset.isActiveInDir;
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
                label: t("presets.contextMenu.open"),
                icon: <FolderOpen className="w-3.5 h-3.5" />,
                onSelect: () => void selectPreset(preset.id),
              },
              {
                id: "preset-edit",
                label: t("presets.contextMenu.edit"),
                icon: <Edit3 className="w-3.5 h-3.5" />,
                dividerBefore: true,
                onSelect: () => onEditPreset(preset),
              },
              {
                id: "preset-clone",
                label: t("presets.contextMenu.clone"),
                icon: <Copy className="w-3.5 h-3.5" />,
                onSelect: () =>
                  void clonePreset(preset.id, `${preset.name} (${t("presets.cloneSuffix")})`),
              },
              {
                id: "preset-export",
                label: t("presets.contextMenu.export"),
                icon: <Share2 className="w-3.5 h-3.5" />,
                onSelect: () => onExportPreset(preset),
              },
              {
                id: "preset-delete",
                label: t("presets.contextMenu.delete"),
                icon: <Trash2 className="w-3.5 h-3.5" />,
                dividerBefore: true,
                danger: true,
                onSelect: () => setDeletingPreset(preset),
              },
            ],
            t("presets.contextMenu.ariaLabel", { name: preset.name }),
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
            <Tooltip content={t("presets.activeInVersion")} side="right">
              <span
                className="shrink-0 inline-flex text-emerald-500"
                aria-label={t("presets.activeInVersion")}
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
  };

  return (
    <aside className="w-[184px] lg:w-[208px] shrink-0 flex flex-col bg-[var(--bg-sidebar)] border-r border-[var(--border-subtle)] select-none">
      {/* Primary Global Navigation */}
      <nav aria-label={t("nav.ariaLabel")} className="p-2 border-b border-[var(--border-subtle)] space-y-0.5">
        <NavItem
          active={activeView === "discover"}
          onClick={() => setActiveView("discover")}
          icon={<Compass className="w-4 h-4" />}
          label={t("nav.discover")}
          dataTour={TOUR_ANCHORS.navDiscover}
        />
        <NavItem
          active={activeView === "versions"}
          onClick={() => setActiveView("versions")}
          icon={<Gamepad2 className="w-4 h-4" />}
          label={t("nav.versions")}
          dataTour={TOUR_ANCHORS.navVersions}
        />
        <NavItem
          active={activeView === "library"}
          onClick={() => setActiveView("library")}
          icon={<Package className="w-4 h-4" />}
          label={t("nav.library")}
          dataTour={TOUR_ANCHORS.navLibrary}
        />
        <NavItem
          active={activeView === "environment"}
          onClick={() => setActiveView("environment")}
          icon={<Radar className="w-4 h-4" />}
          label={t("nav.environment")}
          dataTour={TOUR_ANCHORS.navEnvironment}
        />
      </nav>

      {/* Presets Section */}
      <div data-tour={TOUR_ANCHORS.sidebarPresets} className="flex-1 min-h-0 flex flex-col">
        <div className="pl-3 pr-2 pt-3 pb-1.5 flex items-center justify-between">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold tracking-wide text-[var(--text-muted)]">
            <span>{t("nav.presets")}</span>
            {presets.length > 0 && (
              <span className="tabular-nums font-normal text-[var(--text-faint)]">
                {presets.length}
              </span>
            )}
          </div>
          <ActionMenu
            trigger={<Plus className="w-3.5 h-3.5 stroke-[2.25]" />}
            triggerLabel={t("presets.createOrImportTooltip")}
            triggerTooltip={t("presets.createOrImportTooltip")}
            triggerClassName="w-6 h-6 rounded-md flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
            align="left"
            widthClass="w-52"
            items={[
              {
                id: "create-preset",
                label: t("presets.createBlank"),
                icon: <Plus className="w-3.5 h-3.5" />,
                onSelect: () => onCreatePreset(),
              },
              {
                id: "import-preset",
                label: t("presets.importModpackLabel"),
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
              <p className="text-xs font-medium text-[var(--text-secondary)]">{t("presets.sidebarEmpty")}</p>
              <button type="button" onClick={() => onCreatePreset()} className="btn btn-secondary btn-sm">
                <Plus />
                {t("presets.createFirst")}
              </button>
            </div>
          ) : (
            groups.map((group) => {
              const collapsed = collapsedGroups[group.key] ?? false;
              const Chevron = collapsed ? ChevronRight : ChevronDown;
              const Icon = group.kind === "version" ? Gamepad2 : group.kind === "custom_dir" ? Folder : Package;
              const createLabel = group.kind === "custom_dir"
                ? t("presets.createForDirTooltip")
                : t("presets.createForVersionTooltip");

              return (
                <div key={group.key}>
                  <div className="flex items-center gap-0.5">
                    <Tooltip content={group.targetModsDir ?? t("presets.sidebarUnboundHint")} side="right">
                      <button
                        type="button"
                        aria-expanded={!collapsed}
                        onClick={() => setCollapsedGroups((prev) => ({
                          ...prev,
                          [group.key]: !prev[group.key],
                        }))}
                        className="flex flex-1 min-w-0 items-center gap-1 h-7 px-1 rounded-md text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                      >
                        <Chevron className="size-3 shrink-0" />
                        <Icon className="size-3.5 shrink-0 text-[var(--text-muted)]" />
                        <span className="truncate">
                          {group.kind === "unbound" ? t("presets.sidebarUnboundGroup") : group.label}
                        </span>
                        {group.presets.length > 1 && (
                          <span className="shrink-0 px-1 rounded bg-[var(--bg-hover)] text-[11px] text-[var(--text-muted)] tabular-nums">
                            {group.presets.length}
                          </span>
                        )}
                      </button>
                    </Tooltip>
                    {group.kind !== "unbound" && (
                      <Tooltip content={createLabel} side="right">
                        <button
                          type="button"
                          aria-label={createLabel}
                          onClick={() => onCreatePreset({
                            targetModsDir: group.targetModsDir,
                            mcVersion: group.version?.mcVersion || group.presets[0]?.mcVersion || "",
                            loader: inferPrimaryLoader(group.version, group.presets),
                          })}
                          className="size-6 shrink-0 flex items-center justify-center rounded-md text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                        >
                          <Plus className="size-3.5" />
                        </button>
                      </Tooltip>
                    )}
                  </div>
                  {!collapsed && (
                    <div className="ml-2.5 pl-1 border-l border-[var(--border-subtle)] space-y-0.5">
                      {group.presets.map(renderPreset)}
                    </div>
                  )}
                </div>
              );
            })
          )}
        </div>
      </div>

      <button type="button" className="btn btn-ghost mx-2 my-1 shrink-0 justify-start" onClick={openLinkImportModal}>
        <Link2 /> {t("nav.linkImport")}
      </button>

      {/* Bottom: Compact 48px Account Row */}
      <div className="h-12 shrink-0 px-2 border-t border-[var(--border-subtle)] flex items-center">
        <Tooltip
          content={
            activeAccount
              ? t("accounts.sidebarTooltip", {
                  username: activeAccount.username,
                  status: accountStatusLabel,
                })
              : t("accounts.sidebarEmptyTooltip")
          }
          side="right"
        >
          <button
            type="button"
            onClick={() => openAccountModal(isExternal ? "yggdrasil" : undefined)}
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
              <span className="min-w-0">
                <span className="block truncate text-xs font-medium text-[var(--text-primary)]">
                  {activeAccount?.username ?? t("accounts.status.unconfigured")}
                </span>
                {isExternal && (
                  <span className="block truncate text-[10px] text-[var(--text-secondary)]">
                    {provider}
                  </span>
                )}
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
                  {t("presets.deleteConfirm.title", { name: deletingPreset.name })}
                </h2>
                <p className="modal-subtitle">{t("presets.deleteConfirm.subtitle")}</p>
              </div>
              <button
                type="button"
                aria-label={t("common.close")}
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
                {t("common.cancel")}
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
                {t("presets.deleteConfirm.confirm")}
              </button>
            </div>
          </div>
        </div>
      )}
    </aside>
  );
}
