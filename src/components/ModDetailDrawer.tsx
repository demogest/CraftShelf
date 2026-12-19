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

  return (
    <aside className="w-[330px] xl:w-[360px] max-w-[42vw] min-h-0 shrink-0 border-l border-[var(--border-subtle)] bg-[var(--bg-surface)] flex flex-col animate-slide-right">
      {/* Header */}
      <div className="p-4 border-b border-[var(--border-subtle)] flex items-start justify-between gap-3">
        <div className="flex items-start gap-3 min-w-0">
          <ModIcon
            hash={mod.hash}
            name={mod.name}
            hasIcon={mod.hasIcon}
            size="lg"
            dimmed={enabledState === false}
          />
          <div className="min-w-0 space-y-1">
            <h2 className="text-base font-bold text-[var(--text-primary)] leading-snug break-words">
              {mod.name}
            </h2>
            <div className="flex items-center gap-1.5 flex-wrap">
              <span
                className={`px-2 py-0.5 rounded-md text-[11px] font-medium border ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
              >
                {loaderStyle.label}
              </span>
              <span className="text-xs font-mono text-[var(--text-secondary)]">{mod.version}</span>
            </div>
          </div>
        </div>
        <button
          type="button"
          aria-label="关闭模组详情"
          onClick={() => setSelectedMod(null)}
          className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] shrink-0"
        >
          <X className="w-4 h-4" />
        </button>
      </div>

      {/* Scrollable Details */}
      <div className="flex-1 overflow-y-auto p-4 space-y-4 text-xs">
        {/* Preset Action Strip */}
        {activeView === "preset" && currentDetail && enabledState !== null && (
          <div className="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
            <span className="font-medium text-[var(--text-primary)]">
              当前预设状态：{enabledState ? "已启用" : "已禁用"}
            </span>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() =>
                  void setModsEnabled(currentDetail.preset.id, [mod.hash], !enabledState)
                }
                className={`px-2.5 py-1 rounded-lg font-medium transition-colors ${
                  enabledState
                    ? "bg-slate-500/20 text-[var(--text-primary)] hover:bg-slate-500/30"
                    : "bg-emerald-500 text-white hover:bg-emerald-400"
                }`}
              >
                {enabledState ? "禁用" : "启用"}
              </button>
              <button
                type="button"
                title="从当前预设移除"
                onClick={() => void removeModsFromPreset(currentDetail.preset.id, [mod.hash])}
                className="p-1.5 rounded-lg text-rose-500 hover:bg-rose-500/15"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        )}

        {/* Description */}
        <div className="space-y-1.5">
          <h4 className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
            简介
          </h4>
          <p className="text-[var(--text-secondary)] leading-relaxed whitespace-pre-line">
            {mod.description || "该模组未提供简介。"}
          </p>
        </div>

        {/* Links */}
        {(mod.homepage || mod.sources) && (
          <div className="flex items-center gap-2">
            {mod.homepage && (
              <button
                type="button"
                onClick={() => void openUrlSafe(mod.homepage!)}
                className="flex-1 flex items-center justify-center gap-1.5 py-2 px-3 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-medium transition-colors"
              >
                <Globe className="w-3.5 h-3.5 text-emerald-500" />
                官网 / 主页
                <ExternalLink className="w-3 h-3 opacity-60" />
              </button>
            )}
            {mod.sources && (
              <button
                type="button"
                onClick={() => void openUrlSafe(mod.sources!)}
                className="flex-1 flex items-center justify-center gap-1.5 py-2 px-3 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-medium transition-colors"
              >
                <GitBranch className="w-3.5 h-3.5 text-sky-500" />
                源码仓库
                <ExternalLink className="w-3 h-3 opacity-60" />
              </button>
            )}
          </div>
        )}

        {/* Basic Info Grid */}
        <div className="space-y-2">
          <h4 className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
            基础元数据
          </h4>
          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] divide-y divide-[var(--border-subtle)]">
            <div className="px-3 py-2 flex items-center justify-between gap-2">
              <span className="text-[var(--text-muted)]">Mod ID</span>
              <button
                type="button"
                onClick={() => copyText("id", mod.modId)}
                className="flex items-center gap-1 font-mono text-[var(--text-primary)] hover:text-emerald-500"
              >
                <span className="truncate max-w-[180px]">{mod.modId}</span>
                {copiedKey === "id" ? <Check className="w-3 h-3 text-emerald-500" /> : <Copy className="w-3 h-3 opacity-60" />}
              </button>
            </div>
            <div className="px-3 py-2 flex items-center justify-between gap-2">
              <span className="text-[var(--text-muted)]">适配 MC 版本</span>
              <span className="font-mono text-[var(--text-primary)]">
                {mod.mcVersion || "未声明"}
              </span>
            </div>
            <div className="px-3 py-2 flex items-center justify-between gap-2">
              <span className="text-[var(--text-muted)]">作者</span>
              <span className="text-[var(--text-primary)] text-right truncate max-w-[200px]">
                {mod.authors.length > 0 ? mod.authors.join(", ") : "未知"}
              </span>
            </div>
            {mod.license && (
              <div className="px-3 py-2 flex items-center justify-between gap-2">
                <span className="text-[var(--text-muted)]">开源协议</span>
                <span className="text-[var(--text-primary)] truncate max-w-[200px]">
                  {mod.license}
                </span>
              </div>
            )}
            <div className="px-3 py-2 flex items-center justify-between gap-2">
              <span className="text-[var(--text-muted)]">文件名</span>
              <span className="font-mono text-[11px] text-[var(--text-primary)] truncate max-w-[200px]">
                {mod.defaultFileName}
              </span>
            </div>
            <div className="px-3 py-2 flex items-center justify-between gap-2">
              <span className="text-[var(--text-muted)]">文件大小</span>
              <span className="tabular-nums text-[var(--text-primary)]">
                {formatBytes(mod.fileSize)}
              </span>
            </div>
            <div className="px-3 py-2 flex items-center justify-between gap-2">
              <span className="text-[var(--text-muted)]">入库时间</span>
              <span className="text-[var(--text-secondary)]">{formatDateTime(mod.importedAt)}</span>
            </div>
            <div className="px-3 py-2 flex items-center justify-between gap-2">
              <span className="text-[var(--text-muted)]">SHA-256</span>
              <button
                type="button"
                onClick={() => copyText("hash", mod.hash)}
                className="flex items-center gap-1 font-mono text-[11px] text-[var(--text-secondary)] hover:text-emerald-500"
              >
                <span>{mod.hash.slice(0, 12)}...</span>
                {copiedKey === "hash" ? (
                  <Check className="w-3 h-3 text-emerald-500" />
                ) : (
                  <Copy className="w-3 h-3 opacity-60" />
                )}
              </button>
            </div>
          </div>
        </div>

        {/* Dependencies */}
        {declaredDeps.length > 0 && (
          <div className="space-y-2">
            <h4 className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
              依赖声明 ({declaredDeps.length})
            </h4>
            <div className="space-y-1.5">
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
                    className="px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-between gap-2"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <Package className="w-3 h-3 text-[var(--text-muted)] shrink-0" />
                        <span className="font-mono text-[var(--text-primary)] truncate">
                          {dep.modId}
                        </span>
                      </div>
                      <span className="text-[10px] font-mono text-[var(--text-muted)]">
                        {dep.versionRange} {dep.mandatory ? "· 必需" : "· 可选"}
                      </span>
                    </div>
                    {isBuiltin ? (
                      <span className="text-[10px] px-1.5 py-0.5 rounded bg-slate-500/15 text-[var(--text-muted)] shrink-0">
                        环境内置
                      </span>
                    ) : isSelfBundled ? (
                      <span className="flex items-center gap-0.5 text-[10px] px-1.5 py-0.5 rounded bg-teal-500/15 text-teal-600 dark:text-teal-300 shrink-0">
                        <CheckCircle2 className="w-3 h-3" />
                        本包内置
                      </span>
                    ) : satisfied ? (
                      <span className="flex items-center gap-0.5 text-[10px] px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-700 dark:text-emerald-300 shrink-0">
                        <CheckCircle2 className="w-3 h-3" />
                        已满足
                      </span>
                    ) : missing ? (
                      <span className="flex items-center gap-0.5 text-[10px] px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-700 dark:text-amber-300 shrink-0">
                        <AlertCircle className="w-3 h-3" />
                        未找到
                      </span>
                    ) : null}
                  </div>
                );
              })}
            </div>
          </div>
        )}

        {/* Bundled / Embedded Libraries (Jar-in-Jar / provides) */}
        {bundledProvides.length > 0 && (
          <div className="space-y-2">
            <h4 className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
              内嵌模块 / Provides ({bundledProvides.length})
            </h4>
            <div className="flex flex-wrap gap-1.5">
              {bundledProvides.map((p, idx) => (
                <span
                  key={`${p.modId}-${idx}`}
                  className="px-2 py-0.5 rounded-lg bg-teal-500/10 border border-teal-500/25 font-mono text-[11px] text-teal-600 dark:text-teal-300"
                >
                  {p.modId}
                </span>
              ))}
            </div>
          </div>
        )}

        {/* Used by Presets */}
        <div className="space-y-2">
          <h4 className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-muted)] flex items-center gap-1.5">
            <Layers className="w-3 h-3" />
            所属预设 ({mod.presetNames.length})
          </h4>
          {mod.presetNames.length === 0 ? (
            <p className="text-[var(--text-muted)]">当前未被任何预设引用</p>
          ) : (
            <div className="flex flex-wrap gap-1.5">
              {mod.presetNames.map((pname, idx) => (
                <span
                  key={`${pname}-${idx}`}
                  className="px-2 py-1 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)]"
                >
                  {pname}
                </span>
              ))}
            </div>
          )}
        </div>

        {/* Delete from Library when in library view */}
        {activeView === "library" && (
          <div className="pt-2 border-t border-[var(--border-subtle)]">
            {confirmDeleteLib ? (
              <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 space-y-2">
                <p className="text-[11px] text-rose-500 dark:text-rose-300 leading-relaxed">
                  {mod.presetCount > 0
                    ? `确认彻底删除？该模组当前被 ${mod.presetCount} 个预设引用，删除后将从这些预设中一并移除。`
                    : "确认从中央仓库永久删除该模组文件？此操作不可撤销。"}
                </p>
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => {
                      setConfirmDeleteLib(false);
                      void deleteLibraryMods([mod.hash]);
                    }}
                    className="flex-1 py-1.5 rounded-lg text-xs font-semibold bg-rose-500 hover:bg-rose-400 text-white transition-colors"
                  >
                    确认彻底删除
                  </button>
                  <button
                    type="button"
                    onClick={() => setConfirmDeleteLib(false)}
                    className="px-3 py-1.5 rounded-lg text-xs text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                  >
                    取消
                  </button>
                </div>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => setConfirmDeleteLib(true)}
                className="w-full py-2 rounded-xl text-xs font-medium bg-rose-500/12 text-rose-500 hover:bg-rose-500 hover:text-white transition-colors"
              >
                从中央仓库彻底删除此文件
              </button>
            )}
          </div>
        )}
      </div>
    </aside>
  );
}
