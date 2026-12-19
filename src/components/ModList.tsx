import {
  AlertTriangle,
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
import { useMemo, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import type { PresetDetail, PresetModItem } from "../types";
import { formatBytes, getLoaderStyle } from "../utils/format";
import { ModIcon } from "./ModIcon";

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

  const renderToggle = (item: PresetModItem) => (
    <button
      type="button"
      role="switch"
      aria-checked={item.enabled}
      title={item.enabled ? "点击禁用此模组" : "点击启用此模组"}
      onClick={(e) => {
        e.stopPropagation();
        void setModsEnabled(preset.id, [item.modHash], !item.enabled);
      }}
      className={`relative w-9 h-5 rounded-full transition-colors shrink-0 ${
        item.enabled ? "bg-emerald-500" : "bg-slate-400/40 dark:bg-slate-600/60"
      }`}
    >
      <span
        className={`absolute top-0.5 left-0.5 w-4 h-4 rounded-full bg-white shadow-sm transition-transform ${
          item.enabled ? "translate-x-4" : "translate-x-0"
        }`}
      />
    </button>
  );

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Toolbar */}
      <div className="shrink-0 px-6 py-3 flex flex-wrap items-center justify-between gap-2.5 border-b border-[var(--border-subtle)] bg-[var(--bg-app)]">
        {/* Search */}
        <div className="relative flex-1 min-w-[200px] max-w-sm">
          <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2" />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索模组名、ID、作者或文件名..."
            className="w-full pl-8 pr-3 py-1.5 rounded-xl text-xs bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-emerald-500/60"
          />
        </div>

        {/* Filters + Sort + View */}
        <div className="flex items-center gap-2 flex-wrap">
          <div className="flex items-center p-0.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-xs">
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
                className={`px-2.5 py-1 rounded-lg font-medium transition-colors ${
                  statusFilter === key
                    ? "bg-emerald-500 text-white shadow-xs"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          <select
            value={loaderFilter}
            onChange={(e) => setLoaderFilter(e.target.value)}
            className="px-2.5 py-1.5 rounded-xl text-xs bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500/60"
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
            className="px-2.5 py-1.5 rounded-xl text-xs bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500/60"
          >
            <option value="name">按名称</option>
            <option value="size">按体积</option>
            <option value="added">按添加时间</option>
          </select>

          <button
            type="button"
            onClick={toggleSelectAll}
            title={allFilteredSelected ? "取消全选" : "全选当前列表"}
            className="p-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          >
            {allFilteredSelected ? (
              <CheckSquare className="w-4 h-4 text-emerald-500" />
            ) : (
              <Square className="w-4 h-4" />
            )}
          </button>

          <div className="flex items-center p-0.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)]">
            <button
              type="button"
              onClick={() => setViewMode("grid")}
              title="卡片视图"
              className={`p-1.5 rounded-lg ${
                viewMode === "grid"
                  ? "bg-[var(--bg-elevated)] text-emerald-500"
                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              }`}
            >
              <LayoutGrid className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              onClick={() => setViewMode("list")}
              title="紧凑列表"
              className={`p-1.5 rounded-lg ${
                viewMode === "list"
                  ? "bg-[var(--bg-elevated)] text-emerald-500"
                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              }`}
            >
              <List className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      </div>

      {/* Batch Action Bar */}
      {checkedList.length > 0 && (
        <div className="shrink-0 mx-6 mt-3 px-4 py-2 rounded-xl bg-emerald-500/12 border border-emerald-500/30 flex items-center justify-between animate-fade-in">
          <span className="text-xs font-medium text-emerald-600 dark:text-emerald-300">
            已选中 {checkedList.length} 个模组
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void handleBatchEnable(true)}
              className="flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium bg-emerald-500 text-white hover:bg-emerald-400"
            >
              <Power className="w-3 h-3" />
              批量启用
            </button>
            <button
              type="button"
              onClick={() => void handleBatchEnable(false)}
              className="flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
            >
              <PowerOff className="w-3 h-3" />
              批量禁用
            </button>
            <button
              type="button"
              onClick={() => void handleBatchRemove()}
              className="flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium bg-rose-500/15 text-rose-500 hover:bg-rose-500 hover:text-white transition-colors"
            >
              <Trash2 className="w-3 h-3" />
              从预设移除
            </button>
            <button
              type="button"
              onClick={() => setChecked(new Set())}
              className="text-xs text-[var(--text-muted)] hover:text-[var(--text-primary)] px-1.5"
            >
              取消
            </button>
          </div>
        </div>
      )}

      {/* Mod Content Area */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4">
        {mods.length === 0 ? (
          <div className="h-full min-h-[260px] flex flex-col items-center justify-center rounded-2xl border-2 border-dashed border-[var(--border-strong)] p-8 text-center space-y-3">
            <div className="w-14 h-14 rounded-2xl bg-emerald-500/12 flex items-center justify-center text-emerald-500">
              <UploadCloud className="w-7 h-7" />
            </div>
            <div className="space-y-1">
              <h3 className="text-sm font-semibold text-[var(--text-primary)]">
                这个预设还没有任何模组
              </h3>
              <p className="text-xs text-[var(--text-secondary)] max-w-sm">
                直接把本地 <code className="px-1 py-0.5 rounded bg-[var(--bg-elevated)]">.jar</code>{" "}
                文件拖进窗口，或点击下方按钮批量导入。
              </p>
            </div>
            <button
              type="button"
              onClick={() => void handlePickJars()}
              className="flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-sm transition-colors"
            >
              <FolderPlus className="w-4 h-4" />
              选择本地 .jar 模组
            </button>
          </div>
        ) : filteredMods.length === 0 ? (
          <div className="py-16 text-center space-y-2">
            <Search className="w-8 h-8 text-[var(--text-muted)] mx-auto opacity-45" />
            <p className="text-sm text-[var(--text-muted)]">没有匹配当前筛选条件的模组</p>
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
                  onClick={() => setSelectedMod(item.modInfo, item.enabled)}
                  className={`group relative rounded-2xl p-3.5 border cursor-pointer transition-all animate-fade-in ${
                    isSelected
                      ? "bg-[var(--bg-surface)] border-emerald-500/60 ring-1 ring-emerald-500/30"
                      : "bg-[var(--bg-surface)] border-[var(--border-subtle)] hover:border-[var(--border-strong)] hover:shadow-sm"
                  } ${!item.enabled ? "opacity-70" : ""}`}
                >
                  <div className="flex items-start gap-3">
                    <div className="relative">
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
                        className={`absolute -top-1.5 -left-1.5 w-4 h-4 rounded flex items-center justify-center border transition-opacity ${
                          isChecked
                            ? "opacity-100 bg-emerald-500 border-emerald-500 text-white"
                            : "opacity-0 group-hover:opacity-100 bg-[var(--bg-surface)] border-[var(--border-strong)] text-transparent"
                        }`}
                      >
                        ✓
                      </button>
                    </div>

                    <div className="min-w-0 flex-1">
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <h3 className="text-sm font-semibold text-[var(--text-primary)] truncate">
                              {item.modInfo.name}
                            </h3>
                            {hasIssue && (
                              <AlertTriangle
                                className="w-3.5 h-3.5 text-amber-500 shrink-0"
                                aria-label="存在兼容性或依赖提示"
                              />
                            )}
                          </div>
                          <div className="flex items-center gap-1.5 mt-0.5 flex-wrap">
                            <span className="text-[11px] font-mono text-[var(--text-muted)] truncate max-w-[120px]">
                              {item.modInfo.version}
                            </span>
                            <span
                              className={`px-1.5 py-0.5 rounded text-[10px] font-medium border ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
                            >
                              {loaderStyle.label}
                            </span>
                          </div>
                        </div>
                        {renderToggle(item)}
                      </div>

                      <p className="mt-2 text-xs text-[var(--text-secondary)] line-clamp-2 min-h-[2rem] leading-relaxed">
                        {item.modInfo.description || item.fileName}
                      </p>

                      <div className="mt-2.5 pt-2 border-t border-[var(--border-subtle)] flex items-center justify-between text-[11px] text-[var(--text-muted)]">
                        <span className="truncate max-w-[65%]">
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
          <div className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--bg-surface)] divide-y divide-[var(--border-subtle)] overflow-hidden">
            {filteredMods.map((item) => {
              const loaderStyle = getLoaderStyle(item.modInfo.loader);
              const hasIssue = issueHashSet.has(item.modHash);
              const isSelected = selectedMod?.hash === item.modHash;
              const isChecked = checked.has(item.modHash);

              return (
                <div
                  key={item.modHash}
                  onClick={() => setSelectedMod(item.modInfo, item.enabled)}
                  className={`flex items-center gap-3 px-4 py-2.5 cursor-pointer transition-colors ${
                    isSelected ? "bg-emerald-500/8" : "hover:bg-[var(--bg-hover)]"
                  } ${!item.enabled ? "opacity-65" : ""}`}
                >
                  <input
                    type="checkbox"
                    checked={isChecked}
                    onClick={(e) => e.stopPropagation()}
                    onChange={() => toggleChecked(item.modHash)}
                    className="rounded accent-emerald-500"
                  />
                  <ModIcon
                    hash={item.modHash}
                    name={item.modInfo.name}
                    hasIcon={item.modInfo.hasIcon}
                    size="sm"
                    dimmed={!item.enabled}
                  />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span className="text-sm font-medium text-[var(--text-primary)] truncate">
                        {item.modInfo.name}
                      </span>
                      {hasIssue && <AlertTriangle className="w-3.5 h-3.5 text-amber-500 shrink-0" />}
                      <span className="text-xs font-mono text-[var(--text-muted)] truncate">
                        {item.modInfo.version}
                      </span>
                    </div>
                    <p className="text-xs text-[var(--text-muted)] truncate">
                      {item.modInfo.description || item.fileName}
                    </p>
                  </div>
                  <span
                    className={`hidden sm:inline-block px-2 py-0.5 rounded-md text-[11px] font-medium border shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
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
