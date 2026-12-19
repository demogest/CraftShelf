import { Download, FolderOpen, Loader2, Search, Sparkles, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { RemoteAddonsBundle, RemoteMcVersion } from "../../types";
import { joinPath } from "../../utils/format";

interface InstallVersionModalProps {
  rootPath: string;
  onClose: () => void;
}

type LoaderChoice = "none" | "fabric" | "neoforge" | "forge" | "quilt";

export function InstallVersionModal({ rootPath, onClose }: InstallVersionModalProps) {
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const refreshAll = useAppStore((s) => s.refreshAll);
  const addGameRoot = useAppStore((s) => s.addGameRoot);

  const [targetRoot, setTargetRoot] = useState(rootPath);
  const [mcVersions, setMcVersions] = useState<RemoteMcVersion[]>([]);
  const [loadingMc, setLoadingMc] = useState(true);
  const [mcTypeFilter, setMcTypeFilter] = useState<"release" | "snapshot" | "all">("release");
  const [mcSearch, setMcSearch] = useState("");
  const [selectedMc, setSelectedMc] = useState<string>("");

  const [addons, setAddons] = useState<RemoteAddonsBundle | null>(null);
  const [loadingAddons, setLoadingAddons] = useState(false);

  const [loaderKind, setLoaderKind] = useState<LoaderChoice>("none");
  const [loaderVersion, setLoaderVersion] = useState("");
  const [optifineVersion, setOptifineVersion] = useState("");
  const [versionName, setVersionName] = useState("");
  const [isCustomName, setIsCustomName] = useState(false);
  const [isolated, setIsolated] = useState(true);
  const [createPreset, setCreatePreset] = useState(true);
  const [installing, setInstalling] = useState(false);

  useEscapeKey(onClose, installing);

  useEffect(() => {
    let cancelled = false;
    setLoadingMc(true);
    api
      .fetchRemoteMcVersions()
      .then((list) => {
        if (cancelled) return;
        setMcVersions(list);
        const latestRel = list.find((v) => v.versionType === "release")?.id ?? list[0]?.id ?? "";
        setSelectedMc(latestRel);
      })
      .catch((e) => {
        if (!cancelled) pushToast("error", `拉取在线版本清单失败: ${String(e)}`);
      })
      .finally(() => {
        if (!cancelled) setLoadingMc(false);
      });
    return () => {
      cancelled = true;
    };
  }, [pushToast]);

  useEffect(() => {
    if (!selectedMc) return;
    let cancelled = false;
    setLoadingAddons(true);
    setAddons(null);
    setLoaderKind("none");
    setLoaderVersion("");
    setOptifineVersion("");
    api
      .fetchRemoteAddons(selectedMc)
      .then((res) => {
        if (!cancelled) setAddons(res);
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setLoadingAddons(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedMc]);

  // Auto-generate friendly version name when selections change (unless user customized it)
  useEffect(() => {
    if (!selectedMc || isCustomName) return;
    const parts = [selectedMc];
    if (loaderKind !== "none") {
      const label =
        loaderKind === "fabric"
          ? "Fabric"
          : loaderKind === "neoforge"
            ? "NeoForge"
            : loaderKind === "forge"
              ? "Forge"
              : "Quilt";
      parts.push(label);
    }
    if (optifineVersion) {
      parts.push("OptiFine");
    }
    setVersionName(parts.join("-"));
  }, [selectedMc, loaderKind, optifineVersion, isCustomName]);

  const filteredMc = useMemo(() => {
    const q = mcSearch.trim().toLowerCase();
    return mcVersions
      .filter((v) => {
        if (mcTypeFilter === "release" && v.versionType !== "release") return false;
        if (mcTypeFilter === "snapshot" && v.versionType !== "snapshot") return false;
        if (!q) return true;
        return v.id.toLowerCase().includes(q);
      })
      .slice(0, 60);
  }, [mcVersions, mcTypeFilter, mcSearch]);

  const currentLoaderList = useMemo(() => {
    if (!addons || loaderKind === "none") return [];
    return addons[loaderKind] ?? [];
  }, [addons, loaderKind]);

  const handleSelectLoaderKind = (kind: LoaderChoice) => {
    setLoaderKind(kind);
    if (kind === "none" || !addons) {
      setLoaderVersion("");
    } else {
      const list = addons[kind] ?? [];
      setLoaderVersion(list[0]?.version ?? "");
    }
  };

  const handlePickTargetRoot = async () => {
    const picked = await api.pickFolder("选择游戏安装目录（.minecraft 根目录，可放 D:/E: 盘）");
    if (picked) {
      try {
        await addGameRoot("", picked);
        setTargetRoot(picked);
      } catch (e) {
        pushToast("error", `切换安装目录失败: ${String(e)}`);
      }
    }
  };

  const handleUsePortableRoot = async () => {
    try {
      const exeDir = await api.getExeDir();
      const portableMc = joinPath(exeDir, ".minecraft");
      await addGameRoot("当前程序目录 (.minecraft)", portableMc);
      setTargetRoot(portableMc);
    } catch (e) {
      pushToast("error", `创建便携安装目录失败: ${String(e)}`);
    }
  };

  const handleInstall = async () => {
    if (!selectedMc || !versionName.trim()) return;
    setInstalling(true);
    try {
      const res = await api.installGameVersion({
        rootPath: targetRoot,
        versionName: versionName.trim(),
        mcVersion: selectedMc,
        loaderKind: loaderKind === "none" ? null : loaderKind,
        loaderVersion: loaderKind === "none" ? null : loaderVersion || null,
        optifineVersion: optifineVersion || null,
        isolated,
        createPreset,
      });
      setProgress(null);
      await refreshEnvironment();
      if (res.createdPresetId) {
        await refreshAll(res.createdPresetId);
      }
      pushToast(
        "success",
        `版本「${res.versionId}」安装完成（耗时 ${(res.elapsedMs / 1000).toFixed(1)}s）`,
      );
      if (res.notes && res.notes.length > 0) {
        pushToast("info", res.notes.join("；"));
      }
      onClose();
    } catch (e) {
      setProgress(null);
      pushToast("error", `安装失败: ${String(e)}`);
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
      <div className="w-full max-w-2xl max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2">
          <div className="min-w-0">
            <h2 className="text-sm font-bold text-[var(--text-primary)]">
              安装新 Minecraft 游戏版本（含加载器与 OptiFine）
            </h2>
            <div className="flex items-center gap-2 mt-1 flex-wrap">
              <span className="text-[11px] text-[var(--text-muted)] font-mono truncate max-w-sm">
                安装位置：{targetRoot}
              </span>
              <button
                type="button"
                onClick={() => void handlePickTargetRoot()}
                className="text-[11px] text-sky-600 dark:text-sky-400 hover:underline flex items-center gap-0.5 shrink-0"
              >
                <FolderOpen className="w-3 h-3" />
                换到其他盘
              </button>
              <button
                type="button"
                onClick={() => void handleUsePortableRoot()}
                className="text-[11px] text-emerald-600 dark:text-emerald-400 hover:underline shrink-0"
              >
                放当前程序目录
              </button>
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

        <div className="flex-1 min-h-0 overflow-y-auto p-5 grid grid-cols-1 md:grid-cols-12 gap-5 text-xs">
          {/* Left 5 cols: MC Version Picker */}
          <div className="md:col-span-5 space-y-2.5 flex flex-col">
            <div className="flex items-center justify-between">
              <span className="font-semibold text-[var(--text-primary)]">1. 选择 MC 版本</span>
              <div className="flex items-center gap-1 text-[11px]">
                {(
                  [
                    ["release", "正式"],
                    ["snapshot", "快照"],
                    ["all", "全部"],
                  ] as const
                ).map(([t, label]) => (
                  <button
                    key={t}
                    type="button"
                    onClick={() => setMcTypeFilter(t)}
                    className={`px-2 py-0.5 rounded-md ${
                      mcTypeFilter === t
                        ? "bg-emerald-500 text-white"
                        : "bg-[var(--bg-elevated)] text-[var(--text-muted)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <div className="relative">
              <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2" />
              <input
                type="text"
                value={mcSearch}
                onChange={(e) => setMcSearch(e.target.value)}
                placeholder="筛选如 1.21.1 / 1.20.1 / 1.12.2"
                className="w-full pl-8 pr-2.5 py-1.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-mono focus:outline-none focus:border-emerald-500"
              />
            </div>

            <div className="flex-1 min-h-[240px] max-h-[300px] overflow-y-auto rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] divide-y divide-[var(--border-subtle)]">
              {loadingMc ? (
                <div className="py-12 flex flex-col items-center gap-2 text-[var(--text-muted)]">
                  <Loader2 className="w-5 h-5 animate-spin text-emerald-500" />
                  <span>正在拉取版本列表...</span>
                </div>
              ) : (
                filteredMc.map((v) => (
                  <button
                    key={v.id}
                    type="button"
                    onClick={() => setSelectedMc(v.id)}
                    className={`w-full px-3 py-2 flex items-center justify-between text-left transition-colors ${
                      selectedMc === v.id
                        ? "bg-emerald-500/15 text-emerald-500 font-semibold"
                        : "text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                    }`}
                  >
                    <span className="font-mono">{v.id}</span>
                    <span className="text-[10px] text-[var(--text-muted)]">
                      {v.versionType === "release" ? "正式版" : v.versionType}
                    </span>
                  </button>
                ))
              )}
            </div>
          </div>

          {/* Right 7 cols: Loader, OptiFine, and Options */}
          <div className="md:col-span-7 space-y-4">
            <div className="space-y-2">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-[var(--text-primary)]">
                  2. 叠加模组加载器（可选）
                </span>
                {loadingAddons && (
                  <span className="flex items-center gap-1 text-[11px] text-emerald-500">
                    <Loader2 className="w-3 h-3 animate-spin" />
                    查询可用版本...
                  </span>
                )}
              </div>

              <div className="grid grid-cols-5 gap-1.5">
                {(
                  [
                    ["none", "无", true],
                    ["fabric", "Fabric", (addons?.fabric.length ?? 0) > 0],
                    ["neoforge", "NeoForge", (addons?.neoforge.length ?? 0) > 0],
                    ["forge", "Forge", (addons?.forge.length ?? 0) > 0],
                    ["quilt", "Quilt", (addons?.quilt.length ?? 0) > 0],
                  ] as [LoaderChoice, string, boolean][]
                ).map(([k, label, available]) => (
                  <button
                    key={k}
                    type="button"
                    disabled={!available && k !== "none"}
                    onClick={() => handleSelectLoaderKind(k)}
                    className={`py-1.5 rounded-xl font-medium border transition-colors disabled:opacity-35 disabled:cursor-not-allowed ${
                      loaderKind === k
                        ? "bg-emerald-500 text-white border-emerald-500"
                        : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>

              {loaderKind !== "none" && currentLoaderList.length > 0 && (
                <select
                  value={loaderVersion}
                  onChange={(e) => setLoaderVersion(e.target.value)}
                  className="w-full px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[var(--text-primary)]"
                >
                  {currentLoaderList.map((opt) => (
                    <option key={opt.rawId} value={opt.version}>
                      {opt.version} {opt.recommended ? "（推荐）" : ""}
                    </option>
                  ))}
                </select>
              )}
            </div>

            {/* OptiFine */}
            <div className="space-y-2">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1">
                  <Sparkles className="w-3.5 h-3.5 text-emerald-500" />
                  3. 附加 OptiFine 高清修复（可选）
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">
                  {addons ? `${addons.optifine.length} 个可用` : ""}
                </span>
              </div>
              <select
                value={optifineVersion}
                onChange={(e) => setOptifineVersion(e.target.value)}
                disabled={!addons || addons.optifine.length === 0}
                className="w-full px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[var(--text-primary)] disabled:opacity-45"
              >
                <option value="">
                  {!addons
                    ? "请先选择 MC 版本"
                    : addons.optifine.length === 0
                      ? "该 MC 版本暂无可用 OptiFine"
                      : "不安装 OptiFine"}
                </option>
                {addons?.optifine.map((opt) => (
                  <option key={opt.rawId} value={opt.version}>
                    OptiFine {opt.version} {opt.recommended ? "（最新）" : ""}
                  </option>
                ))}
              </select>
              {optifineVersion && (
                <p className="text-[11px] text-emerald-600 dark:text-emerald-300">
                  {loaderKind === "forge" || loaderKind === "neoforge"
                    ? "检测到 Forge/NeoForge：将自动以 mods/ 插件形式安装 OptiFine 以获得最佳兼容性。"
                    : "将作为独立优化补丁集成至版本配置，兼容 PCL2 / HMCL / 官方启动器。"}
                </p>
              )}
            </div>

            {/* Custom Name & Toggles */}
            <div className="space-y-2 pt-2 border-t border-[var(--border-subtle)]">
              <label className="font-semibold text-[var(--text-primary)]">4. 版本名称与联动设置</label>
              <input
                type="text"
                value={versionName}
                onChange={(e) => {
                  const val = e.target.value;
                  setVersionName(val);
                  setIsCustomName(val.trim().length > 0);
                }}
                placeholder="自定义版本文件夹名称"
                className="w-full px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-mono focus:outline-none focus:border-emerald-500"
              />
              <label className="flex items-center gap-2 pt-1 cursor-pointer text-[var(--text-secondary)]">
                <input
                  type="checkbox"
                  checked={isolated}
                  onChange={(e) => setIsolated(e.target.checked)}
                  className="accent-emerald-500"
                />
                开启版本隔离（在该版本目录下创建独立 mods 文件夹）
              </label>
              <label className="flex items-center gap-2 cursor-pointer text-[var(--text-secondary)]">
                <input
                  type="checkbox"
                  checked={createPreset}
                  onChange={(e) => setCreatePreset(e.target.checked)}
                  className="accent-emerald-500"
                />
                安装完成后自动创建并绑定对应的 CraftShelf Mod 预设
              </label>
            </div>
          </div>
        </div>

        <div className="shrink-0 px-5 py-3.5 border-t border-[var(--border-subtle)] flex items-center justify-end gap-2 bg-[var(--bg-elevated)]">
          <button
            type="button"
            onClick={onClose}
            className="px-3.5 py-2 rounded-xl text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
          >
            取消
          </button>
          <button
            type="button"
            disabled={installing || !selectedMc || !versionName.trim()}
            onClick={() => void handleInstall()}
            className="flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-50 transition-colors"
          >
            {installing ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <Download className="w-3.5 h-3.5" />
            )}
            {installing ? "正在下载安装..." : "开始安装"}
          </button>
        </div>
      </div>
    </div>
  );
}
