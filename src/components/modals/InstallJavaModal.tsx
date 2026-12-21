import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronUp,
  Cpu,
  Download,
  FolderOpen,
  Loader2,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  X,
} from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { api } from "../../api/tauri";
import {
  formatManagedJavaSubdir,
  isManagedJavaRuntime,
  isUsableJavaRuntime,
  JAVA_IMAGE_TYPE_OPTIONS,
  JAVA_STORAGE_CONFIG,
  JAVA_VERSION_CATALOG,
  type JavaImageType,
  resolveDefaultJavaInstallRoot,
  resolveEffectiveJavaInstallRoot,
  resolveInstallableJavaMajor,
} from "../../config/java";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";
import type { InstallJavaResult, PlatformCapabilities, RemoteJavaRelease } from "../../types";
import { getErrorMessage as formatAppError } from "../../utils/errors";
import { formatBytes, joinPath, normalizePathForCompare } from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";

interface InstallJavaModalProps {
  initialMajor?: number | null;
  onClose: () => void;
  onInstalled?: (result: InstallJavaResult) => void;
}

const releaseCache = new Map<string, RemoteJavaRelease[]>();

export function ManualJavaButton({ onAdded }: { onAdded?: () => void }) {
  const { t } = useTranslation();
  const addCustomJava = useAppStore((s) => s.addCustomJava);
  const pushToast = useAppStore((s) => s.pushToast);
  const [busy, setBusy] = useState(false);
  const label = t("platformGuards.manualAddJavaBtn");

  const pickJava = async () => {
    setBusy(true);
    try {
      // Unix Java executables have no .exe extension.
      const path = await open({ title: label, directory: false, multiple: false });
      if (typeof path === "string" && await addCustomJava(path)) onAdded?.();
    } catch (error) {
      pushToast("error", formatAppError(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <button type="button" disabled={busy} onClick={() => void pickJava()} className="btn btn-primary">
      {busy ? <Loader2 className="animate-spin" /> : <FolderOpen />}
      {label}
    </button>
  );
}

export function JavaAutoInstallNotice({ capabilities }: { capabilities: PlatformCapabilities }) {
  const { t } = useTranslation();
  const { os, arch } = capabilities;
  return (
    <div role="status" className="callout callout-warning">
      <AlertCircle />
      <div className="min-w-0 space-y-1 text-xs leading-relaxed">
        <h3 className="font-semibold">{t("platformGuards.javaAutoInstallUnsupportedTitle")}</h3>
        <p>{t("platformGuards.javaAutoInstallUnsupportedDesc", { os, arch })}</p>
      </div>
    </div>
  );
}

export function ManualJavaModal({ capabilities, onClose, children }: {
  capabilities: PlatformCapabilities | null;
  onClose: () => void;
  children?: ReactNode;
}) {
  const { t } = useTranslation();
  useEscapeKey(onClose);

  return (
    <div role="dialog" aria-modal="true" aria-labelledby="manual-java-title" className="modal-backdrop"
      onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}
    >
      <div className="modal-panel max-w-lg">
        <div className="modal-header">
          <h2 id="manual-java-title" className="modal-title">{t("environment.javaSection.title")}</h2>
          <button type="button" aria-label={t("common.close")} onClick={onClose} className="modal-close">
            <X />
          </button>
        </div>
        <div className="modal-body space-y-3">
          {capabilities ? <JavaAutoInstallNotice capabilities={capabilities} /> : (
            <p role="status" className="field-hint">{t("common.loading")}</p>
          )}
          {children}
        </div>
        <div className="modal-footer">
          <button type="button" className="btn btn-secondary" onClick={onClose}>{t("common.cancel")}</button>
          <ManualJavaButton onAdded={onClose} />
        </div>
      </div>
    </div>
  );
}

export function InstallJavaModal(props: InstallJavaModalProps) {
  const platformCapabilities = useTaskStore((s) => s.platformCapabilities);
  if (!platformCapabilities?.javaAutoInstallSupported) {
    return <ManualJavaModal capabilities={platformCapabilities} onClose={props.onClose} />;
  }
  return <OnlineJavaModal {...props} />;
}

function OnlineJavaModal({ initialMajor, onClose, onInstalled }: InstallJavaModalProps) {
  const config = useAppStore((s) => s.config);
  const javaRuntimes = useAppStore((s) => s.javaRuntimes);
  const systemEnv = useAppStore((s) => s.systemEnv);
  const installingJava = useAppStore((s) => s.installingJava);
  const progress = useAppStore((s) => s.progress);
  const installJavaRuntime = useAppStore((s) => s.installJavaRuntime);
  const cancelJavaInstall = useAppStore((s) => s.cancelJavaInstall);

  const defaultValidMajor = useMemo(() => {
    if (initialMajor) {
      return resolveInstallableJavaMajor(initialMajor);
    }
    return JAVA_STORAGE_CONFIG.defaultRecommendedMajor;
  }, [initialMajor]);

  const [selectedMajor, setSelectedMajor] = useState<number>(defaultValidMajor);
  const [imageType, setImageType] = useState<JavaImageType>("jre");
  const [showMoreVersions, setShowMoreVersions] = useState<boolean>(
    () => !JAVA_VERSION_CATALOG.find((c) => c.major === defaultValidMajor)?.primary,
  );
  const [releases, setReleases] = useState<RemoteJavaRelease[]>([]);
  const [loadingReleases, setLoadingReleases] = useState<boolean>(true);
  const [fetchError, setFetchError] = useState<string | null>(null);
  const [fetchNonce, setFetchNonce] = useState<number>(0);

  const defaultRoot = resolveDefaultJavaInstallRoot(config);
  const currentConfiguredRoot = resolveEffectiveJavaInstallRoot(config);
  const [installRootDir, setInstallRootDir] = useState<string>(currentConfiguredRoot);
  const [saveAsDefaultDir, setSaveAsDefaultDir] = useState<boolean>(false);
  const [setAsDefaultJava, setSetAsDefaultJava] = useState<boolean>(false);
  const [installError, setInstallError] = useState<string | null>(null);

  useEscapeKey(onClose, installingJava);

  useEffect(() => {
    setInstallRootDir(currentConfiguredRoot);
  }, [currentConfiguredRoot]);

  const mirrorKey = config?.downloadMirror ?? "bmclapi";

  useEffect(() => {
    const cacheKey = `${mirrorKey}:${imageType}`;
    if (fetchNonce === 0 && releaseCache.has(cacheKey)) {
      setReleases(releaseCache.get(cacheKey) ?? []);
      setLoadingReleases(false);
      setFetchError(null);
      return;
    }
    let cancelled = false;
    setLoadingReleases(true);
    setFetchError(null);
    api
      .fetchRemoteJavaReleases(imageType)
      .then((list) => {
        if (cancelled) return;
        releaseCache.set(cacheKey, list);
        setReleases(list);
      })
      .catch((e) => {
        if (!cancelled) {
          setFetchError(formatAppError(e));
        }
      })
      .finally(() => {
        if (!cancelled) setLoadingReleases(false);
      });
    return () => {
      cancelled = true;
    };
  }, [imageType, mirrorKey, fetchNonce]);

  const releaseByMajor = useMemo(() => {
    const map = new Map<number, RemoteJavaRelease>();
    for (const rel of releases) {
      map.set(rel.majorVersion, rel);
    }
    return map;
  }, [releases]);

  const localStatusByMajor = useMemo(() => {
    const map = new Map<number, { hasAny: boolean; hasManaged: boolean }>();
    for (const rt of javaRuntimes) {
      if (!isUsableJavaRuntime(rt)) continue;
      const prev = map.get(rt.majorVersion) ?? { hasAny: false, hasManaged: false };
      prev.hasAny = true;
      if (isManagedJavaRuntime(rt)) prev.hasManaged = true;
      map.set(rt.majorVersion, prev);
    }
    return map;
  }, [javaRuntimes]);

  const selectedRelease = releaseByMajor.get(selectedMajor);
  const previewArch =
    selectedRelease?.arch ??
    (systemEnv?.osArch?.toLowerCase().includes("aarch64") && selectedMajor >= 17 ? "arm64" : "x64");
  const effectiveRootTrimmed = installRootDir.trim() || currentConfiguredRoot;
  const targetPreviewPath = effectiveRootTrimmed
    ? joinPath(
        effectiveRootTrimmed,
        formatManagedJavaSubdir(selectedMajor, imageType, previewArch),
      )
    : "";

  const isCustomRoot =
    Boolean(effectiveRootTrimmed) &&
    Boolean(defaultRoot) &&
    normalizePathForCompare(effectiveRootTrimmed) !== normalizePathForCompare(defaultRoot);

  const rootDiffersFromSaved =
    Boolean(effectiveRootTrimmed) &&
    Boolean(currentConfiguredRoot) &&
    normalizePathForCompare(effectiveRootTrimmed) !==
      normalizePathForCompare(currentConfiguredRoot);

  const handlePickRoot = async () => {
    const picked = await api.pickFolder("选择 Java 托管安装根目录");
    if (picked) {
      setInstallRootDir(picked);
      setSaveAsDefaultDir(true);
    }
  };

  const handleResetDefaultRoot = () => {
    setInstallRootDir(defaultRoot);
    if (config?.javaInstallDir) {
      setSaveAsDefaultDir(true);
    }
  };

  const handleInstall = async () => {
    setInstallError(null);
    const outcome = await installJavaRuntime({
      majorVersion: selectedMajor,
      imageType,
      installRootDir: effectiveRootTrimmed || null,
      saveAsDefaultDir,
      setAsDefaultJava,
    });
    if (outcome.result) {
      onInstalled?.(outcome.result);
      onClose();
    } else if (!outcome.cancelled && outcome.error) {
      setInstallError(formatAppError(outcome.error));
    }
  };

  const primaryCatalog = JAVA_VERSION_CATALOG.filter((c) => c.primary);
  const extraCatalog = JAVA_VERSION_CATALOG.filter((c) => !c.primary);

  const javaProgress = progress?.task === JAVA_STORAGE_CONFIG.installTaskName ? progress : null;
  const progressPct =
    javaProgress && javaProgress.total > 0
      ? Math.min(100, Math.round((javaProgress.current / javaProgress.total) * 100))
      : 0;

  const renderVersionCard = (item: (typeof JAVA_VERSION_CATALOG)[number]) => {
    const rel = releaseByMajor.get(item.major);
    const local = localStatusByMajor.get(item.major);
    const active = selectedMajor === item.major;
    return (
      <button
        key={item.major}
        type="button"
        disabled={installingJava}
        onClick={() => setSelectedMajor(item.major)}
        aria-pressed={active}
        className={`p-3 rounded-xl border text-left flex flex-col gap-1.5 transition-colors disabled:opacity-60 ${
          active
            ? "bg-[var(--accent-soft)] border-[var(--accent-border)] shadow-[inset_0_0_0_1px_var(--accent-border)]"
            : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)] hover:bg-[var(--bg-hover)]"
        }`}
      >
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 min-w-0">
            <span className="text-xs font-bold text-[var(--text-primary)]">{item.title}</span>
            {local?.hasManaged ? (
              <span className="badge badge-accent">已托管</span>
            ) : local?.hasAny ? (
              <span className="badge badge-info">本机已有</span>
            ) : null}
          </div>
          <span
            aria-hidden
            className={`w-4 h-4 rounded-full border flex items-center justify-center shrink-0 ${
              active
                ? "border-[var(--accent)] bg-[var(--accent)] text-white"
                : "border-[var(--border-strong)]"
            }`}
          >
            {active && <Check className="w-3 h-3" strokeWidth={3} />}
          </span>
        </div>

        <p className="text-[11px] font-medium text-[var(--accent-text)]">{item.mcHint}</p>
        <p className="text-[11px] text-[var(--text-secondary)] leading-relaxed">{item.description}</p>

        <div className="pt-1 mt-auto flex items-center justify-between gap-2 text-[10px] font-mono text-[var(--text-muted)]">
          {loadingReleases ? (
            <span className="skeleton h-3 w-28 inline-block" />
          ) : rel ? (
            <>
              <span className="truncate">
                {rel.fullVersion} · {rel.arch}
              </span>
              <span className="shrink-0">
                {rel.fileSize ? formatBytes(rel.fileSize) : rel.sourceLabel}
              </span>
            </>
          ) : (
            <span>将在线解析最新构建</span>
          )}
        </div>
      </button>
    );
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="install-java-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !installingJava) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-2xl">
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Cpu />
            </div>
            <div className="min-w-0">
              <h2 id="install-java-title" className="modal-title">
                <span className="truncate">在线安装 Eclipse Temurin Java</span>
              </h2>
              <p className="modal-subtitle">
                绿色免安装 ZIP · SHA-256 严格校验 · 自动探测多镜像并智能回退
              </p>
            </div>
          </div>
          <Tooltip content={installingJava ? "安装进行中，请先点击下方取消安装" : "关闭 (Esc)"} side="bottom">
            <button
              type="button"
              disabled={installingJava}
              aria-label="关闭"
              onClick={onClose}
              className="modal-close disabled:opacity-40"
            >
              <X />
            </button>
          </Tooltip>
        </div>

        <div className="modal-body space-y-5">
          {/* Package Type + Refresh */}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2" role="group" aria-label="安装包类型">
              {JAVA_IMAGE_TYPE_OPTIONS.map((opt) => {
                const active = imageType === opt.value;
                return (
                  <Tooltip key={opt.value} content={opt.desc}>
                    <button
                      type="button"
                      disabled={installingJava}
                      aria-pressed={active}
                      onClick={() => setImageType(opt.value)}
                      className={`btn btn-sm ${active ? "btn-primary" : "btn-secondary"}`}
                    >
                      <span>{opt.label}</span>
                      <span className="opacity-80 text-[10px] font-normal">{opt.badge}</span>
                    </button>
                  </Tooltip>
                );
              })}
            </div>

            <button
              type="button"
              disabled={loadingReleases || installingJava}
              onClick={() => setFetchNonce((n) => n + 1)}
              className="btn btn-sm btn-ghost"
            >
              <RefreshCw className={loadingReleases ? "animate-spin" : ""} />
              刷新版本信息
            </button>
          </div>

          {fetchError && (
            <div role="alert" className="callout callout-warning text-xs">
              <AlertCircle />
              <span className="min-w-0 break-words">
                预拉取在线版本元数据受阻（仍可直接点击安装自动回退镜像）：{fetchError}
              </span>
            </div>
          )}

          {/* Primary Java Version Cards */}
          <section className="space-y-2.5">
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
              {primaryCatalog.map(renderVersionCard)}
            </div>

            {/* Expandable LTS versions */}
            <div>
              <button
                type="button"
                disabled={installingJava}
                onClick={() => setShowMoreVersions((v) => !v)}
                className="btn btn-sm btn-ghost text-[var(--text-secondary)]"
              >
                {showMoreVersions ? <ChevronUp /> : <ChevronDown />}
                {showMoreVersions ? "收起更多 LTS 版本" : "展开更多 LTS 版本（Java 11 / 25）"}
              </button>
              {showMoreVersions && (
                <div className="mt-2 grid grid-cols-1 sm:grid-cols-2 gap-2.5 animate-fade-in">
                  {extraCatalog.map(renderVersionCard)}
                </div>
              )}
            </div>
          </section>

          {/* Install Directory Section */}
          <section className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5">
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                <FolderOpen className="w-3.5 h-3.5 text-[var(--accent)]" />
                <span>安装根目录</span>
                <span className={`badge ${isCustomRoot ? "badge-info" : "badge-accent"}`}>
                  {isCustomRoot ? "自定义目录" : "默认数据目录"}
                </span>
              </div>
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={installingJava}
                  onClick={() => void handlePickRoot()}
                  className="btn btn-sm btn-secondary"
                >
                  <FolderOpen />
                  选择目录
                </button>
                {isCustomRoot && (
                  <button
                    type="button"
                    disabled={installingJava}
                    onClick={handleResetDefaultRoot}
                    className="btn btn-sm btn-ghost"
                  >
                    <RotateCcw />
                    恢复默认
                  </button>
                )}
              </div>
            </div>

            <div className="font-mono text-[11px] text-[var(--text-secondary)] bg-[var(--bg-surface)] px-2.5 py-1.5 rounded-lg border border-[var(--border-subtle)] break-all select-text">
              {effectiveRootTrimmed || "读取默认目录中..."}
            </div>

            {targetPreviewPath && (
              <p className="text-[11px] text-[var(--text-muted)] break-all">
                实际将解压至专属子目录：
                <code className="ml-1 text-[var(--text-secondary)]">{targetPreviewPath}</code>
              </p>
            )}

            <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 pt-0.5 text-xs text-[var(--text-secondary)]">
              <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                <input
                  type="checkbox"
                  disabled={installingJava}
                  checked={saveAsDefaultDir}
                  onChange={(e) => setSaveAsDefaultDir(e.target.checked)}
                  className="accent-[var(--accent)]"
                />
                <span>
                  {rootDiffersFromSaved ? "记住为默认 Java 安装目录" : "同步保存为默认安装目录"}
                </span>
              </label>

              <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                <input
                  type="checkbox"
                  disabled={installingJava}
                  checked={setAsDefaultJava}
                  onChange={(e) => setSetAsDefaultJava(e.target.checked)}
                  className="accent-[var(--accent)]"
                />
                <span>安装后设为全局默认 Java（不勾选则按 MC 版本自动匹配）</span>
              </label>
            </div>
          </section>

          {/* Progress or Error */}
          {installingJava && (
            <div className="p-3.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--accent-border)] space-y-2 animate-fade-in">
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="flex items-center gap-2 font-medium text-[var(--text-primary)] min-w-0 truncate">
                  <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)] shrink-0" />
                  <span className="truncate">
                    {javaProgress?.label || `正在准备下载 Java ${selectedMajor}...`}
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
              <AlertCircle />
              <span className="min-w-0 break-words">{installError}</span>
            </div>
          )}
        </div>

        <div className="modal-footer justify-between">
          <span className="inline-flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
            <ShieldCheck className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
            {mirrorKey === "bmclapi"
              ? "自动探测华为云 / 清华 / 南大 / 中科大等国内镜像并择优下载，失败自动回退"
              : "优先 Adoptium 官方源，不可达时自动探测并回退至国内镜像"}
          </span>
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
                <button type="button" onClick={onClose} className="btn btn-ghost">
                  关闭
                </button>
                <button
                  type="button"
                  onClick={() => void handleInstall()}
                  className="btn btn-primary"
                >
                  <Download />
                  安装 Java {selectedMajor} ({imageType.toUpperCase()})
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
