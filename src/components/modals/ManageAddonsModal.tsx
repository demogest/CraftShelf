import { Download, FolderUp, Loader2, Puzzle, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { InstalledVersion, RemoteAddonsBundle } from "../../types";

interface ManageAddonsModalProps {
  version: InstalledVersion;
  onClose: () => void;
}

type AddonTab = "optifine" | "fabric" | "neoforge" | "forge" | "quilt";

export function ManageAddonsModal({ version, onClose }: ManageAddonsModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const removeAddonFromVersion = useAppStore((s) => s.removeAddonFromVersion);

  const [bundle, setBundle] = useState<RemoteAddonsBundle | null>(null);
  const [loading, setLoading] = useState(true);
  const [tab, setTab] = useState<AddonTab>("optifine");
  const [selectedVer, setSelectedVer] = useState("");
  const [optifineMode, setOptifineMode] = useState<"auto" | "mod_jar" | "version_json">("auto");
  const [working, setWorking] = useState(false);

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
        if (!cancelled) pushToast("error", `拉取组件列表失败: ${String(e)}`);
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

  const handleInstallOnline = async () => {
    if (!selectedVer) return;
    setWorking(true);
    try {
      const res = await api.attachVersionAddon({
        rootPath: version.rootPath,
        versionId: version.id,
        addonKind: tab,
        addonVersion: selectedVer,
        installMode: tab === "optifine" ? optifineMode : "auto",
        localInstallerPath: null,
      });
      setProgress(null);
      await refreshInstalledVersions(version.rootPath);
      pushToast("success", res.message);
    } catch (e) {
      setProgress(null);
      pushToast("error", `安装组件失败: ${String(e)}`);
    } finally {
      setWorking(false);
    }
  };

  const handleInstallLocalJar = async () => {
    const jarPath = await api.pickLocalAddonJar();
    if (!jarPath) return;
    setWorking(true);
    try {
      const res = await api.attachVersionAddon({
        rootPath: version.rootPath,
        versionId: version.id,
        addonKind: tab,
        addonVersion: null,
        installMode: tab === "optifine" ? optifineMode : "auto",
        localInstallerPath: jarPath,
      });
      await refreshInstalledVersions(version.rootPath);
      pushToast("success", res.message);
    } catch (e) {
      pushToast("error", `离线附加失败: ${String(e)}`);
    } finally {
      setProgress(null);
      setWorking(false);
    }
  };

  const handleRemoveAddon = async (addonKind: string) => {
    setWorking(true);
    try {
      await removeAddonFromVersion(version.rootPath, version.id, addonKind);
    } finally {
      setWorking(false);
    }
  };

  const options = bundle ? bundle[tab] ?? [] : [];

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !working) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/55 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-lg max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <Puzzle className="w-4 h-4 text-violet-600 dark:text-violet-400 shrink-0" />
            <div className="min-w-0">
              <h2 className="text-sm font-bold text-[var(--text-primary)] truncate">
                管理版本插件 · {version.id}
              </h2>
              <p className="text-[11px] text-[var(--text-muted)]">
                MC {version.mcVersion} · 修改 version.json 前将自动备份 .json.bak
              </p>
            </div>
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

        <div className="flex-1 min-h-0 overflow-y-auto p-5 space-y-5 text-xs">
          {/* Installed Addons */}
          <div className="space-y-2">
            <div className="font-semibold text-[var(--text-secondary)]">当前已安装的组件</div>
            {version.addons.length === 0 ? (
              <div className="p-3 rounded-xl bg-[var(--bg-elevated)] text-[var(--text-muted)]">
                当前为纯净原版，尚未安装任何加载器或 OptiFine。
              </div>
            ) : (
              <div className="space-y-1.5">
                {version.addons.map((a, idx) => (
                  <div
                    key={`${a.kind}-${idx}`}
                    className="px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-between"
                  >
                    <div>
                      <span className="font-semibold uppercase text-[var(--text-primary)]">
                        {a.kind}
                      </span>
                      <span className="ml-2 font-mono text-[var(--text-secondary)]">
                        {a.version}
                      </span>
                      <span className="ml-2 text-[10px] text-[var(--text-muted)]">
                        {a.installMode === "mod_jar" ? "(mods/ 插件)" : "(版本补丁)"}
                      </span>
                    </div>
                    <button
                      type="button"
                      disabled={working}
                      onClick={() => void handleRemoveAddon(a.kind)}
                      className="flex items-center gap-1 px-2 py-1 rounded-lg text-rose-500 hover:bg-rose-500/15 disabled:opacity-45 disabled:cursor-not-allowed"
                    >
                      <Trash2 className="w-3 h-3" />
                      移除
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* Install / Upgrade Addon */}
          <div className="space-y-3 pt-3 border-t border-[var(--border-subtle)]">
            <div className="font-semibold text-[var(--text-secondary)]">
              安装 / 升级组件（支持在线拉取或离线 .jar 安装包）
            </div>

            <div className="grid grid-cols-5 gap-1.5">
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
                  onClick={() => setTab(k)}
                  className={`py-1.5 rounded-xl font-medium border transition-colors ${
                    tab === k
                      ? "bg-emerald-500 text-white border-emerald-500"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>

            {tab === "optifine" && (
              <div className="flex items-center gap-2">
                <span className="text-[var(--text-muted)] shrink-0">安装形态：</span>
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
                    onClick={() => setOptifineMode(m)}
                    className={`px-2 py-1 rounded-lg text-[11px] border ${
                      optifineMode === m
                        ? "bg-emerald-500/15 border-emerald-500/40 text-emerald-500"
                        : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-muted)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            )}

            {loading ? (
              <div className="py-5 flex items-center justify-center gap-2 text-[var(--text-muted)]">
                <Loader2 className="w-4 h-4 animate-spin text-emerald-500" />
                正在查询适配 MC {version.mcVersion} 的版本...
              </div>
            ) : options.length === 0 ? (
              <div className="p-3 rounded-xl bg-[var(--bg-elevated)] text-[var(--text-muted)]">
                在线镜像源未返回适配 MC {version.mcVersion} 的 {tab} 版本，你仍可使用下方按钮离线导入本地安装包。
              </div>
            ) : (
              <div className="flex items-center gap-2">
                <select
                  value={selectedVer}
                  onChange={(e) => setSelectedVer(e.target.value)}
                  className="flex-1 px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[var(--text-primary)]"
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
                  onClick={() => void handleInstallOnline()}
                  className="flex items-center gap-1.5 px-4 py-2 rounded-xl font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-50 shrink-0"
                >
                  {working ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Download className="w-3.5 h-3.5" />
                  )}
                  在线安装
                </button>
              </div>
            )}

            {(tab === "optifine" || tab === "forge" || tab === "neoforge") && (
              <button
                type="button"
                disabled={working}
                onClick={() => void handleInstallLocalJar()}
                className="w-full flex items-center justify-center gap-1.5 py-2 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-dashed border-[var(--border-strong)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
              >
                <FolderUp className="w-3.5 h-3.5 text-sky-500" />
                选择本地 {tab} 安装包 (.jar) 离线附加
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
