import {
  AlertCircle,
  Check,
  CheckSquare,
  ChevronLeft,
  ChevronRight,
  Compass,
  Download,
  ExternalLink,
  Heart,
  Info,
  KeyRound,
  Link2,
  Loader2,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Square,
  Trash2,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import { canBatchInstall, marketProjectModes } from "../types";
import type { MarketProject, MarketSearchRequest, MarketSearchResult } from "../types";
import { formatCount } from "../utils/format";
import { isSupportedExternalLink } from "../utils/externalLinks";
import { buildInstallTargetOptions, normalizeMarketLoader } from "../utils/installTargets";
import {
  buildSearchPaginationKey,
  computePagination,
  getNextPage,
  getPrevPage,
  recordEmptyPageBound,
} from "../utils/pagination";
import { BatchInstallModal, projectQueueKey } from "./modals/BatchInstallModal";
import { ProjectDetailModal } from "./modals/ProjectDetailModal";
import { openContextMenu } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";

const HOT_CHIPS = [
  "机械动力",
  "钠",
  "鸢尾",
  "农夫乐事",
  "物品管理器",
  "暮色森林",
  "精妙背包",
  "小地图",
  "互补光影",
];

const QUICK_MC = ["", "1.21.4", "1.21.1", "1.20.4", "1.20.1", "1.19.2", "1.18.2", "1.12.2"];

const FILTER_SELECT =
  "input h-7 w-auto pr-2 text-xs bg-[var(--bg-surface)] shrink-0";

export type { InstallTargetOption } from "../utils/installTargets";

export function DiscoverView() {
  const config = useAppStore((s) => s.config);
  const presets = useAppStore((s) => s.presets);
  const selectedPresetId = useAppStore((s) => s.selectedPresetId);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const openSettings = useAppStore((s) => s.openSettings);
  const openLinkImportModal = useAppStore((s) => s.openLinkImportModal);
  const handleExternalLink = useAppStore((s) => s.handleExternalLink);
  const pushToast = useAppStore((s) => s.pushToast);

  const targetOptions = useMemo(
    () => buildInstallTargetOptions(presets, installedVersions),
    [presets, installedVersions],
  );

  const defaultTargetValue = useMemo(() => {
    if (selectedPresetId && targetOptions.some((o) => o.value === `preset:${selectedPresetId}`)) {
      return `preset:${selectedPresetId}`;
    }
    return targetOptions[0]?.value ?? "library";
  }, [selectedPresetId, targetOptions]);

  const [targetValue, setTargetValue] = useState(defaultTargetValue);
  const activeTarget = useMemo(
    () =>
      targetOptions.find((o) => o.value === targetValue) ?? targetOptions[targetOptions.length - 1],
    [targetOptions, targetValue],
  );

  const [query, setQuery] = useState("");
  const [committedQuery, setCommittedQuery] = useState("");
  const [searchFocused, setSearchFocused] = useState(false);
  const [searchNonce, setSearchNonce] = useState(0);
  const [source, setSource] = useState<"all" | "modrinth" | "curseforge">("all");
  const [projectType, setProjectType] = useState<MarketSearchRequest["projectType"]>("mod");
  const showLoader = projectType === "mod" || projectType === "modpack";
  const batchEnabled = canBatchInstall(projectType);
  const [mcVersion, setMcVersion] = useState(activeTarget?.mcVersion ?? "");
  const [loader, setLoader] = useState(normalizeMarketLoader(activeTarget?.loader || "all"));
  const [sortBy, setSortBy] = useState<"relevance" | "downloads" | "updated" | "follows">(
    "downloads",
  );
  const [page, setPage] = useState(1);

  const [result, setResult] = useState<{ key: string; page: number; data: MarketSearchResult } | null>(null);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [searching, setSearching] = useState(false);
  const [selectedProject, setSelectedProject] = useState<MarketProject | null>(null);
  const modes = selectedProject && marketProjectModes(selectedProject);
  const [queuedMap, setQueuedMap] = useState<Map<string, MarketProject>>(() => new Map());
  const [showBatchModal, setShowBatchModal] = useState(false);
  const [confirmedMaxPageEntry, setConfirmedMaxPageEntry] = useState<{
    key: string;
    hasCfKey: boolean;
    maxPage: number;
  } | null>(null);
  const requestIdRef = useRef(0);
  const hasCfKey = Boolean(config?.hasCurseforgeApiKey);
  const searchKey = useMemo(
    () =>
      buildSearchPaginationKey({
        query: committedQuery,
        source,
        projectType,
        mcVersion,
        loader,
        sortBy,
      }) + (projectType === "modpack" ? `:${loader}` : ""),
    [committedQuery, source, projectType, mcVersion, loader, sortBy],
  );
  const confirmedMaxPage =
    confirmedMaxPageEntry &&
    confirmedMaxPageEntry.key === searchKey &&
    confirmedMaxPageEntry.hasCfKey === hasCfKey
      ? confirmedMaxPageEntry.maxPage
      : null;

  useEffect(() => {
    setConfirmedMaxPageEntry(null);
  }, [searchKey, hasCfKey]);

  const queuedList = useMemo(() => Array.from(queuedMap.values()), [queuedMap]);

  const toggleQueueProject = useCallback((proj: MarketProject) => {
    if (!canBatchInstall(proj.projectType)) return;
    const key = projectQueueKey(proj);
    setQueuedMap((prev) => {
      const next = new Map(prev);
      if (next.has(key)) next.delete(key);
      else next.set(key, proj);
      return next;
    });
  }, []);

  const removeQueuedKey = useCallback((key: string) => {
    setQueuedMap((prev) => {
      if (!prev.has(key)) return prev;
      const next = new Map(prev);
      next.delete(key);
      return next;
    });
  }, []);

  const removeCompletedKeys = useCallback((keys: string[]) => {
    setQueuedMap((prev) => {
      const next = new Map(prev);
      for (const k of keys) next.delete(k);
      return next;
    });
  }, []);

  const activeResult = result?.page === page && result.key === searchKey ? result.data : null;
  const queueableItems = useMemo(
    () => activeResult?.items.filter((p) => canBatchInstall(p.projectType)) ?? [],
    [activeResult],
  );

  const allPageQueued = useMemo(() => {
    return queueableItems.length > 0 && queueableItems.every((p) => queuedMap.has(projectQueueKey(p)));
  }, [queueableItems, queuedMap]);

  const toggleSelectPage = () => {
    const items = queueableItems;
    if (!batchEnabled || items.length === 0) return;
    setQueuedMap((prev) => {
      const next = new Map(prev);
      if (allPageQueued) {
        for (const p of items) next.delete(projectQueueKey(p));
      } else {
        for (const p of items) next.set(projectQueueKey(p), p);
      }
      return next;
    });
  };

  const handleTargetChange = (nextVal: string) => {
    setTargetValue(nextVal);
    const opt = targetOptions.find((o) => o.value === nextVal);
    if (opt) {
      setMcVersion(opt.mcVersion);
      setLoader(normalizeMarketLoader(opt.loader));
      setPage(1);
    }
  };

  useEffect(() => {
    const reqId = ++requestIdRef.current;
    setSearching(true);
    setSearchError(null);
    api
      .searchMarket({
        query: committedQuery,
        source,
        projectType,
        mcVersion: mcVersion.trim() || null,
        loader: showLoader && loader !== "all" ? loader : null,
        sortBy,
        page,
        pageSize: 18,
      })
      .then((res) => {
        if (reqId !== requestIdRef.current) return;
        setResult({ key: searchKey, page, data: res });
        if (page > 1 && res.items.length === 0 && res.warnings.length === 0) {
          setConfirmedMaxPageEntry((prev) => {
            const current =
              prev && prev.key === searchKey && prev.hasCfKey === hasCfKey
                ? prev.maxPage
                : null;
            const nextCap = recordEmptyPageBound(
              current,
              page,
              res.items.length,
              res.warnings.length > 0,
            );
            return nextCap !== null ? { key: searchKey, hasCfKey, maxPage: nextCap } : prev;
          });
        } else if (res.items.length > 0) {
          setConfirmedMaxPageEntry((prev) =>
            prev &&
            prev.key === searchKey &&
            prev.hasCfKey === hasCfKey &&
            page > prev.maxPage
              ? null
              : prev,
          );
        }
      })
      .catch((e) => {
        if (reqId !== requestIdRef.current) return;
        const msg = String(e);
        setSearchError(msg);
        pushToast("error", `搜索失败: ${msg}`);
      })
      .finally(() => {
        if (reqId === requestIdRef.current) {
          setSearching(false);
        }
      });
  }, [
    committedQuery,
    source,
    projectType,
    showLoader,
    mcVersion,
    loader,
    sortBy,
    page,
    searchKey,
    hasCfKey,
    searchNonce,
    pushToast,
  ]);

  const handleSearchSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = query.trim();
    if (isSupportedExternalLink(trimmed)) {
      void handleExternalLink(trimmed);
      return;
    }
    if (committedQuery === query && page === 1) {
      setSearchNonce((n) => n + 1);
    } else {
      setCommittedQuery(query);
      setPage(1);
    }
  };

  const handleChipClick = (chip: string) => {
    setQuery(chip);
    if (committedQuery === chip && sortBy === "relevance" && page === 1) {
      setSearchNonce((n) => n + 1);
    } else {
      setCommittedQuery(chip);
      setSortBy("relevance");
      setPage(1);
    }
  };

  const openExternalSafe = (url: string) => {
    void api.openExternalUrl(url).catch((e) => pushToast("error", `无法打开链接: ${String(e)}`));
  };

  const pageSize = 18;
  const pagination = useMemo(
    () =>
      computePagination({
        page,
        pageSize,
        totalHits: activeResult?.totalHits ?? 0,
        itemCount: activeResult?.items.length ?? 0,
        confirmedMaxPage,
      }),
    [page, activeResult?.totalHits, activeResult?.items.length, confirmedMaxPage],
  );
  const totalPages = pagination.displayTotalPages;
  const showHotChips = query.trim() === "" || searchFocused;

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Row 1: Compact Search-First Header (48px) */}
      <header className="h-12 shrink-0 px-5 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] flex items-center gap-3 flex-nowrap">
        <h1 className="text-[17px] font-semibold tracking-tight leading-6 text-[var(--text-primary)] shrink-0">
          资源市场
        </h1>

        <form
          onSubmit={handleSearchSubmit}
          role="search"
          className="flex items-center gap-1.5 flex-1 min-w-0 max-w-[590px]"
        >
          <div className="relative flex-1 min-w-0">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onFocus={() => setSearchFocused(true)}
              onBlur={() => setSearchFocused(false)}
              placeholder="搜索资源名称或粘贴资源链接…"
              aria-label="搜索在线资源"
              className="input h-8 pl-8 pr-7 bg-[var(--bg-elevated)]"
            />
            {query && (
              <button
                type="button"
                aria-label="清空搜索词"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  setQuery("");
                  setCommittedQuery("");
                  setPage(1);
                }}
                className="btn-icon btn-icon-sm absolute right-1 top-1/2 -translate-y-1/2"
              >
                <X className="!w-3 !h-3" />
              </button>
            )}
          </div>
          <button type="submit" className="btn btn-primary shrink-0">
            {searching ? <Loader2 className="animate-spin" /> : null}
            搜索
          </button>
        </form>

        <button type="button" className="btn btn-secondary btn-sm shrink-0" onClick={openLinkImportModal}>
          <Link2 /> 链接导入
        </button>
        {batchEnabled ? (
          <div className="ml-auto shrink-0">
            <Tooltip
              content={activeTarget ? `下载的资源将安装到：${activeTarget.label}` : null}
              side="bottom"
            >
              <label className="h-8 flex items-center gap-1.5 pl-2.5 pr-1.5 rounded-[var(--radius-md)] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] hover:border-[var(--border-strong)] focus-within:border-[var(--accent)] text-xs transition-colors min-w-0">
                <Download className="w-3.5 h-3.5 text-[var(--text-muted)] shrink-0" />
                <span className="text-[var(--text-muted)] shrink-0">安装到</span>
                <select
                  value={targetValue}
                  onChange={(e) => handleTargetChange(e.target.value)}
                  aria-label="安装目标"
                  className="min-w-0 bg-transparent text-[var(--text-primary)] font-medium focus:outline-none focus-visible:outline-none max-w-[170px] lg:max-w-[210px] truncate"
                >
                  {targetOptions.map((opt) => (
                    <option
                      key={opt.value}
                      value={opt.value}
                      className="bg-[var(--bg-surface)] text-[var(--text-primary)]"
                    >
                      {opt.label}
                    </option>
                  ))}
                </select>
              </label>
            </Tooltip>
          </div>
        ) : (
          <span className="ml-auto shrink-0 text-xs text-[var(--text-muted)]">
            {projectType === "modpack" ? "在详情页下载并导入整合包" : "在详情页选择游戏版本和存档"}
          </span>
        )}
      </header>

      {/* Row 2: 40px Compact Filter Strip */}
      <div className="h-10 shrink-0 px-5 border-b border-[var(--border-subtle)] bg-[var(--bg-app)] flex items-center gap-2 overflow-x-auto scrollbar-none">
        {/* Resource Type Segment */}
        <div
          role="group"
          aria-label="资源类型"
          className="h-7 shrink-0 flex items-center gap-0.5 p-0.5 rounded-[var(--radius-md)] bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-xs"
        >
          {(
            [
              ["mod", "模组"],
              ["modpack", "整合包"],
              ["shader", "光影"],
              ["resourcepack", "材质"],
              ["datapack", "数据包"],
            ] as const
          ).map(([t, label]) => (
            <button
              key={t}
              type="button"
              onClick={() => {
                setProjectType(t);
                setPage(1);
              }}
              aria-pressed={projectType === t}
              className={`h-full px-2.5 rounded-[var(--radius-sm)] font-medium transition-colors whitespace-nowrap ${
                projectType === t
                  ? "bg-[var(--accent-soft)] text-[var(--accent-text)]"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {/* MC Version */}
        <select
          value={mcVersion}
          onChange={(e) => {
            setMcVersion(e.target.value);
            setPage(1);
          }}
          aria-label="MC 版本筛选"
          className={`${FILTER_SELECT} font-mono`}
        >
          <option value="">全部 MC 版本</option>
          {QUICK_MC.filter(Boolean).map((v) => (
            <option key={v} value={v}>
              MC {v}
            </option>
          ))}
          {mcVersion && !QUICK_MC.includes(mcVersion) && (
            <option value={mcVersion}>MC {mcVersion}</option>
          )}
        </select>

        {showLoader && (
          <select
            value={loader}
            onChange={(e) => {
              setLoader(e.target.value);
              setPage(1);
            }}
            aria-label="加载器筛选"
            className={FILTER_SELECT}
          >
            <option value="all">全部加载器</option>
            <option value="fabric">Fabric</option>
            <option value="neoforge">NeoForge</option>
            <option value="forge">Forge</option>
            <option value="quilt">Quilt</option>
          </select>
        )}

        {/* Sort */}
        <select
          value={sortBy}
          onChange={(e) => {
            setSortBy(e.target.value as typeof sortBy);
            setPage(1);
          }}
          aria-label="排序方式"
          className={FILTER_SELECT}
        >
          <option value="downloads">下载量最高</option>
          <option value="relevance">综合相关性</option>
          <option value="updated">最近更新</option>
          <option value="follows">收藏最多</option>
        </select>

        {/* Platform Source */}
        <select
          value={source}
          onChange={(e) => {
            setSource(e.target.value as typeof source);
            setPage(1);
          }}
          aria-label="资源平台"
          className={FILTER_SELECT}
        >
          <option value="all">全部源</option>
          <option value="modrinth">Modrinth</option>
          <option value="curseforge">CurseForge</option>
        </select>

        {!hasCfKey && (
          <button
            type="button"
            onClick={() => openSettings("downloads")}
            className={`ml-auto shrink-0 inline-flex items-center gap-1 text-[11px] whitespace-nowrap transition-colors ${
              source === "curseforge"
                ? "text-[var(--warning)] font-medium hover:underline"
                : "text-[var(--text-muted)] hover:text-[var(--accent-text)]"
            }`}
          >
            <KeyRound className="w-3 h-3 shrink-0" />
            {source === "curseforge"
              ? "前往「设置 → 下载与服务」配置 CurseForge Key"
              : "配置 CurseForge Key"}
          </button>
        )}
      </div>

      {/* Results Area */}
      <div className="@container flex-1 overflow-y-auto px-5 pt-2.5 pb-4 space-y-2.5" aria-busy={searching}>
        {/* Hot Chinese Quick Chips — shown only when query is empty or search input is focused */}
        {showHotChips && (
          <div className="h-6 flex items-center gap-1.5 overflow-x-auto scrollbar-none text-[11px] whitespace-nowrap">
            <span className="inline-flex items-center gap-1 text-[var(--text-muted)] shrink-0">
              <Sparkles className="w-3 h-3 text-[var(--accent)]" />
              热门
            </span>
            {HOT_CHIPS.map((chip) => {
              const isActive = committedQuery === chip;
              return (
                <button
                  key={chip}
                  type="button"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => handleChipClick(chip)}
                  aria-pressed={isActive}
                  className={`h-6 px-2 rounded-full border shrink-0 transition-colors ${
                    isActive
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)] font-medium"
                      : "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {chip}
                </button>
              );
            })}
          </div>
        )}

        {/* Subtle 1-line Chinese expansion note */}
        {activeResult?.expandedQuery && (
          <div className="flex items-center justify-between gap-3 text-[11px] text-[var(--text-muted)]">
            <span className="truncate min-w-0">
              同时检索：
              <span className="font-mono text-[var(--text-secondary)]">{activeResult.expandedQuery}</span>
            </span>
            <button
              type="button"
              onClick={() =>
                openExternalSafe(
                  `https://search.mcmod.cn/s?key=${encodeURIComponent(committedQuery.trim() || query.trim())}`,
                )
              }
              className="inline-flex items-center gap-1 shrink-0 text-[var(--accent-text)] hover:underline"
            >
              前往 MC 百科
              <ExternalLink className="w-3 h-3" />
            </button>
          </div>
        )}

        {/* Warnings */}
        {activeResult?.warnings.map((w, i) => (
          <div
            key={i}
            role="alert"
            className="callout callout-warning items-center justify-between gap-3 py-2"
          >
            <span className="flex items-start gap-2 min-w-0">
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5 text-[var(--warning)]" />
              <span className="select-text break-all leading-relaxed">{w}</span>
            </span>
            <button
              type="button"
              onClick={() => setSearchNonce((n) => n + 1)}
              className="btn btn-sm btn-secondary shrink-0"
            >
              <RefreshCw />
              重试
            </button>
          </div>
        ))}

        {searching ? (
          <div className="space-y-2.5">
            <div className="flex items-center gap-2 text-xs text-[var(--text-muted)]" role="status">
              <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)]" />
              <span>正在检索在线资源库...</span>
            </div>
            <div className="grid grid-cols-1 @[580px]:grid-cols-2 @[920px]:grid-cols-3 gap-2.5">
              {Array.from({ length: 6 }).map((_, idx) => (
                <div key={idx} aria-hidden className="card p-3 flex flex-col gap-2">
                  <div className="flex items-start gap-2.5">
                    <div className="skeleton w-10 h-10 rounded-lg shrink-0" />
                    <div className="flex-1 space-y-1.5 pt-0.5">
                      <div className="flex justify-between gap-2">
                        <div className="skeleton h-3.5 w-1/2" />
                        <div className="skeleton h-3.5 w-12" />
                      </div>
                      <div className="skeleton h-3 w-1/4" />
                      <div className="skeleton h-3 w-full" />
                    </div>
                  </div>
                  <div className="pt-2 border-t border-[var(--border-subtle)] flex justify-between">
                    <div className="skeleton h-3 w-20" />
                    <div className="skeleton h-3 w-14" />
                  </div>
                </div>
              ))}
            </div>
          </div>
        ) : searchError ? (
          <div className="empty-state py-16" role="alert">
            <div className="empty-state-icon bg-rose-500/12 border-rose-500/25 text-[var(--danger)]">
              <AlertCircle />
            </div>
            <p className="empty-state-title">加载第 {page} 页失败</p>
            <p className="max-w-md text-[11px] break-words leading-relaxed">
              {searchError}
            </p>
            <div className="flex items-center gap-2 mt-1">
              <button
                type="button"
                onClick={() => setSearchNonce((n) => n + 1)}
                className="btn btn-primary"
              >
                <RefreshCw />
                重试
              </button>
              {page > 1 && result?.key === searchKey && result.page !== page && (
                <button
                  type="button"
                  onClick={() => setPage(result.page)}
                  className="btn btn-secondary"
                >
                  <ChevronLeft />
                  返回第 {result.page} 页
                </button>
              )}
            </div>
          </div>
        ) : !activeResult || activeResult.items.length === 0 ? (
          pagination.isOutOfRangeEmptyPage ? (
            <div className="empty-state py-16" role="status">
              <div className="empty-state-icon">
                <Compass />
              </div>
              <p className="empty-state-title">第 {page} 页暂无结果</p>
              <p className="max-w-sm">
                聚合搜索的总页数可能随数据源变化（当前可用约 {totalPages} 页），你可以返回上一可用页重新浏览。
              </p>
              <div className="flex items-center gap-2 mt-1">
                <button
                  type="button"
                  onClick={() => setPage(pagination.fallbackPage)}
                  className="btn btn-primary"
                >
                  <ChevronLeft />
                  返回第 {pagination.fallbackPage} 页
                </button>
                {pagination.fallbackPage > 1 && (
                  <button
                    type="button"
                    onClick={() => setPage(1)}
                    className="btn btn-secondary"
                  >
                    回到第 1 页
                  </button>
                )}
              </div>
            </div>
          ) : (
            <div className="empty-state py-16">
              <div className="empty-state-icon">
                <Compass />
              </div>
              <p className="empty-state-title">未找到符合条件的资源</p>
              <p className="max-w-sm">
                试试清空版本号筛选、更换关键词，或在「设置 → 下载与服务」中配置 CurseForge API Key。
              </p>
              {!hasCfKey && (
                <button
                  type="button"
                  onClick={() => openSettings("downloads")}
                  className="btn btn-secondary mt-1"
                >
                  <KeyRound />
                  配置 CurseForge Key
                </button>
              )}
            </div>
          )
        ) : (
          <>
            <div className="grid grid-cols-1 @[580px]:grid-cols-2 @[920px]:grid-cols-3 gap-2.5">
              {activeResult.items.map((proj) => {
                const isMr = proj.source === "modrinth";
                const qKey = projectQueueKey(proj);
                const queueable = batchEnabled && canBatchInstall(proj.projectType);
                const isQueued = queueable && queuedMap.has(qKey);
                return (
                  <div
                    key={`${proj.source}-${proj.id}`}
                    data-market-card="true"
                    role="button"
                    tabIndex={0}
                    onClick={() => setSelectedProject(proj)}
                    onContextMenu={(e) => {
                      openContextMenu(
                        e,
                        [
                          {
                            id: "mkt-detail",
                            label: "查看详情与版本",
                            icon: <Info className="w-3.5 h-3.5" />,
                            onSelect: () => setSelectedProject(proj),
                          },
                          ...(queueable ? [{
                            id: "mkt-queue",
                            label: isQueued ? "移出批量安装队列" : "加入批量安装队列",
                            icon: isQueued ? (
                              <Trash2 className="w-3.5 h-3.5" />
                            ) : (
                              <Plus className="w-3.5 h-3.5" />
                            ),
                            onSelect: () => toggleQueueProject(proj),
                          }] : []),
                          {
                            id: "mkt-open-url",
                            label: "在浏览器打开原站页面",
                            icon: <ExternalLink className="w-3.5 h-3.5" />,
                            dividerBefore: true,
                            disabled: !proj.pageUrl,
                            onSelect: () => {
                              if (proj.pageUrl) openExternalSafe(proj.pageUrl);
                            },
                          },
                        ],
                        `资源「${proj.name}」操作`,
                      );
                    }}
                    onKeyDown={(e) => {
                      if (e.target !== e.currentTarget) return;
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setSelectedProject(proj);
                      }
                    }}
                    aria-label={`查看「${proj.name}」详情与可安装版本`}
                    className={`group card p-3 cursor-pointer flex flex-col justify-between gap-2 transition-colors animate-fade-in ${
                      isQueued
                        ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/60"
                        : "hover:border-[var(--border-strong)]"
                    }`}
                  >
                    <div className="flex items-start gap-2.5">
                      <div className="relative shrink-0">
                        {proj.iconUrl ? (
                          <img
                            src={proj.iconUrl}
                            alt={proj.name}
                            loading="lazy"
                            className="w-10 h-10 rounded-lg object-cover shrink-0 bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
                          />
                        ) : (
                          <div
                            aria-hidden="true"
                            className="w-10 h-10 rounded-lg shrink-0 bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)] font-semibold text-xs flex items-center justify-center select-none"
                          >
                            {(proj.name.trim().slice(0, 2) || "M").toUpperCase()}
                          </div>
                        )}
                        {queueable && <Tooltip content={isQueued ? "移出批量安装" : "勾选批量安装"}>
                          <button
                            type="button"
                            role="checkbox"
                            aria-checked={isQueued}
                            aria-label={`${isQueued ? "取消勾选" : "勾选"}「${proj.name}」批量安装`}
                            onClick={(e) => {
                              e.stopPropagation();
                              toggleQueueProject(proj);
                            }}
                            className={`absolute -top-1.5 -left-1.5 w-[18px] h-[18px] rounded-[var(--radius-sm)] flex items-center justify-center border transition-opacity ${
                              isQueued
                                ? "opacity-100 bg-[var(--accent)] border-[var(--accent)] text-white"
                                : queuedList.length > 0
                                  ? "opacity-100 bg-[var(--bg-surface)] border-[var(--border-strong)] text-transparent hover:border-[var(--accent)]"
                                  : "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 bg-[var(--bg-surface)] border-[var(--border-strong)] text-transparent hover:border-[var(--accent)]"
                            }`}
                          >
                            <Check className="w-3 h-3" strokeWidth={3} />
                          </button>
                        </Tooltip>}
                      </div>

                      <div className="min-w-0 flex-1">
                        <div className="flex items-center justify-between gap-1.5">
                          <h3
                            title={proj.name}
                            className="min-w-0 text-[13px] font-semibold leading-5 text-[var(--text-primary)] truncate group-hover:text-[var(--accent-text)] transition-colors"
                          >
                            {proj.name}
                          </h3>
                          <span
                            className={`badge shrink-0 ${
                              isMr
                                ? "badge-accent"
                                : "bg-orange-500/12 text-orange-700 dark:text-orange-300 border-orange-500/25"
                            }`}
                          >
                            {isMr ? "Modrinth" : "CurseForge"}
                          </span>
                        </div>
                        <div className="text-[11px] text-[var(--text-muted)] truncate leading-4">
                          by {proj.author}
                        </div>
                        <p className="mt-1 text-xs text-[var(--text-secondary)] line-clamp-2 min-h-[2rem] leading-4">
                          {proj.summary}
                        </p>
                      </div>
                    </div>

                    <div className="pt-2 border-t border-[var(--border-subtle)] flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                      <div className="flex items-center gap-2.5 shrink-0">
                        <span
                          className="flex items-center gap-1 tabular-nums"
                          title={`下载量 ${proj.downloads}`}
                        >
                          <Download className="w-3 h-3" />
                          {formatCount(proj.downloads)}
                        </span>
                        <span
                          className="flex items-center gap-1 tabular-nums"
                          title={`收藏数 ${proj.follows}`}
                        >
                          <Heart className="w-3 h-3" />
                          {formatCount(proj.follows)}
                        </span>
                      </div>
                      <div
                        className="flex items-center gap-1 min-w-0 overflow-hidden"
                        title={proj.loaders.join(" / ")}
                      >
                        {proj.loaders.slice(0, 3).map((l) => (
                          <span key={l} className="badge font-medium capitalize">
                            {l}
                          </span>
                        ))}
                        {proj.loaders.length > 3 && (
                          <span className="text-[10px] text-[var(--text-muted)] whitespace-nowrap">
                            +{proj.loaders.length - 3}
                          </span>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>

            {/* Pagination */}
            <div className="pt-1.5 pb-2 flex flex-wrap items-center justify-between gap-3 text-xs text-[var(--text-secondary)]">
              <div className="flex items-center gap-3">
                <span className="tabular-nums">
                  共匹配约{" "}
                  <strong className="font-semibold text-[var(--text-primary)]">
                    {formatCount(activeResult.totalHits)}
                  </strong>{" "}
                  项结果 · 第 {page} / {totalPages} 页
                </span>
                {batchEnabled && queueableItems.length > 0 && <button
                  type="button"
                  onClick={toggleSelectPage}
                  className="btn btn-sm btn-ghost text-[var(--text-secondary)]"
                >
                  {allPageQueued ? <CheckSquare className="text-[var(--accent)]" /> : <Square />}
                  {allPageQueued ? "取消本页勾选" : "勾选本页批量安装"}
                </button>}
              </div>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={!pagination.hasPrev}
                  onClick={() => setPage((p) => getPrevPage(p, totalPages))}
                  className="btn btn-secondary"
                >
                  <ChevronLeft />
                  上一页
                </button>
                <button
                  type="button"
                  disabled={!pagination.hasNext}
                  onClick={() => setPage((p) => getNextPage(p, totalPages, pagination.hasNext))}
                  className="btn btn-secondary"
                >
                  下一页
                  <ChevronRight />
                </button>
              </div>
            </div>
          </>
        )}
      </div>

      {/* Docked Batch Install Bar (appears only when >=1 project is queued) */}
      {batchEnabled && queuedList.length > 0 && activeTarget && (
        <div
          role="region"
          aria-label="批量安装队列"
          className="shrink-0 h-12 px-5 border-t border-[var(--accent-border)] bg-[var(--bg-surface)] flex items-center justify-between gap-3 animate-fade-in"
        >
          <div className="flex items-center gap-2.5 min-w-0 text-xs">
            <span className="inline-flex items-center gap-1.5 font-semibold text-[var(--accent-text)] shrink-0 tabular-nums">
              <CheckSquare className="w-3.5 h-3.5" />
              已选 {queuedList.length} 项待安装
            </span>
            <span className="text-[var(--text-muted)] truncate min-w-0 hidden sm:inline">
              {queuedList
                .slice(0, 4)
                .map((p) => p.name)
                .join("、")}
              {queuedList.length > 4 ? ` 等 ${queuedList.length} 项` : ""}
            </span>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <button
              type="button"
              onClick={() => setQueuedMap(new Map())}
              className="btn btn-sm btn-ghost"
            >
              清空
            </button>
            <button
              type="button"
              onClick={() => setShowBatchModal(true)}
              className="btn btn-primary"
            >
              <Download />
              批量安装 ({queuedList.length})
            </button>
          </div>
        </div>
      )}

      {selectedProject && modes && activeTarget && (
        <ProjectDetailModal
          project={selectedProject}
          allowTargetSwitch={modes.supportsDatapackMode}
          {...modes}
          target={activeTarget}
          defaultMcVersion={mcVersion}
          defaultLoader={loader}
          onClose={() => setSelectedProject(null)}
        />
      )}

      {showBatchModal && queuedList.length > 0 && activeTarget && (
        <BatchInstallModal
          projects={queuedList}
          target={activeTarget}
          mcVersion={mcVersion}
          loader={loader}
          onRemoveFromQueue={removeQueuedKey}
          onCompletedKeys={removeCompletedKeys}
          onClose={() => setShowBatchModal(false)}
        />
      )}
    </div>
  );
}
