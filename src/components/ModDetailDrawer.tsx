import {
  Check,
  CheckCircle2,
  Copy,
  ExternalLink,
  GitBranch,
  Globe,
  Layers,
  Package,
  Trash2,
  X,
  AlertCircle,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import { formatBytes, formatDateTime, getLoaderStyle } from "../utils/format";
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

export function ModDetailDrawer() {
  const mod = useAppStore((s) => s.selectedMod);
  const enabledState = useAppStore((s) => s.selectedPresetModEnabled);
  const activeView = useAppStore((s) => s.activeView);
  const currentDetail = useAppStore((s) => s.currentDetail);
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

  if (!mod) return null;

  const loaderStyle = getLoaderStyle(mod.loader);
  const declaredDeps = mod.dependencies.filter((d) => d.kind !== "provides");
  const bundledProvides = mod.dependencies.filter((d) => d.kind === "provides");

  const selfProvidedTokens = new Set<string>();
  for (const p of bundledProvides) {
    for (const t of normalizeDepTokens(p.modId)) {
      selfProvidedTokens.add(t);
    }
  }

  const presetProvidedTokens = new Set<string>();
  for (const m of currentDetail?.mods ?? []) {
    if (!m.enabled) continue;
    for (const t of normalizeDepTokens(m.modInfo.modId)) {
      presetProvidedTokens.add(t);
    }
    for (const t of normalizeDepTokens(m.modInfo.name)) {
      presetProvidedTokens.add(t);
    }
    for (const dep of m.modInfo.dependencies) {
      if (dep.kind === "provides") {
        for (const t of normalizeDepTokens(dep.modId)) {
          presetProvidedTokens.add(t);
        }
      }
    }
  }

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

  const metaRow = "px-3 py-2 flex items-center justify-between gap-3 min-h-[34px]";
  const metaKey = "shrink-0 text-[var(--text-muted)]";

  return (
    <aside
      aria-label="模组详情"
      className="w-[330px] xl:w-[360px] max-w-[42vw] min-h-0 shrink-0 border-l border-[var(--border-subtle)] bg-[var(--bg-surface)] flex flex-col animate-slide-right"
    >
      {/* Header */}
      <div className="shrink-0 px-4 py-4 border-b border-[var(--border-subtle)] flex items-start justify-between gap-3">
        <div className="flex items-start gap-3 min-w-0">
          <ModIcon
            hash={mod.hash}
            name={mod.name}
            hasIcon={mod.hasIcon}
            size="lg"
            dimmed={enabledState === false}
          />
          <div className="min-w-0 space-y-1.5 pt-0.5">
            <h2 className="text-base font-bold text-[var(--text-primary)] leading-snug break-words">
              {mod.name}
            </h2>
            <div className="flex items-center gap-1.5 flex-wrap">
              <span
                className={`badge ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
              >
                {loaderStyle.label}
              </span>
              <span
                className="text-xs font-mono text-[var(--text-secondary)] break-all"
                title={mod.version}
              >
                {mod.version}
              </span>
            </div>
          </div>
        </div>
        <Tooltip content="关闭详情" side="left">
          <button
            type="button"
            aria-label="关闭模组详情"
            onClick={() => setSelectedMod(null)}
            className="btn-icon -mr-1 -mt-0.5"
          >
            <X />
          </button>
        </Tooltip>
      </div>

      {/* Scrollable Details */}
      <div className="flex-1 min-h-0 overflow-y-auto p-4 space-y-5 text-xs">
        {/* Preset Action Strip */}
        {activeView === "preset" && currentDetail && enabledState !== null && (
          <div className="well flex items-center justify-between gap-2 pl-3 pr-2 py-2">
            <span className="flex items-center gap-2 font-medium text-[var(--text-primary)]">
              <span
                className={`w-2 h-2 rounded-full shrink-0 ${
                  enabledState ? "bg-[var(--accent)]" : "bg-slate-400"
                }`}
                aria-hidden="true"
              />
              当前预设中{enabledState ? "已启用" : "已禁用"}
            </span>
            <div className="flex items-center gap-1">
              <button
                type="button"
                onClick={() =>
                  void setModsEnabled(currentDetail.preset.id, [mod.hash], !enabledState)
                }
                className={`btn btn-sm ${enabledState ? "btn-secondary bg-[var(--bg-surface)]" : "btn-primary"}`}
              >
                {enabledState ? "禁用" : "启用"}
              </button>
              <Tooltip content="从当前预设移除（中央仓库文件保留）">
                <button
                  type="button"
                  aria-label="从当前预设移除"
                  onClick={() => void removeModsFromPreset(currentDetail.preset.id, [mod.hash])}
                  className="btn-icon text-[var(--danger)] hover:bg-rose-500/12 hover:text-[var(--danger)]"
                >
                  <Trash2 className="!w-3.5 !h-3.5" />
                </button>
              </Tooltip>
            </div>
          </div>
        )}

        {/* Description */}
        <section className="space-y-2">
          <h4 className="section-label">简介</h4>
          <p
            className={`leading-relaxed whitespace-pre-line break-words ${
              mod.description ? "text-[var(--text-secondary)]" : "text-[var(--text-muted)]"
            }`}
          >
            {mod.description || "该模组未提供简介。"}
          </p>
        </section>

        {/* Links */}
        {(mod.homepage || mod.sources) && (
          <div className="flex items-center gap-2">
            {mod.homepage && (
              <Tooltip content={mod.homepage}>
                <button
                  type="button"
                  onClick={() => void openUrlSafe(mod.homepage!)}
                  className="btn btn-secondary flex-1 min-w-0"
                >
                  <Globe className="text-[var(--accent)]" />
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

        {/* Basic Info Grid */}
        <section className="space-y-2">
          <h4 className="section-label">基础元数据</h4>
          <div className="well divide-y divide-[var(--border-subtle)]">
            <div className={metaRow}>
              <span className={metaKey}>Mod ID</span>
              <Tooltip content={copiedKey === "id" ? "已复制" : "点击复制 Mod ID"}>
                <button
                  type="button"
                  onClick={() => copyText("id", mod.modId)}
                  className="group/copy flex items-center gap-1.5 min-w-0 -mr-1 px-1 py-0.5 rounded-md font-mono text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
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
            <div className={metaRow}>
              <span className={metaKey}>作者</span>
              <span
                className="text-[var(--text-primary)] text-right truncate"
                title={mod.authors.length > 0 ? mod.authors.join(", ") : undefined}
              >
                {mod.authors.length > 0 ? mod.authors.join(", ") : "未知"}
              </span>
            </div>
            {mod.license && (
              <div className={metaRow}>
                <span className={metaKey}>开源协议</span>
                <span className="text-[var(--text-primary)] text-right truncate" title={mod.license}>
                  {mod.license}
                </span>
              </div>
            )}
            <div className={metaRow}>
              <span className={metaKey}>文件名</span>
              <span
                className="font-mono text-[11px] text-[var(--text-primary)] text-right truncate"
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
                  className="group/copy flex items-center gap-1.5 -mr-1 px-1 py-0.5 rounded-md font-mono text-[11px] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors"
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
          </div>
        </section>

        {/* Dependencies */}
        {declaredDeps.length > 0 && (
          <section className="space-y-2">
            <h4 className="section-label">
              依赖声明
              <span className="tabular-nums font-medium normal-case tracking-normal opacity-80">
                ({declaredDeps.length})
              </span>
            </h4>
            <div className="well divide-y divide-[var(--border-subtle)]">
              {declaredDeps.map((dep, idx) => {
                const depLower = dep.modId.toLowerCase();
                const depTokens = normalizeDepTokens(dep.modId);
                const isBuiltin = BUILTIN_DEPS.has(depLower);
                const isSelfBundled =
                  !isBuiltin && depTokens.some((t) => selfProvidedTokens.has(t));
                const satisfied =
                  activeView === "preset" &&
                  !isBuiltin &&
                  !isSelfBundled &&
                  depTokens.some((t) => presetProvidedTokens.has(t));
                const missing =
                  activeView === "preset" &&
                  dep.mandatory &&
                  !isBuiltin &&
                  !isSelfBundled &&
                  !satisfied;

                return (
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
                );
              })}
            </div>
          </section>
        )}

        {/* Bundled / Embedded Libraries (Jar-in-Jar / provides) */}
        {bundledProvides.length > 0 && (
          <section className="space-y-2">
            <h4 className="section-label">
              内嵌模块 / Provides
              <span className="tabular-nums font-medium normal-case tracking-normal opacity-80">
                ({bundledProvides.length})
              </span>
            </h4>
            <div className="flex flex-wrap gap-1.5">
              {bundledProvides.map((p, idx) => (
                <span
                  key={`${p.modId}-${idx}`}
                  className="badge badge-info font-mono font-medium text-[11px] max-w-full"
                  title={p.modId}
                >
                  <span className="truncate">{p.modId}</span>
                </span>
              ))}
            </div>
          </section>
        )}

        {/* Used by Presets */}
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

        {/* Delete from Library when in library view */}
        {activeView === "library" && (
          <div className="pt-4 border-t border-[var(--border-subtle)]">
            {confirmDeleteLib ? (
              <div className="callout callout-danger flex-col items-stretch gap-2.5 animate-fade-in">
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
                    className="btn btn-ghost"
                  >
                    取消
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setConfirmDeleteLib(false);
                      void deleteLibraryMods([mod.hash]);
                    }}
                    className="btn btn-danger flex-1"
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
                从中央仓库彻底删除此文件
              </button>
            )}
          </div>
        )}
      </div>
    </aside>
  );
}
