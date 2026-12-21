import {
  AlertOctagon,
  AlertTriangle,
  ArrowRight,
  Bug,
  Download,
  ExternalLink,
  Globe,
  Loader2,
  Package,
  RefreshCw,
  Settings2,
  ShieldCheck,
  Sparkles,
  Wrench,
  X,
  Zap,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";
import type { AppUpdateInfo, AppUpdateProgressEvent, ChangelogSection, PlatformCapabilities } from "../../types";
import { getErrorMessage as formatAppError } from "../../utils/errors";
import { formatBytes, formatDateTime } from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";

interface AppUpdateModalProps {
  info: AppUpdateInfo;
  onClose: () => void;
  onOpenSettings: () => void;
}

interface SectionMeta {
  icon: typeof Sparkles;
  pillClass: string;
  dotClass: string;
}

function getSectionMeta(kind: string): SectionMeta {
  switch (kind.toLowerCase()) {
    case "breaking":
      return {
        icon: AlertOctagon,
        pillClass:
          "bg-rose-500/12 text-rose-600 dark:text-rose-300 border-rose-500/25",
        dotClass: "bg-rose-500",
      };
    case "feat":
      return {
        icon: Sparkles,
        pillClass:
          "bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/25",
        dotClass: "bg-emerald-500",
      };
    case "fix":
      return {
        icon: Bug,
        pillClass:
          "bg-amber-500/12 text-amber-700 dark:text-amber-300 border-amber-500/25",
        dotClass: "bg-amber-500",
      };
    case "perf":
      return {
        icon: Zap,
        pillClass:
          "bg-sky-500/12 text-sky-700 dark:text-sky-300 border-sky-500/25",
        dotClass: "bg-sky-500",
      };
    case "refactor":
      return {
        icon: Wrench,
        pillClass:
          "bg-violet-500/12 text-violet-700 dark:text-violet-300 border-violet-500/25",
        dotClass: "bg-violet-500",
      };
    default:
      return {
        icon: Package,
        pillClass:
          "bg-slate-500/12 text-slate-600 dark:text-slate-300 border-slate-500/25",
        dotClass: "bg-slate-400",
      };
  }
}

function getStageLabel(stage: AppUpdateProgressEvent["stage"] | undefined): string {
  switch (stage) {
    case "downloading":
      return "正在下载更新包";
    case "verifying":
      return "正在校验签名与 SHA-256 指纹";
    case "extracting":
      return "正在解压并验证程序文件";
    case "applying":
      return "正在启动更新程序并准备重启";
    default:
      return "正在准备下载更新...";
  }
}

function formatSpeed(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return "";
  if (bytesPerSec >= 1024 * 1024) {
    return `${(bytesPerSec / (1024 * 1024)).toFixed(2)} MB/s`;
  }
  if (bytesPerSec >= 1024) {
    return `${(bytesPerSec / 1024).toFixed(0)} KB/s`;
  }
  return `${Math.round(bytesPerSec)} B/s`;
}

export function ManualUpdateNotice({ capabilities, releaseUrl }: {
  capabilities: PlatformCapabilities;
  releaseUrl?: string | null;
}) {
  const { t } = useTranslation();
  const pushToast = useAppStore((s) => s.pushToast);
  const { os, arch, appUpdaterReason } = capabilities;
  const url = releaseUrl?.trim() || "https://github.com/demogest/CraftShelf/releases";

  return (
    <div role="status" className="callout callout-warning">
      <AlertTriangle />
      <div className="min-w-0 space-y-2 text-xs leading-relaxed">
        <h3 className="font-semibold">{t("platformGuards.updaterUnsupportedTitle")}</h3>
        <p>{t("platformGuards.updaterUnsupportedDesc", { os, arch })}</p>
        {appUpdaterReason && <p className="text-[var(--text-secondary)]">{appUpdaterReason}</p>}
        <button
          type="button"
          className="btn btn-primary btn-sm"
          onClick={() => void api.openExternalUrl(url).catch((e) => pushToast("error", formatAppError(e)))}
        >
          <ExternalLink />
          {t("platformGuards.openReleasesBtn")}
        </button>
      </div>
    </div>
  );
}

export function AppUpdateModal({ info, onClose, onOpenSettings }: AppUpdateModalProps) {
  const { t } = useTranslation();
  const platformCapabilities = useTaskStore((s) => s.platformCapabilities);
  const canUpdate = platformCapabilities?.appUpdaterSupported === true;
  const updatingApp = useAppStore((s) => s.updatingApp);
  const appUpdateProgress = useAppStore((s) => s.appUpdateProgress);
  const appUpdateError = useAppStore((s) => s.appUpdateError);
  const runningGames = useAppStore((s) => s.runningGames);
  const startAppUpdate = useAppStore((s) => s.startAppUpdate);
  const cancelAppUpdate = useAppStore((s) => s.cancelAppUpdate);
  const ignoreCurrentAppUpdate = useAppStore((s) => s.ignoreCurrentAppUpdate);
  const pushToast = useAppStore((s) => s.pushToast);

  const [confirmUpdateWithGames, setConfirmUpdateWithGames] = useState(false);

  useEscapeKey(onClose, updatingApp);

  useEffect(() => {
    if (runningGames.length === 0) {
      setConfirmUpdateWithGames(false);
    }
  }, [runningGames.length]);

  const isNsis = info.installKind === "nsis";
  const stage = appUpdateProgress?.stage;
  const totalBytes = appUpdateProgress?.totalBytes || info.assetSize || 0;
  const downloadedBytes = appUpdateProgress?.downloadedBytes ?? 0;
  const progressPct =
    stage === "verifying" || stage === "extracting" || stage === "applying"
      ? 100
      : totalBytes > 0
        ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100))
        : 0;
  const speedText =
    stage === "downloading" ? formatSpeed(appUpdateProgress?.speedBytesPerSec ?? 0) : "";

  const handleOpenReleaseUrl = () => {
    if (!info.releaseUrl) return;
    void api
      .openExternalUrl(info.releaseUrl)
      .catch((e) => pushToast("error", formatAppError(e)));
  };

  const handleStartUpdate = async () => {
    if (!canUpdate) return;
    if (runningGames.length > 0 && !confirmUpdateWithGames) {
      setConfirmUpdateWithGames(true);
      return;
    }
    setConfirmUpdateWithGames(false);
    await startAppUpdate();
  };

  const repoBaseUrl = (() => {
    const match = /^(https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)\/releases\//.exec(
      info.releaseUrl || "",
    );
    return match ? match[1] : null;
  })();

  const handleOpenCommit = (hash: string) => {
    if (!repoBaseUrl || !/^[0-9a-fA-F]{7,40}$/.test(hash)) return;
    void api.openExternalUrl(`${repoBaseUrl}/commit/${hash}`).catch((e) => {
      pushToast("error", formatAppError(e));
    });
  };

  const renderSection = (section: ChangelogSection, idx: number) => {
    const meta = getSectionMeta(section.kind);
    const Icon = meta.icon;
    return (
      <div key={`${section.kind}-${idx}`} className="space-y-1.5">
        <div className="flex items-center gap-2">
          <span
            className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] font-semibold border ${meta.pillClass}`}
          >
            <Icon className="w-3 h-3 shrink-0" />
            {section.title}
          </span>
          <span className="text-[10px] font-mono text-[var(--text-faint)] tabular-nums">
            {section.items.length} 项
          </span>
        </div>
        <ul className="space-y-1 pl-1">
          {section.items.map((item, itemIdx) => {
            const shortHash = item.hash ? item.hash.slice(0, 7) : "";
            const canOpenCommit = Boolean(repoBaseUrl && /^[0-9a-fA-F]{7,40}$/.test(item.hash));
            return (
              <li
                key={`${item.hash}-${itemIdx}`}
                className="flex items-start gap-2 text-xs leading-relaxed text-[var(--text-secondary)]"
              >
                <span
                  aria-hidden="true"
                  className={`w-1.5 h-1.5 rounded-full mt-2 shrink-0 opacity-80 ${meta.dotClass}`}
                />
                <span className="min-w-0 flex-1 break-words">
                  {item.scope && (
                    <span className="inline-flex items-center px-1.5 py-0.5 mr-1.5 rounded bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[10px] text-[var(--text-secondary)] align-baseline">
                      {item.scope}
                    </span>
                  )}
                  <span className="text-[var(--text-primary)]">{item.summary}</span>
                </span>
                {shortHash &&
                  (canOpenCommit ? (
                    <Tooltip content={`在 GitHub 查看提交 ${shortHash}`}>
                      <button
                        type="button"
                        onClick={() => handleOpenCommit(item.hash)}
                        className="shrink-0 font-mono text-[10px] text-[var(--text-faint)] hover:text-[var(--accent-text)] hover:underline pt-0.5 transition-colors cursor-pointer"
                      >
                        {shortHash}
                      </button>
                    </Tooltip>
                  ) : (
                    <code className="shrink-0 font-mono text-[10px] text-[var(--text-faint)] pt-0.5 select-text">
                      {shortHash}
                    </code>
                  ))}
              </li>
            );
          })}
        </ul>
      </div>
    );
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="app-update-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !updatingApp) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-xl">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Sparkles />
            </div>
            <div className="min-w-0">
              <h2 id="app-update-title" className="modal-title">
                <span className="truncate">
                  {info.channel === "ci" ? "发现 CraftShelf CI 预览构建" : "发现 CraftShelf 新版本"}
                </span>
              </h2>
              <p className="modal-subtitle">
                {info.pubDate ? `发布时间：${formatDateTime(info.pubDate)}` : "全新版本已发布，推荐升级体验"}
              </p>
            </div>
          </div>
          <Tooltip content={updatingApp ? "更新进行中，请先取消下载" : "关闭 (Esc)"} side="bottom">
            <button
              type="button"
              disabled={updatingApp}
              aria-label="关闭"
              onClick={onClose}
              className="modal-close"
            >
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div className="modal-body space-y-4">
          {platformCapabilities && !canUpdate && (
            <ManualUpdateNotice capabilities={platformCapabilities} releaseUrl={info.releaseUrl} />
          )}
          {/* Version summary card */}
          <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5">
            <div className="flex items-center justify-between gap-3 flex-wrap">
              <div className="flex items-center gap-2 font-mono text-sm">
                <span className="px-2 py-0.5 rounded-md bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-secondary)] font-medium">
                  v{info.currentVersion}
                </span>
                <ArrowRight className="w-4 h-4 text-[var(--accent)] shrink-0" />
                <span className="px-2.5 py-0.5 rounded-md bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent-text)] font-bold">
                  v{info.latestVersion}
                </span>
              </div>
              {canUpdate && info.assetSize > 0 && (
                <span className="text-[11px] font-mono text-[var(--text-muted)] tabular-nums">
                  安装包 {formatBytes(info.assetSize)}
                </span>
              )}
            </div>

            <div className="flex items-center gap-1.5 flex-wrap">
              <span className={`badge ${info.channel === "ci" ? "badge-warning" : "badge-accent"}`}>
                {info.channel === "ci"
                  ? `CI 预览版${info.commit ? ` (${info.commit})` : ""}`
                  : "Stable 正式版"}
              </span>

              {canUpdate && (
                <span className={`badge ${isNsis ? "badge-info" : "badge-accent"}`}>
                  <Package />
                  {isNsis ? "安装版 · 自动覆盖升级" : "便携版 · 原地替换并保留数据"}
                </span>
              )}

              {canUpdate && info.signatureVerified && (
                <Tooltip content="清单已通过内置 Ed25519 公钥严格验签，安装包还将校验 SHA-256">
                  <span className="badge badge-accent">
                    <ShieldCheck />
                    Ed25519 签名已验证
                  </span>
                </Tooltip>
              )}

              {info.sourceLabel && (
                <span className="badge">
                  <Globe />
                  {info.sourceLabel}
                </span>
              )}

              {canUpdate && info.isDevBuild && (
                <Tooltip content="当前为开发调试构建，将校验完整下载流程但不会覆写本地调试程序">
                  <span className="badge badge-warning">开发构建</span>
                </Tooltip>
              )}
            </div>
          </div>

          {/* Changelog */}
          <section className="space-y-2" aria-labelledby="app-update-changelog-heading">
            <div className="flex items-center justify-between gap-2">
              <h3 id="app-update-changelog-heading" className="section-label">
                更新内容
              </h3>
              {canUpdate && info.releaseUrl && (
                <button
                  type="button"
                  onClick={handleOpenReleaseUrl}
                  className="btn btn-ghost btn-sm -mr-2 text-[var(--accent-text)]"
                >
                  <ExternalLink />
                  在 GitHub 查看完整发布页
                </button>
              )}
            </div>

            <div className="well p-3.5 max-h-60 overflow-y-auto space-y-3.5">
              {info.changelogSections && info.changelogSections.length > 0 ? (
                info.changelogSections.map(renderSection)
              ) : info.notes.trim() ? (
                <div className="whitespace-pre-wrap break-words text-xs leading-relaxed text-[var(--text-secondary)]">
                  {info.notes}
                </div>
              ) : (
                <p className="text-xs text-[var(--text-muted)] text-center py-4">
                  本次版本未附带详细更新日志，可前往 GitHub Release 查看详情。
                </p>
              )}
            </div>
          </section>

          {/* Running games warning */}
          {canUpdate && runningGames.length > 0 && !updatingApp && (
            <div className="callout callout-warning" role="alert">
              <AlertTriangle />
              <div className="min-w-0 space-y-0.5 text-[11px] leading-relaxed">
                <div className="font-semibold text-amber-700 dark:text-amber-300">
                  当前有 {runningGames.length} 个 Minecraft 实例正在运行
                </div>
                <p>
                  应用更新需要退出并重启 CraftShelf，将中断当前游戏日志监控。建议先保存并关闭游戏；若仍需立即升级，请再次点击「确认继续更新」。
                </p>
              </div>
            </div>
          )}

          {/* Download / Verify / Apply progress panel */}
          {canUpdate && updatingApp && (
            <div
              className="p-3.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--accent-border)] space-y-2 animate-fade-in"
              role="status"
            >
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="flex items-center gap-2 font-medium text-[var(--text-primary)] min-w-0 truncate">
                  <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)] shrink-0" />
                  <span className="truncate">
                    {appUpdateProgress?.message || getStageLabel(stage)}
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

              <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)] font-mono tabular-nums flex-wrap">
                <span>
                  {totalBytes > 0
                    ? `${formatBytes(downloadedBytes)} / ${formatBytes(totalBytes)}`
                    : getStageLabel(stage)}
                  {speedText ? ` · ${speedText}` : ""}
                </span>
                <span className="truncate max-w-[200px]">
                  {appUpdateProgress?.sourceLabel || info.sourceLabel}
                </span>
              </div>
            </div>
          )}

          {/* Error panel */}
          {canUpdate && appUpdateError && !updatingApp && (
            <div className="callout callout-danger flex-col gap-2.5" role="alert">
              <div className="flex items-start gap-2 w-full">
                <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5 text-[var(--danger)]" />
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="font-semibold text-[var(--danger)]">更新下载或应用失败</div>
                  <div className="text-[11px] leading-relaxed break-words text-[var(--text-secondary)]">
                    {formatAppError(appUpdateError)}
                  </div>
                </div>
              </div>
              <div className="flex items-center gap-2 pl-6">
                <button
                  type="button"
                  onClick={() => void handleStartUpdate()}
                  className="btn btn-sm btn-secondary"
                >
                  <RefreshCw />
                  重试
                </button>
                <button
                  type="button"
                  onClick={onOpenSettings}
                  className="btn btn-sm btn-ghost text-[var(--text-secondary)]"
                >
                  <Settings2 />
                  调整镜像设置
                </button>
              </div>
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="modal-footer justify-between">
          {!canUpdate ? (
            <button type="button" onClick={onClose} className="btn btn-secondary ml-auto">
              {t("common.close")}
            </button>
          ) : updatingApp ? (
            <>
              <span className="text-[11px] text-[var(--text-muted)] truncate max-w-[260px] font-mono">
                {info.assetFilename}
              </span>
              <button
                type="button"
                disabled={stage === "applying"}
                onClick={() => void cancelAppUpdate()}
                className="btn btn-danger-soft"
              >
                取消下载
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                onClick={() => void ignoreCurrentAppUpdate()}
                className="btn btn-ghost text-[var(--text-muted)]"
              >
                忽略此版本
              </button>
              <div className="flex items-center gap-2">
                <button type="button" onClick={onClose} className="btn btn-secondary">
                  稍后提醒
                </button>
                <button
                  type="button"
                  onClick={() => void handleStartUpdate()}
                  className={`btn ${
                    confirmUpdateWithGames
                      ? "text-white font-semibold bg-amber-500 hover:bg-amber-400"
                      : "btn-primary"
                  }`}
                >
                  <Download />
                  {confirmUpdateWithGames
                    ? "确认继续更新"
                    : appUpdateError
                      ? "重试更新"
                      : "立即更新"}
                </button>
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
