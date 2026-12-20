import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  Copy,
  FileText,
  FolderPlus,
  Info,
  Layers,
  Loader2,
  Package,
  Plus,
  Search,
  Trash2,
  Unlink,
  X,
} from "lucide-react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { createPortal } from "react-dom";
import { api } from "../api/tauri";
import { useEscapeKey } from "../hooks/useEscapeKey";
import { useAppStore } from "../store/useAppStore";
import type { ModInfo } from "../types";
import { formatBytes, getLoaderStyle } from "../utils/format";
import { ModIcon } from "./ModIcon";
import { PageHeader } from "./layout/PageHeader";
import { openContextMenu } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";
import { VirtualList, type VirtualListHandle } from "./ui/VirtualList";

type SortKey = "name" | "version" | "loader" | "presetCount" | "fileSize";
type SortDir = "asc" | "desc";

interface RefPopoverState {
  mod: ModInfo;
  anchorRect: DOMRect;
}

const LIBRARY_ROW_HEIGHT = 44;
const TABLE_GRID =
  "grid grid-cols-[minmax(0,1fr)_120px_76px_88px_76px] @[780px]:grid-cols-[minmax(0,1fr)_148px_88px_96px_84px] items-center gap-3 px-4";

export function LibraryView() {
  const libraryMods = useAppStore((s) => s.libraryMods);
  const selectedMod = useAppStore((s) => s.selectedMod);
  const setSelectedMod = useAppStore((s) => s.setSelectedMod);
  const setVisibleModHashes = useAppStore((s) => s.setVisibleModHashes);
  const importJars = useAppStore((s) => s.importJars);
  const gcOrphans = useAppStore((s) => s.gcOrphans);

  const [query, setQuery] = useState("");
  const [loaderFilter, setLoaderFilter] = useState("all");
  const [onlyOrphans, setOnlyOrphans] = useState(false);
  const [sortKey, setSortKey] = useState<SortKey>("name");
  const [sortDir, setSortDir] = useState<SortDir>("asc");
  const [showGcModal, setShowGcModal] = useState(false);
  const [cleaningOrphans, setCleaningOrphans] = useState(false);
  const gcCancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const gcPrevFocusRef = useRef<HTMLElement | null>(null);

  // Reference presets popover state
  const [refPopover, setRefPopover] = useState<RefPopoverState | null>(null);
  const [refPopoverPos, setRefPopoverPos] = useState<{ top: number; left: number } | null>(null);
  const refPopoverEl = useRef<HTMLDivElement | null>(null);
  const refTriggerEl = useRef<HTMLButtonElement | null>(null);
  const virtualListRef = useRef<VirtualListHandle | null>(null);

  const orphanMods = useMemo(
    () => libraryMods.filter((m) => m.presetCount === 0),
    [libraryMods],
  );
  const orphanCount = orphanMods.length;
  const orphanBytes = useMemo(
    () => orphanMods.reduce((sum, m) => sum + m.fileSize, 0),
    [orphanMods],
  );
  const totalBytes = useMemo(
    () => libraryMods.reduce((sum, m) => sum + m.fileSize, 0),
    [libraryMods],
  );

  useEscapeKey(() => setShowGcModal(false), !showGcModal || cleaningOrphans);

  // Auto-focus Cancel button when GC modal opens and restore previous focus on close
  useEffect(() => {
    if (!showGcModal) return;
    gcPrevFocusRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const rafId = window.requestAnimationFrame(() => {
      gcCancelBtnRef.current?.focus();
    });
    return () => {
      window.cancelAnimationFrame(rafId);
      const prev = gcPrevFocusRef.current;
      gcPrevFocusRef.current = null;
      if (prev && prev.isConnected) {
        window.requestAnimationFrame(() => prev.focus());
      }
    };
  }, [showGcModal]);

  // Close reference popover on outside click, Escape, scroll, or resize
  useEffect(() => {
    if (!refPopover) return;
    const close = () => {
      setRefPopover(null);
      setRefPopoverPos(null);
    };
    const onPointerDown = (e: PointerEvent) => {
      const node = e.target as Node | null;
      if (
        node &&
        (refPopoverEl.current?.contains(node) || refTriggerEl.current?.contains(node))
      ) {
        return;
      }
      close();
    };
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        close();
      }
    };
    const onScroll = (e: Event) => {
      const node = e.target as Node | null;
      if (node && refPopoverEl.current?.contains(node)) return;
      close();
    };

    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", close);
    };
  }, [refPopover]);

  useLayoutEffect(() => {
    if (!refPopover || !refPopoverEl.current) return;
    const popRect = refPopoverEl.current.getBoundingClientRect();
    const { anchorRect } = refPopover;
    const margin = 8;
    const gap = 4;
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    const fitsBelow = anchorRect.bottom + gap + popRect.height <= vh - margin;
    const top = fitsBelow
      ? anchorRect.bottom + gap
      : Math.max(margin, anchorRect.top - gap - popRect.height);
    const left = Math.max(
      margin,
      Math.min(anchorRect.left, vw - margin - popRect.width),
    );
    setRefPopoverPos({ top, left });
  }, [refPopover]);

  const handleSort = useCallback((key: SortKey) => {
    setSortKey((prevKey) => {
      if (prevKey === key) {
        setSortDir((prevDir) => (prevDir === "asc" ? "desc" : "asc"));
        return prevKey;
      }
      setSortDir(key === "presetCount" || key === "fileSize" ? "desc" : "asc");
      return key;
    });
  }, []);

  const filteredAndSorted = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = libraryMods.filter((m) => {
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

    const factor = sortDir === "asc" ? 1 : -1;
    list.sort((a, b) => {
      let cmp = 0;
      switch (sortKey) {
        case "name":
          cmp = a.name.localeCompare(b.name, "zh-CN");
          break;
        case "version":
          cmp = a.version.localeCompare(b.version, undefined, { numeric: true });
          break;
        case "loader":
          cmp = getLoaderStyle(a.loader).label.localeCompare(getLoaderStyle(b.loader).label);
          break;
        case "presetCount":
          cmp = a.presetCount - b.presetCount;
          break;
        case "fileSize":
          cmp = a.fileSize - b.fileSize;
          break;
      }
      if (cmp !== 0) return cmp * factor;
      return a.name.localeCompare(b.name, "zh-CN");
    });

    return list;
  }, [libraryMods, query, loaderFilter, onlyOrphans, sortKey, sortDir]);

  // Keep visible sorted order in sync for ModDetailDrawer ArrowUp/ArrowDown stepping
  useEffect(() => {
    setVisibleModHashes(filteredAndSorted.map((m) => m.hash));
  }, [filteredAndSorted, setVisibleModHashes]);

  useEffect(() => {
    return () => setVisibleModHashes([]);
  }, [setVisibleModHashes]);

  const handleConfirmGcOrphans = async () => {
    setCleaningOrphans(true);
    try {
      const ok = await gcOrphans();
      if (ok) {
        setShowGcModal(false);
      }
    } finally {
      setCleaningOrphans(false);
    }
  };

  const handleImportToLibrary = async () => {
    const paths = await api.pickJarFiles();
    if (paths.length > 0) {
      await importJars(paths, null);
    }
  };

  const selectedIndex = useMemo(() => {
    if (!selectedMod) return -1;
    return filteredAndSorted.findIndex((m) => m.hash === selectedMod.hash);
  }, [filteredAndSorted, selectedMod]);

  const getModKey = useCallback((mod: ModInfo) => mod.hash, []);

  const handleRowKeyDown = (e: KeyboardEvent<HTMLDivElement>, mod: ModInfo, index: number) => {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      setSelectedMod(mod, null);
      return;
    }
    // When detail drawer is open, ModDetailDrawer handles ArrowUp/ArrowDown stepping
    // and VirtualList scrolls the activeIndex into view automatically.
    if (!selectedMod && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      const nextIndex = index + (e.key === "ArrowDown" ? 1 : -1);
      if (nextIndex >= 0 && nextIndex < filteredAndSorted.length) {
        e.preventDefault();
        virtualListRef.current?.focusIndex(nextIndex, "auto");
      }
    }
  };

  const handleRefCellClick = (e: MouseEvent<HTMLButtonElement>, mod: ModInfo) => {
    e.stopPropagation();
    if (refPopover?.mod.hash === mod.hash) {
      refTriggerEl.current = null;
      setRefPopover(null);
      setRefPopoverPos(null);
      return;
    }
    refTriggerEl.current = e.currentTarget;
    setRefPopoverPos(null);
    setRefPopover({
      mod,
      anchorRect: e.currentTarget.getBoundingClientRect(),
    });
  };

  const renderSortIcon = (key: SortKey) => {
    if (sortKey !== key) {
      return <ArrowUpDown className="w-3 h-3 opacity-0 group-hover/col:opacity-60 transition-opacity shrink-0" />;
    }
    return sortDir === "asc" ? (
      <ArrowUp className="w-3 h-3 text-[var(--accent-text)] shrink-0" />
    ) : (
      <ArrowDown className="w-3 h-3 text-[var(--accent-text)] shrink-0" />
    );
  };

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Compact PageHeader */}
      <PageHeader
        title="模组库"
        meta={
          <span className="tabular-nums truncate">
            {libraryMods.length} 个文件 · {formatBytes(totalBytes)} ·{" "}
            <span className={orphanCount > 0 ? "text-[var(--warning)] font-medium" : ""}>
              {orphanCount} 个未引用
            </span>
          </span>
        }
        actions={
          <>
            <Tooltip
              content={
                orphanCount === 0
                  ? "没有未被任何预设引用的文件"
                  : `预览并清理 ${orphanCount} 个未引用缓存文件（预计释放 ${formatBytes(orphanBytes)}）`
              }
            >
              <span className="inline-flex">
                <button
                  type="button"
                  onClick={() => setShowGcModal(true)}
                  disabled={orphanCount === 0}
                  className="btn btn-secondary enabled:hover:bg-rose-500/10 enabled:hover:border-rose-500/30 enabled:hover:text-[var(--danger)]"
                >
                  <Trash2 />
                  预览清理
                  <span className="tabular-nums opacity-75">({orphanCount})</span>
                </button>
              </span>
            </Tooltip>

            <Tooltip content="选择本地 .jar 文件导入中央模组库（不加入任何预设）">
              <button
                type="button"
                onClick={() => void handleImportToLibrary()}
                className="btn btn-primary"
              >
                <Plus />
                导入
              </button>
            </Tooltip>
          </>
        }
      />

      {/* 44px Toolbar */}
      <div className="h-11 shrink-0 px-5 border-b border-[var(--border-subtle)] bg-[var(--bg-app)] flex items-center gap-2 flex-nowrap">
        <div className="relative flex-1 min-w-[160px] max-w-sm">
          <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索名称、ID、作者或文件名..."
            aria-label="搜索模组库中的文件"
            className="input h-8 pl-8 bg-[var(--bg-surface)]"
          />
        </div>

        <select
          value={loaderFilter}
          onChange={(e) => setLoaderFilter(e.target.value)}
          aria-label="按加载器筛选"
          className="input h-8 w-auto pr-2 bg-[var(--bg-surface)] text-xs shrink-0"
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
          className={`btn shrink-0 ${
            onlyOrphans
              ? "bg-amber-500/12 border-amber-500/40 text-[var(--warning)]"
              : "btn-secondary bg-[var(--bg-surface)] text-[var(--text-secondary)]"
          }`}
        >
          <Unlink />
          仅未引用
          <span className="tabular-nums opacity-75">({orphanCount})</span>
        </button>

        {libraryMods.length > 0 && (
          <span className="ml-auto text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
            {filteredAndSorted.length === libraryMods.length
              ? `共 ${libraryMods.length} 项`
              : `显示 ${filteredAndSorted.length} / ${libraryMods.length} 项`}
          </span>
        )}
      </div>

      {/* File-Manager Compact Table */}
      <div className="@container flex-1 min-h-0 flex flex-col px-5 pt-2.5 pb-4 overflow-hidden">
        {libraryMods.length === 0 ? (
          <div className="empty-state h-full min-h-[240px] rounded-[var(--radius-xl)] border border-dashed border-[var(--border-strong)] p-8">
            <div className="empty-state-icon w-12 h-12 bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]">
              <Package className="!w-6 !h-6" />
            </div>
            <p className="empty-state-title">模组库还是空的</p>
            <p className="max-w-sm text-[var(--text-secondary)]">
              导入到预设或在线下载的模组都会集中缓存在这里，相同文件自动去重保存。
            </p>
            <button
              type="button"
              onClick={() => void handleImportToLibrary()}
              className="btn btn-secondary mt-2"
            >
              <FolderPlus />
              导入 .jar 到模组库
            </button>
          </div>
        ) : filteredAndSorted.length === 0 ? (
          <div className="empty-state py-16">
            <div className="empty-state-icon">
              <Search />
            </div>
            <p className="empty-state-title">没有匹配的缓存模组</p>
            <p>试试更换关键词或调整筛选条件</p>
          </div>
        ) : (
          <div
            role="table"
            aria-label="中央模组库文件列表"
            className="flex flex-col min-h-0 max-h-full rounded-[var(--radius-xl)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] overflow-hidden"
          >
            {/* Pinned Sortable Header Row */}
            <div
              role="rowgroup"
              className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)]/60"
            >
              <div role="row" className={`${TABLE_GRID} h-9 text-[11px] font-medium text-[var(--text-muted)] select-none`}>
                <div role="columnheader" aria-sort={sortKey === "name" ? (sortDir === "asc" ? "ascending" : "descending") : "none"}>
                  <button
                    type="button"
                    onClick={() => handleSort("name")}
                    className="group/col inline-flex items-center gap-1 hover:text-[var(--text-primary)] transition-colors"
                  >
                    <span>名称</span>
                    {renderSortIcon("name")}
                  </button>
                </div>

                <div role="columnheader" aria-sort={sortKey === "version" ? (sortDir === "asc" ? "ascending" : "descending") : "none"}>
                  <button
                    type="button"
                    onClick={() => handleSort("version")}
                    className="group/col inline-flex items-center gap-1 hover:text-[var(--text-primary)] transition-colors"
                  >
                    <span>版本</span>
                    {renderSortIcon("version")}
                  </button>
                </div>

                <div role="columnheader" aria-sort={sortKey === "loader" ? (sortDir === "asc" ? "ascending" : "descending") : "none"}>
                  <button
                    type="button"
                    onClick={() => handleSort("loader")}
                    className="group/col inline-flex items-center gap-1 hover:text-[var(--text-primary)] transition-colors"
                  >
                    <span>加载器</span>
                    {renderSortIcon("loader")}
                  </button>
                </div>

                <div role="columnheader" aria-sort={sortKey === "presetCount" ? (sortDir === "asc" ? "ascending" : "descending") : "none"}>
                  <button
                    type="button"
                    onClick={() => handleSort("presetCount")}
                    className="group/col inline-flex items-center gap-1 hover:text-[var(--text-primary)] transition-colors"
                  >
                    <span>引用</span>
                    {renderSortIcon("presetCount")}
                  </button>
                </div>

                <div
                  role="columnheader"
                  aria-sort={sortKey === "fileSize" ? (sortDir === "asc" ? "ascending" : "descending") : "none"}
                  className="text-right"
                >
                  <button
                    type="button"
                    onClick={() => handleSort("fileSize")}
                    className="group/col inline-flex items-center justify-end gap-1 ml-auto hover:text-[var(--text-primary)] transition-colors"
                  >
                    {renderSortIcon("fileSize")}
                    <span>大小</span>
                  </button>
                </div>
              </div>
            </div>

            {/* Scrollable Body Rows */}
            <VirtualList
              ref={virtualListRef}
              items={filteredAndSorted}
              getKey={getModKey}
              itemHeight={LIBRARY_ROW_HEIGHT}
              overscan={4}
              rowDivider
              activeIndex={selectedIndex >= 0 ? selectedIndex : null}
              role="rowgroup"
              ariaLabel="中央模组库文件列表内容"
              className="flex-1 min-h-0"
              renderItem={(mod, index) => {
                const loaderStyle = getLoaderStyle(mod.loader);
                const isSelected = selectedMod?.hash === mod.hash;
                const isPopoverOpen = refPopover?.mod.hash === mod.hash;

                return (
                  <div
                    role="row"
                    data-library-row="true"
                    tabIndex={0}
                    aria-selected={isSelected}
                    onClick={() => setSelectedMod(mod, null)}
                    onContextMenu={(e) => {
                      const pushToast = useAppStore.getState().pushToast;
                      openContextMenu(
                        e,
                        [
                          {
                            id: "lib-detail",
                            label: "查看详情",
                            icon: <Info className="w-3.5 h-3.5" />,
                            onSelect: () => setSelectedMod(mod, null),
                          },
                          {
                            id: "lib-copy-id",
                            label: "复制 Mod ID",
                            icon: <Copy className="w-3.5 h-3.5" />,
                            dividerBefore: true,
                            onSelect: () => {
                              void navigator.clipboard
                                .writeText(mod.modId)
                                .then(() => pushToast("success", `已复制 Mod ID：${mod.modId}`));
                            },
                          },
                          {
                            id: "lib-copy-file",
                            label: "复制文件名",
                            icon: <FileText className="w-3.5 h-3.5" />,
                            onSelect: () => {
                              void navigator.clipboard
                                .writeText(mod.defaultFileName)
                                .then(() => pushToast("success", "已复制文件名"));
                            },
                          },
                        ],
                        `模组「${mod.name}」操作`,
                      );
                    }}
                    onKeyDown={(e) => handleRowKeyDown(e, mod, index)}
                    className={`${TABLE_GRID} relative h-full cursor-pointer transition-colors focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:-outline-offset-2 ${
                      isSelected
                        ? "bg-[var(--accent-soft)] before:absolute before:left-0 before:inset-y-0 before:w-0.5 before:bg-[var(--accent)]"
                        : "hover:bg-[var(--bg-hover)]"
                    }`}
                  >
                    {/* Name */}
                    <div role="cell" className="min-w-0 flex items-center gap-2.5">
                      <ModIcon hash={mod.hash} name={mod.name} hasIcon={mod.hasIcon} size="xs" />
                      <span
                        className="text-[13px] font-medium text-[var(--text-primary)] truncate"
                        title={mod.name}
                      >
                        {mod.name}
                      </span>
                    </div>

                    {/* Version */}
                    <div
                      role="cell"
                      className="text-[11px] font-mono text-[var(--text-muted)] truncate"
                      title={mod.version}
                    >
                      {mod.version || "—"}
                    </div>

                    {/* Loader */}
                    <div role="cell" className="text-xs text-[var(--text-secondary)] truncate">
                      {loaderStyle.label}
                    </div>

                    {/* References */}
                    <div role="cell" className="min-w-0">
                      {mod.presetCount > 0 ? (
                        <button
                          type="button"
                          aria-expanded={isPopoverOpen}
                          aria-haspopup="dialog"
                          onClick={(e) => handleRefCellClick(e, mod)}
                          className={`inline-flex items-center gap-1 px-1.5 py-0.5 -ml-1.5 rounded-[var(--radius-sm)] text-xs tabular-nums transition-colors ${
                            isPopoverOpen
                              ? "bg-[var(--bg-elevated)] text-[var(--text-primary)]"
                              : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-elevated)]"
                          }`}
                        >
                          <span>{mod.presetCount} 个预设</span>
                        </button>
                      ) : (
                        <span className="inline-flex items-center gap-1 text-xs text-[var(--warning)]">
                          未引用
                        </span>
                      )}
                    </div>

                    {/* Size */}
                    <div role="cell" className="text-xs text-[var(--text-muted)] tabular-nums text-right">
                      {formatBytes(mod.fileSize)}
                    </div>
                  </div>
                );
              }}
            />
          </div>
        )}
      </div>

      {/* Portal Popover: Referenced Presets List */}
      {refPopover &&
        createPortal(
          <div
            ref={refPopoverEl}
            role="dialog"
            aria-label={`${refPopover.mod.name} 所属预设`}
            className="menu-panel fixed z-50 w-56 max-h-56 overflow-y-auto p-1.5 animate-fade-in"
            style={
              refPopoverPos
                ? { top: refPopoverPos.top, left: refPopoverPos.left }
                : { top: -9999, left: -9999, visibility: "hidden" }
            }
          >
            <div className="px-2 py-1 text-[11px] font-medium text-[var(--text-muted)] border-b border-[var(--border-subtle)] mb-1 flex items-center justify-between gap-2">
              <span className="truncate">所属预设</span>
              <span className="tabular-nums shrink-0">{refPopover.mod.presetCount}</span>
            </div>
            {refPopover.mod.presetNames.length > 0 ? (
              <ul className="space-y-0.5">
                {refPopover.mod.presetNames.map((pname, idx) => (
                  <li
                    key={`${pname}-${idx}`}
                    className="px-2 py-1.5 rounded-[var(--radius-sm)] text-xs text-[var(--text-primary)] flex items-center gap-2 min-w-0"
                  >
                    <Layers className="w-3.5 h-3.5 text-[var(--text-muted)] shrink-0" />
                    <span className="truncate" title={pname}>
                      {pname}
                    </span>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="px-2 py-1.5 text-xs text-[var(--text-muted)]">
                被 {refPopover.mod.presetCount} 个预设引用
              </p>
            )}
          </div>,
          document.body,
        )}

      {/* Safe Orphan Cleanup Preview Modal */}
      {showGcModal && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby="gc-orphans-title"
          onClick={(e) => {
            if (e.target === e.currentTarget && !cleaningOrphans) {
              setShowGcModal(false);
            }
          }}
          className="modal-backdrop"
        >
          <div className="modal-panel max-w-lg">
            <div className="modal-header">
              <div className="flex items-start gap-3 min-w-0">
                <div className="modal-icon bg-rose-500/12 text-[var(--danger)] border-rose-500/25">
                  <Trash2 />
                </div>
                <div className="min-w-0">
                  <h2 id="gc-orphans-title" className="modal-title">
                    清理未引用模组
                  </h2>
                  <p className="modal-subtitle">
                    将永久删除 {orphanCount} 个文件，预计释放 {formatBytes(orphanBytes)} 磁盘空间
                  </p>
                </div>
              </div>
              <Tooltip content="关闭 (Esc)" side="bottom">
                <button
                  type="button"
                  aria-label="关闭"
                  disabled={cleaningOrphans}
                  onClick={() => setShowGcModal(false)}
                  className="modal-close"
                >
                  <X />
                </button>
              </Tooltip>
            </div>

            <div className="modal-body space-y-3">
              <div className="callout callout-warning text-xs leading-relaxed">
                <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                <span>
                  将清理整个模组库，忽略当前搜索和筛选条件。以下文件将从磁盘永久删除，无法撤销。
                </span>
              </div>

              {orphanMods.length === 0 ? (
                <p className="py-6 text-center text-xs text-[var(--text-muted)]">
                  当前没有未引用的模组文件。
                </p>
              ) : (
                <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] divide-y divide-[var(--border-subtle)] max-h-64 overflow-y-auto">
                  {orphanMods.map((mod) => (
                    <div
                      key={mod.hash}
                      className="px-3 py-2 flex items-center justify-between gap-3 text-xs"
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        <ModIcon hash={mod.hash} name={mod.name} hasIcon={mod.hasIcon} size="xs" />
                        <div className="min-w-0">
                          <div className="font-medium text-[var(--text-primary)] truncate" title={mod.name}>
                            {mod.name}
                          </div>
                          <div
                            className="text-[11px] font-mono text-[var(--text-muted)] truncate"
                            title={mod.defaultFileName}
                          >
                            {mod.defaultFileName}
                          </div>
                        </div>
                      </div>
                      <span className="shrink-0 text-[11px] text-[var(--text-muted)] tabular-nums">
                        {formatBytes(mod.fileSize)}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div className="modal-footer flex items-center justify-end gap-2">
              <button
                ref={gcCancelBtnRef}
                type="button"
                disabled={cleaningOrphans}
                onClick={() => setShowGcModal(false)}
                className="btn btn-secondary"
              >
                取消
              </button>
              <button
                type="button"
                disabled={cleaningOrphans || orphanCount === 0}
                onClick={() => void handleConfirmGcOrphans()}
                className="btn btn-danger"
              >
                {cleaningOrphans ? <Loader2 className="animate-spin" /> : <Trash2 />}
                {cleaningOrphans ? "正在清理..." : `确认永久删除 (${orphanCount})`}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
