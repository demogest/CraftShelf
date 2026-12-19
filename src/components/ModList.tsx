import {
  AlertTriangle,
  Check,
  CheckSquare,
  FolderPlus,
  LayoutGrid,
  List,
  Power,
  PowerOff,
  Search,
  Square,
  Trash2,
  UploadCloud,
} from "lucide-react";
import { useMemo, useState, type KeyboardEvent } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import type { PresetDetail, PresetModItem } from "../types";
import { formatBytes, getLoaderStyle } from "../utils/format";
import { ModIcon } from "./ModIcon";
import { Tooltip } from "./ui/Tooltip";

interface ModListProps {
  detail: PresetDetail;
}

type StatusFilter = "all" | "enabled" | "disabled" | "issues";
type SortKey = "name" | "size" | "added";

export function ModList({ detail }: ModListProps) {
  const { preset, mods, issues } = detail;
  const selectedMod = useAppStore((s) => s.selectedMod);
  const setSelectedMod = useAppStore((s) => s.setSelectedMod);
  const setModsEnabled = useAppStore((s) => s.setModsEnabled);
  const removeModsFromPreset = useAppStore((s) => s.removeModsFromPreset);
  const importJars = useAppStore((s) => s.importJars);

  const [query, setQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [loaderFilter, setLoaderFilter] = useState("all");
  const [sortBy, setSortBy] = useState<SortKey>("name");
  const [viewMode, setViewMode] = useState<"grid" | "list">("grid");
  const [checked, setChecked] = useState<Set<string>>(new Set());

  const issueHashSet = useMemo(() => {
    const s = new Set<string>();
    for (const iss of issues) {
      for (const h of iss.modHashes) s.add(h);
    }
    return s;
  }, [issues]);

  const filteredMods = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = mods.filter((item) => {
      if (statusFilter === "enabled" && !item.enabled) return false;
      if (statusFilter === "disabled" && item.enabled) return false;
      if (statusFilter === "issues" && !issueHashSet.has(item.modHash)) return false;
      if (loaderFilter !== "all" && item.modInfo.loader !== loaderFilter) return false;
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
  }, [mods, query, statusFilter, loaderFilter, sortBy, issueHashSet]);

  const toggleChecked = (hash: string) => {
    setChecked((prev) => {
      const next = new Set(prev);
      if (next.has(hash)) next.delete(hash);
      else next.add(hash);
      return next;
    });
  };

  const allFilteredSelected =
    filteredMods.length > 0 && filteredMods.every((m) => checked.has(m.modHash));

  const toggleSelectAll = () => {
    if (allFilteredSelected) {
      setChecked(new Set());
    } else {
      setChecked(new Set(filteredMods.map((m) => m.modHash)));
    }
  };

  const checkedList = Array.from(checked).filter((h) => mods.some((m) => m.modHash === h));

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

  const handleCardKeyDown = (e: KeyboardEvent<HTMLDivElement>, item: PresetModItem) => {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      setSelectedMod(item.modInfo, item.enabled);
    }
  };


  const selectClass = "input h-8 w-auto pr-2 bg-[var(--bg-surface)]";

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
        className={`relative w-9 h-5 rounded-full transition-colors shrink-0 ${
          item.enabled
            ? "bg-[var(--accent)] hover:bg-emerald-400"
            : "bg-slate-400/40 hover:bg-slate-400/60 dark:bg-slate-600/60 dark:hover:bg-slate-500/70"
        }`}
      >
        <span
          className={`absolute top-0.5 left-0.5 w-4 h-4 rounded-full bg-white shadow-sm transition-transform ${
            item.enabled ? "translate-x-4" : "translate-x-0"
          }`}
        />
      </button>
    </Tooltip>
  );

  const renderIssueIcon = () => (
    <Tooltip content="存在兼容性或依赖提示，详见顶部体检横幅">
      <span
        className="shrink-0 inline-flex text-[var(--warning)]"
        role="img"
        aria-label="存在兼容性或依赖提示"
      >
        <AlertTriangle className="w-3.5 h-3.5" aria-hidden="true" />
      </span>
    </Tooltip>
  );

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Toolbar */}
      <div className="shrink-0 px-6 py-3 flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--bg-app)]">
        {/* Search */}
        <div className="relative flex-1 min-w-[200px] max-w-sm">
          <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索模组名、ID、作者或文件名..."
            aria-label="搜索当前预设中的模组"
            className="input h-8 pl-8 bg-[var(--bg-surface)]"
          />
        </div>

        {/* Filters + Sort + View */}
        <div className="flex items-center gap-2 flex-wrap">
          <div
            role="group"
            aria-label="按启用状态筛选"
            className="h-8 flex items-center gap-0.5 p-0.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-xs"
          >
            {(
              [
                ["all", "全部"],
                ["enabled", "启用"],
                ["disabled", "禁用"],
                ...(issues.length > 0 ? [["issues", "告警"]] : []),
              ] as [StatusFilter, string][]
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                onClick={() => setStatusFilter(key)}
                aria-pressed={statusFilter === key}
                className={`h-full flex items-center gap-1 px-2.5 rounded-lg font-medium transition-colors ${
                  statusFilter === key
                    ? key === "issues"
                      ? "bg-amber-500 text-white shadow-sm"
                      : "bg-[var(--accent)] text-white shadow-sm"
                    : key === "issues"
                      ? "text-[var(--warning)] hover:bg-amber-500/10"
                      : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                }`}
              >
                {key === "issues" && <AlertTriangle className="w-3 h-3" />}
                {label}
              </button>
            ))}
          </div>

          <select
            value={loaderFilter}
            onChange={(e) => setLoaderFilter(e.target.value)}
            aria-label="按加载器筛选"
            className={selectClass}
          >
            <option value="all">全部加载器</option>
            <option value="fabric">Fabric</option>
            <option value="neoforge">NeoForge</option>
            <option value="forge">Forge</option>
            <option value="quilt">Quilt</option>
            <option value="forge-legacy">Forge 1.12-</option>
            <option value="unknown">未知</option>
          </select>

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

          <Tooltip content={allFilteredSelected ? "取消全选" : "全选当前列表"}>
            <button
              type="button"
              onClick={toggleSelectAll}
              aria-label={allFilteredSelected ? "取消全选" : "全选当前列表"}
              className="btn btn-secondary w-8 px-0 bg-[var(--bg-surface)] text-[var(--text-secondary)]"
            >
              {allFilteredSelected ? (
                <CheckSquare className="!w-4 !h-4 text-[var(--accent)]" />
              ) : (
                <Square className="!w-4 !h-4" />
              )}
            </button>
          </Tooltip>

          <div
            role="group"
            aria-label="视图模式"
            className="h-8 flex items-center gap-0.5 p-0.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)]"
          >
            {(
              [
                ["grid", "卡片视图", LayoutGrid],
                ["list", "紧凑列表", List],
              ] as const
            ).map(([mode, label, Icon]) => (
              <Tooltip key={mode} content={label}>
                <button
                  type="button"
                  onClick={() => setViewMode(mode)}
                  aria-label={label}
                  aria-pressed={viewMode === mode}
                  className={`h-full px-1.5 flex items-center rounded-lg transition-colors ${
                    viewMode === mode
                      ? "bg-[var(--bg-elevated)] text-[var(--accent)]"
                      : "text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                  }`}
                >
                  <Icon className="w-3.5 h-3.5" />
                </button>
              </Tooltip>
            ))}
          </div>
        </div>
      </div>

      {/* Batch Action Bar */}
      {checkedList.length > 0 && (
        <div
          role="toolbar"
          aria-label="批量操作"
          className="shrink-0 mx-6 mt-3 pl-4 pr-2 py-1.5 rounded-xl bg-[var(--accent-soft)] border border-[var(--accent-border)] flex flex-wrap items-center justify-between gap-x-3 gap-y-2 animate-fade-in"
        >
          <span className="flex items-center gap-1.5 text-xs font-medium text-[var(--accent-text)]">
            <CheckSquare className="w-3.5 h-3.5" />
            已选中 <span className="font-semibold tabular-nums">{checkedList.length}</span> 个模组
          </span>
          <div className="flex items-center gap-1.5 flex-wrap">
            <button
              type="button"
              onClick={() => void handleBatchEnable(true)}
              className="btn btn-sm btn-primary"
            >
              <Power />
              批量启用
            </button>
            <button
              type="button"
              onClick={() => void handleBatchEnable(false)}
              className="btn btn-sm btn-secondary bg-[var(--bg-surface)]"
            >
              <PowerOff />
              批量禁用
            </button>
            <Tooltip content="仅从当前预设移除，中央仓库中的文件会保留">
              <button
                type="button"
                onClick={() => void handleBatchRemove()}
                className="btn btn-sm btn-danger-soft"
              >
                <Trash2 />
                从预设移除
              </button>
            </Tooltip>
            <span className="w-px h-4 bg-[var(--accent-border)] mx-0.5" aria-hidden="true" />
            <button
              type="button"
              onClick={() => setChecked(new Set())}
              className="btn btn-sm btn-ghost"
            >
              取消选择
            </button>
          </div>
        </div>
      )}

      {/* Mod Content Area */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4">
        {mods.length === 0 ? (
          <div className="empty-state h-full min-h-[260px] rounded-2xl border-2 border-dashed border-[var(--border-strong)] p-8">
            <div className="empty-state-icon w-14 h-14 bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]">
              <UploadCloud className="!w-7 !h-7" />
            </div>
            <p className="empty-state-title">这个预设还没有任何模组</p>
            <p className="max-w-sm text-[var(--text-secondary)]">
              直接把本地 <code className="kbd">.jar</code> 文件拖进窗口，或点击下方按钮批量导入。
            </p>
            <button
              type="button"
              onClick={() => void handlePickJars()}
              className="btn btn-primary mt-2"
            >
              <FolderPlus />
              选择本地 .jar 模组
            </button>
          </div>
        ) : filteredMods.length === 0 ? (
          <div className="empty-state py-16">
            <div className="empty-state-icon">
              <Search />
            </div>
            <p className="empty-state-title">没有匹配当前筛选条件的模组</p>
            <p>共 {mods.length} 个模组，试试更换关键词或调整筛选条件</p>
          </div>
        ) : viewMode === "grid" ? (
          <div className="grid grid-cols-1 @[560px]:grid-cols-2 @[880px]:grid-cols-3 gap-3">
            {filteredMods.map((item) => {
              const loaderStyle = getLoaderStyle(item.modInfo.loader);
              const hasIssue = issueHashSet.has(item.modHash);
              const isSelected = selectedMod?.hash === item.modHash;
              const isChecked = checked.has(item.modHash);

              return (
                <div
                  key={item.modHash}
                  tabIndex={0}
                  aria-current={isSelected || undefined}
                  onClick={() => setSelectedMod(item.modInfo, item.enabled)}
                  onKeyDown={(e) => handleCardKeyDown(e, item)}
                  className={`group card card-interactive relative p-3.5 cursor-pointer animate-fade-in focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:outline-offset-1 ${
                    isSelected ? "border-[var(--accent-border)] ring-1 ring-[var(--accent-border)]" : ""
                  } ${isChecked ? "bg-[var(--accent-soft)]" : ""} ${
                    !item.enabled ? "opacity-70 hover:opacity-90" : ""
                  }`}
                >
                  <div className="flex items-start gap-3">
                    <div className="relative shrink-0">
                      <ModIcon
                        hash={item.modHash}
                        name={item.modInfo.name}
                        hasIcon={item.modInfo.hasIcon}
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
                        className={`absolute -top-1.5 -left-1.5 w-[18px] h-[18px] rounded-md flex items-center justify-center border shadow-sm transition-opacity ${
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

                    <div className="min-w-0 flex-1">
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <h3
                              className="text-sm font-semibold text-[var(--text-primary)] truncate"
                              title={item.modInfo.name}
                            >
                              {item.modInfo.name}
                            </h3>
                            {hasIssue && renderIssueIcon()}
                          </div>
                          <div className="flex items-center gap-1.5 mt-1 min-w-0">
                            <span
                              className={`badge shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
                            >
                              {loaderStyle.label}
                            </span>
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

                      <p className="mt-2 text-xs text-[var(--text-secondary)] line-clamp-2 min-h-[2.5rem] leading-5">
                        {item.modInfo.description || item.fileName}
                      </p>

                      <div className="mt-2.5 pt-2 border-t border-[var(--border-subtle)] flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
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
            })}
          </div>
        ) : (
          <div className="card divide-y divide-[var(--border-subtle)] overflow-hidden">
            {filteredMods.map((item) => {
              const loaderStyle = getLoaderStyle(item.modInfo.loader);
              const hasIssue = issueHashSet.has(item.modHash);
              const isSelected = selectedMod?.hash === item.modHash;
              const isChecked = checked.has(item.modHash);

              return (
                <div
                  key={item.modHash}
                  tabIndex={0}
                  aria-current={isSelected || undefined}
                  onClick={() => setSelectedMod(item.modInfo, item.enabled)}
                  onKeyDown={(e) => handleCardKeyDown(e, item)}
                  className={`relative flex items-center gap-3 px-4 py-2.5 cursor-pointer transition-colors focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:-outline-offset-2 ${
                    isSelected
                      ? "bg-[var(--accent-soft)] before:absolute before:left-0 before:inset-y-0 before:w-0.5 before:bg-[var(--accent)]"
                      : isChecked
                        ? "bg-[var(--accent-soft)]/50 hover:bg-[var(--bg-hover)]"
                        : "hover:bg-[var(--bg-hover)]"
                  } ${!item.enabled ? "opacity-65" : ""}`}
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
                    size="sm"
                    dimmed={!item.enabled}
                  />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className="text-sm font-medium text-[var(--text-primary)] truncate"
                        title={item.modInfo.name}
                      >
                        {item.modInfo.name}
                      </span>
                      {hasIssue && renderIssueIcon()}
                      <span
                        className="text-[11px] font-mono text-[var(--text-muted)] truncate max-w-[40%] shrink-0"
                        title={item.modInfo.version}
                      >
                        {item.modInfo.version}
                      </span>
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--text-muted)] truncate">
                      {item.modInfo.description || item.fileName}
                    </p>
                  </div>
                  <span
                    className={`badge hidden sm:inline-flex shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
                  >
                    {loaderStyle.label}
                  </span>
                  <span className="hidden md:inline-block text-xs text-[var(--text-muted)] tabular-nums w-20 text-right shrink-0">
                    {formatBytes(item.modInfo.fileSize)}
                  </span>
                  {renderToggle(item)}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
