import { Check, CheckSquare, Library, Loader2, PackageSearch, Plus, Search, Square, X } from "lucide-react";
import { useMemo, useState } from "react";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import { formatBytes, getLoaderStyle } from "../../utils/format";
import { ModIcon } from "../ModIcon";
import { Tooltip } from "../ui/Tooltip";

interface AddFromLibraryModalProps {
  presetId: string;
  existingHashes: Set<string>;
  onClose: () => void;
}

export function AddFromLibraryModal({
  presetId,
  existingHashes,
  onClose,
}: AddFromLibraryModalProps) {
  const libraryMods = useAppStore((s) => s.libraryMods);
  const addLibraryMods = useAppStore((s) => s.addLibraryMods);

  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [saving, setSaving] = useState(false);

  useEscapeKey(onClose, saving);

  const candidates = useMemo(() => {
    const q = query.trim().toLowerCase();
    return libraryMods.filter((m) => {
      if (existingHashes.has(m.hash)) return false;
      if (!q) return true;
      return (
        m.name.toLowerCase().includes(q) ||
        m.modId.toLowerCase().includes(q) ||
        m.defaultFileName.toLowerCase().includes(q)
      );
    });
  }, [libraryMods, existingHashes, query]);

  const toggle = (hash: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(hash)) next.delete(hash);
      else next.add(hash);
      return next;
    });
  };

  const allCandidatesSelected =
    candidates.length > 0 && candidates.every((m) => selected.has(m.hash));

  const toggleSelectAllCandidates = () => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (allCandidatesSelected) {
        for (const m of candidates) next.delete(m.hash);
      } else {
        for (const m of candidates) next.add(m.hash);
      }
      return next;
    });
  };

  const handleAdd = async () => {
    setSaving(true);
    try {
      const ok = await addLibraryMods(presetId, Array.from(selected));
      if (ok) onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="add-from-library-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !saving) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-xl">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Library className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <h2 id="add-from-library-title" className="modal-title">
                <span className="truncate">从中央模组库添加</span>
              </h2>
              <p className="modal-subtitle">
                直接复用已入库的模组，零磁盘重复占用
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" className="modal-close" aria-label="关闭" onClick={onClose}>
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Search + Select All */}
        <div className="shrink-0 px-5 py-3 border-b border-[var(--border-subtle)] flex items-center gap-2">
          <div className="relative flex-1 min-w-0">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="text"
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索模组名、Mod ID 或文件名..."
              aria-label="搜索中央模组库"
              className="input pl-8"
            />
          </div>
          {candidates.length > 0 && (
            <button
              type="button"
              onClick={toggleSelectAllCandidates}
              className="btn btn-secondary shrink-0"
            >
              {allCandidatesSelected ? <CheckSquare className="text-[var(--accent)]" /> : <Square />}
              {allCandidatesSelected ? "取消全选" : "全选当前"}
            </button>
          )}
        </div>

        {/* List */}
        <div className="flex-1 min-h-0 overflow-y-auto divide-y divide-[var(--border-subtle)]">
          {candidates.length === 0 ? (
            <div className="empty-state py-14">
              <div className="empty-state-icon">
                <PackageSearch />
              </div>
              <div className="empty-state-title">
                {libraryMods.length === 0
                  ? "中央模组库为空，请先拖入或导入 .jar 文件"
                  : "没有可添加的其他模组"}
              </div>
              {libraryMods.length > 0 && query.trim() && (
                <div className="text-[11px]">试试更换关键词，或清空搜索查看全部</div>
              )}
            </div>
          ) : (
            candidates.map((mod) => {
              const isPicked = selected.has(mod.hash);
              const loaderStyle = getLoaderStyle(mod.loader);
              return (
                <button
                  key={mod.hash}
                  type="button"
                  role="checkbox"
                  aria-checked={isPicked}
                  onClick={() => toggle(mod.hash)}
                  className={`w-full px-5 py-2.5 flex items-center gap-3 text-left transition-colors focus-visible:-outline-offset-2 ${
                    isPicked ? "bg-emerald-500/10 hover:bg-emerald-500/15" : "hover:bg-[var(--bg-hover)]"
                  }`}
                >
                  <span
                    className={`w-4 h-4 rounded flex items-center justify-center border shrink-0 transition-colors ${
                      isPicked
                        ? "bg-emerald-500 border-emerald-500 text-white"
                        : "border-[var(--border-strong)] bg-[var(--bg-surface)]"
                    }`}
                  >
                    {isPicked && <Check className="w-3 h-3 stroke-[3]" />}
                  </span>
                  <ModIcon hash={mod.hash} name={mod.name} hasIcon={mod.hasIcon} size="sm" />
                  <span className="min-w-0 flex-1">
                    <span className="flex items-baseline gap-1.5 min-w-0">
                      <span className="text-xs font-semibold text-[var(--text-primary)] truncate">
                        {mod.name}
                      </span>
                      <span className="text-[11px] font-mono text-[var(--text-muted)] truncate max-w-[40%] shrink-0">
                        {mod.version}
                      </span>
                    </span>
                    <Tooltip content={mod.defaultFileName} delay={700}>
                      <span className="block text-[11px] text-[var(--text-muted)] truncate">
                        {mod.defaultFileName}
                      </span>
                    </Tooltip>
                  </span>
                  <span
                    className={`px-1.5 py-0.5 rounded text-[10px] font-medium border shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
                  >
                    {loaderStyle.label}
                  </span>
                  <span className="w-14 text-right text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                    {formatBytes(mod.fileSize)}
                  </span>
                </button>
              );
            })
          )}
        </div>

        {/* Footer */}
        <div className="modal-footer">
          <span className="mr-auto text-[11px] text-[var(--text-muted)] tabular-nums">
            已选 <span className="font-semibold text-[var(--text-primary)]">{selected.size}</span> 项
            {candidates.length > 0 && ` · 可添加 ${candidates.length} 项`}
          </span>
          <button
            type="button"
            onClick={onClose}
            className="btn btn-ghost"
          >
            取消
          </button>
          <Tooltip content={selected.size === 0 ? "请先勾选要添加的模组" : null}>
            <span className="inline-flex">
              <button
                type="button"
                disabled={selected.size === 0 || saving}
                onClick={() => void handleAdd()}
                className="btn btn-primary"
              >
                {saving ? <Loader2 className="animate-spin" /> : <Plus />}
                {saving ? "添加中..." : `加入当前预设 (${selected.size})`}
              </button>
            </span>
          </Tooltip>
        </div>
      </div>
    </div>
  );
}
