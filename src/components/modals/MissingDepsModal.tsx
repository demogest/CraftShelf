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
import { Tooltip } from "../ui/Tooltip";

interface MissingDepsModalProps {
  preset: PresetSummary;
  onClose: () => void;
}

export function MissingDepsModal({ preset, onClose }: MissingDepsModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);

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
    if (migrationPendingRestart) {
      pushToast("info", "数据目录已迁移，请先重启应用后再补全前置模组");
      return;
    }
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
      aria-labelledby="missing-deps-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !installing) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-lg">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Sparkles />
            </div>
            <div className="min-w-0">
              <h2 id="missing-deps-title" className="modal-title">
                <span className="truncate">自动搜索并补全缺失前置 · {preset.name}</span>
              </h2>
              <p className="modal-subtitle">
                优先复用本地中央仓库，未缓存的前置自动从 Modrinth / CurseForge 匹配下载
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" className="modal-close" aria-label="关闭" onClick={onClose}>
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div className="modal-body">
          {loading ? (
            <div className="empty-state py-12">
              <Loader2 className="w-6 h-6 animate-spin text-emerald-500" />
              <span>正在为缺失前置自动检索匹配版本...</span>
            </div>
          ) : !plan || plan.items.length === 0 ? (
            <div className="empty-state py-12">
              <div className="empty-state-icon bg-[var(--accent-soft)] border-[var(--accent-border)] text-emerald-500">
                <CheckCircle2 />
              </div>
              <div className="empty-state-title">当前预设未发现缺失的前置依赖！</div>
              <div className="text-[11px]">所有模组的前置条件均已满足，无需额外操作</div>
            </div>
          ) : (
            <div className="space-y-3">
              {unresolvedWarnings.length > 0 && (
                <div className="callout callout-warning">
                  <AlertTriangle />
                  <div className="min-w-0 space-y-0.5">
                    <div className="font-semibold text-[var(--text-primary)]">
                      部分前置未能自动补全（{unresolvedWarnings.length} 项）
                    </div>
                    <div className="text-[11px] break-all">{unresolvedWarnings.join("、")}</div>
                  </div>
                </div>
              )}
              <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                <span>共 {plan.items.length} 个待处理前置</span>
                <span className="tabular-nums">已勾选 {selectedItems.length} 项</span>
              </div>
              <div className="well overflow-hidden divide-y divide-[var(--border-subtle)]">
                {plan.items.map((dep) => {
                  const key = `${dep.source}:${dep.projectId}`;
                  const isChecked = checked.has(key);
                  const canPick = dep.status === "missing" || dep.status === "in_library";
                  return (
                    <div
                      key={key}
                      role={canPick ? "checkbox" : undefined}
                      aria-checked={canPick ? isChecked : undefined}
                      tabIndex={canPick ? 0 : undefined}
                      onClick={() => {
                        if (canPick) toggle(key);
                      }}
                      onKeyDown={(e) => {
                        if (e.target !== e.currentTarget) return;
                        if (canPick && (e.key === " " || e.key === "Enter")) {
                          e.preventDefault();
                          toggle(key);
                        }
                      }}
                      className={`px-3 py-2.5 flex items-center justify-between gap-3 transition-colors focus-visible:outline-2 focus-visible:outline-[var(--focus)] focus-visible:-outline-offset-2 ${
                        canPick
                          ? `cursor-pointer ${isChecked ? "bg-emerald-500/8 hover:bg-emerald-500/12" : "hover:bg-[var(--bg-hover)]"}`
                          : ""
                      }`}
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        {canPick ? (
                          <span
                            className={`w-4 h-4 rounded flex items-center justify-center border shrink-0 transition-colors ${
                              isChecked
                                ? "bg-emerald-500 border-emerald-500 text-white"
                                : "border-[var(--border-strong)] bg-[var(--bg-surface)]"
                            }`}
                          >
                            {isChecked && <Check className="w-3 h-3 stroke-[3]" />}
                          </span>
                        ) : (
                          <AlertTriangle className="w-4 h-4 text-amber-500 shrink-0" />
                        )}
                        {dep.iconUrl ? (
                          <img
                            src={dep.iconUrl}
                            alt={dep.name}
                            className="w-8 h-8 rounded-lg shrink-0 object-cover bg-[var(--bg-surface)] border border-[var(--border-subtle)]"
                          />
                        ) : (
                          <span className="w-8 h-8 rounded-lg shrink-0 grid place-items-center bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-muted)]">
                            <Package className="w-4 h-4" />
                          </span>
                        )}
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <span className="font-semibold text-[var(--text-primary)] truncate">
                              {dep.name}
                            </span>
                            {dep.status === "missing" && (
                              <span
                                className={`badge shrink-0 ${
                                  dep.source === "modrinth"
                                    ? "badge-accent"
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
                        <span className="badge badge-accent shrink-0">仓库已有·免下载</span>
                      ) : dep.status === "missing" ? (
                        <span className="badge badge-info shrink-0">自动下载</span>
                      ) : dep.pageUrl ? (
                        <Tooltip content="在浏览器中打开项目页面">
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              void api
                                .openExternalUrl(dep.pageUrl!)
                                .catch((err) => pushToast("error", `无法打开链接: ${String(err)}`));
                            }}
                            className="badge badge-warning shrink-0 hover:underline"
                          >
                            需手动查找
                            <ExternalLink />
                          </button>
                        </Tooltip>
                      ) : (
                        <span className="badge badge-warning shrink-0">需手动查找</span>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="modal-footer">
          <button type="button" onClick={onClose} className="btn btn-ghost">
            关闭
          </button>
          {selectedItems.length > 0 && (
            <button
              type="button"
              disabled={installing || Boolean(migrationPendingRestart)}
              onClick={() => void handleInstall()}
              className="btn btn-primary"
            >
              {installing ? <Loader2 className="animate-spin" /> : <Download />}
              {installing ? "正在补全..." : `一键补全选中前置 (${selectedItems.length})`}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
