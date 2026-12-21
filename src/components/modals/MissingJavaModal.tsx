import {
  AlertTriangle,
  Cpu,
  Download,
  FolderOpen,
  Loader2,
  Play,
  Settings2,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import {
  getJavaMcHint,
  JAVA_STORAGE_CONFIG,
  resolveEffectiveJavaInstallRoot,
  resolveInstallableJavaMajor,
} from "../../config/java";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";
import type { MissingJavaPrompt } from "../../types";
import { getErrorMessage as formatAppError } from "../../utils/errors";
import { ManualJavaModal } from "./InstallJavaModal";

interface MissingJavaModalProps {
  prompt: MissingJavaPrompt;
  onClose: (suppressFutureStartup?: boolean) => void;
}

export function MissingJavaModal({ prompt, onClose }: MissingJavaModalProps) {
  const { t } = useTranslation();
  const platformCapabilities = useTaskStore((s) => s.platformCapabilities);
  const [suppressFuture, setSuppressFuture] = useState(false);
  if (!platformCapabilities?.javaAutoInstallSupported) {
    return (
      <ManualJavaModal capabilities={platformCapabilities} onClose={() => onClose(suppressFuture)}>
        {prompt.reason === "launch" ? (
          <p className="text-xs text-[var(--text-secondary)]">
            {t("environment.missingJavaModal.subtitle", { major: prompt.requiredMajor || prompt.recommendedMajor })}
          </p>
        ) : (
          <label className="inline-flex items-center gap-2 text-xs text-[var(--text-muted)] cursor-pointer">
            <input
              type="checkbox"
              checked={suppressFuture}
              onChange={(e) => setSuppressFuture(e.target.checked)}
              className="accent-[var(--accent)]"
            />
            {t("environment.missingJavaModal.dontAskAgain")}
          </label>
        )}
      </ManualJavaModal>
    );
  }
  return <QuickInstallJavaModal prompt={prompt} onClose={onClose} />;
}

function QuickInstallJavaModal({ prompt, onClose }: MissingJavaModalProps) {
  const config = useAppStore((s) => s.config);
  const installingJava = useAppStore((s) => s.installingJava);
  const progress = useAppStore((s) => s.progress);
  const installJavaRuntime = useAppStore((s) => s.installJavaRuntime);
  const cancelJavaInstall = useAppStore((s) => s.cancelJavaInstall);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const openInstallJavaModal = useAppStore((s) => s.openInstallJavaModal);

  const configuredRoot = resolveEffectiveJavaInstallRoot(config);
  const [installRootDir, setInstallRootDir] = useState<string>(configuredRoot);
  const [changedDir, setChangedDir] = useState<boolean>(false);
  const [suppressFuture, setSuppressFuture] = useState<boolean>(false);

  useEscapeKey(() => onClose(suppressFuture), installingJava);

  useEffect(() => {
    setInstallRootDir(configuredRoot);
  }, [configuredRoot]);

  const isLaunch = prompt.reason === "launch";
  const targetMajor = resolveInstallableJavaMajor(
    prompt.recommendedMajor || JAVA_STORAGE_CONFIG.defaultRecommendedMajor,
  );
  const [installError, setInstallError] = useState<string | null>(null);

  const handlePickDir = async () => {
    const picked = await api.pickFolder("选择 Java 托管安装根目录");
    if (picked) {
      setInstallRootDir(picked);
      setChangedDir(true);
    }
  };

  const handleQuickInstall = async () => {
    setInstallError(null);
    const outcome = await installJavaRuntime({
      majorVersion: targetMajor,
      imageType: "jre",
      installRootDir: installRootDir.trim() || null,
      saveAsDefaultDir: changedDir,
      setAsDefaultJava: false,
    });
    if (outcome.result) {
      const pendingLaunch = prompt.pendingLaunch;
      onClose(false);
      if (isLaunch && pendingLaunch) {
        void launchGameVersion(pendingLaunch);
      }
    } else if (!outcome.cancelled && outcome.error) {
      setInstallError(formatAppError(outcome.error));
    }
  };

  const handleOpenFullManager = () => {
    onClose(false);
    openInstallJavaModal(targetMajor);
  };

  const javaProgress = progress?.task === JAVA_STORAGE_CONFIG.installTaskName ? progress : null;
  const progressPct =
    javaProgress && javaProgress.total > 0
      ? Math.min(100, Math.round((javaProgress.current / javaProgress.total) * 100))
      : 0;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="missing-java-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !installingJava) onClose(suppressFuture);
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-lg">
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon !bg-amber-500/15 !text-amber-500">
              {isLaunch ? <AlertTriangle /> : <Cpu />}
            </div>
            <div className="min-w-0">
              <h2 id="missing-java-title" className="modal-title">
                <span className="truncate">
                  {isLaunch
                    ? `启动「${prompt.versionId ?? "游戏"}」需要 Java ${targetMajor}`
                    : "未检测到本机 Java 运行环境"}
                </span>
              </h2>
              <p className="modal-subtitle">
                {prompt.mcVersion ? `MC ${prompt.mcVersion} · ` : ""}
                {getJavaMcHint(targetMajor)}
              </p>
            </div>
          </div>
          <button
            type="button"
            disabled={installingJava}
            aria-label="关闭"
            onClick={() => onClose(suppressFuture)}
            className="modal-close disabled:opacity-40"
          >
            <X />
          </button>
        </div>

        <div className="modal-body space-y-4">
          <p className="text-xs leading-relaxed text-[var(--text-secondary)]">{prompt.message}</p>

          <div className="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2 text-xs">
            <div className="flex items-center justify-between gap-2">
              <span className="font-medium text-[var(--text-primary)]">
                将自动安装 Eclipse Temurin Java {targetMajor} (JRE 绿色版)
              </span>
              <button
                type="button"
                disabled={installingJava}
                onClick={() => void handlePickDir()}
                className="btn btn-sm btn-ghost text-[var(--accent-text)]"
              >
                <FolderOpen />
                更改目录
              </button>
            </div>
            <div className="font-mono text-[11px] text-[var(--text-muted)] break-all select-text">
              安装目录：{installRootDir || "默认数据目录 / runtimes"}
            </div>
          </div>

          {installingJava && (
            <div className="p-3 rounded-xl bg-[var(--bg-surface)] border border-[var(--accent-border)] space-y-2 animate-fade-in">
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="flex items-center gap-2 font-medium text-[var(--text-primary)] min-w-0 truncate">
                  <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)] shrink-0" />
                  <span className="truncate">
                    {javaProgress?.label || `正在下载并安装 Java ${targetMajor}...`}
                  </span>
                </span>
                <span className="font-mono text-[11px] text-[var(--accent-text)] font-semibold tabular-nums shrink-0">
                  {progressPct}%
                </span>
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
          )}

          {installError && !installingJava && (
            <div role="alert" className="callout callout-danger text-xs">
              <AlertTriangle />
              <span className="min-w-0 break-words">{installError}</span>
            </div>
          )}

          {!isLaunch && !installingJava && (
            <label className="inline-flex items-center gap-2 text-xs text-[var(--text-muted)] cursor-pointer select-none">
              <input
                type="checkbox"
                checked={suppressFuture}
                onChange={(e) => setSuppressFuture(e.target.checked)}
                className="accent-[var(--accent)]"
              />
              <span>下次启动不再自动弹出此提示（随时可在「运行环境」页安装）</span>
            </label>
          )}
        </div>

        <div className="modal-footer justify-between">
          <button
            type="button"
            disabled={installingJava}
            onClick={handleOpenFullManager}
            className="btn btn-secondary"
          >
            <Settings2 />
            选择其他版本 / 目录
          </button>

          <div className="flex items-center gap-2">
            {installingJava ? (
              <button
                type="button"
                onClick={() => void cancelJavaInstall()}
                className="btn btn-danger-soft"
              >
                取消安装
              </button>
            ) : (
              <>
                <button
                  type="button"
                  onClick={() => onClose(suppressFuture)}
                  className="btn btn-ghost"
                >
                  {isLaunch ? "取消" : "暂不安装"}
                </button>
                <button
                  type="button"
                  onClick={() => void handleQuickInstall()}
                  className="btn btn-primary"
                >
                  {isLaunch ? <Play className="fill-current" /> : <Download />}
                  {isLaunch
                    ? `一键安装 Java ${targetMajor} 并启动`
                    : `一键安装 Java ${targetMajor}`}
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
