import {
  AlertCircle,
  ChevronLeft,
  ChevronRight,
  Compass,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  Heart,
  KeyRound,
  Loader2,
  RefreshCw,
  Search,
  Sparkles,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import type { MarketProject, MarketSearchResult } from "../types";
import { formatCount, getAvatarGradient } from "../utils/format";
import { ProjectDetailModal } from "./modals/ProjectDetailModal";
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

/** Shared look for compact filter selects so every control in the toolbar shares .input styling at 32px height. */
const FILTER_CONTROL = "input h-8 w-auto pr-2";

const SEGMENT_GROUP =
  "h-8 flex items-center gap-0.5 p-0.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs";

const SEGMENT_BTN =
  "h-full px-2.5 rounded-lg font-medium transition-colors whitespace-nowrap";

const SEGMENT_IDLE =
  "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]";

function normalizeMarketLoader(raw: string): string {
  const lower = raw.trim().toLowerCase();
  if (lower === "forge-legacy") return "forge";
  if (lower === "fabric" || lower === "neoforge" || lower === "forge" || lower === "quilt") {
    return lower;
  }
  return "all";
}

export interface InstallTargetOption {
  value: string;
  label: string;
  kind: "preset" | "version" | "library";
  presetId: string | null;
  versionDir: string | null;
  modsDir: string | null;
  mcVersion: string;
  loader: string;
}

export function DiscoverView() {
  const config = useAppStore((s) => s.config);
  const presets = useAppStore((s) => s.presets);
  const selectedPresetId = useAppStore((s) => s.selectedPresetId);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const setCurseforgeApiKey = useAppStore((s) => s.setCurseforgeApiKey);
  const pushToast = useAppStore((s) => s.pushToast);

  const targetOptions = useMemo<InstallTargetOption[]>(() => {
    const opts: InstallTargetOption[] = [];
    for (const p of presets) {
      opts.push({
        value: `preset:${p.id}`,
        label: `预设 · ${p.name}${p.mcVersion ? ` (${p.mcVersion})` : ""}`,
        kind: "preset",
        presetId: p.id,
        versionDir: null,
        modsDir: null,
        mcVersion: p.mcVersion || "",
        loader: normalizeMarketLoader(p.loader || "all"),
      });
    }
    for (const v of installedVersions) {
      const mainLoader =
        v.addons.find((a) => ["fabric", "neoforge", "forge", "quilt"].includes(a.kind))?.kind ??
        "all";
      opts.push({
        value: `version:${v.id}`,
        label: `游戏版本 · ${v.id} (MC ${v.mcVersion})`,
        kind: "version",
        presetId: null,
        versionDir: v.isIsolated ? v.versionDir : v.rootPath,
        modsDir: v.modsDir,
        mcVersion: v.mcVersion,
        loader: mainLoader,
      });
    }
    opts.push({
      value: "library",
      label: "仅下载至中央模组库",
      kind: "library",
      presetId: null,
      versionDir: null,
      modsDir: null,
      mcVersion: "",
      loader: "all",
    });
    return opts;
  }, [presets, installedVersions]);

  const defaultTargetValue = useMemo(() => {
    if (selectedPresetId && targetOptions.some((o) => o.value === `preset:${selectedPresetId}`)) {
      return `preset:${selectedPresetId}`;
    }
    return targetOptions[0]?.value ?? "library";
  }, [selectedPresetId, targetOptions]);

  const [targetValue, setTargetValue] = useState(defaultTargetValue);
  const activeTarget = useMemo(
    () => targetOptions.find((o) => o.value === targetValue) ?? targetOptions[targetOptions.length - 1],
    [targetOptions, targetValue],
  );

  const [query, setQuery] = useState("");
  const [committedQuery, setCommittedQuery] = useState("");
  const [searchNonce, setSearchNonce] = useState(0);
  const [source, setSource] = useState<"all" | "modrinth" | "curseforge">("all");
  const [projectType, setProjectType] = useState<"mod" | "shader" | "resourcepack">("mod");
  const [mcVersion, setMcVersion] = useState(activeTarget?.mcVersion ?? "");
  const [loader, setLoader] = useState(normalizeMarketLoader(activeTarget?.loader || "all"));
  const [sortBy, setSortBy] = useState<"relevance" | "downloads" | "updated" | "follows">(
    "downloads",
  );
  const [page, setPage] = useState(1);

  const [result, setResult] = useState<MarketSearchResult | null>(null);
  const [searching, setSearching] = useState(false);
  const [selectedProject, setSelectedProject] = useState<MarketProject | null>(null);
  const requestIdRef = useRef(0);

  const [showKeyBox, setShowKeyBox] = useState(false);
  const [keyInput, setKeyInput] = useState("");
  const [showKeyText, setShowKeyText] = useState(false);
  const [savingKey, setSavingKey] = useState(false);
  const [keyError, setKeyError] = useState<string | null>(null);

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
    api
      .searchMarket({
        query: committedQuery,
        source,
        projectType,
        mcVersion: mcVersion.trim() || null,
        loader: projectType === "mod" && loader !== "all" ? loader : null,
        sortBy,
        page,
        pageSize: 18,
      })
      .then((res) => {
        if (reqId !== requestIdRef.current) return;
        setResult(res);
      })
      .catch((e) => {
        if (reqId !== requestIdRef.current) return;
        pushToast("error", `搜索失败: ${String(e)}`);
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
    mcVersion,
    loader,
    sortBy,
    page,
    config?.hasCurseforgeApiKey,
    searchNonce,
    pushToast,
  ]);

  const handleSearchSubmit = (e: React.FormEvent) => {
    e.preventDefault();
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
  const totalPages = result ? Math.max(1, Math.ceil(result.totalHits / pageSize)) : 1;
  const hasCfKey = Boolean(config?.hasCurseforgeApiKey);

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Header + Install Target Bar */}
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 pt-4 pb-3.5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
          <div className="min-w-0 flex items-center gap-3">
            <div className="w-10 h-10 rounded-xl bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
              <Compass className="w-5 h-5" />
            </div>
            <div className="min-w-0 space-y-1">
              <div className="flex items-center gap-2">
                <h1 className="text-lg font-bold tracking-tight leading-6 text-[var(--text-primary)]">在线资源市场</h1>
                <span className="badge hidden sm:inline-flex">搜索 · 下载 · 安装一体化</span>
              </div>
              <p className="text-xs text-[var(--text-secondary)] leading-relaxed">
                聚合 Modrinth 与 CurseForge，支持中文模组名智能联想、必需前置依赖自动解析与一键直装。
              </p>
            </div>
          </div>

          <div className="flex items-center gap-2 flex-wrap">
            {/* Install Target Selector */}
            <Tooltip
              content={activeTarget ? `下载的资源将安装到：${activeTarget.label}` : null}
              side="bottom"
            >
              <label className="h-8 flex items-center gap-1.5 pl-2.5 pr-1.5 rounded-xl bg-[var(--bg-elevated)] border border-emerald-500/35 hover:border-emerald-500/60 focus-within:border-[var(--accent)] focus-within:shadow-[0_0_0_3px_var(--accent-soft)] text-xs transition-all min-w-0">
                <Download className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
                <span className="text-[var(--text-muted)] shrink-0">安装到</span>
                <select
                  value={targetValue}
                  onChange={(e) => handleTargetChange(e.target.value)}
                  aria-label="安装目标"
                  className="min-w-0 bg-transparent text-[var(--text-primary)] font-medium focus:outline-none focus-visible:outline-none max-w-[240px] truncate"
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

            {/* CurseForge API Key Quick Button */}
            <Tooltip
              content={
                hasCfKey
                  ? "CurseForge API Key 已配置，点击修改或清除"
                  : "配置 CurseForge API Key 以解锁 CurseForge 搜索结果"
              }
              side="bottom"
            >
              <button
                type="button"
                onClick={() => {
                  setKeyInput("");
                  setKeyError(null);
                  setShowKeyBox((v) => !v);
                }}
                aria-expanded={showKeyBox}
                className={`h-8 flex items-center gap-1.5 px-3 rounded-xl text-xs font-medium border transition-colors whitespace-nowrap ${
                  hasCfKey
                    ? "bg-orange-500/12 border-orange-500/30 text-orange-600 dark:text-orange-400 hover:bg-orange-500/20"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:border-orange-500/40 hover:text-orange-500"
                } ${showKeyBox ? "ring-2 ring-orange-500/25" : ""}`}
              >
                <KeyRound className="w-3.5 h-3.5" />
                {hasCfKey ? "CurseForge 已连接" : "配置 CurseForge Key"}
                {hasCfKey && <span className="w-1.5 h-1.5 rounded-full bg-emerald-500" aria-hidden />}
              </button>
            </Tooltip>
          </div>
        </div>

        {/* Inline CurseForge Key Config Drawer */}
        {showKeyBox && (
          <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-orange-500/35 space-y-2.5 text-xs animate-fade-in">
            <div className="flex flex-wrap items-center gap-2">
              <span className="flex items-center gap-1.5 text-[var(--text-primary)] font-semibold shrink-0">
                <KeyRound className="w-3.5 h-3.5 text-orange-500" />
                CurseForge Core API Key
              </span>
              <div className="relative flex-1 min-w-[240px]">
                <input
                  type={showKeyText ? "text" : "password"}
                  value={keyInput}
                  onChange={(e) => {
                    setKeyInput(e.target.value);
                    setKeyError(null);
                  }}
                  placeholder={
                    hasCfKey
                      ? "已通过系统加密保存（输入新 Key 可覆盖）"
                      : "粘贴以 $2a$10$ 开头的 60 位 Core API Key..."
                  }
                  aria-label="CurseForge Core API Key"
                  aria-invalid={keyError ? true : undefined}
                  className="input h-8 pr-8 font-mono text-[11px] bg-[var(--bg-surface)]"
                />
                <Tooltip content={showKeyText ? "隐藏密钥" : "明文查看粘贴内容"}>
                  <button
                    type="button"
                    onClick={() => setShowKeyText((v) => !v)}
                    aria-label={showKeyText ? "隐藏密钥" : "明文查看粘贴内容"}
                    className="btn-icon btn-icon-sm absolute right-1 top-1/2 -translate-y-1/2"
                  >
                    {showKeyText ? <EyeOff /> : <Eye />}
                  </button>
                </Tooltip>
              </div>
              <button
                type="button"
                disabled={savingKey}
                onClick={async () => {
                  setSavingKey(true);
                  setKeyError(null);
                  const res = await setCurseforgeApiKey(keyInput);
                  setSavingKey(false);
                  if (res.ok) {
                    setKeyInput("");
                    setShowKeyBox(false);
                    setPage(1);
                  } else {
                    setKeyError(res.error ?? "验证失败");
                  }
                }}
                className="btn bg-orange-500 hover:bg-orange-400 text-white font-semibold"
              >
                {savingKey && <Loader2 className="animate-spin" />}
                {savingKey ? "验证中..." : "验证并保存"}
              </button>
              {hasCfKey && (
                <button
                  type="button"
                  onClick={async () => {
                    await setCurseforgeApiKey(null);
                    setKeyInput("");
                    setKeyError(null);
                  }}
                  className="btn btn-danger-soft"
                >
                  清除
                </button>
              )}
              <button
                type="button"
                onClick={() => openExternalSafe("https://console.curseforge.com/")}
                className="btn btn-ghost px-2 text-sky-600 dark:text-sky-400"
              >
                前往 Console 申请
                <ExternalLink />
              </button>
              <Tooltip content="收起">
                <button
                  type="button"
                  onClick={() => setShowKeyBox(false)}
                  aria-label="收起 CurseForge Key 配置"
                  className="btn-icon ml-auto"
                >
                  <X />
                </button>
              </Tooltip>
            </div>
            <p className="text-[11px] leading-relaxed text-[var(--text-muted)]">
              提示：请使用 <code className="text-orange-400">console.curseforge.com → API Keys</code>{" "}
              中以 <code className="text-orange-400">$2a$10$</code> 开头的 60 位 Core API Key（注意不是{" "}
              <code>curseforge.com/account/api-tokens</code> 的 UUID 上传 Token）。
            </p>
            {keyError && (
              <div role="alert" className="callout callout-danger text-[11px] leading-relaxed select-text">
                <AlertCircle />
                <span className="min-w-0 break-words">{keyError}</span>
              </div>
            )}
          </div>
        )}

        {/* Search + Filter Controls */}
        <div className="flex flex-wrap items-center gap-2">
          {/* Project Type */}
          <div className={SEGMENT_GROUP} role="group" aria-label="资源类型">
            {(
              [
                ["mod", "模组"],
                ["shader", "光影"],
                ["resourcepack", "材质"],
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
                className={`${SEGMENT_BTN} ${
                  projectType === t ? "bg-emerald-500 text-white shadow-sm" : SEGMENT_IDLE
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          {/* Platform Source */}
          <div className={SEGMENT_GROUP} role="group" aria-label="资源平台">
            {(
              [
                ["all", "全部源"],
                ["modrinth", "Modrinth"],
                ["curseforge", "CurseForge"],
              ] as const
            ).map(([s, label]) => (
              <Tooltip
                key={s}
                content={
                  s === "curseforge" && !hasCfKey
                    ? "CurseForge 需要先配置 API Key 才能返回结果"
                    : null
                }
              >
                <button
                  type="button"
                  onClick={() => {
                    setSource(s);
                    setPage(1);
                  }}
                  aria-pressed={source === s}
                  className={`${SEGMENT_BTN} ${
                    source === s
                      ? s === "curseforge"
                        ? "bg-orange-500 text-white shadow-sm"
                        : "bg-emerald-500 text-white shadow-sm"
                      : SEGMENT_IDLE
                  }`}
                >
                  {label}
                </button>
              </Tooltip>
            ))}
          </div>

          {/* Search Form */}
          <form onSubmit={handleSearchSubmit} role="search" className="relative flex-1 min-w-[220px]">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="输入中文或英文名（如：机械动力 / Sodium / 光影），回车搜索"
              aria-label="搜索在线资源"
              className="input h-8 pl-8 pr-16"
            />
            <button
              type="submit"
              className="absolute right-1 top-1/2 -translate-y-1/2 h-6 flex items-center gap-1 px-2.5 rounded-lg text-[11px] font-semibold bg-emerald-500 hover:bg-emerald-400 text-white transition-colors"
            >
              {searching ? <Loader2 className="w-3 h-3 animate-spin" /> : null}
              搜索
            </button>
          </form>

          {/* MC Version */}
          <select
            value={mcVersion}
            onChange={(e) => {
              setMcVersion(e.target.value);
              setPage(1);
            }}
            aria-label="MC 版本筛选"
            className={`${FILTER_CONTROL} font-mono`}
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

          {/* Loader (Mods only) */}
          {projectType === "mod" && (
            <select
              value={loader}
              onChange={(e) => {
                setLoader(e.target.value);
                setPage(1);
              }}
              aria-label="加载器筛选"
              className={FILTER_CONTROL}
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
            className={FILTER_CONTROL}
          >
            <option value="downloads">下载量最高</option>
            <option value="relevance">综合相关性</option>
            <option value="updated">最近更新</option>
            <option value="follows">收藏最多</option>
          </select>
        </div>

        {/* Hot Chinese Quick Chips */}
        <div className="flex items-center gap-1.5 flex-wrap text-[11px]">
          <span className="flex items-center gap-1 text-[var(--text-muted)] mr-0.5">
            <Sparkles className="w-3 h-3 text-emerald-500" />
            热门速搜
          </span>
          {HOT_CHIPS.map((chip) => {
            const isActive = committedQuery === chip;
            return (
              <button
                key={chip}
                type="button"
                onClick={() => handleChipClick(chip)}
                aria-pressed={isActive}
                className={`h-6 px-2.5 rounded-full border transition-colors ${
                  isActive
                    ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)] font-medium"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--accent-soft)] hover:border-[var(--accent-border)] hover:text-[var(--accent-text)]"
                }`}
              >
                {chip}
              </button>
            );
          })}
        </div>
      </div>

      {/* Results Area */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4 space-y-3" aria-busy={searching}>
        {/* Smart Chinese Expansion / Warnings */}
        {result?.expandedQuery && (
          <div className="callout callout-success items-center justify-between gap-x-3 gap-y-1.5 flex-wrap">
            <span className="flex items-center gap-1.5 min-w-0">
              <Sparkles className="w-3.5 h-3.5 shrink-0 text-[var(--accent-text)]" />
              <span className="min-w-0">
                中文搜索智能增强：已自动联想英文关键词{" "}
                <strong className="font-mono break-all text-[var(--accent-text)]">"{result.expandedQuery}"</strong> 进行跨平台检索
              </span>
            </span>
            <button
              type="button"
              onClick={() =>
                openExternalSafe(
                  `https://search.mcmod.cn/s?key=${encodeURIComponent(committedQuery.trim() || query.trim())}`,
                )
              }
              className="btn btn-sm btn-ghost text-[var(--accent-text)] shrink-0"
            >
              前往 MC 百科
              <ExternalLink />
            </button>
          </div>
        )}

        {result?.warnings.map((w, i) => (
          <div
            key={i}
            role="alert"
            className="callout callout-warning items-center justify-between gap-3"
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
          <div className="space-y-3">
            <div className="flex items-center gap-2 text-xs text-[var(--text-muted)]" role="status">
              <Loader2 className="w-4 h-4 animate-spin text-emerald-500" />
              <span>正在实时检索在线资源库...</span>
            </div>
            <div className="grid grid-cols-1 @[580px]:grid-cols-2 @[920px]:grid-cols-3 gap-3">
              {Array.from({ length: 6 }).map((_, idx) => (
                <div
                  key={idx}
                  aria-hidden
                  className="card p-3.5 flex flex-col gap-2.5"
                >
                  <div className="flex items-start gap-3">
                    <div className="skeleton w-12 h-12 rounded-xl shrink-0" />
                    <div className="flex-1 space-y-2 pt-0.5">
                      <div className="flex justify-between gap-2">
                        <div className="skeleton h-4 w-1/2" />
                        <div className="skeleton h-4 w-14" />
                      </div>
                      <div className="skeleton h-3 w-1/4" />
                      <div className="skeleton h-3 w-full" />
                      <div className="skeleton h-3 w-2/3" />
                    </div>
                  </div>
                  <div className="pt-2 border-t border-[var(--border-subtle)] flex justify-between">
                    <div className="skeleton h-3 w-20" />
                    <div className="skeleton h-3 w-16" />
                  </div>
                </div>
              ))}
            </div>
          </div>
        ) : !result || result.items.length === 0 ? (
          <div className="empty-state py-16">
            <div className="empty-state-icon">
              <Compass />
            </div>
            <p className="empty-state-title">未找到符合条件的资源</p>
            <p className="max-w-sm">
              试试清空版本号筛选、更换关键词，或点击右上角配置 CurseForge API Key 扩展结果源。
            </p>
          </div>
        ) : (
          <>
            <div className="grid grid-cols-1 @[580px]:grid-cols-2 @[920px]:grid-cols-3 gap-3">
              {result.items.map((proj) => {
                const isMr = proj.source === "modrinth";
                return (
                  <div
                    key={`${proj.source}-${proj.id}`}
                    role="button"
                    tabIndex={0}
                    onClick={() => setSelectedProject(proj)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setSelectedProject(proj);
                      }
                    }}
                    aria-label={`查看「${proj.name}」详情与可安装版本`}
                    className="group card card-interactive p-3.5 hover:-translate-y-px cursor-pointer flex flex-col justify-between gap-2.5 animate-fade-in"
                  >
                    <div className="flex items-start gap-3">
                      {proj.iconUrl ? (
                        <img
                          src={proj.iconUrl}
                          alt={proj.name}
                          loading="lazy"
                          className="w-12 h-12 rounded-xl object-cover shrink-0 bg-black/15 border border-[var(--border-subtle)]"
                        />
                      ) : (
                        <div
                          className={`w-12 h-12 rounded-xl shrink-0 bg-gradient-to-br ${getAvatarGradient(
                            proj.name,
                          )} text-white font-bold flex items-center justify-center text-sm`}
                        >
                          {proj.name.slice(0, 2).toUpperCase()}
                        </div>
                      )}

                      <div className="min-w-0 flex-1">
                        <div className="flex items-start justify-between gap-2">
                          <h3 title={proj.name} className="min-w-0 text-sm font-bold leading-snug text-[var(--text-primary)] truncate group-hover:text-[var(--accent-text)] transition-colors">
                            {proj.name}
                          </h3>
                          <span className={`badge shrink-0 ${isMr ? "badge-accent" : "bg-orange-500/12 text-orange-700 dark:text-orange-300 border-orange-500/25"}`}>
                            {isMr ? "Modrinth" : "CurseForge"}
                          </span>
                        </div>
                        <div className="text-[11px] text-[var(--text-muted)] truncate mt-0.5">
                          by {proj.author}
                        </div>
                        <p className="mt-1.5 text-xs text-[var(--text-secondary)] line-clamp-2 min-h-[2rem] leading-relaxed">
                          {proj.summary}
                        </p>
                      </div>
                    </div>

                    <div className="pt-2 border-t border-[var(--border-subtle)] flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                      <div className="flex items-center gap-2.5 shrink-0">
                        <span className="flex items-center gap-1 tabular-nums" title={`下载量 ${proj.downloads}`}>
                          <Download className="w-3 h-3" />
                          {formatCount(proj.downloads)}
                        </span>
                        <span className="flex items-center gap-1 tabular-nums" title={`收藏数 ${proj.follows}`}>
                          <Heart className="w-3 h-3" />
                          {formatCount(proj.follows)}
                        </span>
                      </div>
                      <div className="flex items-center gap-1 min-w-0 overflow-hidden" title={proj.loaders.join(" / ")}>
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
            <div className="pt-2 pb-4 flex flex-wrap items-center justify-between gap-3 text-xs text-[var(--text-secondary)]">
              <span className="tabular-nums">
                共匹配约 <strong className="font-semibold text-[var(--text-primary)]">{formatCount(result.totalHits)}</strong> 项结果 · 第 {page} / {totalPages} 页
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={page <= 1}
                  onClick={() => setPage((p) => Math.max(1, p - 1))}
                  className="btn btn-secondary"
                >
                  <ChevronLeft />
                  上一页
                </button>
                <button
                  type="button"
                  disabled={page >= totalPages}
                  onClick={() => setPage((p) => p + 1)}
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

      {selectedProject && activeTarget && (
        <ProjectDetailModal
          project={selectedProject}
          target={activeTarget}
          defaultMcVersion={mcVersion}
          defaultLoader={loader}
          onClose={() => setSelectedProject(null)}
        />
      )}
    </div>
  );
}
