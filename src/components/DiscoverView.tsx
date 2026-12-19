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
  const [keyInput, setKeyInput] = useState(config?.curseforgeApiKey ?? "");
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
    config?.curseforgeApiKey,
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
  const hasCfKey = Boolean(config?.curseforgeApiKey);

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Header + Install Target Bar */}
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="space-y-0.5">
            <div className="flex items-center gap-2">
              <Compass className="w-5 h-5 text-emerald-500" />
              <h1 className="text-lg font-bold text-[var(--text-primary)]">
                在线资源市场（搜索 · 下载 · 安装一体化）
              </h1>
            </div>
            <p className="text-xs text-[var(--text-secondary)]">
              聚合 Modrinth 与 CurseForge，支持中文模组名智能联想、必需前置依赖自动解析与一键直装。
            </p>
          </div>

          <div className="flex items-center gap-2 flex-wrap">
            {/* Install Target Selector */}
            <div className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-[var(--bg-elevated)] border border-emerald-500/35 text-xs">
              <span className="text-[var(--text-muted)] shrink-0">安装目标：</span>
              <select
                value={targetValue}
                onChange={(e) => handleTargetChange(e.target.value)}
                className="bg-transparent text-[var(--text-primary)] font-medium focus:outline-none max-w-[230px]"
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
            </div>

            {/* CurseForge API Key Quick Button */}
            <button
              type="button"
              onClick={() => {
                setKeyInput(config?.curseforgeApiKey ?? "");
                setShowKeyBox((v) => !v);
              }}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-xl text-xs font-medium border transition-colors ${
                hasCfKey
                  ? "bg-orange-500/12 border-orange-500/30 text-orange-500"
                  : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:border-orange-500/40 hover:text-orange-400"
              }`}
            >
              <KeyRound className="w-3.5 h-3.5" />
              {hasCfKey ? "CurseForge 已连接" : "配置 CurseForge Key"}
            </button>
          </div>
        </div>

        {/* Inline CurseForge Key Config Drawer */}
        {showKeyBox && (
          <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-orange-500/35 space-y-2 text-xs animate-fade-in">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-[var(--text-secondary)] font-medium shrink-0">
                CurseForge Core API Key：
              </span>
              <div className="relative flex-1 min-w-[240px]">
                <input
                  type={showKeyText ? "text" : "password"}
                  value={keyInput}
                  onChange={(e) => {
                    setKeyInput(e.target.value);
                    setKeyError(null);
                  }}
                  placeholder="粘贴以 $2a$10$ 开头的 60 位 Core API Key..."
                  className="w-full pl-2.5 pr-8 py-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[11px] text-[var(--text-primary)] focus:outline-none focus:border-orange-500"
                />
                <button
                  type="button"
                  onClick={() => setShowKeyText((v) => !v)}
                  title={showKeyText ? "隐藏密钥" : "明文查看粘贴内容"}
                  className="absolute right-2 top-1/2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                >
                  {showKeyText ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                </button>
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
                    setShowKeyBox(false);
                    setPage(1);
                  } else {
                    setKeyError(res.error ?? "验证失败");
                  }
                }}
                className="flex items-center gap-1 px-3 py-1.5 rounded-lg bg-orange-500 hover:bg-orange-400 text-white font-semibold disabled:opacity-50"
              >
                {savingKey && <Loader2 className="w-3 h-3 animate-spin" />}
                {savingKey ? "验证中..." : "验证并保存"}
              </button>
              {config?.curseforgeApiKey && (
                <button
                  type="button"
                  onClick={async () => {
                    await setCurseforgeApiKey(null);
                    setKeyInput("");
                    setKeyError(null);
                  }}
                  className="px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)] hover:bg-rose-500/15 text-[var(--text-muted)] hover:text-rose-500"
                >
                  清除
                </button>
              )}
              <button
                type="button"
                onClick={() => openExternalSafe("https://console.curseforge.com/")}
                className="flex items-center gap-1 px-2 py-1.5 rounded-lg text-sky-500 hover:underline"
              >
                前往 Console 申请
                <ExternalLink className="w-3 h-3" />
              </button>
              <button
                type="button"
                onClick={() => setShowKeyBox(false)}
                className="p-1 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
            <p className="text-[11px] text-[var(--text-muted)]">
              提示：请使用 <code className="text-orange-400">console.curseforge.com → API Keys</code>{" "}
              中以 <code className="text-orange-400">$2a$10$</code> 开头的 60 位 Core API Key（注意不是{" "}
              <code>curseforge.com/account/api-tokens</code> 的 UUID 上传 Token）。
            </p>
            {keyError && (
              <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-500/30 text-rose-500 dark:text-rose-300 text-[11px] leading-relaxed select-text">
                {keyError}
              </div>
            )}
          </div>
        )}

        {/* Search + Filter Controls */}
        <div className="flex flex-wrap items-center gap-2">
          {/* Project Type */}
          <div className="flex items-center p-0.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs">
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
                className={`px-2.5 py-1 rounded-lg font-medium transition-colors ${
                  projectType === t
                    ? "bg-emerald-500 text-white"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          {/* Platform Source */}
          <div className="flex items-center p-0.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs">
            {(
              [
                ["all", "全部源"],
                ["modrinth", "Modrinth"],
                ["curseforge", "CurseForge"],
              ] as const
            ).map(([s, label]) => (
              <button
                key={s}
                type="button"
                onClick={() => {
                  setSource(s);
                  setPage(1);
                }}
                className={`px-2.5 py-1 rounded-lg font-medium transition-colors ${
                  source === s
                    ? s === "curseforge"
                      ? "bg-orange-500 text-white"
                      : "bg-emerald-500 text-white"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          {/* Search Form */}
          <form onSubmit={handleSearchSubmit} className="relative flex-1 min-w-[200px]">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="输入英文或中文名搜索（如：机械动力 / Sodium / 光影）回车搜索..."
              className="w-full pl-8 pr-16 py-1.5 rounded-xl text-xs bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500"
            />
            <button
              type="submit"
              className="absolute right-1 top-1/2 -translate-y-1/2 px-2.5 py-1 rounded-lg text-[11px] font-semibold bg-emerald-500 hover:bg-emerald-400 text-white"
            >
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
            className="px-2.5 py-1.5 rounded-xl text-xs bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-mono"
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
              className="px-2.5 py-1.5 rounded-xl text-xs bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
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
            className="px-2.5 py-1.5 rounded-xl text-xs bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
          >
            <option value="downloads">下载量最高</option>
            <option value="relevance">综合相关性</option>
            <option value="updated">最近更新</option>
            <option value="follows">收藏最多</option>
          </select>
        </div>

        {/* Hot Chinese Quick Chips */}
        <div className="flex items-center gap-1.5 flex-wrap text-[11px]">
          <span className="text-[var(--text-muted)]">热门速搜：</span>
          {HOT_CHIPS.map((chip) => (
            <button
              key={chip}
              type="button"
              onClick={() => handleChipClick(chip)}
              className="px-2 py-0.5 rounded-full bg-[var(--bg-elevated)] hover:bg-emerald-500/15 border border-[var(--border-subtle)] hover:border-emerald-500/35 text-[var(--text-secondary)] hover:text-emerald-500 transition-colors"
            >
              {chip}
            </button>
          ))}
        </div>
      </div>

      {/* Results Area */}
      <div className="@container flex-1 overflow-y-auto px-6 py-4 space-y-3">
        {/* Smart Chinese Expansion / Warnings */}
        {result?.expandedQuery && (
          <div className="px-3.5 py-2 rounded-xl bg-emerald-500/10 border border-emerald-500/25 text-xs text-emerald-600 dark:text-emerald-300 flex items-center justify-between">
            <span className="flex items-center gap-1.5">
              <Sparkles className="w-3.5 h-3.5 shrink-0" />
              中文搜索智能增强：已自动联想英文关键词{" "}
              <strong className="font-mono">"{result.expandedQuery}"</strong> 进行跨平台检索
            </span>
            <button
              type="button"
              onClick={() =>
                openExternalSafe(
                  `https://search.mcmod.cn/s?key=${encodeURIComponent(committedQuery.trim() || query.trim())}`,
                )
              }
              className="text-[11px] underline flex items-center gap-0.5 shrink-0"
            >
              前往 MC 百科
              <ExternalLink className="w-3 h-3" />
            </button>
          </div>
        )}

        {result?.warnings.map((w, i) => (
          <div
            key={i}
            className="px-3.5 py-2 rounded-xl bg-amber-500/10 border border-amber-500/30 text-xs text-amber-600 dark:text-amber-300 flex items-center justify-between gap-2"
          >
            <span className="flex items-center gap-2 min-w-0">
              <AlertCircle className="w-4 h-4 shrink-0" />
              <span className="select-text break-all">{w}</span>
            </span>
            <button
              type="button"
              onClick={() => setSearchNonce((n) => n + 1)}
              className="px-2.5 py-1 rounded-lg bg-amber-500/15 hover:bg-amber-500/25 font-medium shrink-0"
            >
              重试
            </button>
          </div>
        ))}

        {searching ? (
          <div className="space-y-3">
            <div className="flex items-center gap-2 text-xs text-[var(--text-muted)]">
              <Loader2 className="w-4 h-4 animate-spin text-emerald-500" />
              <span>正在实时检索在线资源库...</span>
            </div>
            <div className="grid grid-cols-1 @[580px]:grid-cols-2 @[920px]:grid-cols-3 gap-3">
              {Array.from({ length: 6 }).map((_, idx) => (
                <div
                  key={idx}
                  className="rounded-2xl p-3.5 bg-[var(--bg-surface)] border border-[var(--border-subtle)] space-y-3 animate-pulse"
                >
                  <div className="flex items-start gap-3">
                    <div className="w-12 h-12 rounded-xl bg-[var(--bg-elevated)] shrink-0" />
                    <div className="flex-1 space-y-2">
                      <div className="h-4 w-3/4 rounded bg-[var(--bg-elevated)]" />
                      <div className="h-3 w-1/3 rounded bg-[var(--bg-elevated)]" />
                      <div className="h-3 w-full rounded bg-[var(--bg-elevated)]" />
                    </div>
                  </div>
                  <div className="pt-2 border-t border-[var(--border-subtle)] flex justify-between">
                    <div className="h-3 w-20 rounded bg-[var(--bg-elevated)]" />
                    <div className="h-3 w-16 rounded bg-[var(--bg-elevated)]" />
                  </div>
                </div>
              ))}
            </div>
          </div>
        ) : !result || result.items.length === 0 ? (
          <div className="py-16 text-center space-y-2.5 text-xs text-[var(--text-muted)]">
            <Compass className="w-9 h-9 mx-auto opacity-35" />
            <p className="text-sm font-medium text-[var(--text-secondary)]">未找到符合条件的资源</p>
            <p>试试清空版本号筛选、更换关键词，或点击右上角配置 CurseForge API Key 扩展结果源。</p>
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
                    className="group rounded-2xl p-3.5 bg-[var(--bg-surface)] border border-[var(--border-subtle)] hover:border-emerald-500/50 hover:shadow-md cursor-pointer transition-all flex flex-col justify-between gap-2.5 animate-fade-in"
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
                        <div className="flex items-start justify-between gap-1.5">
                          <h3 className="text-sm font-bold text-[var(--text-primary)] truncate group-hover:text-emerald-600 dark:group-hover:text-emerald-400 transition-colors">
                            {proj.name}
                          </h3>
                          <span
                            className={`shrink-0 px-1.5 py-0.5 rounded text-[10px] font-semibold border ${
                              isMr
                                ? "bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/25"
                                : "bg-orange-500/12 text-orange-700 dark:text-orange-300 border-orange-500/25"
                            }`}
                          >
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
                        <span className="flex items-center gap-1 tabular-nums">
                          <Download className="w-3 h-3" />
                          {formatCount(proj.downloads)}
                        </span>
                        <span className="flex items-center gap-1 tabular-nums">
                          <Heart className="w-3 h-3" />
                          {formatCount(proj.follows)}
                        </span>
                      </div>
                      <div className="flex items-center gap-1 truncate">
                        {proj.loaders.slice(0, 3).map((l) => (
                          <span
                            key={l}
                            className="px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] text-[10px] capitalize"
                          >
                            {l}
                          </span>
                        ))}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>

            {/* Pagination */}
            <div className="pt-2 pb-4 flex items-center justify-between text-xs text-[var(--text-secondary)]">
              <span>
                共匹配约 {formatCount(result.totalHits)} 项结果 · 第 {page} / {totalPages} 页
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={page <= 1}
                  onClick={() => setPage((p) => Math.max(1, p - 1))}
                  className="flex items-center gap-1 px-3 py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] disabled:opacity-40"
                >
                  <ChevronLeft className="w-3.5 h-3.5" />
                  上一页
                </button>
                <button
                  type="button"
                  disabled={page >= totalPages}
                  onClick={() => setPage((p) => p + 1)}
                  className="flex items-center gap-1 px-3 py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] disabled:opacity-40"
                >
                  下一页
                  <ChevronRight className="w-3.5 h-3.5" />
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
