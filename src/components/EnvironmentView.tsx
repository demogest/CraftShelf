import {
  CheckCircle2,
  Cpu,
  ExternalLink,
  Eye,
  EyeOff,
  FolderOpen,
  FolderPlus,
  Globe,
  HardDrive,
  KeyRound,
  Loader2,
  MemoryStick,
  Plus,
  Radar,
  RefreshCw,
  Star,
  Trash2,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import { normalizePathForCompare } from "../utils/format";

const LAUNCHER_BADGE: Record<string, { label: string; cls: string }> = {
  pcl2: { label: "PCL2", cls: "bg-sky-500/12 text-sky-700 dark:text-sky-300 border-sky-500/25" },
  hmcl: { label: "HMCL", cls: "bg-indigo-500/12 text-indigo-700 dark:text-indigo-300 border-indigo-500/25" },
  official: { label: "官方", cls: "bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/25" },
  prism: { label: "Prism / MultiMC", cls: "bg-purple-500/12 text-purple-700 dark:text-purple-300 border-purple-500/25" },
  modrinth: { label: "Modrinth", cls: "bg-teal-500/12 text-teal-700 dark:text-teal-300 border-teal-500/25" },
  custom: { label: "自定义", cls: "bg-slate-500/12 text-[var(--text-secondary)] border-[var(--border-subtle)]" },
};

function javaMcHint(major: number): string {
  if (major >= 21) return "适用 MC 1.20.5 – 1.21.x+";
  if (major >= 17) return "适用 MC 1.18 – 1.20.4";
  if (major === 16) return "适用 MC 1.17";
  if (major === 8) return "适用 MC 1.16.5 及更早";
  return "通用 Java 环境";
}

export function EnvironmentView() {
  const config = useAppStore((s) => s.config);
  const systemEnv = useAppStore((s) => s.systemEnv);
  const javaRuntimes = useAppStore((s) => s.javaRuntimes);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const envLoading = useAppStore((s) => s.envLoading);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const setDefaultJava = useAppStore((s) => s.setDefaultJava);
  const addCustomJava = useAppStore((s) => s.addCustomJava);
  const removeCustomJava = useAppStore((s) => s.removeCustomJava);
  const setDownloadMirror = useAppStore((s) => s.setDownloadMirror);
  const setCurseforgeApiKey = useAppStore((s) => s.setCurseforgeApiKey);
  const selectGameRoot = useAppStore((s) => s.selectGameRoot);
  const addGameRoot = useAppStore((s) => s.addGameRoot);
  const removeGameRoot = useAppStore((s) => s.removeGameRoot);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const pushToast = useAppStore((s) => s.pushToast);

  const [cfKeyInput, setCfKeyInput] = useState(config?.curseforgeApiKey ?? "");
  const [showCfKey, setShowCfKey] = useState(false);
  const [savingCfKey, setSavingCfKey] = useState(false);
  const [cfKeyError, setCfKeyError] = useState<string | null>(null);

  useEffect(() => {
    setCfKeyInput(config?.curseforgeApiKey ?? "");
  }, [config?.curseforgeApiKey]);

  const handleAddJava = async () => {
    const picked = await api.pickJavaExe();
    if (picked) {
      await addCustomJava(picked);
    }
  };

  const handleAddRoot = async () => {
    const picked = await api.pickFolder("选择 .minecraft 游戏根目录");
    if (picked) {
      try {
        await addGameRoot("", picked);
      } catch (e) {
        pushToast("error", String(e));
      }
    }
  };

  const memUsedPct =
    systemEnv && systemEnv.totalMemoryMb > 0
      ? Math.round(
          ((systemEnv.totalMemoryMb - systemEnv.availableMemoryMb) / systemEnv.totalMemoryMb) * 100,
        )
      : 0;

  return (
    <div className="flex-1 flex flex-col min-h-0 overflow-hidden">
      {/* Header */}
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-4 flex flex-wrap items-center justify-between gap-4">
        <div className="space-y-1">
          <div className="flex items-center gap-2">
            <Radar className="w-5 h-5 text-emerald-500" />
            <h1 className="text-lg font-bold text-[var(--text-primary)]">运行环境与游戏探测中心</h1>
          </div>
          <p className="text-xs text-[var(--text-secondary)]">
            自动识别本机 Java 运行时、硬件内存建议、已安装的 Minecraft 启动器目录与高速下载镜像源。
          </p>
        </div>

        <button
          type="button"
          onClick={() => void refreshEnvironment()}
          disabled={envLoading}
          className="flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-sm disabled:opacity-50 transition-colors"
        >
          <RefreshCw className={`w-3.5 h-3.5 ${envLoading ? "animate-spin" : ""}`} />
          一键重新探测全部环境
        </button>
      </div>

      {/* Dashboard Body */}
      <div className="flex-1 overflow-y-auto px-6 py-5 space-y-5">
        {/* Top Row: Hardware + Download Mirror */}
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          {/* System Hardware */}
          <div className="rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] p-4 space-y-3">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2 text-xs font-bold text-[var(--text-primary)]">
                <MemoryStick className="w-4 h-4 text-emerald-500" />
                系统硬件与内存建议
              </div>
              {systemEnv && (
                <span className="text-[11px] font-mono text-[var(--text-muted)]">
                  {systemEnv.cpuCores} 线程 · {systemEnv.osArch}
                </span>
              )}
            </div>

            {systemEnv ? (
              <div className="space-y-2.5 text-xs">
                <div className="flex items-center justify-between">
                  <span className="text-[var(--text-secondary)]">物理内存使用</span>
                  <span className="font-mono text-[var(--text-primary)]">
                    可用 {(systemEnv.availableMemoryMb / 1024).toFixed(1)} GB / 总计{" "}
                    {(systemEnv.totalMemoryMb / 1024).toFixed(1)} GB
                  </span>
                </div>
                <div className="h-2 rounded-full bg-[var(--bg-elevated)] overflow-hidden">
                  <div
                    className="h-full bg-gradient-to-r from-emerald-500 to-teal-400 rounded-full"
                    style={{ width: `${Math.min(100, Math.max(5, memUsedPct))}%` }}
                  />
                </div>
                <div className="p-2.5 rounded-xl bg-emerald-500/8 border border-emerald-500/20 text-[11px] text-emerald-600 dark:text-emerald-300">
                  建议分配给 Minecraft 的 JVM 内存：
                  <strong className="font-mono ml-1">
                    {systemEnv.recommendedMinMb} MB ~ {systemEnv.recommendedMaxMb} MB
                  </strong>
                </div>
              </div>
            ) : (
              <div className="text-xs text-[var(--text-muted)]">正在读取系统信息...</div>
            )}
          </div>

          {/* Download Mirror */}
          <div className="rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] p-4 space-y-3">
            <div className="flex items-center gap-2 text-xs font-bold text-[var(--text-primary)]">
              <Globe className="w-4 h-4 text-sky-500" />
              游戏版本与插件下载源
            </div>
            <div className="grid grid-cols-2 gap-2.5 text-xs">
              <button
                type="button"
                onClick={() => void setDownloadMirror("bmclapi")}
                className={`p-3 rounded-xl border text-left space-y-1 transition-all ${
                  (config?.downloadMirror ?? "bmclapi") === "bmclapi"
                    ? "bg-emerald-500/12 border-emerald-500/45"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="font-semibold text-[var(--text-primary)] flex items-center justify-between">
                  <span>BMCLAPI 镜像</span>
                  {(config?.downloadMirror ?? "bmclapi") === "bmclapi" && (
                    <CheckCircle2 className="w-3.5 h-3.5 text-emerald-500" />
                  )}
                </div>
                <p className="text-[11px] text-[var(--text-secondary)]">
                  国内高速直连，支持 MC、Forge、NeoForge、Fabric、Quilt、OptiFine。
                </p>
              </button>

              <button
                type="button"
                onClick={() => void setDownloadMirror("official")}
                className={`p-3 rounded-xl border text-left space-y-1 transition-all ${
                  config?.downloadMirror === "official"
                    ? "bg-emerald-500/12 border-emerald-500/45"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="font-semibold text-[var(--text-primary)] flex items-center justify-between">
                  <span>Mojang 官方源</span>
                  {config?.downloadMirror === "official" && (
                    <CheckCircle2 className="w-3.5 h-3.5 text-emerald-500" />
                  )}
                </div>
                <p className="text-[11px] text-[var(--text-secondary)]">
                  直连官方元数据节点，适合具备良好海外网络环境时使用。
                </p>
              </button>
            </div>

            {/* CurseForge API Key Config */}
            <div className="pt-2.5 border-t border-[var(--border-subtle)] space-y-2 text-xs">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                  <KeyRound className="w-3.5 h-3.5 text-orange-400" />
                  CurseForge API Key（解锁 CurseForge 聚合搜索与下载）
                </span>
                <button
                  type="button"
                  onClick={() =>
                    void api
                      .openExternalUrl("https://console.curseforge.com/")
                      .catch((e) => pushToast("error", `无法打开链接: ${String(e)}`))
                  }
                  className="text-[11px] text-sky-500 hover:underline flex items-center gap-0.5"
                >
                  免费申请
                  <ExternalLink className="w-3 h-3" />
                </button>
              </div>
              <div className="flex items-center gap-2">
                <div className="relative flex-1">
                  <input
                    type={showCfKey ? "text" : "password"}
                    value={cfKeyInput}
                    onChange={(e) => {
                      setCfKeyInput(e.target.value);
                      setCfKeyError(null);
                    }}
                    placeholder={
                      config?.curseforgeApiKey
                        ? "已验证并配置 Key（重新输入可覆盖）"
                        : "粘贴以 $2a$10$ 开头的 60 位 CurseForge Core API Key"
                    }
                    className="w-full pl-3 pr-8 py-1.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[11px] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500"
                  />
                  <button
                    type="button"
                    onClick={() => setShowCfKey((v) => !v)}
                    className="absolute right-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  >
                    {showCfKey ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                  </button>
                </div>
                <button
                  type="button"
                  disabled={savingCfKey}
                  onClick={async () => {
                    setSavingCfKey(true);
                    setCfKeyError(null);
                    const res = await setCurseforgeApiKey(cfKeyInput);
                    setSavingCfKey(false);
                    if (!res.ok) setCfKeyError(res.error ?? "验证失败");
                  }}
                  className="flex items-center gap-1 px-3 py-1.5 rounded-xl bg-emerald-500 hover:bg-emerald-400 text-white font-semibold shrink-0 disabled:opacity-50"
                >
                  {savingCfKey && <Loader2 className="w-3 h-3 animate-spin" />}
                  {savingCfKey ? "验证中..." : "验证保存"}
                </button>
                {config?.curseforgeApiKey && (
                  <button
                    type="button"
                    onClick={() => {
                      setCfKeyInput("");
                      setCfKeyError(null);
                      void setCurseforgeApiKey(null);
                    }}
                    className="px-2.5 py-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-rose-500/15 text-[var(--text-muted)] hover:text-rose-500 shrink-0"
                  >
                    清除
                  </button>
                )}
              </div>
              <p className="text-[11px] text-[var(--text-muted)]">
                须从 <code>console.curseforge.com → API Keys</code> 复制以{" "}
                <code>$2a$10$</code> 开头的 Core API Key（非网页账号的 UUID 上传 Token）。
              </p>
              {cfKeyError && (
                <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-500/30 text-rose-500 dark:text-rose-300 text-[11px] leading-relaxed select-text">
                  {cfKeyError}
                </div>
              )}
            </div>
          </div>
        </div>

        {/* Java Runtimes Section */}
        <section className="rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] overflow-hidden">
          <div className="px-4 py-3.5 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Cpu className="w-4 h-4 text-amber-500" />
              <h2 className="text-sm font-bold text-[var(--text-primary)]">
                Java 运行环境 ({javaRuntimes.length})
              </h2>
            </div>
            <div className="flex items-center gap-2">
              {config?.defaultJavaPath && (
                <button
                  type="button"
                  onClick={() => void setDefaultJava(null)}
                  className="text-xs text-[var(--text-muted)] hover:text-[var(--text-primary)] px-2 py-1"
                >
                  恢复自动选择
                </button>
              )}
              <button
                type="button"
                onClick={() => void handleAddJava()}
                className="flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
              >
                <Plus className="w-3.5 h-3.5 text-emerald-500" />
                手动添加 Java
              </button>
            </div>
          </div>

          {javaRuntimes.length === 0 ? (
            <div className="p-8 text-center text-xs text-[var(--text-muted)]">
              未检测到本机 Java 环境，请安装 Eclipse Adoptium JDK 21 / 17 / 8 或手动添加路径。
            </div>
          ) : (
            <div className="divide-y divide-[var(--border-subtle)]">
              {javaRuntimes.map((rt) => {
                const isDefault =
                  config?.defaultJavaPath != null &&
                  normalizePathForCompare(config.defaultJavaPath) ===
                    normalizePathForCompare(rt.path);
                return (
                  <div
                    key={rt.path}
                    className="px-4 py-3 flex items-center justify-between gap-3 hover:bg-[var(--bg-hover)]/50 transition-colors"
                  >
                    <div className="flex items-center gap-3 min-w-0">
                      <div className="w-11 h-11 rounded-xl bg-amber-500/12 border border-amber-500/25 flex flex-col items-center justify-center shrink-0">
                        <span className="text-[10px] text-amber-500 font-semibold leading-none">
                          JAVA
                        </span>
                        <span className="text-sm font-bold text-amber-600 dark:text-amber-300 leading-tight">
                          {rt.majorVersion}
                        </span>
                      </div>
                      <div className="min-w-0 space-y-0.5">
                        <div className="flex items-center gap-1.5 flex-wrap text-xs">
                          <span className="font-semibold text-[var(--text-primary)]">
                            {rt.vendor} {rt.fullVersion}
                          </span>
                          <span className="px-1.5 py-0.5 rounded text-[10px] bg-[var(--bg-elevated)] text-[var(--text-secondary)]">
                            {rt.isJdk ? "JDK" : "JRE"} · {rt.arch}
                          </span>
                          <span className="px-1.5 py-0.5 rounded text-[10px] bg-sky-500/12 text-sky-700 dark:text-sky-300">
                            {rt.source}
                          </span>
                          <span className="text-[11px] text-emerald-700 dark:text-emerald-400">
                            {javaMcHint(rt.majorVersion)}
                          </span>
                        </div>
                        <div className="font-mono text-[11px] text-[var(--text-muted)] truncate">
                          {rt.path}
                        </div>
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5 shrink-0">
                      <button
                        type="button"
                        onClick={() => void setDefaultJava(isDefault ? null : rt.path)}
                        className={`flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs font-medium border transition-colors ${
                          isDefault
                            ? "bg-emerald-500 text-white border-emerald-500"
                            : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                        }`}
                      >
                        <Star className={`w-3 h-3 ${isDefault ? "fill-current" : ""}`} />
                        {isDefault ? "默认" : "设为默认"}
                      </button>
                      {rt.source === "手动添加" && (
                        <button
                          type="button"
                          onClick={() => void removeCustomJava(rt.path)}
                          className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-rose-500 hover:bg-rose-500/10"
                        >
                          <Trash2 className="w-3.5 h-3.5" />
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {/* Game Roots & Launchers Section */}
        <section className="rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] overflow-hidden">
          <div className="px-4 py-3.5 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <HardDrive className="w-4 h-4 text-emerald-500" />
              <h2 className="text-sm font-bold text-[var(--text-primary)]">
                已识别的 Minecraft 游戏根目录 ({gameRoots.length})
              </h2>
            </div>
            <button
              type="button"
              onClick={() => void handleAddRoot()}
              className="flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
            >
              <FolderPlus className="w-3.5 h-3.5 text-emerald-500" />
              添加 .minecraft 目录
            </button>
          </div>

          {gameRoots.length === 0 ? (
            <div className="p-8 text-center text-xs text-[var(--text-muted)]">
              暂未自动发现本机 .minecraft 目录，可点击右上角手动添加。
            </div>
          ) : (
            <div className="divide-y divide-[var(--border-subtle)]">
              {gameRoots.map((root) => {
                const isActive = config?.activeGameRootId === root.id;
                const badge = LAUNCHER_BADGE[root.launcherType] ?? LAUNCHER_BADGE.custom;

                return (
                  <div
                    key={root.id}
                    className="px-4 py-3 flex items-center justify-between gap-3 hover:bg-[var(--bg-hover)]/50 transition-colors"
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="flex items-center gap-2 flex-wrap text-xs">
                        <FolderOpen className="w-4 h-4 text-emerald-500 shrink-0" />
                        <span className="font-semibold text-[var(--text-primary)]">
                          {root.name}
                        </span>
                        <span className={`px-1.5 py-0.5 rounded text-[10px] border ${badge.cls}`}>
                          {badge.label}
                        </span>
                        <span className="text-[11px] text-[var(--text-muted)]">
                          {root.versionCount} 个已安装版本
                        </span>
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)] truncate pl-6">
                        {root.path}
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5 shrink-0">
                      <button
                        type="button"
                        onClick={async () => {
                          await selectGameRoot(root.id);
                          setActiveView("versions");
                        }}
                        className={`px-3 py-1.5 rounded-lg text-xs font-medium border transition-colors ${
                          isActive
                            ? "bg-emerald-500 text-white border-emerald-500"
                            : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-primary)] hover:border-emerald-500/50"
                        }`}
                      >
                        {isActive ? "管理版本" : "切换并管理"}
                      </button>
                      <button
                        type="button"
                        title="在资源管理器打开"
                        onClick={() =>
                          void api
                            .openFolderInExplorer(root.path)
                            .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                        }
                        className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                      >
                        <ExternalLink className="w-3.5 h-3.5" />
                      </button>
                      {!root.autoDetected && (
                        <button
                          type="button"
                          title="移除此记录"
                          onClick={() => void removeGameRoot(root.id)}
                          className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-rose-500 hover:bg-rose-500/10"
                        >
                          <Trash2 className="w-3.5 h-3.5" />
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
