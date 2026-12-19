import { FolderPlus, HardDrive, Package, Search, Trash2, Unlink } from "lucide-react";
import { useMemo, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import { formatBytes, getLoaderStyle } from "../utils/format";
import { ModIcon } from "./ModIcon";
import { Tooltip } from "./ui/Tooltip";

export function LibraryView() {
  const libraryMods = useAppStore((s) => s.libraryMods);
  const selectedMod = useAppStore((s) => s.selectedMod);
  const setSelectedMod = useAppStore((s) => s.setSelectedMod);
  const importJars = useAppStore((s) => s.importJars);
  const gcOrphans = useAppStore((s) => s.gcOrphans);

  const [query, setQuery] = useState("");
  const [loaderFilter, setLoaderFilter] = useState("all");
  const [onlyOrphans, setOnlyOrphans] = useState(false);

  const orphanCount = useMemo(
    () => libraryMods.filter((m) => m.presetCount === 0).length,
    [libraryMods],
  );

  const totalBytes = useMemo(
    () => libraryMods.reduce((sum, m) => sum + m.fileSize, 0),
    [libraryMods],
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return libraryMods.filter((m) => {
      if (onlyOrphans && m.presetCount > 0) return false;
      if (loaderFilter !== "all" && m.loader !== loaderFilter) return false;
      if (!q) return true;
      return (
        m.name.toLowerCase().includes(q) ||
        m.modId.toLowerCase().includes(q) ||
        m.defaultFileName.toLowerCase().includes(q) ||
        m.authors.some((a) => a.toLowerCase().includes(q))
      );
    });
  }, [libraryMods, query, loaderFilter, onlyOrphans]);

  const handleImportToLibrary = async () => {
    const paths = await api.pickJarFiles();
    if (paths.length > 0) {
      await importJars(paths, null);
    }
  };

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Header */}
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-4 flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
        <div className="min-w-0 flex items-center gap-3">
          <div className="w-10 h-10 rounded-xl bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
            <Package className="w-5 h-5" />
          </div>
          <div className="min-w-0 space-y-1">
            <div className="flex items-center gap-2">
              <h1 className="text-lg font-bold tracking-tight leading-6 text-[var(--text-primary)]">
                中央模组库
              </h1>
              <Tooltip content="同一个 .jar 只保存一份，多个预设共享引用，不重复占用磁盘空间">
                <span className="badge badge-accent cursor-help">去重存储</span>
              </Tooltip>
            </div>
            <div className="flex items-center gap-x-4 gap-y-1 flex-wrap text-xs text-[var(--text-muted)]">
              <span className="flex items-center gap-1.5">
                <Package className="w-3.5 h-3.5" />
                <span className="font-semibold tabular-nums text-[var(--text-primary)]">
                  {libraryMods.length}
                </span>
                个独立模组
              </span>
              <span className="flex items-center gap-1.5">
                <HardDrive className="w-3.5 h-3.5" />
                占用
                <span className="font-semibold tabular-nums text-[var(--text-primary)]">
                  {formatBytes(totalBytes)}
                </span>
              </span>
              <span className="flex items-center gap-1.5">
                <Unlink className="w-3.5 h-3.5" />
                <span
                  className={`font-semibold tabular-nums ${
                    orphanCount > 0 ? "text-[var(--warning)]" : "text-[var(--text-primary)]"
                  }`}
                >
                  {orphanCount}
                </span>
                个未被引用
              </span>
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <Tooltip
            content={
              orphanCount === 0
                ? "没有未被任何预设引用的文件"
                : `删除 ${orphanCount} 个未被任何预设引用的缓存文件，释放磁盘空间`
            }
          >
            <span className="inline-flex">
              <button
                type="button"
                onClick={() => void gcOrphans()}
                disabled={orphanCount === 0}
                className="btn btn-secondary enabled:hover:bg-rose-500/10 enabled:hover:border-rose-500/30 enabled:hover:text-[var(--danger)]"
              >
                <Trash2 />
                清理未引用
                <span className="tabular-nums opacity-70">({orphanCount})</span>
              </button>
            </span>
          </Tooltip>

          <Tooltip content="选择本地 .jar 文件导入中央仓库（不加入任何预设）">
            <button
              type="button"
              onClick={() => void handleImportToLibrary()}
              className="btn btn-primary"
            >
              <FolderPlus />
              导入 .jar 到仓库
            </button>
          </Tooltip>
        </div>
      </div>

      {/* Filter Bar */}
      <div className="shrink-0 px-6 py-3 flex flex-wrap items-center gap-2 border-b border-[var(--border-subtle)] bg-[var(--bg-app)]">
        <div className="relative flex-1 min-w-[200px] max-w-sm">
          <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索名称、ID、作者或文件名..."
            aria-label="搜索仓库中的模组"
            className="input h-8 pl-8 bg-[var(--bg-surface)]"
          />
        </div>

        <select
          value={loaderFilter}
          onChange={(e) => setLoaderFilter(e.target.value)}
          aria-label="按加载器筛选"
          className="input h-8 w-auto pr-2 bg-[var(--bg-surface)]"
        >
          <option value="all">全部加载器</option>
          <option value="fabric">Fabric</option>
          <option value="neoforge">NeoForge</option>
          <option value="forge">Forge</option>
          <option value="quilt">Quilt</option>
          <option value="forge-legacy">Forge 1.12-</option>
          <option value="unknown">未知</option>
        </select>

        <button
          type="button"
          onClick={() => setOnlyOrphans((v) => !v)}
          aria-pressed={onlyOrphans}
          className={`btn ${
            onlyOrphans
              ? "bg-amber-500/12 border-amber-500/40 text-[var(--warning)]"
              : "btn-secondary bg-[var(--bg-surface)] text-[var(--text-secondary)]"
          }`}
        >
          <Unlink />
          仅看未引用
          <span className="tabular-nums opacity-70">({orphanCount})</span>
        </button>

        {libraryMods.length > 0 && (
          <span className="ml-auto text-[11px] text-[var(--text-muted)] tabular-nums">
            {filtered.length === libraryMods.length
              ? `共 ${libraryMods.length} 项`
              : `显示 ${filtered.length} / ${libraryMods.length} 项`}
          </span>
        )}
      </div>

      {/* Grid */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4">
        {libraryMods.length === 0 ? (
          <div className="empty-state h-full min-h-[260px] rounded-2xl border-2 border-dashed border-[var(--border-strong)]">
            <div className="empty-state-icon bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]">
              <Package />
            </div>
            <p className="empty-state-title">中央仓库还是空的</p>
            <p className="max-w-sm">
              导入到预设或在线下载的模组都会自动缓存到这里，相同文件只保存一份。
            </p>
            <button
              type="button"
              onClick={() => void handleImportToLibrary()}
              className="btn btn-primary mt-2"
            >
              <FolderPlus />
              导入 .jar 到仓库
            </button>
          </div>
        ) : filtered.length === 0 ? (
          <div className="empty-state py-16">
            <div className="empty-state-icon">
              <Search />
            </div>
            <p className="empty-state-title">没有匹配的缓存模组</p>
            <p>试试更换关键词或调整筛选条件</p>
          </div>
        ) : (
          <div className="grid grid-cols-1 @[560px]:grid-cols-2 @[880px]:grid-cols-3 gap-3">
            {filtered.map((mod) => {
              const loaderStyle = getLoaderStyle(mod.loader);
              const isSelected = selectedMod?.hash === mod.hash;
              return (
                <div
                  key={mod.hash}
                  role="button"
                  tabIndex={0}
                  aria-pressed={isSelected}
                  onClick={() => setSelectedMod(mod, null)}
                  onKeyDown={(e) => {
                    if (e.target !== e.currentTarget) return;
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      setSelectedMod(mod, null);
                    }
                  }}
                  className={`card card-interactive p-3.5 cursor-pointer ${
                    isSelected ? "border-[var(--accent-border)] ring-1 ring-[var(--accent-border)]" : ""
                  }`}
                >
                  <div className="flex items-start gap-3">
                    <ModIcon hash={mod.hash} name={mod.name} hasIcon={mod.hasIcon} />
                    <div className="min-w-0 flex-1">
                      <h3
                        className="text-sm font-semibold text-[var(--text-primary)] truncate"
                        title={mod.name}
                      >
                        {mod.name}
                      </h3>
                      <div className="flex items-center gap-1.5 mt-1 min-w-0">
                        <span
                          className={`badge shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
                        >
                          {loaderStyle.label}
                        </span>
                        <span
                          className="text-[11px] font-mono text-[var(--text-muted)] truncate"
                          title={mod.version}
                        >
                          {mod.version}
                        </span>
                      </div>
                      <p className="mt-2 text-xs text-[var(--text-secondary)] line-clamp-2 min-h-[2.5rem] leading-5">
                        {mod.description || mod.defaultFileName}
                      </p>
                      <div className="mt-2.5 pt-2 border-t border-[var(--border-subtle)] flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                        {mod.presetCount > 0 ? (
                          <span
                            className="truncate"
                            title={mod.presetNames.length > 0 ? mod.presetNames.join("、") : undefined}
                          >
                            被 {mod.presetCount} 个预设引用
                          </span>
                        ) : (
                          <span className="flex items-center gap-1 text-[var(--warning)]">
                            <Unlink className="w-3 h-3" />
                            未被预设引用
                          </span>
                        )}
                        <span className="tabular-nums shrink-0">{formatBytes(mod.fileSize)}</span>
                      </div>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
