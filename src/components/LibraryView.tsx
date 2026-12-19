import { FolderPlus, Package, Search, Sparkles, Trash2 } from "lucide-react";
import { useMemo, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import { formatBytes, getLoaderStyle } from "../utils/format";
import { ModIcon } from "./ModIcon";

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
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-4 flex flex-wrap items-center justify-between gap-4">
        <div className="space-y-1">
          <div className="flex items-center gap-2">
            <Package className="w-5 h-5 text-emerald-500" />
            <h1 className="text-lg font-bold text-[var(--text-primary)]">中央模组库（去重存储）</h1>
          </div>
          <p className="text-xs text-[var(--text-secondary)]">
            共缓存 {libraryMods.length} 个独立模组，占用 {formatBytes(totalBytes)}，多个预设共享同一文件不重复占空间。
          </p>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => void handleImportToLibrary()}
            className="flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-sm transition-colors"
          >
            <FolderPlus className="w-3.5 h-3.5" />
            导入 .jar 到仓库
          </button>

          <button
            type="button"
            onClick={() => void gcOrphans()}
            disabled={orphanCount === 0}
            className="flex items-center gap-1.5 px-3 py-2 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-rose-500/15 border border-[var(--border-subtle)] text-[var(--text-primary)] hover:text-rose-500 disabled:opacity-45 disabled:cursor-not-allowed transition-colors"
          >
            <Trash2 className="w-3.5 h-3.5" />
            清理未引用 ({orphanCount})
          </button>
        </div>
      </div>

      {/* Filter Bar */}
      <div className="shrink-0 px-6 py-3 flex flex-wrap items-center gap-2.5 border-b border-[var(--border-subtle)]">
        <div className="relative flex-1 min-w-[200px] max-w-sm">
          <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2" />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索仓库中的模组..."
            className="w-full pl-8 pr-3 py-1.5 rounded-xl text-xs bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-emerald-500/60"
          />
        </div>

        <select
          value={loaderFilter}
          onChange={(e) => setLoaderFilter(e.target.value)}
          className="px-2.5 py-1.5 rounded-xl text-xs bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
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
          className={`px-3 py-1.5 rounded-xl text-xs font-medium border transition-colors ${
            onlyOrphans
              ? "bg-amber-500/15 border-amber-500/40 text-amber-500"
              : "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          }`}
        >
          仅看未引用 ({orphanCount})
        </button>
      </div>

      {/* Grid */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4">
        {filtered.length === 0 ? (
          <div className="py-16 text-center space-y-2">
            <Sparkles className="w-8 h-8 text-[var(--text-muted)] mx-auto opacity-50" />
            <p className="text-sm text-[var(--text-muted)]">暂无匹配的缓存模组</p>
          </div>
        ) : (
          <div className="grid grid-cols-1 @[560px]:grid-cols-2 @[880px]:grid-cols-3 gap-3">
            {filtered.map((mod) => {
              const loaderStyle = getLoaderStyle(mod.loader);
              const isSelected = selectedMod?.hash === mod.hash;
              return (
                <div
                  key={mod.hash}
                  onClick={() => setSelectedMod(mod, null)}
                  className={`rounded-2xl p-3.5 border cursor-pointer transition-all bg-[var(--bg-surface)] ${
                    isSelected
                      ? "border-emerald-500/60 ring-1 ring-emerald-500/30"
                      : "border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  <div className="flex items-start gap-3">
                    <ModIcon hash={mod.hash} name={mod.name} hasIcon={mod.hasIcon} />
                    <div className="min-w-0 flex-1">
                      <h3 className="text-sm font-semibold text-[var(--text-primary)] truncate">
                        {mod.name}
                      </h3>
                      <div className="flex items-center gap-1.5 mt-0.5 flex-wrap">
                        <span className="text-[11px] font-mono text-[var(--text-muted)] truncate max-w-[110px]">
                          {mod.version}
                        </span>
                        <span
                          className={`px-1.5 py-0.5 rounded text-[10px] font-medium border ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
                        >
                          {loaderStyle.label}
                        </span>
                      </div>
                      <p className="mt-2 text-xs text-[var(--text-secondary)] line-clamp-2 min-h-[2rem]">
                        {mod.description || mod.defaultFileName}
                      </p>
                      <div className="mt-2 pt-2 border-t border-[var(--border-subtle)] flex items-center justify-between text-[11px] text-[var(--text-muted)]">
                        <span>
                          {mod.presetCount > 0 ? `被 ${mod.presetCount} 个预设引用` : "未被预设引用"}
                        </span>
                        <span className="tabular-nums">{formatBytes(mod.fileSize)}</span>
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
