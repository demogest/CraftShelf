import { Download, FolderUp, Info, Loader2, Puzzle, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { InstalledVersion, RemoteAddonsBundle } from "../../types";
import { getErrorMessage as formatAppError, isCancelledError } from "../../utils/errors";
import { CancelInstallButton } from "../ProgressToast";
import { Tooltip } from "../ui/Tooltip";

interface ManageAddonsModalProps {
  version: InstalledVersion;
  onClose: () => void;
}

type AddonTab = "optifine" | "fabric" | "neoforge" | "forge" | "quilt";

export function ManageAddonsModal({ version, onClose }: ManageAddonsModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const removeAddonFromVersion = useAppStore((s) => s.removeAddonFromVersion);

  const [bundle, setBundle] = useState<RemoteAddonsBundle | null>(null);
  const [loading, setLoading] = useState(true);
  const [tab, setTab] = useState<AddonTab>("optifine");
  const [selectedVer, setSelectedVer] = useState("");
  const [optifineMode, setOptifineMode] = useState<"auto" | "mod_jar" | "version_json">("auto");
  const [phase, setPhase] = useState<"installing" | "refreshing" | "removing" | null>(null);
  const working = phase !== null;

  useEscapeKey(onClose, working);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    api
      .fetchRemoteAddons(version.mcVersion)
      .then((res) => {
        if (cancelled) return;
        setBundle(res);
        const first = res[tab]?.[0]?.version ?? "";
        setSelectedVer(first);
      })
      .catch((e) => {
        if (!cancelled && !isCancelledError(e)) pushToast("error", `拉取组件列表失败: ${formatAppError(e)}`);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [version.mcVersion, pushToast]);

  useEffect(() => {
    if (!bundle) return;
    setSelectedVer(bundle[tab]?.[0]?.version ?? "");
  }, [tab, bundle]);

  const handleInstall = async (jarPath: string | null) => {
    if (working || (!jarPath && !selectedVer)) return;
    setPhase("installing");
    try {
      const res = await api.attachVersionAddon({
        rootPath: version.rootPath,
        versionId: version.id,
        addonKind: tab,
        addonVersion: jarPath ? null : selectedVer,
        installMode: tab === "optifine" ? optifineMode : "auto",
        localInstallerPath: jarPath,
      });
      setPhase("refreshing");
      await refreshInstalledVersions(version.rootPath);
      pushToast("success", res.message);
    } catch (e) {
      if (isCancelledError(e)) {
        pushToast("info", "已取消安装并清理临时文件");
      } else {
        pushToast("error", `安装组件失败: ${formatAppError(e)}`);
      }
    } finally {
      setPhase(null);
    }
  };

  const handleInstallLocalJar = async () => {
    try {
      const jarPath = await api.pickLocalAddonJar();
      if (jarPath) await handleInstall(jarPath);
    } catch (e) {
      if (!isCancelledError(e)) pushToast("error", formatAppError(e));
    }
  };

  const handleRemoveAddon = async (addonKind: string) => {
    setPhase("removing");
    try {
      await removeAddonFromVersion(version.rootPath, version.id, addonKind);
    } finally {
      setPhase(null);
    }
  };

  const options = bundle ? bundle[tab] ?? [] : [];

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="manage-addons-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !working) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-lg">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon bg-violet-500/12 text-violet-600 dark:text-violet-400">
              <Puzzle />
            </div>
            <div className="min-w-0">
              <h2 id="manage-addons-title" className="modal-title">
                <span className="truncate">管理版本插件 · {version.id}</span>
              </h2>
              <p className="modal-subtitle">
                MC {version.mcVersion} · 修改 version.json 前将自动备份 .json.bak
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" className="modal-close" aria-label="关闭" disabled={working} onClick={onClose}>
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div inert={working} className="modal-body space-y-5">
          {/* Installed Addons */}
          <section className="space-y-2">
            <div className="flex items-center justify-between gap-2">
              <span className="font-semibold text-[var(--text-primary)]">当前已安装的组件</span>
              <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                {version.addons.length} 个
              </span>
            </div>
            {version.addons.length === 0 ? (
              <div className="callout">
                <Info className="text-[var(--text-muted)]" />
                <span>当前为纯净原版，尚未安装任何加载器或 OptiFine。</span>
              </div>
            ) : (
              <div className="space-y-1.5">
                {version.addons.map((a, idx) => (
                  <div
                    key={`${a.kind}-${idx}`}
                    className="well pl-3 pr-1.5 py-1.5 flex items-center justify-between gap-2"
                  >
                    <div className="min-w-0 flex items-center gap-2">
                      <span className="font-semibold uppercase tracking-wide text-[var(--text-primary)] shrink-0">
                        {a.kind}
                      </span>
                      <span className="font-mono text-[var(--text-secondary)] truncate">{a.version}</span>
                      <span className="badge shrink-0">
                        {a.installMode === "mod_jar" ? "mods/ 插件" : "版本补丁"}
                      </span>
                    </div>
                    <button
                      type="button"
                      disabled={working}
                      onClick={() => void handleRemoveAddon(a.kind)}
                      className="btn btn-sm btn-ghost text-rose-600 dark:text-rose-400 enabled:hover:bg-rose-500/12 enabled:hover:text-rose-700 dark:enabled:hover:text-rose-300 shrink-0"
                    >
                      <Trash2 />
                      移除
                    </button>
                  </div>
                ))}
              </div>
            )}
          </section>

          {/* Install / Upgrade Addon */}
          <section className="space-y-3 pt-4 border-t border-[var(--border-subtle)]">
            <div className="space-y-0.5">
              <div className="font-semibold text-[var(--text-primary)]">安装 / 升级组件</div>
              <div className="text-[11px] text-[var(--text-muted)]">
                支持在线拉取或离线 .jar 安装包
              </div>
            </div>

            <div role="group" aria-label="组件类型" className="grid grid-cols-5 gap-1.5">
              {(
                [
                  ["optifine", "OptiFine"],
                  ["fabric", "Fabric"],
                  ["neoforge", "NeoForge"],
                  ["forge", "Forge"],
                  ["quilt", "Quilt"],
                ] as [AddonTab, string][]
              ).map(([k, label]) => (
                <button
                  key={k}
                  type="button"
                  aria-pressed={tab === k}
                  onClick={() => setTab(k)}
                  className={`h-8 px-1 rounded-xl font-medium border truncate transition-colors ${
                    tab === k
                      ? "bg-emerald-500 text-white border-emerald-500 shadow-sm shadow-emerald-500/20"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>

            {tab === "optifine" && (
              <div className="flex items-center gap-2 flex-wrap">
                <span className="text-[11px] text-[var(--text-muted)] shrink-0">安装形态</span>
                {(
                  [
                    ["auto", "智能自动"],
                    ["mod_jar", "放入 mods/ (推荐 Forge)"],
                    ["version_json", "写入版本补丁 (原版)"],
                  ] as const
                ).map(([m, label]) => (
                  <button
                    key={m}
                    type="button"
                    aria-pressed={optifineMode === m}
                    onClick={() => setOptifineMode(m)}
                    className={`px-2.5 py-1 rounded-lg text-[11px] font-medium border transition-colors ${
                      optifineMode === m
                        ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)]"
                        : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            )}

            {loading ? (
              <div className="well py-5 flex items-center justify-center gap-2 text-[var(--text-muted)]">
                <Loader2 className="w-4 h-4 animate-spin text-emerald-500" />
                正在查询适配 MC {version.mcVersion} 的版本...
              </div>
            ) : options.length === 0 ? (
              <div className="callout callout-info">
                <Info />
                <span>
                  在线镜像源未返回适配 MC {version.mcVersion} 的 {tab} 版本，你仍可使用下方按钮离线导入本地安装包。
                </span>
              </div>
            ) : (
              <div className="flex items-center gap-2">
                <select
                  value={selectedVer}
                  onChange={(e) => setSelectedVer(e.target.value)}
                  aria-label={`${tab} 版本`}
                  className="input flex-1 min-w-0 font-mono"
                >
                  {options.map((o) => (
                    <option key={o.rawId} value={o.version}>
                      {o.version} {o.recommended ? "（推荐）" : ""}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  disabled={working || !selectedVer}
                  onClick={() => void handleInstall(null)}
                  className="btn btn-primary btn-lg shrink-0"
                >
                  {working ? <Loader2 className="animate-spin" /> : <Download />}
                  在线安装
                </button>
              </div>
            )}

            {(tab === "optifine" || tab === "forge" || tab === "neoforge") && (
              <button
                type="button"
                disabled={working}
                onClick={() => void handleInstallLocalJar()}
                className="btn btn-secondary btn-lg w-full border-dashed border-[var(--border-strong)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              >
                <FolderUp className="text-sky-500" />
                选择本地 {tab} 安装包 (.jar) 离线附加
              </button>
            )}
          </section>
        </div>

        {/* Footer */}
        <div className="modal-footer">
          {working && (
            <span className="mr-auto flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
              <Loader2 className="w-3 h-3 animate-spin text-emerald-500" />
              正在处理，请稍候...
            </span>
          )}
          {phase === "installing" ? (
            <CancelInstallButton cancel={api.cancelAddonAttach} />
          ) : (
            <button type="button" onClick={onClose} disabled={working} className="btn btn-ghost">
              关闭
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
