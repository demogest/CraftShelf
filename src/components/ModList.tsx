import {
  AlertTriangle,
  Check,
  CheckSquare,
  ChevronDown,
  Compass,
  Copy,
  FileText,
  FolderPlus,
  Info,
  LayoutGrid,
  Library,
  List,
  Plus,
  Power,
  PowerOff,
  Search,
  Square,
  Trash2,
  UploadCloud,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import type { PresetDetail, PresetModItem } from "../types";
import { CONNECTOR_BRIDGE_STYLE, formatBytes, getLoaderStyle } from "../utils/format";
import {
  getPresetLoaderFilterOptions,
  hasSinytraConnector,
  isSingleTargetPresetLoader,
  matchesPresetLoaderFilter,
  resolvePresetModLoader,
} from "../utils/modLoader";
import { ModIcon } from "./ModIcon";
import { ActionMenu, type ActionMenuItem } from "./ui/ActionMenu";
import { openContextMenu } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";
import { VirtualList, type VirtualListHandle } from "./ui/VirtualList";

interface ModListProps {
  detail: PresetDetail;
  onOpenAddFromLibrary?: () => void;
}

type StatusFilter = "all" | "enabled" | "disabled" | "issues";
type SortKey = "name" | "size" | "added";

const LIST_ROW_HEIGHT = 44;
const GRID_CARD_HEIGHT = 148;
const GRID_GAP = 10;
const getModGridColumns = (width: number) => (width >= 880 ? 3 : width >= 560 ? 2 : 1);

export function ModList({ detail, onOpenAddFromLibrary }: ModListProps) {
  const { preset, mods, issues } = detail;
  const selectedMod = useAppStore((s) => s.selectedMod);
  const setSelectedMod = useAppStore((s) => s.setSelectedMod);
  const setModsEnabled = useAppStore((s) => s.setModsEnabled);
  const removeModsFromPreset = useAppStore((s) => s.removeModsFromPreset);
  const importJars = useAppStore((s) => s.importJars);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const viewMode = useAppStore((s) => s.modListViewMode);
  const setViewMode = useAppStore((s) => s.setModListViewMode);
  const setVisibleModHashes = useAppStore((s) => s.setVisibleModHashes);

  const [query, setQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [loaderFilter, setLoaderFilter] = useState("all");
  const [sortBy, setSortBy] = useState<SortKey>("name");
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const virtualListRef = useRef<VirtualListHandle | null>(null);

  // Reset per-preset transient UI state when switching presets (preserving persisted viewMode)
  useEffect(() => {
    setQuery("");
    setStatusFilter("all");
    setLoaderFilter("all");
    setChecked(new Set());
  }, [preset.id]);

  const issueHashSet = useMemo(() => {
    const s = new Set<string>();
    for (const iss of issues) {
      for (const h of iss.modHashes) s.add(h);
    }
    return s;
  }, [issues]);

  const hasConnector = useMemo(() => hasSinytraConnector(mods), [mods]);
  const isSingleLoaderPreset = useMemo(
    () => isSingleTargetPresetLoader(preset.loader),
    [preset.loader],
  );
  const presetLoaderLabel = useMemo(
    () => getLoaderStyle(preset.loader).label,
    [preset.loader],
  );

  // Show loader filter only when non-native/bridged mods exist or preset is mixed
  const loaderFilterOptions = useMemo(
    () => getPresetLoaderFilterOptions(mods, preset.loader, hasConnector),
    [mods, preset.loader, hasConnector],
  );
  const showLoaderFilter = loaderFilterOptions.length > 0;
  // Mixed presets keep a dedicated right-hand loader column; single-loader presets only surface
  // inline Connector-bridged / mismatched badges so native rows stay clean and aligned.
  const showDedicatedLoaderColumn = !isSingleLoaderPreset && showLoaderFilter;
  const effectiveLoaderFilter =
    loaderFilter === "all" || loaderFilterOptions.some((opt) => opt.value === loaderFilter)
      ? loaderFilter
      : "all";

  const filteredMods = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = mods.filter((item) => {
      if (statusFilter === "enabled" && !item.enabled) return false;
      if (statusFilter === "disabled" && item.enabled) return false;
      if (statusFilter === "issues" && !issueHashSet.has(item.modHash)) return false;
      if (
        showLoaderFilter &&
        effectiveLoaderFilter !== "all" &&
        !matchesPresetLoaderFilter(item, effectiveLoaderFilter, preset.loader, hasConnector)
      ) {
        return false;
      }
      if (!q) return true;
      return (
        item.modInfo.name.toLowerCase().includes(q) ||
        item.modInfo.modId.toLowerCase().includes(q) ||
        item.fileName.toLowerCase().includes(q) ||
        item.modInfo.description.toLowerCase().includes(q) ||
        item.modInfo.authors.some((a) => a.toLowerCase().includes(q))
      );
    });

    list.sort((a, b) => {
      if (sortBy === "size") return b.modInfo.fileSize - a.modInfo.fileSize;
      if (sortBy === "added") return b.addedAt.localeCompare(a.addedAt);
      return a.modInfo.name.localeCompare(b.modInfo.name, "zh-CN");
    });
    return list;
  }, [
    mods,
    query,
    statusFilter,
    effectiveLoaderFilter,
    showLoaderFilter,
    preset.loader,
    hasConnector,
    sortBy,
    issueHashSet,
  ]);

  useEffect(() => {
    setVisibleModHashes(filteredMods.map((m) => m.modHash));
  }, [filteredMods, setVisibleModHashes]);

  useEffect(() => {
    return () => setVisibleModHashes([]);
  }, [setVisibleModHashes]);

  const toggleChecked = (hash: string) => {
    setChecked((prev) => {
      const next = new Set(prev);
      if (next.has(hash)) next.delete(hash);
      else next.add(hash);
      return next;
    });
  };

  const checkedList = useMemo(
    () => Array.from(checked).filter((h) => mods.some((m) => m.modHash === h)),
    [checked, mods],
  );

  const filteredHashSet = useMemo(
    () => new Set(filteredMods.map((m) => m.modHash)),
    [filteredMods],
  );

  const hiddenCheckedCount = useMemo(
    () => checkedList.filter((h) => !filteredHashSet.has(h)).length,
    [checkedList, filteredHashSet],
  );

  const allFilteredSelected =
    filteredMods.length > 0 && filteredMods.every((m) => checked.has(m.modHash));

  const toggleSelectAll = () => {
    if (allFilteredSelected) {
      setChecked((prev) => {
        const next = new Set(prev);
        for (const m of filteredMods) next.delete(m.modHash);
        return next;
      });
    } else {
      setChecked((prev) => {
        const next = new Set(prev);
        for (const m of filteredMods) next.add(m.modHash);
        return next;
      });
    }
  };

  const handleBatchEnable = async (enabled: boolean) => {
    const ok = await setModsEnabled(preset.id, checkedList, enabled);
    if (ok) setChecked(new Set());
  };

  const handleBatchRemove = async () => {
    const ok = await removeModsFromPreset(preset.id, checkedList);
    if (ok) setChecked(new Set());
  };

  const handlePickJars = async () => {
    const paths = await api.pickJarFiles();
    if (paths.length > 0) {
      await importJars(paths, preset.id);
    }
  };

  const selectedIndex = useMemo(() => {
    if (!selectedMod) return -1;
    return filteredMods.findIndex((m) => m.modHash === selectedMod.hash);
  }, [filteredMods, selectedMod]);

  const getItemKey = useCallback((item: PresetModItem) => item.modHash, []);

  const handleRowKeyDown = (
    e: KeyboardEvent<HTMLDivElement>,
    item: PresetModItem,
    index: number,
  ) => {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      setSelectedMod(item.modInfo, item.enabled);
      return;
    }
    // When detail drawer is open, ModDetailDrawer handles ArrowUp/ArrowDown stepping
    // and VirtualList scrolls the activeIndex into view automatically.
    if (!selectedMod && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      const nextIndex = index + (e.key === "ArrowDown" ? 1 : -1);
      if (nextIndex >= 0 && nextIndex < filteredMods.length) {
        e.preventDefault();
        virtualListRef.current?.focusIndex(nextIndex, "auto");
      }
    }
  };

  const addMenuItems: ActionMenuItem[] = [
    {
      id: "add-discover",
      label: "从资源市场下载",
      icon: <Compass className="w-3.5 h-3.5" />,
      onSelect: () => setActiveView("discover"),
    },
    {
      id: "add-jar",
      label: "导入本地 .jar",
      icon: <FolderPlus className="w-3.5 h-3.5" />,
      onSelect: () => {
        void handlePickJars();
      },
    },
    {
      id: "add-library",
      label: "从模组库选择",
      icon: <Library className="w-3.5 h-3.5" />,
      disabled: !onOpenAddFromLibrary,
      onSelect: () => {
        onOpenAddFromLibrary?.();
      },
    },
  ];

  const selectClass =
    "input h-8 w-auto pr-2 bg-[var(--bg-surface)] text-xs shrink-0";

  const renderToggle = (item: PresetModItem) => (
    <Tooltip content={item.enabled ? "已启用 · 点击禁用" : "已禁用 · 点击启用"}>
      <button
        type="button"
        role="switch"
        aria-checked={item.enabled}
        aria-label={`启用 ${item.modInfo.name}`}
        onClick={(e) => {
          e.stopPropagation();
          void setModsEnabled(preset.id, [item.modHash], !item.enabled);
        }}
        className={`relative w-8 h-[18px] rounded-full border transition-colors shrink-0 ${
          item.enabled
            ? "bg-[#059669] hover:bg-[#047857] dark:bg-[var(--accent)] dark:hover:bg-emerald-400 border-transparent"
            : "bg-slate-300/70 hover:bg-slate-300 dark:bg-slate-700/80 dark:hover:bg-slate-600 border-[var(--border-strong)]"
        }`}
      >
        <span
          className={`absolute top-[1px] left-[1px] w-3.5 h-3.5 rounded-full bg-white shadow-sm transition-transform ${
            item.enabled ? "translate-x-3.5" : "translate-x-0"
          }`}
        />
      </button>
    </Tooltip>
  );

  const renderIssueIcon = () => (
    <Tooltip content="存在兼容性或依赖提示，点击查看详情">
      <span
        className="shrink-0 inline-flex text-[var(--warning)]"
        role="img"
        aria-label="存在兼容性或依赖提示"
      >
        <AlertTriangle className="w-3.5 h-3.5" aria-hidden="true" />
      </span>
    </Tooltip>
  );

  const renderModLoaderBadge = (item: PresetModItem, placement: "inline" | "column" | "grid") => {
    const resolved = resolvePresetModLoader(item.modInfo, preset.loader, hasConnector);

    if (isSingleLoaderPreset) {
      if (!resolved.showBadgeInSingleLoaderPreset) return null;
      const responsiveClass = placement === "inline" ? "hidden @[520px]:inline-flex" : "";
      if (resolved.status === "bridged") {
        return (
          <Tooltip
            content={`Fabric 模组 · 通过 Sinytra Connector 在 ${presetLoaderLabel} 中桥接运行`}
          >
            <span
              className={`badge shrink-0 cursor-help ${responsiveClass} ${CONNECTOR_BRIDGE_STYLE.bg} ${CONNECTOR_BRIDGE_STYLE.text} ${CONNECTOR_BRIDGE_STYLE.border}`}
            >
              {CONNECTOR_BRIDGE_STYLE.label}
            </span>
          </Tooltip>
        );
      }
      const mismatchStyle = getLoaderStyle(resolved.effectiveLoader);
      return (
        <Tooltip
          content={`该模组为 ${mismatchStyle.label}，与当前预设 (${presetLoaderLabel}) 不匹配`}
        >
          <span
            className={`badge shrink-0 cursor-help ${responsiveClass} ${mismatchStyle.bg} ${mismatchStyle.text} ${mismatchStyle.border}`}
          >
            {mismatchStyle.label}
          </span>
        </Tooltip>
      );
    }

    if (!showDedicatedLoaderColumn) return null;
    const loaderStyle = getLoaderStyle(resolved.effectiveLoader);
    const responsiveClass = placement === "column" ? "hidden @[560px]:inline-flex" : "";
    const badge = (
      <span
        className={`badge shrink-0 ${responsiveClass} ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
      >
        {loaderStyle.label}
      </span>
    );
    if (resolved.isMultiLoader) {
      const supportedLabels = resolved.allLoaders.map((l) => getLoaderStyle(l).label).join(" / ");
      return <Tooltip content={`多加载器包 · 支持 ${supportedLabels}`}>{badge}</Tooltip>;
    }
    return badge;
  };

  const handleModContextMenu = (e: MouseEvent<HTMLDivElement>, item: PresetModItem) => {
    const pushToast = useAppStore.getState().pushToast;
    openContextMenu(
      e,
      [
        {
          id: "mod-detail",
          label: "查看详情",
          icon: <Info className="w-3.5 h-3.5" />,
          onSelect: () => setSelectedMod(item.modInfo, item.enabled),
        },
        {
          id: "mod-toggle",
          label: item.enabled ? "禁用此模组" : "启用此模组",
          icon: item.enabled ? (
            <PowerOff className="w-3.5 h-3.5" />
          ) : (
            <Power className="w-3.5 h-3.5" />
          ),
          onSelect: () => void setModsEnabled(preset.id, [item.modHash], !item.enabled),
        },
        {
          id: "mod-copy-id",
          label: "复制 Mod ID",
          icon: <Copy className="w-3.5 h-3.5" />,
          dividerBefore: true,
          onSelect: () => {
            void navigator.clipboard
              .writeText(item.modInfo.modId)
              .then(() => pushToast("success", `已复制 Mod ID：${item.modInfo.modId}`));
          },
        },
        {
          id: "mod-copy-file",
          label: "复制文件名",
          icon: <FileText className="w-3.5 h-3.5" />,
          onSelect: () => {
            void navigator.clipboard
              .writeText(item.fileName)
              .then(() => pushToast("success", "已复制文件名"));
          },
        },
        {
          id: "mod-remove",
          label: "从当前预设移除",
          icon: <Trash2 className="w-3.5 h-3.5" />,
          dividerBefore: true,
          danger: true,
          onSelect: () => void removeModsFromPreset(preset.id, [item.modHash]),
        },
      ],
      `模组「${item.modInfo.name}」操作`,
    );
  };

  const disabledCount = Math.max(0, preset.totalMods - preset.enabledMods);

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* 48px Single-Row Toolbar — Replaced IN-PLACE by Batch Bar when checkedList.length > 0 */}
      {checkedList.length > 0 ? (
        <div
          role="toolbar"
          aria-label="批量操作"
          className="h-12 shrink-0 px-5 border-b border-[var(--accent-border)] bg-[var(--accent-soft)] flex items-center justify-between gap-3 animate-fade-in"
        >
          <div className="flex items-center gap-2 min-w-0">
            <Tooltip content={allFilteredSelected ? "取消全选当前列表" : "全选当前列表"}>
              <button
                type="button"
                onClick={toggleSelectAll}
                aria-label={allFilteredSelected ? "取消全选当前列表" : "全选当前列表"}
                className="btn-icon btn-icon-sm text-[var(--accent-text)] hover:bg-[var(--accent-soft-hover)]"
              >
                {allFilteredSelected ? <CheckSquare /> : <Square />}
              </button>
            </Tooltip>
            <span className="text-xs font-medium text-[var(--accent-text)] whitespace-nowrap">
              已选中 <span className="font-semibold tabular-nums">{checkedList.length}</span> 项
            </span>
            {hiddenCheckedCount > 0 && (
              <span
                className="badge badge-warning shrink-0"
                title="批量操作将作用于全部已选项，包括被当前搜索或筛选隐藏的模组"
              >
                <AlertTriangle />
                含 {hiddenCheckedCount} 项被筛选隐藏
              </span>
            )}
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              onClick={() => void handleBatchEnable(true)}
              className="btn btn-sm btn-secondary bg-[var(--bg-surface)]"
            >
              <Power className="text-[var(--accent)]" />
              启用
            </button>
            <button
              type="button"
              onClick={() => void handleBatchEnable(false)}
              className="btn btn-sm btn-secondary bg-[var(--bg-surface)]"
            >
              <PowerOff />
              禁用
            </button>
            <Tooltip content="仅从当前预设移除，中央仓库中的文件会保留">
              <button
                type="button"
                onClick={() => void handleBatchRemove()}
                className="btn btn-sm btn-danger-soft"
              >
                <Trash2 />
                移除
              </button>
            </Tooltip>
            <span className="w-px h-4 bg-[var(--accent-border)] mx-0.5" aria-hidden="true" />
            <button
              type="button"
              onClick={() => setChecked(new Set())}
              className="btn btn-sm btn-ghost"
            >
              取消
            </button>
          </div>
        </div>
      ) : (
        <div className="@container h-12 shrink-0 px-5 border-b border-[var(--border-subtle)] bg-[var(--bg-app)] flex items-center gap-2 flex-nowrap">
          {/* Wide Search */}
          <div className="relative flex-1 min-w-[140px]">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索模组名、ID、作者或文件名..."
              aria-label="搜索当前预设中的模组"
              className="input h-8 pl-8 bg-[var(--bg-surface)]"
            />
          </div>

          {/* Status Filter */}
          <select
            value={statusFilter}
            onChange={(e) => setStatusFilter(e.target.value as StatusFilter)}
            aria-label="按状态筛选"
            className={selectClass}
          >
            <option value="all">全部 ({mods.length})</option>
            <option value="enabled">已启用 ({preset.enabledMods})</option>
            <option value="disabled">已禁用 ({disabledCount})</option>
            {issues.length > 0 && <option value="issues">存在问题 ({issueHashSet.size})</option>}
          </select>

          {/* Loader Filter — only shown for mixed / bridged / mismatched presets */}
          {showLoaderFilter && (
            <select
              value={effectiveLoaderFilter}
              onChange={(e) => setLoaderFilter(e.target.value)}
              aria-label="按加载器筛选"
              className={`${selectClass} hidden @[680px]:block`}
            >
              {loaderFilterOptions.map((opt) => {
                const label =
                  opt.kind === "all"
                    ? "全部加载器"
                    : opt.kind === "native"
                      ? `${getLoaderStyle(opt.loader ?? preset.loader).label}（原生）`
                      : opt.kind === "bridged"
                        ? CONNECTOR_BRIDGE_STYLE.label
                        : getLoaderStyle(opt.loader ?? "unknown").label;
                return (
                  <option key={opt.value} value={opt.value}>
                    {label}
                  </option>
                );
              })}
            </select>
          )}

          {/* Sort */}
          <select
            value={sortBy}
            onChange={(e) => setSortBy(e.target.value as SortKey)}
            aria-label="排序方式"
            className={selectClass}
          >
            <option value="name">按名称</option>
            <option value="size">按体积</option>
            <option value="added">按添加时间</option>
          </select>

          {/* View Toggle */}
          <div
            role="group"
            aria-label="视图模式"
            className="h-8 shrink-0 flex items-center gap-0.5 p-0.5 rounded-[var(--radius-md)] bg-[var(--bg-surface)] border border-[var(--border-subtle)]"
          >
            {(
              [
                ["list", "紧凑列表", List],
                ["grid", "卡片视图", LayoutGrid],
              ] as const
            ).map(([mode, label, Icon]) => (
              <Tooltip key={mode} content={label}>
                <button
                  type="button"
                  onClick={() => setViewMode(mode)}
                  aria-label={label}
                  aria-pressed={viewMode === mode}
                  className={`h-full px-1.5 flex items-center rounded-[var(--radius-sm)] transition-colors ${
                    viewMode === mode
                      ? "bg-[var(--bg-elevated)] text-[var(--accent-text)]"
                      : "text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                  }`}
                >
                  <Icon className="w-3.5 h-3.5" />
                </button>
              </Tooltip>
            ))}
          </div>

          {/* Add Mod Menu */}
          <ActionMenu
            align="right"
            trigger={
              <>
                <Plus className="w-3.5 h-3.5" />
                <span className="hidden @[540px]:inline">添加模组</span>
                <ChevronDown className="w-3 h-3 opacity-65" />
              </>
            }
            triggerLabel="添加模组"
            triggerClassName="btn btn-secondary bg-[var(--bg-surface)] shrink-0"
            items={addMenuItems}
          />
        </div>
      )}

      {/* Mod Content Area */}
      {mods.length === 0 ? (
        <div className="@container flex-1 overflow-y-auto px-5 pt-2.5 pb-4">
          <div className="empty-state h-full min-h-[240px] rounded-[var(--radius-xl)] border border-dashed border-[var(--border-strong)] p-8">
            <div className="empty-state-icon w-12 h-12 bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]">
              <UploadCloud className="!w-6 !h-6" />
            </div>
            <p className="empty-state-title">这个预设还没有任何模组</p>
            <p className="max-w-sm text-[var(--text-secondary)]">
              直接把本地 <code className="kbd">.jar</code> 文件拖进窗口，或点击下方按钮导入。
            </p>
            <div className="mt-2 flex items-center gap-2">
              <button
                type="button"
                onClick={() => void handlePickJars()}
                className="btn btn-secondary"
              >
                <FolderPlus />
                导入本地 .jar
              </button>
              <button
                type="button"
                onClick={() => setActiveView("discover")}
                className="btn btn-soft"
              >
                <Compass />
                前往资源市场
              </button>
            </div>
          </div>
        </div>
      ) : filteredMods.length === 0 ? (
        <div className="@container flex-1 overflow-y-auto px-5 pt-2.5 pb-4">
          <div className="empty-state py-16">
            <div className="empty-state-icon">
              <Search />
            </div>
            <p className="empty-state-title">没有匹配当前筛选条件的模组</p>
            <p>共 {mods.length} 个模组，试试更换关键词或调整筛选条件</p>
          </div>
        </div>
      ) : viewMode === "list" ? (
        <VirtualList
          key="mod-list"
          ref={virtualListRef}
          items={filteredMods}
          getKey={getItemKey}
          itemHeight={LIST_ROW_HEIGHT}
          overscan={4}
          rowDivider
          activeIndex={selectedIndex >= 0 ? selectedIndex : null}
          resetScrollKey={preset.id}
          className="@container flex-1 min-h-0 px-5 pt-2.5 pb-4"
          innerClassName="rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] overflow-hidden"
          renderItem={(item, index) => {
            const hasIssue = issueHashSet.has(item.modHash);
            const isSelected = selectedMod?.hash === item.modHash;
            const isChecked = checked.has(item.modHash);

            return (
              <div
                data-mod-row="true"
                tabIndex={0}
                aria-current={isSelected || undefined}
                onClick={() => setSelectedMod(item.modInfo, item.enabled)}
                onContextMenu={(e) => handleModContextMenu(e, item)}
                onKeyDown={(e) => handleRowKeyDown(e, item, index)}
                className={`relative h-full flex items-center gap-3 px-3.5 cursor-pointer transition-colors focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:-outline-offset-2 ${
                  isSelected
                    ? "bg-[var(--accent-soft)] before:absolute before:left-0 before:inset-y-0 before:w-0.5 before:bg-[var(--accent)]"
                    : isChecked
                      ? "bg-[var(--accent-soft)]/50 hover:bg-[var(--bg-hover)]"
                      : "hover:bg-[var(--bg-hover)]"
                }`}
              >
                <input
                  type="checkbox"
                  checked={isChecked}
                  onClick={(e) => e.stopPropagation()}
                  onChange={() => toggleChecked(item.modHash)}
                  aria-label={`选择 ${item.modInfo.name}`}
                  className="w-3.5 h-3.5 rounded shrink-0"
                />
                <ModIcon
                  hash={item.modHash}
                  name={item.modInfo.name}
                  hasIcon={item.modInfo.hasIcon}
                  size="xs"
                  dimmed={!item.enabled}
                />
                <div className="min-w-0 flex-1 flex items-center gap-1.5">
                  <span
                    className={`text-[13px] font-medium truncate ${
                      item.enabled ? "text-[var(--text-primary)]" : "text-[var(--text-muted)]"
                    }`}
                    title={item.modInfo.name}
                  >
                    {item.modInfo.name}
                  </span>
                  {hasIssue && renderIssueIcon()}
                  {isSingleLoaderPreset && renderModLoaderBadge(item, "inline")}
                </div>
                <span
                  className="text-[11px] font-mono text-[var(--text-muted)] truncate max-w-[130px] @[680px]:max-w-[180px] text-right shrink-0"
                  title={item.modInfo.version}
                >
                  {item.modInfo.version}
                </span>
                {showDedicatedLoaderColumn && renderModLoaderBadge(item, "column")}
                <span className="hidden @[480px]:inline-block text-xs text-[var(--text-muted)] tabular-nums w-[68px] text-right shrink-0">
                  {formatBytes(item.modInfo.fileSize)}
                </span>
                {renderToggle(item)}
              </div>
            );
          }}
        />
      ) : (
        <VirtualList
          key="mod-grid"
          ref={virtualListRef}
          items={filteredMods}
          getKey={getItemKey}
          itemHeight={GRID_CARD_HEIGHT}
          gap={GRID_GAP}
          columnGap={GRID_GAP}
          columns={getModGridColumns}
          overscan={1}
          activeIndex={selectedIndex >= 0 ? selectedIndex : null}
          resetScrollKey={preset.id}
          className="@container flex-1 min-h-0 px-5 pt-2.5 pb-4"
          nonVirtualizedInnerClassName="grid grid-cols-1 @[560px]:grid-cols-2 @[880px]:grid-cols-3 gap-2.5"
          renderItem={(item, index) => {
            const hasIssue = issueHashSet.has(item.modHash);
            const isSelected = selectedMod?.hash === item.modHash;
            const isChecked = checked.has(item.modHash);

            return (
              <div
                data-mod-row="true"
                tabIndex={0}
                aria-current={isSelected || undefined}
                onClick={() => setSelectedMod(item.modInfo, item.enabled)}
                onContextMenu={(e) => handleModContextMenu(e, item)}
                onKeyDown={(e) => handleRowKeyDown(e, item, index)}
                className={`group card relative h-full overflow-hidden p-3 cursor-pointer transition-colors hover:border-[var(--border-strong)] focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:outline-offset-1 ${
                  isSelected ? "border-[var(--accent-border)] ring-1 ring-[var(--accent-border)]" : ""
                } ${isChecked ? "bg-[var(--accent-soft)]" : ""}`}
              >
                <div className="flex items-start gap-2.5 h-full">
                  <div className="relative shrink-0">
                    <ModIcon
                      hash={item.modHash}
                      name={item.modInfo.name}
                      hasIcon={item.modInfo.hasIcon}
                      size="sm"
                      dimmed={!item.enabled}
                    />
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        toggleChecked(item.modHash);
                      }}
                      role="checkbox"
                      aria-checked={isChecked}
                      aria-label={`选择 ${item.modInfo.name}`}
                      className={`absolute -top-1.5 -left-1.5 w-[18px] h-[18px] rounded-[var(--radius-sm)] flex items-center justify-center border transition-opacity ${
                        isChecked
                          ? "opacity-100 bg-[var(--accent)] border-[var(--accent)] text-white"
                          : checkedList.length > 0
                            ? "opacity-100 bg-[var(--bg-surface)] border-[var(--border-strong)] text-transparent hover:border-[var(--accent)]"
                            : "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 bg-[var(--bg-surface)] border-[var(--border-strong)] text-transparent hover:border-[var(--accent)]"
                      }`}
                    >
                      <Check className="w-3 h-3" strokeWidth={3} />
                    </button>
                  </div>

                  <div className="min-w-0 flex-1 flex flex-col h-full">
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5">
                          <h3
                            className={`text-[13px] font-semibold truncate ${
                              item.enabled ? "text-[var(--text-primary)]" : "text-[var(--text-muted)]"
                            }`}
                            title={item.modInfo.name}
                          >
                            {item.modInfo.name}
                          </h3>
                          {hasIssue && renderIssueIcon()}
                        </div>
                        <div className="flex items-center gap-1.5 mt-0.5 min-w-0">
                          {(isSingleLoaderPreset || showDedicatedLoaderColumn) &&
                            renderModLoaderBadge(item, "grid")}
                          <span
                            className="text-[11px] font-mono text-[var(--text-muted)] truncate"
                            title={item.modInfo.version}
                          >
                            {item.modInfo.version}
                          </span>
                        </div>
                      </div>
                      {renderToggle(item)}
                    </div>

                    <p className="mt-2 text-xs text-[var(--text-secondary)] line-clamp-2 min-h-[2.25rem] leading-[1.125rem]">
                      {item.modInfo.description || item.fileName}
                    </p>

                    <div className="mt-auto pt-1.5 border-t border-[var(--border-subtle)] flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                      <span
                        className="truncate min-w-0"
                        title={item.modInfo.authors.join(", ") || item.modInfo.modId}
                      >
                        {item.modInfo.authors.length > 0
                          ? item.modInfo.authors.slice(0, 2).join(", ")
                          : item.modInfo.modId}
                      </span>
                      <span className="tabular-nums shrink-0">
                        {formatBytes(item.modInfo.fileSize)}
                      </span>
                    </div>
                  </div>
                </div>
              </div>
            );
          }}
        />
      )}
    </div>
  );
}
