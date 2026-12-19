import {
  AlertCircle,
  Check,
  CheckCircle2,
  Cpu,
  Download,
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
  RotateCcw,
  Star,
  Trash2,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../api/tauri";
import {
  getJavaMcHint,
  isManagedJavaRuntime,
  JAVA_STORAGE_CONFIG,
  resolveDefaultJavaInstallRoot,
  resolveEffectiveJavaInstallRoot,
} from "../config/java";
import { useAppStore } from "../store/useAppStore";
import { normalizePathForCompare } from "../utils/format";
import { Tooltip } from "./ui/Tooltip";

/** Consistent header bar for every dashboard card on this page. */
function CardHeader({
  icon,
  title,
  meta,
  actions,
}: {
  icon: React.ReactNode;
  title: React.ReactNode;
  meta?: React.ReactNode;
  actions?: React.ReactNode;
}) {
  return (
    <div className="min-h-[52px] px-4 py-2.5 border-b border-[var(--border-subtle)] flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
      <div className="flex items-center gap-2 min-w-0">
        {icon}
        <h2 className="text-sm font-semibold text-[var(--text-primary)] truncate">{title}</h2>
        {meta}
      </div>
      {actions && <div className="flex items-center gap-1.5 shrink-0">{actions}</div>}
    </div>
  );
}

const LAUNCHER_BADGE: Record<string, { label: string; cls: string }> = {
  pcl2: { label: "PCL2", cls: "bg-sky-500/12 text-sky-700 dark:text-sky-300 border-sky-500/25" },
  hmcl: { label: "HMCL", cls: "bg-indigo-500/12 text-indigo-700 dark:text-indigo-300 border-indigo-500/25" },
  official: { label: "官方", cls: "bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/25" },
  prism: { label: "Prism / MultiMC", cls: "bg-purple-500/12 text-purple-700 dark:text-purple-300 border-purple-500/25" },
  modrinth: { label: "Modrinth", cls: "bg-teal-500/12 text-teal-700 dark:text-teal-300 border-teal-500/25" },
  custom: { label: "自定义", cls: "bg-slate-500/12 text-[var(--text-secondary)] border-[var(--border-subtle)]" },
};

export function EnvironmentView() {
  const config = useAppStore((s) => s.config);
  const systemEnv = useAppStore((s) => s.systemEnv);
  const javaRuntimes = useAppStore((s) => s.javaRuntimes);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const envLoading = useAppStore((s) => s.envLoading);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const setDefaultJava = useAppStore((s) => s.setDefaultJava);
  const setJavaInstallDir = useAppStore((s) => s.setJavaInstallDir);
  const addCustomJava = useAppStore((s) => s.addCustomJava);
  const removeCustomJava = useAppStore((s) => s.removeCustomJava);
  const uninstallManagedJava = useAppStore((s) => s.uninstallManagedJava);
  const openInstallJavaModal = useAppStore((s) => s.openInstallJavaModal);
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
  const [uninstallingPath, setUninstallingPath] = useState<string | null>(null);
  const [busyUninstallPath, setBusyUninstallPath] = useState<string | null>(null);

  useEffect(() => {
    setCfKeyInput(config?.curseforgeApiKey ?? "");
  }, [config?.curseforgeApiKey]);

  const handleAddJava = async () => {
    const picked = await api.pickJavaExe();
    if (picked) {
      await addCustomJava(picked);
    }
  };

  const handlePickJavaInstallDir = async () => {
    const picked = await api.pickFolder("选择默认 Java 托管安装目录");
    if (picked) {
      await setJavaInstallDir(picked);
    }
  };

  const defaultJavaRoot = resolveDefaultJavaInstallRoot(config);
  const effectiveJavaRoot = resolveEffectiveJavaInstallRoot(config);
  const isCustomJavaRoot =
    Boolean(config?.javaInstallDir) &&
    Boolean(defaultJavaRoot) &&
    normalizePathForCompare(effectiveJavaRoot) !== normalizePathForCompare(defaultJavaRoot);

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
      <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-4 flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
        <div className="min-w-0 flex items-center gap-3">
          <div className="w-10 h-10 rounded-xl bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
            <Radar className="w-5 h-5" />
          </div>
          <div className="min-w-0 space-y-1">
            <h1 className="text-lg font-bold tracking-tight leading-6 text-[var(--text-primary)]">运行环境与游戏探测中心</h1>
            <p className="text-xs text-[var(--text-secondary)] leading-relaxed">
              自动识别本机 Java 运行时、硬件内存建议、已安装的 Minecraft 启动器目录与高速下载镜像源。
            </p>
          </div>
        </div>

        <button
          type="button"
          onClick={() => void refreshEnvironment()}
          disabled={envLoading}
          className="btn btn-primary"
        >
          <RefreshCw className={envLoading ? "animate-spin" : ""} />
          {envLoading ? "正在探测..." : "一键重新探测全部环境"}
        </button>
      </div>

      {/* Dashboard Body */}
      <div className="flex-1 overflow-y-auto px-6 py-5 space-y-4" aria-busy={envLoading}>
        {/* Top Row: Hardware + Download Mirror */}
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 items-start">
          {/* System Hardware */}
          <section className="card overflow-hidden">
            <CardHeader
              icon={<MemoryStick className="w-4 h-4 text-emerald-500 shrink-0" />}
              title="系统硬件与内存建议"
              actions={
                systemEnv && (
                  <span className="badge font-mono font-medium">
                    {systemEnv.cpuCores} 线程 · {systemEnv.osArch}
                  </span>
                )
              }
            />

            <div className="p-4">
            {systemEnv ? (
              <div className="space-y-3 text-xs">
                <div className="flex items-baseline justify-between gap-2 flex-wrap">
                  <span className="text-[var(--text-secondary)]">
                    物理内存使用
                    <span className="ml-1.5 font-semibold tabular-nums text-[var(--text-primary)]">{memUsedPct}%</span>
                  </span>
                  <span className="font-mono tabular-nums text-[11px] text-[var(--text-muted)]">
                    可用 <span className="text-[var(--text-primary)]">{(systemEnv.availableMemoryMb / 1024).toFixed(1)} GB</span> / 总计{" "}
                    {(systemEnv.totalMemoryMb / 1024).toFixed(1)} GB
                  </span>
                </div>
                <div
                  className="h-2 rounded-full bg-[var(--bg-elevated)] overflow-hidden"
                  role="progressbar"
                  aria-label="物理内存使用率"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={memUsedPct}
                >
                  <div
                    className={`h-full rounded-full bg-gradient-to-r transition-[width] duration-500 ${
                      memUsedPct >= 90
                        ? "from-rose-500 to-orange-400"
                        : memUsedPct >= 75
                          ? "from-amber-500 to-yellow-400"
                          : "from-emerald-500 to-teal-400"
                    }`}
                    style={{ width: `${Math.min(100, Math.max(5, memUsedPct))}%` }}
                  />
                </div>
                <div className="callout callout-success text-[11px]">
                  <CheckCircle2 />
                  <span>
                    建议分配给 Minecraft 的 JVM 内存：
                    <strong className="font-mono ml-1 text-[var(--accent-text)]">
                      {systemEnv.recommendedMinMb} MB ~ {systemEnv.recommendedMaxMb} MB
                    </strong>
                  </span>
                </div>
              </div>
            ) : (
              <div className="space-y-3" aria-hidden>
                <div className="flex justify-between">
                  <div className="skeleton h-3.5 w-24" />
                  <div className="skeleton h-3.5 w-40" />
                </div>
                <div className="skeleton h-2 w-full rounded-full" />
                <div className="skeleton h-9 w-full rounded-xl" />
                <span className="sr-only">正在读取系统信息...</span>
              </div>
            )}
            </div>
          </section>

          {/* Download Mirror */}
          <section className="card overflow-hidden">
            <CardHeader
              icon={<Globe className="w-4 h-4 text-sky-500 shrink-0" />}
              title="游戏版本与插件下载源"
            />
            <div className="p-4 space-y-4">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 text-xs" role="group" aria-label="下载源">
              {(
                [
                  {
                    key: "bmclapi",
                    title: "BMCLAPI 镜像",
                    tag: "推荐",
                    desc: "国内高速直连，支持 MC、Forge、NeoForge、Fabric、Quilt、OptiFine。",
                    active: (config?.downloadMirror ?? "bmclapi") === "bmclapi",
                    onSelect: () => void setDownloadMirror("bmclapi"),
                  },
                  {
                    key: "official",
                    title: "Mojang 官方源",
                    tag: null,
                    desc: "直连官方元数据节点，适合具备良好海外网络环境时使用。",
                    active: config?.downloadMirror === "official",
                    onSelect: () => void setDownloadMirror("official"),
                  },
                ] as const
              ).map((m) => (
                <button
                  key={m.key}
                  type="button"
                  onClick={m.onSelect}
                  aria-pressed={m.active}
                  className={`p-3 rounded-xl border text-left flex flex-col gap-1 transition-colors ${
                    m.active
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)] shadow-[inset_0_0_0_1px_var(--accent-border)]"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)] hover:bg-[var(--bg-hover)]"
                  }`}
                >
                  <div className="font-semibold text-[var(--text-primary)] flex items-center justify-between gap-2">
                    <span className="flex items-center gap-1.5">
                      {m.title}
                      {m.tag && <span className="badge badge-accent">{m.tag}</span>}
                    </span>
                    <span
                      aria-hidden
                      className={`w-4 h-4 rounded-full border flex items-center justify-center shrink-0 ${
                        m.active ? "border-[var(--accent)] bg-[var(--accent)] text-white" : "border-[var(--border-strong)]"
                      }`}
                    >
                      {m.active && <Check className="w-3 h-3" strokeWidth={3} />}
                    </span>
                  </div>
                  <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">{m.desc}</p>
                </button>
              ))}
            </div>

            {/* CurseForge API Key Config */}
            <div className="pt-4 border-t border-[var(--border-subtle)] space-y-2 text-xs">
              <div className="flex items-center justify-between gap-2 flex-wrap">
                <div className="min-w-0">
                  <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                    <KeyRound className="w-3.5 h-3.5 text-orange-500 shrink-0" />
                    CurseForge API Key
                    {config?.curseforgeApiKey ? (
                      <span className="badge badge-accent">已配置</span>
                    ) : (
                      <span className="badge">未配置</span>
                    )}
                  </span>
                  <p className="mt-0.5 text-[11px] text-[var(--text-muted)]">解锁 CurseForge 聚合搜索与下载</p>
                </div>
                <button
                  type="button"
                  onClick={() =>
                    void api
                      .openExternalUrl("https://console.curseforge.com/")
                      .catch((e) => pushToast("error", `无法打开链接: ${String(e)}`))
                  }
                  className="btn btn-sm btn-ghost text-sky-600 dark:text-sky-400"
                >
                  免费申请
                  <ExternalLink />
                </button>
              </div>
              <div className="flex items-center gap-2 flex-wrap">
                <div className="relative flex-1 min-w-[200px]">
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
                    aria-label="CurseForge API Key"
                    aria-invalid={cfKeyError ? true : undefined}
                    className="input h-8 pr-9 font-mono text-[11px]"
                  />
                  <Tooltip content={showCfKey ? "隐藏密钥" : "明文查看"}>
                    <button
                      type="button"
                      onClick={() => setShowCfKey((v) => !v)}
                      aria-label={showCfKey ? "隐藏密钥" : "明文查看"}
                      className="btn-icon btn-icon-sm absolute right-1.5 top-1/2 -translate-y-1/2"
                    >
                      {showCfKey ? <EyeOff /> : <Eye />}
                    </button>
                  </Tooltip>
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
                  className="btn btn-primary"
                >
                  {savingCfKey && <Loader2 className="animate-spin" />}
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
                    className="btn btn-danger-soft"
                  >
                    清除
                  </button>
                )}
              </div>
              <p className="text-[11px] leading-relaxed text-[var(--text-muted)]">
                须从 <code>console.curseforge.com → API Keys</code> 复制以{" "}
                <code>$2a$10$</code> 开头的 Core API Key（非网页账号的 UUID 上传 Token）。
              </p>
              {cfKeyError && (
                <div role="alert" className="callout callout-danger text-[11px] leading-relaxed select-text">
                  <AlertCircle />
                  <span className="min-w-0 break-words">{cfKeyError}</span>
                </div>
              )}
            </div>
            </div>
          </section>
        </div>

        {/* Java Runtimes Section */}
        <section className="card overflow-hidden">
          <CardHeader
            icon={<Cpu className="w-4 h-4 text-amber-500 shrink-0" />}
            title="Java 运行环境"
            meta={<span className="badge tabular-nums">{javaRuntimes.length}</span>}
            actions={
              <>
              {config?.defaultJavaPath && (
                <Tooltip content="取消手动指定的默认 Java，启动时按游戏版本自动匹配">
                  <button
                    type="button"
                    onClick={() => void setDefaultJava(null)}
                    className="btn btn-ghost"
                  >
                    恢复自动选择
                  </button>
                </Tooltip>
              )}
              <button
                type="button"
                onClick={() => void handleAddJava()}
                className="btn btn-secondary"
              >
                <Plus className="text-emerald-500" />
                手动添加 Java
              </button>
              <button
                type="button"
                onClick={() => openInstallJavaModal(null)}
                className="btn btn-primary"
              >
                <Download />
                在线安装 Java
              </button>
              </>
            }
          />

          {/* Default Managed Java Install Root Bar */}
          {effectiveJavaRoot && (
            <div className="px-4 py-2 border-b border-[var(--border-subtle)] bg-[var(--bg-app)]/60 flex flex-wrap items-center justify-between gap-2 text-[11px]">
              <div className="flex items-center gap-2 min-w-0">
                <FolderOpen className="w-3.5 h-3.5 text-[var(--accent)] shrink-0" />
                <span className="text-[var(--text-secondary)] shrink-0">托管安装目录：</span>
                <span className={`badge shrink-0 ${isCustomJavaRoot ? "badge-info" : "badge-accent"}`}>
                  {isCustomJavaRoot ? "自定义" : "默认数据目录"}
                </span>
                <Tooltip content={effectiveJavaRoot}>
                  <span className="font-mono text-[var(--text-muted)] truncate select-text">
                    {effectiveJavaRoot}
                  </span>
                </Tooltip>
              </div>
              <div className="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  onClick={() => void handlePickJavaInstallDir()}
                  className="btn btn-sm btn-ghost text-[var(--accent-text)]"
                >
                  更改目录
                </button>
                <Tooltip content="在资源管理器打开托管目录">
                  <button
                    type="button"
                    aria-label="在资源管理器打开托管目录"
                    onClick={() =>
                      void api
                        .openFolderInExplorer(effectiveJavaRoot)
                        .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                    }
                    className="btn-icon btn-icon-sm"
                  >
                    <ExternalLink className="!w-3 !h-3" />
                  </button>
                </Tooltip>
                {isCustomJavaRoot && (
                  <Tooltip content="恢复使用 CraftShelf 数据目录下的 runtimes 文件夹">
                    <button
                      type="button"
                      onClick={() => void setJavaInstallDir(null)}
                      className="btn btn-sm btn-ghost"
                    >
                      <RotateCcw />
                      恢复默认
                    </button>
                  </Tooltip>
                )}
              </div>
            </div>
          )}

          {javaRuntimes.length === 0 ? (
            envLoading ? (
              <div className="divide-y divide-[var(--border-subtle)]" aria-hidden>
                {[0, 1].map((i) => (
                  <div key={i} className="px-4 py-3 flex items-center gap-3">
                    <div className="skeleton w-11 h-11 rounded-xl shrink-0" />
                    <div className="flex-1 space-y-2">
                      <div className="skeleton h-3.5 w-1/3" />
                      <div className="skeleton h-3 w-2/3" />
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <div className="empty-state">
                <div className="empty-state-icon text-amber-500">
                  <Cpu />
                </div>
                <p className="empty-state-title">未检测到本机 Java 环境</p>
                <p className="max-w-md">
                  可直接一键在线安装 Eclipse Temurin 绿色版 Java 21 / 17 / 8，或手动指定已有 java.exe 路径。
                </p>
                <div className="mt-1 flex flex-wrap items-center justify-center gap-2">
                  <button
                    type="button"
                    onClick={() => openInstallJavaModal(JAVA_STORAGE_CONFIG.defaultRecommendedMajor)}
                    className="btn btn-primary"
                  >
                    <Download />
                    一键在线安装 Java
                  </button>
                  <button type="button" onClick={() => void handleAddJava()} className="btn btn-secondary">
                    <Plus className="text-emerald-500" />
                    手动添加 Java
                  </button>
                </div>
              </div>
            )
          ) : (
            <div className="divide-y divide-[var(--border-subtle)]">
              {javaRuntimes.map((rt) => {
                const isDefault =
                  config?.defaultJavaPath != null &&
                  normalizePathForCompare(config.defaultJavaPath) ===
                    normalizePathForCompare(rt.path);
                const isManaged = isManagedJavaRuntime(rt);
                const isConfirmingUninstall = uninstallingPath === rt.path;
                const isBusyUninstall = busyUninstallPath === rt.path;
                const openTargetDir = rt.installDir ?? rt.path;

                return (
                  <div
                    key={rt.path}
                    className={`px-4 py-3 flex items-center justify-between gap-3 transition-colors ${
                      isDefault ? "bg-[var(--accent-soft)]" : "hover:bg-[var(--bg-hover)]/50"
                    }`}
                  >
                    <div className="flex items-center gap-3 min-w-0">
                      <div className="w-11 h-11 rounded-xl bg-amber-500/12 border border-amber-500/25 flex flex-col items-center justify-center shrink-0">
                        <span className="text-[9px] tracking-wider text-amber-600 dark:text-amber-400 font-semibold leading-none">
                          JAVA
                        </span>
                        <span className="text-sm font-bold text-amber-700 dark:text-amber-300 leading-tight tabular-nums">
                          {rt.majorVersion}
                        </span>
                      </div>
                      <div className="min-w-0 space-y-1">
                        <div className="flex items-center gap-1.5 flex-wrap text-xs">
                          <span className="font-semibold text-[var(--text-primary)]">
                            {rt.vendor} {rt.fullVersion}
                          </span>
                          <span className="badge font-medium">
                            {rt.isJdk ? "JDK" : "JRE"} · {rt.arch}
                          </span>
                          <span
                            className={`badge font-medium ${isManaged ? "badge-accent" : "badge-info"}`}
                          >
                            {rt.source}
                          </span>
                          <span className="text-[11px] text-[var(--accent-text)]">
                            {getJavaMcHint(rt.majorVersion)}
                          </span>
                        </div>
                        <Tooltip content={rt.path}>
                          <div className="font-mono text-[11px] text-[var(--text-muted)] truncate select-text">
                            {rt.path}
                          </div>
                        </Tooltip>
                      </div>
                    </div>

                    <div className="flex items-center gap-1 shrink-0">
                      <Tooltip content={isDefault ? "当前默认 Java，点击取消并恢复自动选择" : "启动游戏时优先使用此 Java"}>
                        <button
                          type="button"
                          onClick={() => void setDefaultJava(isDefault ? null : rt.path)}
                          aria-pressed={isDefault}
                          className={`btn btn-sm ${isDefault ? "btn-primary" : "btn-secondary"}`}
                        >
                          <Star className={`!w-3 !h-3 ${isDefault ? "fill-current" : ""}`} />
                          {isDefault ? "默认" : "设为默认"}
                        </button>
                      </Tooltip>
                      <Tooltip content="在资源管理器打开 Java 所在目录">
                        <button
                          type="button"
                          aria-label="打开 Java 所在目录"
                          onClick={() =>
                            void api
                              .openFolderInExplorer(openTargetDir)
                              .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                          }
                          className="btn-icon"
                        >
                          <ExternalLink className="!w-3.5 !h-3.5" />
                        </button>
                      </Tooltip>
                      {isManaged && rt.installDir ? (
                        isConfirmingUninstall ? (
                          <div
                            role="group"
                            aria-label="确认卸载此托管 Java"
                            className="flex items-center gap-1 pl-2 pr-0.5 h-7 rounded-lg bg-rose-500/10 border border-rose-500/30 text-[11px] animate-fade-in"
                          >
                            <span className="text-rose-600 dark:text-rose-300 whitespace-nowrap">
                              卸载此 Java？
                            </span>
                            <button
                              type="button"
                              disabled={isBusyUninstall}
                              onClick={async () => {
                                setBusyUninstallPath(rt.path);
                                await uninstallManagedJava(rt.managedId, rt.installDir!);
                                setBusyUninstallPath(null);
                                setUninstallingPath(null);
                              }}
                              className="btn btn-danger h-6 px-2 rounded-md text-[11px]"
                            >
                              {isBusyUninstall ? <Loader2 className="!w-3 !h-3 animate-spin" /> : "确认卸载"}
                            </button>
                            <button
                              type="button"
                              disabled={isBusyUninstall}
                              onClick={() => setUninstallingPath(null)}
                              className="btn btn-ghost h-6 px-2 rounded-md text-[11px]"
                            >
                              取消
                            </button>
                          </div>
                        ) : (
                          <Tooltip content="卸载此 CraftShelf 托管 Java（删除托管目录）">
                            <button
                              type="button"
                              onClick={() => setUninstallingPath(rt.path)}
                              aria-label="卸载此托管 Java"
                              className="btn-icon hover:!text-rose-500 hover:!bg-rose-500/10"
                            >
                              <Trash2 className="!w-3.5 !h-3.5" />
                            </button>
                          </Tooltip>
                        )
                      ) : rt.source === JAVA_STORAGE_CONFIG.customSourceLabel ? (
                        <Tooltip content="移除此手动添加的 Java 记录（不删除磁盘文件）">
                          <button
                            type="button"
                            onClick={() => void removeCustomJava(rt.path)}
                            aria-label="移除此手动添加的 Java"
                            className="btn-icon hover:!text-rose-500 hover:!bg-rose-500/10"
                          >
                            <Trash2 className="!w-3.5 !h-3.5" />
                          </button>
                        </Tooltip>
                      ) : null}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {/* Game Roots & Launchers Section */}
        <section className="card overflow-hidden">
          <CardHeader
            icon={<HardDrive className="w-4 h-4 text-emerald-500 shrink-0" />}
            title="已识别的 Minecraft 游戏根目录"
            meta={<span className="badge tabular-nums">{gameRoots.length}</span>}
            actions={
              <button type="button" onClick={() => void handleAddRoot()} className="btn btn-secondary">
                <FolderPlus className="text-emerald-500" />
                添加 .minecraft 目录
              </button>
            }
          />

          {gameRoots.length === 0 ? (
            <div className="empty-state">
              <div className="empty-state-icon text-emerald-500">
                <HardDrive />
              </div>
              <p className="empty-state-title">暂未自动发现本机 .minecraft 目录</p>
              <p className="max-w-md">可点击「一键重新探测」再次扫描启动器，或点击右上角手动添加。</p>
            </div>
          ) : (
            <div className="divide-y divide-[var(--border-subtle)]">
              {gameRoots.map((root) => {
                const isActive = config?.activeGameRootId === root.id;
                const badge = LAUNCHER_BADGE[root.launcherType] ?? LAUNCHER_BADGE.custom;

                return (
                  <div
                    key={root.id}
                    className={`px-4 py-3 flex items-center justify-between gap-3 transition-colors ${
                      isActive ? "bg-[var(--accent-soft)]" : "hover:bg-[var(--bg-hover)]/50"
                    }`}
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="flex items-center gap-2 flex-wrap text-xs">
                        <FolderOpen className="w-4 h-4 text-emerald-500 shrink-0" />
                        <span className="font-semibold text-[var(--text-primary)]">{root.name}</span>
                        <span className={`badge font-medium ${badge.cls}`}>{badge.label}</span>
                        {isActive && <span className="badge badge-accent">当前使用</span>}
                        <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                          {root.versionCount} 个已安装版本
                        </span>
                      </div>
                      <Tooltip content={root.path}>
                        <div className="font-mono text-[11px] text-[var(--text-muted)] truncate pl-6 select-text">
                          {root.path}
                        </div>
                      </Tooltip>
                    </div>

                    <div className="flex items-center gap-1 shrink-0">
                      <button
                        type="button"
                        onClick={async () => {
                          await selectGameRoot(root.id);
                          setActiveView("versions");
                        }}
                        className={`btn btn-sm ${isActive ? "btn-primary" : "btn-secondary"}`}
                      >
                        {isActive ? "管理版本" : "切换并管理"}
                      </button>
                      <Tooltip content="在资源管理器打开">
                        <button
                          type="button"
                          aria-label="在资源管理器打开"
                          onClick={() =>
                            void api
                              .openFolderInExplorer(root.path)
                              .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                          }
                          className="btn-icon"
                        >
                          <ExternalLink className="!w-3.5 !h-3.5" />
                        </button>
                      </Tooltip>
                      {!root.autoDetected && (
                        <Tooltip content="移除此记录（不会删除磁盘文件）">
                          <button
                            type="button"
                            aria-label="移除此记录"
                            onClick={() => void removeGameRoot(root.id)}
                            className="btn-icon hover:!text-rose-500 hover:!bg-rose-500/10"
                          >
                            <Trash2 className="!w-3.5 !h-3.5" />
                          </button>
                        </Tooltip>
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
