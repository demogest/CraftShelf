import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Download,
  ExternalLink,
  Loader2,
  Package,
  Sparkles,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { DependencyPlan, PresetSummary } from "../../types";
import { formatBytes } from "../../utils/format";

interface MissingDepsModalProps {
  preset: PresetSummary;
  onClose: () => void;
}

export function MissingDepsModal({ preset, onClose }: MissingDepsModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshAll = useAppStore((s) => s.refreshAll);

  const [loading, setLoading] = useState(true);
  const [plan, setPlan] = useState<DependencyPlan | null>(null);
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [installing, setInstalling] = useState(false);
  const [unresolvedWarnings, setUnresolvedWarnings] = useState<string[]>([]);

  useEscapeKey(onClose, installing);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setUnresolvedWarnings([]);
    api
      .resolveMissingPresetDependencies(preset.id)
      .then((res) => {
        if (cancelled) return;
        setPlan(res);
        const def = new Set<string>();
        for (const item of res.items) {
          if (item.status === "missing" || item.status === "in_library") {
            def.add(`${item.source}:${item.projectId}`);
          }
        }
        setChecked(def);
      })
      .catch((e) => {
        if (!cancelled) pushToast("error", `搜索缺失前置失败: ${String(e)}`);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [preset.id, pushToast]);

  const toggle = (key: string) => {
    setChecked((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const selectedItems =
    plan?.items.filter((i) => checked.has(`${i.source}:${i.projectId}`)) ?? [];

  const handleInstall = async () => {
    if (selectedItems.length === 0) return;
    setInstalling(true);
    setUnresolvedWarnings([]);
    try {
      const res = await api.installResolvedDependencies(preset.id, selectedItems);
      setProgress(null);
      await refreshAll(preset.id);
      const unresolved = res.unresolvedDependencies ?? [];
      if (res.dependenciesInstalled === 0 && unresolved.length > 0) {
        setUnresolvedWarnings(unresolved);
        pushToast(
          "error",
          `未能补全选中的前置模组，失败项：${unresolved.join("、")}`,
        );
        return;
      }
      if (res.dependenciesInstalled > 0) {
        const reuseNote =
          res.reusedFromLibrary > 0 ? `（其中 ${res.reusedFromLibrary} 个直接复用中央仓库）` : "";
        pushToast("success", `已自动补全 ${res.dependenciesInstalled} 个前置模组${reuseNote}`);
      } else {
        pushToast("info", "选中前置已存在，无需重复安装");
      }
      if (unresolved.length > 0) {
        setUnresolvedWarnings(unresolved);
        pushToast(
          "error",
          `以下 ${unresolved.length} 个前置未能自动补全，请手动核查：${unresolved.join("、")}`,
        );
        return;
      }
      onClose();
    } catch (e) {
      setProgress(null);
      pushToast("error", `补全失败: ${String(e)}`);
    } finally {
      setInstalling(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !installing) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/55 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-lg max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2">
          <div className="min-w-0">
            <h2 className="text-sm font-bold text-[var(--text-primary)] flex items-center gap-1.5">
              <Sparkles className="w-4 h-4 text-emerald-500 shrink-0" />
              <span className="truncate">自动搜索并补全缺失前置 · {preset.name}</span>
            </h2>
            <p className="text-[11px] text-[var(--text-muted)]">
              优先复用本地中央仓库，未缓存的前置自动从 Modrinth / CurseForge 匹配下载
            </p>
          </div>
          <button
            type="button"
            aria-label="关闭"
            onClick={onClose}
            className="p-1 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] shrink-0"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto p-5 text-xs">
          {loading ? (
            <div className="py-12 flex flex-col items-center gap-2.5 text-[var(--text-muted)]">
              <Loader2 className="w-6 h-6 animate-spin text-emerald-500" />
              <span>正在为缺失前置自动检索匹配版本...</span>
            </div>
          ) : !plan || plan.items.length === 0 ? (
            <div className="py-10 text-center space-y-2">
              <CheckCircle2 className="w-10 h-10 text-emerald-500 mx-auto" />
              <div className="text-sm font-semibold text-[var(--text-primary)]">
                当前预设未发现缺失的前置依赖！
              </div>
            </div>
          ) : (
            <div className="space-y-2.5">
              {unresolvedWarnings.length > 0 && (
                <div className="p-3 rounded-xl bg-amber-500/12 border border-amber-500/35 text-amber-600 dark:text-amber-300 space-y-1">
                  <div className="font-semibold flex items-center gap-1.5">
                    <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                    部分前置未能自动补全（{unresolvedWarnings.length} 项）
                  </div>
                  <div className="text-[11px] break-all">{unresolvedWarnings.join("、")}</div>
                </div>
              )}
              <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] divide-y divide-[var(--border-subtle)]">
                {plan.items.map((dep) => {
                  const key = `${dep.source}:${dep.projectId}`;
                  const isChecked = checked.has(key);
                  const canPick = dep.status === "missing" || dep.status === "in_library";
                  return (
                    <div
                      key={key}
                      onClick={() => {
                        if (canPick) toggle(key);
                      }}
                      className={`p-3 flex items-center justify-between gap-2.5 ${
                        canPick ? "cursor-pointer hover:bg-[var(--bg-hover)]" : ""
                      }`}
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        {canPick ? (
                          <div
                            className={`w-4 h-4 rounded flex items-center justify-center border shrink-0 ${
                              isChecked
                                ? "bg-emerald-500 border-emerald-500 text-white"
                                : "border-[var(--border-strong)]"
                            }`}
                          >
                            {isChecked && <Check className="w-3 h-3 stroke-[3]" />}
                          </div>
                        ) : (
                          <AlertTriangle className="w-4 h-4 text-amber-500 shrink-0" />
                        )}
                        {dep.iconUrl ? (
                          <img src={dep.iconUrl} alt={dep.name} className="w-7 h-7 rounded-lg shrink-0" />
                        ) : (
                          <Package className="w-5 h-5 text-[var(--text-muted)] shrink-0" />
                        )}
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5 flex-wrap">
                            <span className="font-semibold text-[var(--text-primary)] truncate">
                              {dep.name}
                            </span>
                            {dep.status === "missing" && (
                              <span
                                className={`text-[9px] px-1.5 py-0.5 rounded font-medium border shrink-0 ${
                                  dep.source === "modrinth"
                                    ? "bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/25"
                                    : "bg-orange-500/12 text-orange-700 dark:text-orange-300 border-orange-500/25"
                                }`}
                              >
                                {dep.source === "modrinth" ? "Modrinth" : "CurseForge"}
                              </span>
                            )}
                          </div>
                          <div className="text-[11px] text-[var(--text-muted)] truncate">
                            {dep.matchedVersionNumber
                              ? `${dep.matchedVersionNumber} · ${formatBytes(dep.matchedFileSize)}`
                              : dep.requiredBy}
                          </div>
                        </div>
                      </div>
                      {dep.status === "in_library" ? (
                        <span className="text-[10px] px-2 py-0.5 rounded-full bg-teal-500/15 text-teal-500 shrink-0">
                          仓库已有·免下载
                        </span>
                      ) : dep.status === "missing" ? (
                        <span className="text-[10px] px-2 py-0.5 rounded-full bg-sky-500/15 text-sky-500 shrink-0">
                          自动下载
                        </span>
                      ) : dep.pageUrl ? (
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            void api
                              .openExternalUrl(dep.pageUrl!)
                              .catch((err) => pushToast("error", `无法打开链接: ${String(err)}`));
                          }}
                          className="text-[10px] px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-500 hover:underline flex items-center gap-0.5 shrink-0"
                        >
                          需手动查找
                          <ExternalLink className="w-2.5 h-2.5" />
                        </button>
                      ) : (
                        <span className="text-[10px] px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-500 shrink-0">
                          需手动查找
                        </span>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        <div className="shrink-0 px-5 py-3.5 border-t border-[var(--border-subtle)] flex items-center justify-end gap-2 bg-[var(--bg-elevated)]">
          <button
            type="button"
            onClick={onClose}
            className="px-3.5 py-2 rounded-xl text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
          >
            关闭
          </button>
          {selectedItems.length > 0 && (
            <button
              type="button"
              disabled={installing}
              onClick={() => void handleInstall()}
              className="flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-45"
            >
              {installing ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Download className="w-3.5 h-3.5" />
              )}
              {installing ? "正在补全..." : `一键补全选中前置 (${selectedItems.length})`}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
