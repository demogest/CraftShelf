import { Check, Search, X } from "lucide-react";
import { useMemo, useState } from "react";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import { formatBytes, getLoaderStyle } from "../../utils/format";
import { ModIcon } from "../ModIcon";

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
      onClick={(e) => {
        if (e.target === e.currentTarget && !saving) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/50 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-xl max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between">
          <div>
            <h2 className="text-sm font-bold text-[var(--text-primary)]">从中央模组库添加</h2>
            <p className="text-[11px] text-[var(--text-muted)]">
              直接复用已入库的模组，零磁盘重复占用
            </p>
          </div>
          <button
            type="button"
            aria-label="关闭"
            onClick={onClose}
            className="p-1 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="shrink-0 p-4 border-b border-[var(--border-subtle)]">
          <div className="relative">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2" />
            <input
              type="text"
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索模组名、Mod ID 或文件名..."
              className="w-full pl-8 pr-3 py-2 rounded-xl text-xs bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500"
            />
          </div>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto divide-y divide-[var(--border-subtle)]">
          {candidates.length === 0 ? (
            <div className="py-12 text-center text-xs text-[var(--text-muted)]">
              {libraryMods.length === 0
                ? "中央模组库为空，请先拖入或导入 .jar 文件"
                : "没有可添加的其他模组"}
            </div>
          ) : (
            candidates.map((mod) => {
              const isPicked = selected.has(mod.hash);
              const loaderStyle = getLoaderStyle(mod.loader);
              return (
                <div
                  key={mod.hash}
                  onClick={() => toggle(mod.hash)}
                  className={`px-4 py-2.5 flex items-center gap-3 cursor-pointer transition-colors ${
                    isPicked ? "bg-emerald-500/10" : "hover:bg-[var(--bg-hover)]"
                  }`}
                >
                  <div
                    className={`w-4 h-4 rounded flex items-center justify-center border shrink-0 ${
                      isPicked
                        ? "bg-emerald-500 border-emerald-500 text-white"
                        : "border-[var(--border-strong)]"
                    }`}
                  >
                    {isPicked && <Check className="w-3 h-3 stroke-[3]" />}
                  </div>
                  <ModIcon hash={mod.hash} name={mod.name} hasIcon={mod.hasIcon} size="sm" />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span className="text-xs font-semibold text-[var(--text-primary)] truncate">
                        {mod.name}
                      </span>
                      <span className="text-[11px] font-mono text-[var(--text-muted)]">
                        {mod.version}
                      </span>
                    </div>
                    <div className="text-[11px] text-[var(--text-muted)] truncate">
                      {mod.defaultFileName}
                    </div>
                  </div>
                  <span
                    className={`px-1.5 py-0.5 rounded text-[10px] font-medium border shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
                  >
                    {loaderStyle.label}
                  </span>
                  <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                    {formatBytes(mod.fileSize)}
                  </span>
                </div>
              );
            })
          )}
        </div>

        <div className="shrink-0 px-5 py-3.5 border-t border-[var(--border-subtle)] flex items-center justify-between bg-[var(--bg-elevated)]">
          <span className="text-xs text-[var(--text-secondary)]">已选 {selected.size} 项</span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3.5 py-2 rounded-xl text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
            >
              取消
            </button>
            <button
              type="button"
              disabled={selected.size === 0 || saving}
              onClick={() => void handleAdd()}
              className="px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-50 transition-colors"
            >
              {saving ? "添加中..." : `加入当前预设 (${selected.size})`}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
