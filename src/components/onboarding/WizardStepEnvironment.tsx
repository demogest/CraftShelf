import {
  AlertTriangle,
  CheckCircle2,
  Cpu,
  Download,
  FolderOpen,
  Globe,
  Loader2,
  Plus,
  RefreshCw,
  Zap,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api } from "../../api/tauri";
import {
  isUsableJavaRuntime,
  JAVA_STORAGE_CONFIG,
  JAVA_VERSION_CATALOG,
  resolveEffectiveJavaInstallRoot,
} from "../../config/java";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";

export function WizardStepEnvironment() {
  const { t } = useTranslation();
  const config = useAppStore((s) => s.config);
  const javaRuntimes = useAppStore((s) => s.javaRuntimes);
  const envLoading = useAppStore((s) => s.envLoading);
  const installingJava = useAppStore((s) => s.installingJava);
  const progress = useAppStore((s) => s.progress);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const addCustomJava = useAppStore((s) => s.addCustomJava);
  const installJavaRuntime = useAppStore((s) => s.installJavaRuntime);
  const cancelJavaInstall = useAppStore((s) => s.cancelJavaInstall);
  const setDownloadMirror = useAppStore((s) => s.setDownloadMirror);
  const platformCapabilities = useTaskStore((s) => s.platformCapabilities);
  const javaAutoInstallSupported = platformCapabilities?.javaAutoInstallSupported ?? true;

  const usableJavas = useMemo(() => javaRuntimes.filter(isUsableJavaRuntime), [javaRuntimes]);
  const primaryCatalog = useMemo(() => JAVA_VERSION_CATALOG.filter((e) => e.primary), []);

  const configuredRoot = resolveEffectiveJavaInstallRoot(config);
  const [selectedMajor, setSelectedMajor] = useState<number>(
    JAVA_STORAGE_CONFIG.defaultRecommendedMajor,
  );
  const [installRootDir, setInstallRootDir] = useState<string>(configuredRoot);
  const [changedDir, setChangedDir] = useState(false);
  const [showExtraInstaller, setShowExtraInstaller] = useState(false);
  const [installError, setInstallError] = useState<string | null>(null);

  useEffect(() => {
    setInstallRootDir(configuredRoot);
  }, [configuredRoot]);

  const installedMajors = useMemo(
    () =>
      Array.from(new Set(usableJavas.map((rt) => rt.majorVersion))).sort((a, b) => b - a),
    [usableJavas],
  );

  const handlePickInstallDir = async () => {
    const picked = await api.pickFolder("选择 Java 托管安装根目录");
    if (picked) {
      setInstallRootDir(picked);
      setChangedDir(true);
    }
  };

  const handleAddCustomJava = async () => {
    const picked = await api.pickJavaExe();
    if (picked) {
      await addCustomJava(picked);
    }
  };

  const handleInstallJava = async () => {
    if (!javaAutoInstallSupported) return;
    setInstallError(null);
    const outcome = await installJavaRuntime({
      majorVersion: selectedMajor,
      imageType: "jre",
      installRootDir: installRootDir.trim() || null,
      saveAsDefaultDir: changedDir,
      setAsDefaultJava: usableJavas.length === 0,
    });
    if (outcome.result) {
      setShowExtraInstaller(false);
    } else if (!outcome.cancelled && outcome.error) {
      setInstallError(outcome.error);
    }
  };

  const javaProgress = progress?.task === JAVA_STORAGE_CONFIG.installTaskName ? progress : null;
  const progressPct =
    javaProgress && javaProgress.total > 0
      ? Math.min(100, Math.round((javaProgress.current / javaProgress.total) * 100))
      : 0;

  const mirror = config?.downloadMirror === "official" ? "official" : "bmclapi";
  const showInstallerPanel =
    javaAutoInstallSupported && (usableJavas.length === 0 || showExtraInstaller || installingJava);

  return (
    <div className="space-y-5">
      {/* Section 1: Java Runtime */}
      <section className="space-y-2.5">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
            <Cpu className="w-4 h-4 text-[var(--accent)]" />
            Java 运行环境
          </div>
          <div className="flex items-center gap-1">
            {javaAutoInstallSupported && usableJavas.length > 0 && !installingJava && (
              <button
                type="button"
                onClick={() => setShowExtraInstaller((v) => !v)}
                className="btn btn-ghost btn-sm text-[var(--accent-text)]"
              >
                <Plus />
                {showExtraInstaller ? "收起安装器" : "安装其他版本"}
              </button>
            )}
            {!javaAutoInstallSupported && (
              <button
                type="button"
                onClick={() => void handleAddCustomJava()}
                className="btn btn-ghost btn-sm text-[var(--accent-text)]"
              >
                <FolderOpen />
                {t("platformGuards.manualAddJavaBtn")}
              </button>
            )}
            <button
              type="button"
              disabled={envLoading || installingJava}
              onClick={() => void refreshEnvironment()}
              className="btn btn-ghost btn-sm"
            >
              <RefreshCw className={envLoading ? "animate-spin" : ""} />
              重新检测
            </button>
          </div>
        </div>

        {envLoading && javaRuntimes.length === 0 ? (
          <div className="space-y-2" role="status" aria-label="正在探测 Java 环境">
            <div className="skeleton h-14 w-full rounded-xl" />
          </div>
        ) : usableJavas.length > 0 ? (
          <div className="p-3.5 rounded-xl bg-[var(--accent-soft)] border border-[var(--accent-border)] space-y-2">
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <div className="flex items-center gap-2 text-xs font-semibold text-[var(--accent-text)]">
                <CheckCircle2 className="w-4 h-4 shrink-0" />
                已检测到 {usableJavas.length} 个可用 Java 运行时
              </div>
              <div className="flex items-center gap-1 flex-wrap">
                {installedMajors.map((maj) => (
                  <span key={maj} className="badge badge-accent font-mono">
                    Java {maj}
                  </span>
                ))}
              </div>
            </div>
            <p className="text-[11px] text-[var(--text-secondary)] leading-relaxed truncate" title={usableJavas[0].path}>
              优先匹配：{usableJavas[0].vendor} {usableJavas[0].fullVersion}（{usableJavas[0].path}）
            </p>
          </div>
        ) : (
          <div className="callout callout-warning text-xs">
            <AlertTriangle />
            <div className="space-y-1.5 min-w-0">
              <div className="font-semibold text-[var(--text-primary)]">
                {javaAutoInstallSupported
                  ? "未检测到本机可用的 Java 环境"
                  : t("platformGuards.javaAutoInstallUnsupportedTitle")}
              </div>
              <p className="text-[11px] text-[var(--text-secondary)] leading-relaxed">
                {javaAutoInstallSupported
                  ? "Minecraft 与加载器安装需要 Java。你可以在下方一键安装绿色版 Eclipse Temurin JRE（不污染系统环境变量），或先跳过稍后在「运行环境」页处理。"
                  : platformCapabilities?.javaAutoInstallReason ||
                    t("platformGuards.javaAutoInstallUnsupportedDesc", {
                      os: platformCapabilities?.os ?? "",
                      arch: platformCapabilities?.arch ?? "",
                    })}
              </p>
              {!javaAutoInstallSupported && (
                <button
                  type="button"
                  onClick={() => void handleAddCustomJava()}
                  className="btn btn-secondary btn-sm"
                >
                  <FolderOpen />
                  {t("platformGuards.manualAddJavaBtn")}
                </button>
              )}
            </div>
          </div>
        )}

        {showInstallerPanel && (
          <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3">
            <div className="grid grid-cols-3 gap-2">
              {primaryCatalog.map((item) => {
                const active = selectedMajor === item.major;
                const alreadyInstalled = installedMajors.includes(item.major);
                return (
                  <button
                    key={item.major}
                    type="button"
                    disabled={installingJava}
                    onClick={() => setSelectedMajor(item.major)}
                    className={`p-2.5 rounded-xl border text-left transition-colors space-y-1 ${
                      active
                        ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                        : "bg-[var(--bg-surface)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                    }`}
                  >
                    <div className="flex items-center justify-between gap-1">
                      <span className="text-xs font-semibold text-[var(--text-primary)]">
                        Java {item.major}
                      </span>
                      {alreadyInstalled ? (
                        <span className="badge badge-accent">已装</span>
                      ) : item.major === JAVA_STORAGE_CONFIG.defaultRecommendedMajor ? (
                        <span className="badge badge-info">推荐</span>
                      ) : null}
                    </div>
                    <div className="text-[10px] leading-tight text-[var(--text-muted)]">
                      {item.mcHint}
                    </div>
                  </button>
                );
              })}
            </div>

            <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)] bg-[var(--bg-surface)] px-3 py-2 rounded-lg border border-[var(--border-subtle)]">
              <span className="font-mono truncate min-w-0" title={installRootDir}>
                安装目录：{installRootDir || "默认数据目录 / runtimes"}
              </span>
              <button
                type="button"
                disabled={installingJava}
                onClick={() => void handlePickInstallDir()}
                className="btn btn-ghost btn-sm shrink-0 text-[var(--accent-text)]"
              >
                <FolderOpen />
                更改
              </button>
            </div>

            {installingJava ? (
              <div className="space-y-2 p-2.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--accent-border)]">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="flex items-center gap-2 font-medium text-[var(--text-primary)] min-w-0 truncate">
                    <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)] shrink-0" />
                    <span className="truncate">
                      {javaProgress?.label || `正在下载并安装 Java ${selectedMajor}...`}
                    </span>
                  </span>
                  <div className="flex items-center gap-2 shrink-0">
                    <span className="font-mono text-[11px] text-[var(--accent-text)] font-semibold tabular-nums">
                      {progressPct}%
                    </span>
                    <button
                      type="button"
                      onClick={() => void cancelJavaInstall()}
                      className="btn btn-danger-soft btn-sm"
                    >
                      取消
                    </button>
                  </div>
                </div>
                <div
                  className="h-2 rounded-full bg-[var(--bg-elevated)] overflow-hidden"
                  role="progressbar"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={progressPct}
                >
                  <div
                    className="h-full rounded-full bg-gradient-to-r from-emerald-500 to-teal-400 transition-[width] duration-200"
                    style={{ width: `${Math.max(4, progressPct)}%` }}
                  />
                </div>
              </div>
            ) : (
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {mirror === "bmclapi"
                    ? "自动探测华为云 / 清华 / 南大 / 中科大等国内镜像择优下载，严格校验 SHA-256"
                    : "优先 Adoptium 官方源，不可达时自动回退至国内镜像，严格校验 SHA-256"}
                </span>
                <button
                  type="button"
                  onClick={() => void handleInstallJava()}
                  className="btn btn-primary shrink-0"
                >
                  <Download />
                  一键安装 Java {selectedMajor} (JRE)
                </button>
              </div>
            )}

            {installError && !installingJava && (
              <div role="alert" className="callout callout-danger text-[11px]">
                <AlertTriangle />
                <span className="min-w-0 break-words">{installError}</span>
              </div>
            )}
          </div>
        )}
      </section>

      {/* Section 2: Download Mirror */}
      <section className="space-y-2.5 pt-4 border-t border-[var(--border-subtle)]">
        <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
          <Globe className="w-4 h-4 text-[var(--accent)]" />
          游戏与加载器下载源
        </div>
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
          {(
            [
              {
                id: "bmclapi",
                title: "BMCLAPI 国内多镜像加速",
                badge: "推荐",
                desc: "自动探测 BMCLAPI、阿里云 / 腾讯云 / 华为云 Maven 与华为 / 清华 / 南大 / 中科大等国内 Adoptium 镜像并择优下载，失败自动回退",
                icon: <Zap className="w-4 h-4 text-emerald-500" />,
              },
              {
                id: "official",
                title: "官方源 (Mojang / 官方仓库)",
                badge: "直连",
                desc: "优先直连 Mojang、官方加载器与 Adoptium 源，不可达时自动探测并回退至国内镜像，适合海外网络或全局代理环境",
                icon: <Globe className="w-4 h-4 text-sky-500" />,
              },
            ] as const
          ).map((opt) => {
            const active = mirror === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                disabled={installingJava}
                aria-pressed={active}
                onClick={() => void setDownloadMirror(opt.id)}
                className={`p-3 rounded-xl border text-left transition-colors flex items-start gap-2.5 ${
                  active
                    ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                }`}
              >
                <span className="mt-0.5 shrink-0">{opt.icon}</span>
                <span className="min-w-0 space-y-1">
                  <span className="flex items-center gap-1.5 font-semibold text-xs text-[var(--text-primary)]">
                    <span className="truncate">{opt.title}</span>
                    <span className={`badge ${active ? "badge-accent" : ""}`}>{opt.badge}</span>
                  </span>
                  <span className="block text-[11px] leading-relaxed text-[var(--text-secondary)]">
                    {opt.desc}
                  </span>
                </span>
              </button>
            );
          })}
        </div>
      </section>
    </div>
  );
}
