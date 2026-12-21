import {
  AlertCircle,
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  Copy,
  ExternalLink,
  GitBranch,
  Globe,
  Layers,
  Package,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/tauri";
import { issueBadge, tConflicts } from "../i18n/domains/conflicts";
import { useTranslation } from "../i18n/useTranslation";
import { useAppStore } from "../store/useAppStore";
import {
  CONNECTOR_BRIDGE_STYLE,
  formatBytes,
  formatDateTime,
  getLoaderStyle,
} from "../utils/format";
import {
  getModAllLoaders,
  hasSinytraConnector,
  resolvePresetModLoader,
} from "../utils/modLoader";
import { ModIcon } from "./ModIcon";
import { Tooltip } from "./ui/Tooltip";

const BUILTIN_DEPS = new Set([
  "minecraft",
  "java",
  "fabricloader",
  "fabric-loader",
  "forge",
  "neoforge",
  "quilt_loader",
  "quilt_base",
  "fmlcore",
  "lowcodeloader",
  "mclanguage",
  "javafml",
  "mixinextras",
]);

function normalizeDepTokens(raw: string): string[] {
  const out = new Set<string>();
  const lower = raw.trim().toLowerCase();
  if (!lower) return [];
  out.add(lower);

  let cur = lower.replace(/[^a-z0-9]/g, "");
  if (cur) out.add(cur);

  for (let i = 0; i < 3 && cur.length >= 3; i++) {
    let changed = false;
    const noDigits = cur.replace(/\d+$/, "");
    if (noDigits.length >= 3 && noDigits !== cur) {
      out.add(noDigits);
      cur = noDigits;
      changed = true;
    }
    for (const suffix of [
      "neoforge",
      "forforge",
      "forfabric",
      "fabric",
      "forge",
      "quilt",
      "library",
      "corelib",
      "api",
      "lib",
      "core",
      "mod",
    ]) {
      if (cur.endsWith(suffix) && cur.length - suffix.length >= 3) {
        cur = cur.slice(0, -suffix.length);
        out.add(cur);
        changed = true;
        break;
      }
    }
    if (!changed) break;
  }
  return Array.from(out);
}

function isEditableElement(el: Element | null): boolean {
  if (!el) return false;
  const tag = el.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  return (el as HTMLElement).isContentEditable === true;
}

export function ModDetailDrawer() {
  const { locale } = useTranslation();
  const mod = useAppStore((s) => s.selectedMod);
  const enabledState = useAppStore((s) => s.selectedPresetModEnabled);
  const activeView = useAppStore((s) => s.activeView);
  const currentDetail = useAppStore((s) => s.currentDetail);
  const libraryMods = useAppStore((s) => s.libraryMods);
  const visibleModHashes = useAppStore((s) => s.visibleModHashes);
  const setSelectedMod = useAppStore((s) => s.setSelectedMod);
  const setModsEnabled = useAppStore((s) => s.setModsEnabled);
  const removeModsFromPreset = useAppStore((s) => s.removeModsFromPreset);
  const deleteLibraryMods = useAppStore((s) => s.deleteLibraryMods);
  const pushToast = useAppStore((s) => s.pushToast);

  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [confirmDeleteLib, setConfirmDeleteLib] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    setConfirmDeleteLib(false);
  }, [mod?.hash]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  // Keyboard shortcuts: Esc to close, ArrowUp / ArrowDown to step through adjacent mods
  useEffect(() => {
    if (!mod) return;

    const handleKeyDown = (e: KeyboardEvent) => {
      // Do not hijack keys while a modal dialog is open on top
      if (document.querySelector('[role="dialog"][aria-modal="true"]')) return;

      if (e.key === "Escape") {
        e.preventDefault();
        setSelectedMod(null);
        return;
      }

      if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
      if (isEditableElement(document.activeElement)) return;

      const delta = e.key === "ArrowDown" ? 1 : -1;

      if (activeView === "preset" && currentDetail) {
        const modByHash = new Map(currentDetail.mods.map((item) => [item.modHash, item]));
        const ordered =
          visibleModHashes.length > 0
            ? visibleModHashes
                .map((h) => modByHash.get(h))
                .filter((item): item is (typeof currentDetail.mods)[number] => item !== undefined)
            : [];
        const list = ordered.length > 0 ? ordered : currentDetail.mods;
        const idx = list.findIndex((item) => item.modHash === mod.hash);
        if (idx === -1) return;
        const nextIdx = idx + delta;
        if (nextIdx < 0 || nextIdx >= list.length) return;
        e.preventDefault();
        const next = list[nextIdx];
        setSelectedMod(next.modInfo, next.enabled);
      } else if (activeView === "library") {
        const modByHash = new Map(libraryMods.map((item) => [item.hash, item]));
        const ordered =
          visibleModHashes.length > 0
            ? visibleModHashes
                .map((h) => modByHash.get(h))
                .filter((item): item is (typeof libraryMods)[number] => item !== undefined)
            : [];
        const list = ordered.length > 0 ? ordered : libraryMods;
        const idx = list.findIndex((item) => item.hash === mod.hash);
        if (idx === -1) return;
        const nextIdx = idx + delta;
        if (nextIdx < 0 || nextIdx >= list.length) return;
        e.preventDefault();
        setSelectedMod(list[nextIdx], null);
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [mod, activeView, currentDetail, libraryMods, visibleModHashes, setSelectedMod]);

  const { presetProvidedTokens, enabledIds } = useMemo(() => {
    const tokens = new Set<string>();
    // Explicit conflicts match manifest IDs, never fuzzy names or stripped suffixes.
    const enabledIds = new Set<string>();
    for (const m of currentDetail?.mods ?? []) {
      if (!m.enabled) continue;
      enabledIds.add(m.modInfo.modId.trim().toLowerCase());
      for (const t of normalizeDepTokens(m.modInfo.modId)) tokens.add(t);
      for (const t of normalizeDepTokens(m.modInfo.name)) tokens.add(t);
      for (const dep of m.modInfo.dependencies) {
        if (dep.kind === "provides") {
          enabledIds.add(dep.modId.trim().toLowerCase());
          for (const t of normalizeDepTokens(dep.modId)) tokens.add(t);
        }
      }
    }
    return { presetProvidedTokens: tokens, enabledIds };
  }, [currentDetail]);

  const hasConnector = useMemo(
    () =>
      activeView === "preset" && currentDetail ? hasSinytraConnector(currentDetail.mods) : false,
    [activeView, currentDetail],
  );

  if (!mod) return null;

  const presetLoader =
    activeView === "preset" ? currentDetail?.preset.loader?.trim().toLowerCase() ?? "" : "";
  const resolvedLoader =
    activeView === "preset" && currentDetail
      ? resolvePresetModLoader(mod, presetLoader, hasConnector)
      : null;
  const activeLoaderScope =
    resolvedLoader && (resolvedLoader.status === "native" || resolvedLoader.status === "bridged")
      ? resolvedLoader.effectiveLoader
      : null;
  const depMatchesScope = (depLoader?: string | null) =>
    !depLoader || !activeLoaderScope || depLoader.toLowerCase() === activeLoaderScope;

  const isConnectorBridged = resolvedLoader?.bridgedViaConnector === true;
  const presetLoaderLabel = presetLoader ? getLoaderStyle(presetLoader).label : "";
  const allModLoaders = getModAllLoaders(mod);
  const loaderStyle = isConnectorBridged
    ? CONNECTOR_BRIDGE_STYLE
    : getLoaderStyle(resolvedLoader?.effectiveLoader ?? mod.loader);
  const loaderDetailText = isConnectorBridged
    ? `Fabric（经 Sinytra Connector 在 ${presetLoaderLabel} 中运行）`
    : allModLoaders.length > 1
      ? allModLoaders.map((l) => getLoaderStyle(l).label).join(" / ")
      : getLoaderStyle(mod.loader).label;
  const scopedDeps = mod.dependencies.filter((dep) => depMatchesScope(dep.loader));
  const declaredDeps = scopedDeps.filter((dep) => dep.kind === "depends");
  const bundledProvides = scopedDeps.filter((dep) => dep.kind === "provides");
  const declaredConflicts = scopedDeps.filter(
    (dep) => dep.kind === "breaks" || dep.kind === "incompatible" ||
      dep.kind === "conflicts" || dep.kind === "discouraged",
  );

  const selfProvidedTokens = new Set<string>();
  for (const p of bundledProvides) {
    for (const t of normalizeDepTokens(p.modId)) {
      selfProvidedTokens.add(t);
    }
  }

  const annotatedDeps = declaredDeps
    .map((dep) => {
      const depLower = dep.modId.toLowerCase();
      const depTokens = normalizeDepTokens(dep.modId);
      const isBuiltin = BUILTIN_DEPS.has(depLower);
      const isSelfBundled = !isBuiltin && depTokens.some((t) => selfProvidedTokens.has(t));
      const satisfied =
        activeView === "preset" &&
        !isBuiltin &&
        !isSelfBundled &&
        depTokens.some((t) => presetProvidedTokens.has(t));
      const missing =
        activeView === "preset" && dep.mandatory && !isBuiltin && !isSelfBundled && !satisfied;
      const priority = missing ? 0 : dep.mandatory && !isBuiltin ? 1 : isSelfBundled ? 2 : 3;
      return { dep, isBuiltin, isSelfBundled, satisfied, missing, priority };
    })
    .sort((a, b) => a.priority - b.priority);

  const modIssues =
    activeView === "preset" && currentDetail
      ? currentDetail.issues.filter((iss) => iss.modHashes.includes(mod.hash))
      : [];
  const hasErrorIssue = modIssues.some((iss) => iss.severity === "error");

  const copyText = (key: string, text: string) => {
    navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopiedKey(key);
        if (copyTimerRef.current !== null) {
          window.clearTimeout(copyTimerRef.current);
        }
        copyTimerRef.current = window.setTimeout(() => {
          setCopiedKey(null);
          copyTimerRef.current = null;
        }, 1500);
      })
      .catch((e) => {
        pushToast("error", `复制失败: ${String(e)}`);
      });
  };

  const openUrlSafe = async (url: string) => {
    try {
      await api.openExternalUrl(url);
    } catch (e) {
      pushToast("error", `无法打开链接: ${String(e)}`);
    }
  };

  const metaRow = "px-3 py-1.5 flex items-center justify-between gap-3 min-h-[30px]";
  const metaKey = "shrink-0 text-[var(--text-muted)]";

  const showPresetFooter = activeView === "preset" && currentDetail && enabledState !== null;
  const showLibraryFooter = activeView === "library";

  return (
    <aside
      aria-label="模组详情"
      className="absolute inset-y-0 right-0 z-30 w-[352px] max-w-[92vw] border-l border-[var(--border-strong)] bg-[var(--bg-surface)] shadow-[var(--shadow-drawer,var(--shadow-lg))] flex flex-col animate-slide-right"
    >
      {/* Compact 64px Header */}
      <div className="h-16 box-border shrink-0 px-4 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2.5">
        <div className="flex items-center gap-2.5 min-w-0 flex-1">
          <ModIcon
            hash={mod.hash}
            name={mod.name}
            hasIcon={mod.hasIcon}
            size="lg"
            dimmed={enabledState === false}
          />
          <div className="min-w-0 flex-1">
            <h2
              className="text-[14px] font-semibold text-[var(--text-primary)] leading-5 truncate"
              title={mod.name}
            >
              {mod.name}
            </h2>
            <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] min-w-0">
              <span className="font-mono truncate" title={mod.version}>
                {mod.version}
              </span>
              <span aria-hidden="true" className="opacity-45">
                ·
              </span>
              {isConnectorBridged ? (
                <Tooltip
                  content={`Fabric 模组 · 通过 Sinytra Connector 在 ${presetLoaderLabel} 中桥接运行`}
                >
                  <span
                    className={`shrink-0 font-medium cursor-help ${CONNECTOR_BRIDGE_STYLE.text}`}
                  >
                    {CONNECTOR_BRIDGE_STYLE.label}
                  </span>
                </Tooltip>
              ) : (
                <span className="shrink-0">{loaderStyle.label}</span>
              )}
              {activeView === "library" && (
                <>
                  <span aria-hidden="true" className="opacity-45">
                    ·
                  </span>
                  <span className="tabular-nums shrink-0">{formatBytes(mod.fileSize)}</span>
                </>
              )}
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {showPresetFooter && (
            <Tooltip content={enabledState ? "当前已启用 · 点击禁用" : "当前已禁用 · 点击启用"}>
              <button
                type="button"
                role="switch"
                aria-checked={enabledState}
                aria-label={`启用 ${mod.name}`}
                onClick={() =>
                  void setModsEnabled(currentDetail.preset.id, [mod.hash], !enabledState)
                }
                className={`relative w-8 h-[18px] rounded-full border transition-colors shrink-0 ${
                  enabledState
                    ? "bg-[#059669] hover:bg-[#047857] dark:bg-[var(--accent)] dark:hover:bg-emerald-400 border-transparent"
                    : "bg-slate-300/70 hover:bg-slate-300 dark:bg-slate-700/80 dark:hover:bg-slate-600 border-[var(--border-strong)]"
                }`}
              >
                <span
                  className={`absolute top-[1px] left-[1px] w-3.5 h-3.5 rounded-full bg-white shadow-sm transition-transform ${
                    enabledState ? "translate-x-3.5" : "translate-x-0"
                  }`}
                />
              </button>
            </Tooltip>
          )}
          <Tooltip content="关闭详情 (Esc)" side="left">
            <button
              type="button"
              aria-label="关闭模组详情"
              onClick={() => setSelectedMod(null)}
              className="btn-icon -mr-1"
            >
              <X />
            </button>
          </Tooltip>
        </div>
      </div>

      {/* Scrollable Body — Task-First Order */}
      <div className="flex-1 min-h-0 overflow-y-auto px-4 py-3.5 space-y-4 text-xs">
        {/* (1) Preset conflicts / missing deps OR Library preset usage */}
        {activeView === "preset" && modIssues.length > 0 && (
          <section className="space-y-1.5">
            <div
              className={`callout flex-col items-stretch gap-1.5 ${
                hasErrorIssue ? "callout-danger" : "callout-warning"
              }`}
            >
              <div className="flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
                <AlertTriangle
                  className={`w-3.5 h-3.5 shrink-0 ${
                    hasErrorIssue ? "text-[var(--danger)]" : "text-[var(--warning)]"
                  }`}
                />
                {tConflicts(locale, "presetIssues", { count: modIssues.length })}
              </div>
              <ul className="space-y-1 text-[11px] leading-relaxed text-[var(--text-secondary)]">
                {modIssues.map((issue, idx) => {
                  const badge = issueBadge(locale, issue);
                  return (
                    <li key={idx} className="flex items-start gap-1.5">
                      <span className={`badge rounded-full shrink-0 ${badge.danger ? "badge-danger" : "badge-warning"}`}>
                        {badge.label}
                      </span>
                      <span className="min-w-0 break-words">{issue.message}</span>
                    </li>
                  );
                })}
              </ul>
            </div>
          </section>
        )}

        {activeView === "library" && (
          <section className="space-y-2">
            <h4 className="section-label">
              <Layers className="w-3 h-3" />
              所属预设
              <span className="tabular-nums font-medium normal-case tracking-normal opacity-80">
                ({mod.presetNames.length})
              </span>
            </h4>
            {mod.presetNames.length === 0 ? (
              <p className="text-[var(--text-muted)]">当前未被任何预设引用</p>
            ) : (
              <div className="flex flex-wrap gap-1.5">
                {mod.presetNames.map((pname, idx) => (
                  <span
                    key={`${pname}-${idx}`}
                    className="badge h-6 px-2 font-medium text-[11px] max-w-full"
                    title={pname}
                  >
                    <span className="truncate">{pname}</span>
                  </span>
                ))}
              </div>
            )}
          </section>
        )}

        {declaredConflicts.length > 0 && (
          <section className="space-y-2">
            <h4 className="section-label">
              <AlertTriangle className="w-3 h-3 shrink-0" aria-hidden="true" />
              {tConflicts(locale, "declarations")}
              <span className="tabular-nums">({declaredConflicts.length})</span>
            </h4>
            <ul className="well divide-y divide-[var(--border-subtle)]">
              {declaredConflicts.map((dep, idx) => {
                const hard = dep.kind === "breaks" || dep.kind === "incompatible";
                const depIdLower = dep.modId.trim().toLowerCase();
                const isWildcard = !dep.versionRange || dep.versionRange.trim() === "*";
                const issueTriggered = modIssues.some(
                  (iss) =>
                    (iss.kind === "mod_conflict" || iss.kind === "mod_discouraged") &&
                    iss.message.toLowerCase().includes(`\`${depIdLower}\``),
                );
                const triggered =
                  activeView === "preset" &&
                  enabledIds.has(depIdLower) &&
                  (isWildcard || issueTriggered);
                const highlight = hard
                  ? "bg-rose-500/10 text-[var(--danger)]"
                  : "bg-amber-500/10 text-[var(--warning)]";
                return (
                  <li
                    key={`${dep.modId}-${idx}`}
                    className={`flex items-center justify-between gap-2 px-3 py-2 ${triggered ? highlight : ""}`}
                  >
                    <div className="min-w-0 font-mono break-all">
                      <div className="font-medium">{dep.modId}</div>
                      {dep.versionRange && (
                        <div className="text-[10px] text-[var(--text-muted)]">{dep.versionRange}</div>
                      )}
                    </div>
                    <div className="flex flex-col items-end gap-0.5 shrink-0">
                      <span className={`badge ${triggered ? hard ? "badge-danger" : "badge-warning" : ""}`}>
                        {tConflicts(locale, hard ? "mod_conflict" : "mod_discouraged")}
                      </span>
                      {triggered && <span className="text-[10px] font-medium">{tConflicts(locale, "enabled")}</span>}
                    </div>
                  </li>
                );
              })}
            </ul>
          </section>
        )}

        {/* (2) Dependencies */}
        {annotatedDeps.length > 0 && (
          <section className="space-y-2">
            <h4 className="section-label">
              依赖声明
              <span className="tabular-nums font-medium normal-case tracking-normal opacity-80">
                ({annotatedDeps.length})
              </span>
            </h4>
            <div className="well divide-y divide-[var(--border-subtle)]">
              {annotatedDeps.map(
                ({ dep, isBuiltin, isSelfBundled, satisfied, missing }, idx) => (
                  <div
                    key={`${dep.modId}-${idx}`}
                    className="px-3 py-2 flex items-center justify-between gap-2"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <Package className="w-3 h-3 text-[var(--text-muted)] shrink-0" />
                        <span
                          className="font-mono text-[var(--text-primary)] truncate"
                          title={dep.modId}
                        >
                          {dep.modId}
                        </span>
                      </div>
                      <div className="mt-0.5 pl-[18px] flex items-center gap-1.5 text-[10px] text-[var(--text-muted)] min-w-0">
                        {dep.versionRange && (
                          <span className="font-mono truncate" title={dep.versionRange}>
                            {dep.versionRange}
                          </span>
                        )}
                        <span
                          className={`shrink-0 ${
                            dep.mandatory ? "text-[var(--text-secondary)] font-medium" : ""
                          }`}
                        >
                          {dep.versionRange ? "· " : ""}
                          {dep.mandatory ? "必需" : "可选"}
                        </span>
                      </div>
                    </div>
                    {isBuiltin ? (
                      <Tooltip content="由 Minecraft / 加载器环境提供，无需额外安装">
                        <span className="badge shrink-0 cursor-help">环境内置</span>
                      </Tooltip>
                    ) : isSelfBundled ? (
                      <Tooltip content="该依赖已打包在本模组文件内">
                        <span className="badge badge-info shrink-0 cursor-help">
                          <CheckCircle2 />
                          本包内置
                        </span>
                      </Tooltip>
                    ) : satisfied ? (
                      <Tooltip content="当前预设中已有启用的模组提供此依赖">
                        <span className="badge badge-accent shrink-0 cursor-help">
                          <CheckCircle2 />
                          已满足
                        </span>
                      </Tooltip>
                    ) : missing ? (
                      <Tooltip content="当前预设中未找到提供此依赖的启用模组，游戏可能无法启动">
                        <span className="badge badge-warning shrink-0 cursor-help">
                          <AlertCircle />
                          未找到
                        </span>
                      </Tooltip>
                    ) : null}
                  </div>
                ),
              )}
            </div>
          </section>
        )}

        {/* (3) Description, authors, external links */}
        <section className="space-y-2.5">
          <h4 className="section-label">简介</h4>
          <p
            className={`leading-relaxed whitespace-pre-line break-words ${
              mod.description ? "text-[var(--text-secondary)]" : "text-[var(--text-muted)]"
            }`}
          >
            {mod.description || "该模组未提供简介。"}
          </p>

          {mod.authors.length > 0 && (
            <p className="text-[11px] text-[var(--text-muted)]">
              作者：
              <span className="text-[var(--text-secondary)]">{mod.authors.join(", ")}</span>
            </p>
          )}

          {(mod.homepage || mod.sources) && (
            <div className="flex items-center gap-2 pt-0.5">
              {mod.homepage && (
                <Tooltip content={mod.homepage}>
                  <button
                    type="button"
                    onClick={() => void openUrlSafe(mod.homepage!)}
                    className="btn btn-secondary flex-1 min-w-0"
                  >
                    <Globe className="text-[var(--accent-text)]" />
                    <span className="truncate">官网 / 主页</span>
                    <ExternalLink className="!w-3 !h-3 opacity-60" />
                  </button>
                </Tooltip>
              )}
              {mod.sources && (
                <Tooltip content={mod.sources}>
                  <button
                    type="button"
                    onClick={() => void openUrlSafe(mod.sources!)}
                    className="btn btn-secondary flex-1 min-w-0"
                  >
                    <GitBranch className="text-[var(--info)]" />
                    <span className="truncate">源码仓库</span>
                    <ExternalLink className="!w-3 !h-3 opacity-60" />
                  </button>
                </Tooltip>
              )}
            </div>
          )}
        </section>

        {/* (4) Collapsible Technical Metadata */}
        <details className="group rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-elevated)]/60 overflow-hidden">
          <summary className="px-3 py-2 flex items-center justify-between gap-2 cursor-pointer select-none text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] list-none [&::-webkit-details-marker]:hidden">
            <span>技术元数据与文件信息</span>
            <ChevronDown className="w-3.5 h-3.5 text-[var(--text-muted)] transition-transform group-open:rotate-180" />
          </summary>

          <div className="border-t border-[var(--border-subtle)] divide-y divide-[var(--border-subtle)] text-[11px]">
            <div className={metaRow}>
              <span className={metaKey}>Mod ID</span>
              <Tooltip content={copiedKey === "id" ? "已复制" : "点击复制 Mod ID"}>
                <button
                  type="button"
                  onClick={() => copyText("id", mod.modId)}
                  className="group/copy flex items-center gap-1.5 min-w-0 -mr-1 px-1 py-0.5 rounded-[var(--radius-sm)] font-mono text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
                >
                  <span className="truncate">{mod.modId}</span>
                  {copiedKey === "id" ? (
                    <Check className="w-3 h-3 shrink-0 text-[var(--accent)]" />
                  ) : (
                    <Copy className="w-3 h-3 shrink-0 opacity-50 group-hover/copy:opacity-90" />
                  )}
                </button>
              </Tooltip>
            </div>
            <div className={metaRow}>
              <span className={metaKey}>加载器</span>
              <span
                className="text-[var(--text-primary)] text-right truncate"
                title={loaderDetailText}
              >
                {loaderDetailText}
              </span>
            </div>
            <div className={metaRow}>
              <span className={metaKey}>适配 MC 版本</span>
              <span
                className={`font-mono truncate ${
                  mod.mcVersion ? "text-[var(--text-primary)]" : "text-[var(--text-muted)]"
                }`}
                title={mod.mcVersion || undefined}
              >
                {mod.mcVersion || "未声明"}
              </span>
            </div>
            {mod.license && (
              <div className={metaRow}>
                <span className={metaKey}>开源协议</span>
                <span
                  className="text-[var(--text-primary)] text-right truncate"
                  title={mod.license}
                >
                  {mod.license}
                </span>
              </div>
            )}
            <div className={metaRow}>
              <span className={metaKey}>文件名</span>
              <span
                className="font-mono text-[var(--text-primary)] text-right truncate"
                title={mod.defaultFileName}
              >
                {mod.defaultFileName}
              </span>
            </div>
            <div className={metaRow}>
              <span className={metaKey}>文件大小</span>
              <span className="tabular-nums text-[var(--text-primary)]">
                {formatBytes(mod.fileSize)}
              </span>
            </div>
            <div className={metaRow}>
              <span className={metaKey}>入库时间</span>
              <span className="tabular-nums text-[var(--text-secondary)]">
                {formatDateTime(mod.importedAt)}
              </span>
            </div>
            <div className={metaRow}>
              <span className={metaKey}>SHA-256</span>
              <Tooltip
                content={copiedKey === "hash" ? "已复制" : `点击复制完整哈希\n${mod.hash}`}
              >
                <button
                  type="button"
                  onClick={() => copyText("hash", mod.hash)}
                  className="group/copy flex items-center gap-1.5 -mr-1 px-1 py-0.5 rounded-[var(--radius-sm)] font-mono text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors"
                >
                  <span>{mod.hash.slice(0, 12)}…</span>
                  {copiedKey === "hash" ? (
                    <Check className="w-3 h-3 shrink-0 text-[var(--accent)]" />
                  ) : (
                    <Copy className="w-3 h-3 shrink-0 opacity-50 group-hover/copy:opacity-90" />
                  )}
                </button>
              </Tooltip>
            </div>

            {activeView === "preset" && mod.presetNames.length > 0 && (
              <div className="px-3 py-2 space-y-1.5">
                <span className={metaKey}>所属预设（{mod.presetNames.length}）</span>
                <div className="flex flex-wrap gap-1">
                  {mod.presetNames.map((pname, idx) => (
                    <span
                      key={`${pname}-${idx}`}
                      className="badge font-medium max-w-full"
                      title={pname}
                    >
                      <span className="truncate">{pname}</span>
                    </span>
                  ))}
                </div>
              </div>
            )}

            {bundledProvides.length > 0 && (
              <div className="px-3 py-2 space-y-1.5">
                <span className={metaKey}>内嵌模块 / Provides（{bundledProvides.length}）</span>
                <div className="flex flex-wrap gap-1">
                  {bundledProvides.map((p, idx) => (
                    <span
                      key={`${p.modId}-${idx}`}
                      className="badge badge-info font-mono font-medium max-w-full"
                      title={p.modId}
                    >
                      <span className="truncate">{p.modId}</span>
                    </span>
                  ))}
                </div>
              </div>
            )}
          </div>
        </details>
      </div>

      {/* (5) Bottom Danger Action */}
      {showPresetFooter && (
        <div className="shrink-0 px-4 py-3 border-t border-[var(--border-subtle)] bg-[var(--bg-surface)]">
          <Tooltip content="仅从当前预设移除，中央仓库文件保留">
            <button
              type="button"
              onClick={() => void removeModsFromPreset(currentDetail.preset.id, [mod.hash])}
              className="btn btn-danger-soft w-full"
            >
              <Trash2 />
              从当前预设移除
            </button>
          </Tooltip>
        </div>
      )}

      {showLibraryFooter && (
        <div className="shrink-0 px-4 py-3 border-t border-[var(--border-subtle)] bg-[var(--bg-surface)]">
          {confirmDeleteLib ? (
            <div className="callout callout-danger flex-col items-stretch gap-2 animate-fade-in">
              <p className="flex items-start gap-2 text-[11px] leading-relaxed text-[var(--text-primary)]">
                <AlertCircle className="w-4 h-4 shrink-0 mt-px text-[var(--danger)]" />
                {mod.presetCount > 0
                  ? `确认彻底删除？该模组当前被 ${mod.presetCount} 个预设引用，删除后将从这些预设中一并移除。`
                  : "确认从中央仓库永久删除该模组文件？此操作不可撤销。"}
              </p>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => setConfirmDeleteLib(false)}
                  className="btn btn-sm btn-ghost"
                >
                  取消
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setConfirmDeleteLib(false);
                    void deleteLibraryMods([mod.hash]);
                  }}
                  className="btn btn-sm btn-danger flex-1"
                >
                  <Trash2 />
                  确认彻底删除
                </button>
              </div>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => setConfirmDeleteLib(true)}
              className="btn btn-danger-soft w-full"
            >
              <Trash2 />
              从中央仓库彻底删除
            </button>
          )}
        </div>
      )}
    </aside>
  );
}
