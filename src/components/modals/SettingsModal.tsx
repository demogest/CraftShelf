import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Compass,
  Download,
  ExternalLink,
  FolderInput,
  FolderOpen,
  FolderSync,
  Globe,
  HardDrive,
  LayoutGrid,
  List,
  Loader2,
  Monitor,
  Moon,
  Package,
  Palette,
  Radar,
  RefreshCw,
  Rocket,
  RotateCcw,
  ScanSearch,
  Settings2,
  Sparkles,
  Sun,
  Wand2,
  Wifi,
  X,
} from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { resolveLocale, type LocalePreference, type TranslationKey } from "../../i18n";
import { tHealth } from "../../i18n/domains/health";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";
import type {
  DetectedMcDir,
  MirrorTestResult,
  ModListViewMode,
  SettingsTab,
  ThemePreference,
} from "../../types";
import { getErrorMessage as formatAppError } from "../../utils/errors";
import { normalizePathForCompare } from "../../utils/format";
import { CurseForgeKeyField } from "../settings/CurseForgeKeyField";
import { DownloadPolicySettings } from "../settings/DownloadPolicySettings";
import { ProtocolSettings } from "../settings/ProtocolSettings";
import { Tooltip } from "../ui/Tooltip";
import { ManualUpdateNotice } from "./AppUpdateModal";

export interface SettingsModalProps {
  initialTab?: SettingsTab;
  onClose: () => void;
}

const NAV_TABS: { id: SettingsTab; labelKey: TranslationKey; icon: ReactNode }[] = [
  { id: "appearance", labelKey: "settings.tabs.appearance", icon: <Palette className="w-4 h-4 shrink-0" /> },
  { id: "launch", labelKey: "settings.tabs.launch", icon: <Rocket className="w-4 h-4 shrink-0" /> },
  { id: "sync", labelKey: "settings.tabs.sync", icon: <FolderSync className="w-4 h-4 shrink-0" /> },
  { id: "downloads", labelKey: "settings.tabs.downloads", icon: <Download className="w-4 h-4 shrink-0" /> },
  { id: "storage", labelKey: "settings.tabs.storage", icon: <HardDrive className="w-4 h-4 shrink-0" /> },
  { id: "updates", labelKey: "settings.tabs.updates", icon: <RefreshCw className="w-4 h-4 shrink-0" /> },
];

const RAM_PRESETS_MB = [2048, 3072, 4096, 6144, 8192, 12288, 16384];

const RESOLUTION_PRESETS = [
  { label: "默认 (854×480)", width: 854, height: 480 },
  { label: "720p (1280×720)", width: 1280, height: 720 },
  { label: "1080p (1920×1080)", width: 1920, height: 1080 },
];

function normalizeMirrorMode(m?: string): "auto" | "official" | "custom" {
  return m === "official" || m === "custom" ? m : "auto";
}

function normalizeUpdateChannel(c?: string): "stable" | "ci" {
  return c === "ci" ? "ci" : "stable";
}

function normalizeThemePref(t?: string): ThemePreference {
  if (t === "light" || t === "dark" || t === "system") return t;
  return "system";
}

export function SettingsModal({ initialTab = "appearance", onClose }: SettingsModalProps) {
  const { t, locale, preference: localePreference, setLocalePreference } = useTranslation();
  const config = useAppStore((s) => s.config);
  const systemEnv = useAppStore((s) => s.systemEnv);
  const runningGames = useAppStore((s) => s.runningGames);
  const modListViewMode = useAppStore((s) => s.modListViewMode);
  const setModListViewMode = useAppStore((s) => s.setModListViewMode);
  const setTheme = useAppStore((s) => s.setTheme);
  const launchProfile = useAppStore((s) => s.launchProfile);
  const saveLaunchProfile = useAppStore((s) => s.saveLaunchProfile);
  const setGameDir = useAppStore((s) => s.setGameDir);
  const setDisabledMode = useAppStore((s) => s.setDisabledMode);
  const scanCurrentGameDir = useAppStore((s) => s.scanCurrentGameDir);
  const setDownloadMirror = useAppStore((s) => s.setDownloadMirror);
  const startFeatureTour = useAppStore((s) => s.startFeatureTour);
  const startSetupWizard = useAppStore((s) => s.startSetupWizard);
  const pushToast = useAppStore((s) => s.pushToast);
  const appUpdateInfo = useAppStore((s) => s.appUpdateInfo);
  const platformCapabilities = useTaskStore((s) => s.platformCapabilities);
  const checkingAppUpdate = useAppStore((s) => s.checkingAppUpdate);
  const updatingApp = useAppStore((s) => s.updatingApp);
  const checkForAppUpdates = useAppStore((s) => s.checkForAppUpdates);
  const openAppUpdateModal = useAppStore((s) => s.openAppUpdateModal);
  const clearIgnoredAppUpdate = useAppStore((s) => s.clearIgnoredAppUpdate);
  const saveUpdateSettings = useAppStore((s) => s.saveUpdateSettings);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);
  const setMigrationPendingRestart = useAppStore((s) => s.setMigrationPendingRestart);

  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);

  // Sync tab state
  const [dirInput, setDirInput] = useState(config?.gameModsDir ?? "");
  const [detected, setDetected] = useState<DetectedMcDir[]>([]);
  const [detecting, setDetecting] = useState(false);
  const [hasDetectedOnce, setHasDetectedOnce] = useState(false);
  const [detectNonce, setDetectNonce] = useState(0);
  const [scanning, setScanning] = useState(false);

  // Launch tab state
  const [maxMemoryMb, setMaxMemoryMb] = useState(launchProfile?.maxMemoryMb ?? 4096);
  const [minMemoryMb, setMinMemoryMb] = useState(launchProfile?.minMemoryMb ?? 512);
  const [windowWidth, setWindowWidth] = useState(launchProfile?.windowWidth ?? 854);
  const [windowHeight, setWindowHeight] = useState(launchProfile?.windowHeight ?? 480);
  const [extraJvmArgs, setExtraJvmArgs] = useState(launchProfile?.extraJvmArgs ?? "");
  const [preLaunchHealthCheck, setPreLaunchHealthCheck] = useState(
    Boolean(launchProfile?.preLaunchHealthCheck),
  );
  const [savingLaunch, setSavingLaunch] = useState(false);

  // Storage tab state
  const [migrating, setMigrating] = useState(false);
  const [confirmRestartWithGames, setConfirmRestartWithGames] = useState(false);
  const migrationLocked = Boolean(migrationPendingRestart);
  const awaitingForceRestart = confirmRestartWithGames && runningGames.length > 0;

  // Updates tab state
  const [updateChannel, setUpdateChannel] = useState<"stable" | "ci">(() =>
    normalizeUpdateChannel(config?.updateChannel),
  );
  const [mirrorMode, setMirrorMode] = useState<"auto" | "official" | "custom">(() =>
    normalizeMirrorMode(config?.updateMirrorMode),
  );
  const [customMirrorUrl, setCustomMirrorUrl] = useState(config?.updateCustomMirrorUrl ?? "");
  const [customFallback, setCustomFallback] = useState(config?.updateCustomFallback ?? true);
  const [savingUpdateSettings, setSavingUpdateSettings] = useState(false);
  const [testingMirror, setTestingMirror] = useState(false);
  const [mirrorTestResult, setMirrorTestResult] = useState<MirrorTestResult | null>(null);

  useEffect(() => {
    setActiveTab(initialTab);
  }, [initialTab]);

  useEffect(() => {
    if (config?.gameModsDir !== undefined && config.gameModsDir !== null) {
      setDirInput(config.gameModsDir);
    }
  }, [config?.gameModsDir]);

  useEffect(() => {
    if (!launchProfile) return;
    setMaxMemoryMb(launchProfile.maxMemoryMb);
    setMinMemoryMb(launchProfile.minMemoryMb);
    setWindowWidth(launchProfile.windowWidth);
    setWindowHeight(launchProfile.windowHeight);
    setExtraJvmArgs(launchProfile.extraJvmArgs);
    setPreLaunchHealthCheck(Boolean(launchProfile.preLaunchHealthCheck));
  }, [launchProfile]);

  useEffect(() => {
    if (!config) return;
    setUpdateChannel(normalizeUpdateChannel(config.updateChannel));
    setMirrorMode(normalizeMirrorMode(config.updateMirrorMode));
    setCustomMirrorUrl(config.updateCustomMirrorUrl ?? "");
    setCustomFallback(config.updateCustomFallback);
  }, [
    config?.updateChannel,
    config?.updateMirrorMode,
    config?.updateCustomMirrorUrl,
    config?.updateCustomFallback,
  ]);

  const busy = scanning || migrating;
  useEscapeKey(onClose, busy);

  useEffect(() => {
    if (activeTab !== "sync") return;
    if (hasDetectedOnce && detectNonce === 0) return;

    let cancelled = false;
    setDetecting(true);
    api
      .detectMinecraftDirs()
      .then((list) => {
        if (!cancelled) {
          setDetected(list);
          setHasDetectedOnce(true);
        }
      })
      .catch((e) => {
        if (!cancelled) pushToast("error", `探测 Minecraft 目录失败: ${formatAppError(e)}`);
      })
      .finally(() => {
        if (!cancelled) setDetecting(false);
      });
    return () => {
      cancelled = true;
    };
  }, [activeTab, detectNonce, hasDetectedOnce, pushToast]);

  const handleBrowse = async () => {
    const picked = await api.pickFolder("选择 Minecraft 游戏的 mods 文件夹");
    if (picked) {
      const ok = await setGameDir(picked);
      if (ok) setDirInput(picked);
    }
  };

  const handleSaveManual = async () => {
    if (!dirInput.trim()) return;
    await setGameDir(dirInput.trim());
  };

  const handleScanIntoPreset = async () => {
    const target = dirInput.trim() || config?.gameModsDir;
    if (!target) {
      pushToast("info", "请先选择或输入一个有效的 mods 目录");
      return;
    }
    setScanning(true);
    try {
      const dirOk = await setGameDir(target);
      if (!dirOk) return;
      const stamp = new Date().toLocaleDateString("zh-CN").replace(/\//g, "-");
      const scanOk = await scanCurrentGameDir(target, `目录快照 (${stamp})`);
      if (scanOk) onClose();
    } finally {
      setScanning(false);
    }
  };

  const handleSaveLaunchProfile = async () => {
    const clampedMax = Math.max(512, Math.round(Number(maxMemoryMb) || 4096));
    const clampedMin = Math.max(256, Math.min(clampedMax, Math.round(Number(minMemoryMb) || 512)));
    const clampedWidth = Math.max(320, Math.round(Number(windowWidth) || 854));
    const clampedHeight = Math.max(240, Math.round(Number(windowHeight) || 480));

    setMaxMemoryMb(clampedMax);
    setMinMemoryMb(clampedMin);
    setWindowWidth(clampedWidth);
    setWindowHeight(clampedHeight);

    setSavingLaunch(true);
    try {
      await saveLaunchProfile({
        playerName: launchProfile?.playerName ?? "Player",
        javaPath: launchProfile?.javaPath ?? null,
        maxMemoryMb: clampedMax,
        minMemoryMb: clampedMin,
        windowWidth: clampedWidth,
        windowHeight: clampedHeight,
        extraJvmArgs: extraJvmArgs.trim(),
        preLaunchHealthCheck,
      });
    } finally {
      setSavingLaunch(false);
    }
  };

  const handleResetLaunchDefaults = () => {
    setMaxMemoryMb(systemEnv?.recommendedMaxMb ?? 4096);
    setMinMemoryMb(systemEnv?.recommendedMinMb ?? 512);
    setWindowWidth(854);
    setWindowHeight(480);
    setExtraJvmArgs("");
    setPreLaunchHealthCheck(false);
  };

  const handleRestartApp = async () => {
    if (runningGames.length > 0 && !confirmRestartWithGames) {
      setConfirmRestartWithGames(true);
      return;
    }
    try {
      await api.restartApp();
    } catch (e) {
      pushToast("error", `重启应用失败: ${formatAppError(e)}`);
    }
  };

  const handleMigrateDataDir = async (usePortable: boolean) => {
    if (migrationLocked) return;
    let targetDir: string | null = null;
    if (!usePortable) {
      targetDir = await api.pickFolder("选择新的 CraftShelf 数据与模组仓库目录（可放在 D:/E: 盘）");
      if (!targetDir) return;
    }
    setMigrating(true);
    try {
      const res = await api.migrateDataDir(targetDir, usePortable);
      setMigrationPendingRestart(res);
      pushToast(
        "info",
        `已迁移 ${res.copiedFiles} 个仓库与数据库文件至 ${res.newDataDir}，已暂停当前会话写入，请点击「立即重启」生效`,
        { durationMs: 8000 },
      );
    } catch (e) {
      pushToast("error", `迁移失败: ${formatAppError(e)}`);
    } finally {
      setMigrating(false);
    }
  };

  const currentTheme = normalizeThemePref(config?.theme);
  const currentMode = config?.disabledMode ?? "omit";
  const currentDownloadMirror = config?.downloadMirror === "official" ? "official" : "bmclapi";
  const autoCheckEnabled = config?.updateAutoCheck ?? true;
  const installKindLabel = config?.installKind === "nsis" ? "安装版" : "便携版";

  const handleManualCheckUpdate = async () => {
    const info = await checkForAppUpdates(false);
    if (info?.hasUpdate) {
      onClose();
    }
  };

  const handleToggleAutoCheck = async () => {
    const savedMode = normalizeMirrorMode(config?.updateMirrorMode);
    setSavingUpdateSettings(true);
    try {
      await saveUpdateSettings({
        autoCheck: !autoCheckEnabled,
        channel: updateChannel,
        mirrorMode: savedMode,
        customMirrorUrl: config?.updateCustomMirrorUrl ?? null,
        customFallback: config?.updateCustomFallback ?? true,
      });
    } finally {
      setSavingUpdateSettings(false);
    }
  };

  const handleSelectUpdateChannel = async (channel: "stable" | "ci") => {
    if (channel === updateChannel) return;
    const prev = updateChannel;
    const savedMode = normalizeMirrorMode(config?.updateMirrorMode);
    setUpdateChannel(channel);
    setMirrorTestResult(null);
    setSavingUpdateSettings(true);
    try {
      const ok = await saveUpdateSettings({
        autoCheck: autoCheckEnabled,
        channel,
        mirrorMode: savedMode,
        customMirrorUrl: config?.updateCustomMirrorUrl ?? null,
        customFallback: config?.updateCustomFallback ?? true,
      });
      if (!ok) {
        setUpdateChannel(prev);
      } else {
        void checkForAppUpdates(true);
      }
    } finally {
      setSavingUpdateSettings(false);
    }
  };

  const handleSelectMirrorMode = async (mode: "auto" | "official" | "custom") => {
    setMirrorMode(mode);
    setMirrorTestResult(null);
    if (mode === "custom") {
      return;
    }
    setSavingUpdateSettings(true);
    try {
      const ok = await saveUpdateSettings({
        autoCheck: autoCheckEnabled,
        channel: updateChannel,
        mirrorMode: mode,
        customMirrorUrl: config?.updateCustomMirrorUrl ?? null,
        customFallback: config?.updateCustomFallback ?? true,
      });
      if (!ok) {
        setMirrorMode(normalizeMirrorMode(config?.updateMirrorMode));
      }
    } finally {
      setSavingUpdateSettings(false);
    }
  };

  const handleSaveCustomMirror = async () => {
    const trimmed = customMirrorUrl.trim();
    if (!trimmed) {
      pushToast("info", "请输入自定义加速镜像站地址");
      return;
    }
    setSavingUpdateSettings(true);
    try {
      await saveUpdateSettings({
        autoCheck: autoCheckEnabled,
        channel: updateChannel,
        mirrorMode: "custom",
        customMirrorUrl: trimmed,
        customFallback,
      });
    } finally {
      setSavingUpdateSettings(false);
    }
  };

  const handleTestMirror = async () => {
    const trimmed = customMirrorUrl.trim();
    if (mirrorMode === "custom" && !trimmed) {
      pushToast("info", "请先输入自定义加速镜像站地址");
      return;
    }
    setTestingMirror(true);
    setMirrorTestResult(null);
    try {
      const res = await api.testUpdateMirror(
        mirrorMode,
        mirrorMode === "custom" ? trimmed : null,
        updateChannel,
      );
      setMirrorTestResult(res);
    } catch (e) {
      setMirrorTestResult({
        ok: false,
        sourceLabel: mirrorMode === "custom" ? trimmed : mirrorMode,
        latencyMs: 0,
        latestVersion: null,
        error: formatAppError(e),
      });
    } finally {
      setTestingMirror(false);
    }
  };

  const launchDirty =
    launchProfile != null &&
    (maxMemoryMb !== launchProfile.maxMemoryMb ||
      minMemoryMb !== launchProfile.minMemoryMb ||
      windowWidth !== launchProfile.windowWidth ||
      windowHeight !== launchProfile.windowHeight ||
      extraJvmArgs.trim() !== (launchProfile.extraJvmArgs ?? "").trim() ||
      preLaunchHealthCheck !== Boolean(launchProfile.preLaunchHealthCheck));

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-[760px] h-[min(540px,86vh)]">
        {/* Compact Modal Header */}
        <div className="shrink-0 h-12 px-5 border-b border-[var(--border-subtle)] flex items-center justify-between gap-3">
          <div className="flex items-center gap-2 min-w-0">
            <Settings2 className="w-4 h-4 text-[var(--text-muted)] shrink-0" />
            <h2 id="settings-title" className="text-sm font-semibold text-[var(--text-primary)] truncate">
              {t("settings.title")}
            </h2>
          </div>
          <Tooltip content={t("common.closeWithEsc")} side="bottom">
            <button
              type="button"
              aria-label={t("common.close")}
              disabled={busy}
              onClick={onClose}
              className="modal-close"
            >
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Left Sidebar + Tab Content */}
        <div className="flex-1 min-h-0 flex overflow-hidden">
          <nav
            role="tablist"
            aria-orientation="vertical"
            aria-label={t("settings.categoriesAria")}
            className="w-[172px] shrink-0 border-r border-[var(--border-subtle)] bg-[var(--bg-sidebar)] p-2 flex flex-col gap-0.5 overflow-y-auto"
          >
            {NAV_TABS.map((tab) => {
              const active = activeTab === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  id={`settings-tab-${tab.id}`}
                  aria-selected={active}
                  aria-controls={`settings-panel-${tab.id}`}
                  onClick={() => setActiveTab(tab.id)}
                  className={`w-full h-8 px-2.5 rounded-[var(--radius-md)] flex items-center gap-2 text-xs transition-colors text-left ${
                    active
                      ? "bg-[var(--accent-soft)] text-[var(--accent-text)] font-semibold"
                      : "text-[var(--text-secondary)] font-medium hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  <span className={active ? "text-[var(--accent-text)]" : "text-[var(--text-muted)]"}>
                    {tab.icon}
                  </span>
                  <span className="flex-1 truncate">{t(tab.labelKey)}</span>
                  {tab.id === "updates" && appUpdateInfo?.hasUpdate && (
                    <span
                      aria-label={t("settings.updates.hasNewVersionAria")}
                      className="w-1.5 h-1.5 rounded-full bg-[var(--accent)] shrink-0"
                    />
                  )}
                </button>
              );
            })}
          </nav>

          <div
            role="tabpanel"
            id={`settings-panel-${activeTab}`}
            aria-labelledby={`settings-tab-${activeTab}`}
            className="flex-1 min-w-0 overflow-y-auto p-5 text-xs"
          >
            {/* ── Tab 1: Appearance & General ── */}
            {activeTab === "appearance" && (
              <div className="space-y-6">
                <section className="space-y-2.5" aria-labelledby="settings-language-heading">
                  <div className="space-y-0.5">
                    <h3 id="settings-language-heading" className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                      <Globe className="w-3.5 h-3.5 text-[var(--text-muted)] shrink-0" />
                      {t("settings.language.heading")}
                    </h3>
                    <p className="field-hint">{t("settings.language.hint")}</p>
                  </div>
                  <div role="radiogroup" aria-labelledby="settings-language-heading" className="grid grid-cols-3 gap-2">
                    {(
                      [
                        {
                          id: "system" as LocalePreference,
                          title: t("settings.language.system"),
                          desc: t("settings.language.systemDesc", {
                            locale: resolveLocale("system") === "en-US" ? "English" : "简体中文",
                          }),
                          icon: <Monitor className="w-4 h-4 shrink-0" />,
                        },
                        {
                          id: "zh-CN" as LocalePreference,
                          title: t("settings.language.zhCN"),
                          desc: t("settings.language.zhCNDesc"),
                          icon: <Globe className="w-4 h-4 shrink-0" />,
                        },
                        {
                          id: "en-US" as LocalePreference,
                          title: t("settings.language.enUS"),
                          desc: t("settings.language.enUSDesc"),
                          icon: <Globe className="w-4 h-4 shrink-0" />,
                        },
                      ] as const
                    ).map((opt) => {
                      const active = localePreference === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          role="radio"
                          aria-checked={active}
                          onClick={() => setLocalePreference(opt.id)}
                          className={`p-3 rounded-[var(--radius-lg)] border text-left space-y-1.5 transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span
                              className={
                                active ? "text-[var(--accent-text)]" : "text-[var(--text-muted)]"
                              }
                            >
                              {opt.icon}
                            </span>
                            <span
                              aria-hidden="true"
                              className={`w-3.5 h-3.5 rounded-full border-2 grid place-items-center ${
                                active ? "border-[var(--accent)]" : "border-[var(--border-strong)]"
                              }`}
                            >
                              {active && <span className="w-1.5 h-1.5 rounded-full bg-[var(--accent)]" />}
                            </span>
                          </div>
                          <div>
                            <div className="font-semibold text-[var(--text-primary)]">{opt.title}</div>
                            <div className="text-[11px] text-[var(--text-muted)] mt-0.5">{opt.desc}</div>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </section>

                <section className="space-y-2.5 pt-5 border-t border-[var(--border-subtle)]" aria-labelledby="settings-theme-heading">
                  <div className="space-y-0.5">
                    <h3 id="settings-theme-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      {t("settings.appearance.themeHeading")}
                    </h3>
                    <p className="field-hint">{t("settings.appearance.themeHint")}</p>
                  </div>
                  <div role="radiogroup" aria-labelledby="settings-theme-heading" className="grid grid-cols-3 gap-2">
                    {(
                      [
                        {
                          id: "system" as ThemePreference,
                          title: t("settings.appearance.themeSystem"),
                          desc: t("settings.appearance.themeSystemDesc"),
                          icon: <Monitor className="w-4 h-4 shrink-0" />,
                        },
                        {
                          id: "light" as ThemePreference,
                          title: t("settings.appearance.themeLight"),
                          desc: t("settings.appearance.themeLightDesc"),
                          icon: <Sun className="w-4 h-4 shrink-0" />,
                        },
                        {
                          id: "dark" as ThemePreference,
                          title: t("settings.appearance.themeDark"),
                          desc: t("settings.appearance.themeDarkDesc"),
                          icon: <Moon className="w-4 h-4 shrink-0" />,
                        },
                      ] as const
                    ).map((opt) => {
                      const active = currentTheme === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          role="radio"
                          aria-checked={active}
                          onClick={() => void setTheme(opt.id)}
                          className={`p-3 rounded-[var(--radius-lg)] border text-left space-y-1.5 transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span
                              className={
                                active ? "text-[var(--accent-text)]" : "text-[var(--text-muted)]"
                              }
                            >
                              {opt.icon}
                            </span>
                            <span
                              aria-hidden="true"
                              className={`w-3.5 h-3.5 rounded-full border-2 grid place-items-center ${
                                active ? "border-[var(--accent)]" : "border-[var(--border-strong)]"
                              }`}
                            >
                              {active && <span className="w-1.5 h-1.5 rounded-full bg-[var(--accent)]" />}
                            </span>
                          </div>
                          <div>
                            <div className="font-semibold text-[var(--text-primary)]">{opt.title}</div>
                            <div className="text-[11px] text-[var(--text-muted)] mt-0.5">{opt.desc}</div>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </section>

                <section
                  className="space-y-2.5 pt-5 border-t border-[var(--border-subtle)]"
                  aria-labelledby="settings-viewmode-heading"
                >
                  <div className="space-y-0.5">
                    <h3 id="settings-viewmode-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      {t("settings.appearance.viewModeHeading")}
                    </h3>
                    <p className="field-hint">{t("settings.appearance.viewModeHint")}</p>
                  </div>
                  <div role="radiogroup" aria-labelledby="settings-viewmode-heading" className="grid grid-cols-2 gap-2">
                    {(
                      [
                        {
                          id: "list" as ModListViewMode,
                          title: t("settings.appearance.viewListTitle"),
                          desc: t("settings.appearance.viewListDesc"),
                          icon: <List className="w-4 h-4 shrink-0" />,
                        },
                        {
                          id: "grid" as ModListViewMode,
                          title: t("settings.appearance.viewGridTitle"),
                          desc: t("settings.appearance.viewGridDesc"),
                          icon: <LayoutGrid className="w-4 h-4 shrink-0" />,
                        },
                      ] as const
                    ).map((opt) => {
                      const active = modListViewMode === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          role="radio"
                          aria-checked={active}
                          onClick={() => setModListViewMode(opt.id)}
                          className={`p-3 rounded-[var(--radius-lg)] border text-left flex items-start gap-2.5 transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          <span
                            className={`mt-0.5 ${
                              active ? "text-[var(--accent-text)]" : "text-[var(--text-muted)]"
                            }`}
                          >
                            {opt.icon}
                          </span>
                          <span className="min-w-0">
                            <span className="block font-semibold text-[var(--text-primary)]">{opt.title}</span>
                            <span className="block text-[11px] text-[var(--text-muted)] mt-0.5 leading-relaxed">
                              {opt.desc}
                            </span>
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </section>

                <section
                  className="space-y-2.5 pt-5 border-t border-[var(--border-subtle)]"
                  aria-labelledby="settings-guide-heading"
                >
                  <div className="space-y-0.5">
                    <h3 id="settings-guide-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      {t("settings.appearance.guideHeading")}
                    </h3>
                    <p className="field-hint">{t("settings.appearance.guideHint")}</p>
                  </div>
                  <div className="flex items-center gap-2 flex-wrap">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        onClose();
                        startFeatureTour();
                      }}
                      className="btn btn-secondary"
                    >
                      <Compass />
                      {t("settings.appearance.replayTour")}
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        onClose();
                        startSetupWizard();
                      }}
                      className="btn btn-secondary"
                    >
                      <Wand2 />
                      {t("settings.appearance.openWizard")}
                    </button>
                  </div>
                </section>
              </div>
            )}

            {/* ── Tab 2: Launch Configuration ── */}
            {activeTab === "launch" && (
              <div className="space-y-5">
                <section className="space-y-3" aria-labelledby="settings-memory-heading">
                  <div className="flex items-baseline justify-between gap-2 flex-wrap">
                    <div className="space-y-0.5">
                      <h3 id="settings-memory-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                        JVM 内存分配
                      </h3>
                      <p className="field-hint">
                        控制 Minecraft 进程的最大与初始堆内存（单位 MB）。
                      </p>
                    </div>
                    {systemEnv && (
                      <span className="text-[11px] font-mono tabular-nums text-[var(--text-muted)]">
                        物理内存 {(systemEnv.totalMemoryMb / 1024).toFixed(0)} GB · 建议{" "}
                        {systemEnv.recommendedMinMb}–{systemEnv.recommendedMaxMb} MB
                      </span>
                    )}
                  </div>

                  {/* Quick RAM preset pills */}
                  <div className="flex items-center gap-1.5 flex-wrap" role="group" aria-label="快捷最大内存档位">
                    {RAM_PRESETS_MB.map((mb) => {
                      const active = maxMemoryMb === mb;
                      return (
                        <button
                          key={mb}
                          type="button"
                          aria-pressed={active}
                          onClick={() => {
                            setMaxMemoryMb(mb);
                            if (minMemoryMb > mb) setMinMemoryMb(Math.min(512, mb));
                          }}
                          className={`h-7 px-2.5 rounded-[var(--radius-md)] border text-xs font-mono tabular-nums transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)] font-semibold"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          {mb / 1024} GB
                        </button>
                      );
                    })}
                  </div>

                  <div className="grid grid-cols-2 gap-3">
                    <div className="field">
                      <label htmlFor="settings-max-mem" className="field-label">
                        最大内存 -Xmx (MB)
                      </label>
                      <input
                        id="settings-max-mem"
                        type="number"
                        min={512}
                        step={256}
                        value={maxMemoryMb}
                        onChange={(e) => setMaxMemoryMb(Number(e.target.value))}
                        className="input h-8 font-mono tabular-nums"
                      />
                    </div>
                    <div className="field">
                      <label htmlFor="settings-min-mem" className="field-label">
                        初始内存 -Xms (MB)
                      </label>
                      <input
                        id="settings-min-mem"
                        type="number"
                        min={256}
                        step={256}
                        value={minMemoryMb}
                        onChange={(e) => setMinMemoryMb(Number(e.target.value))}
                        className="input h-8 font-mono tabular-nums"
                      />
                    </div>
                  </div>
                </section>

                <section
                  className="space-y-3 pt-5 border-t border-[var(--border-subtle)]"
                  aria-labelledby="settings-window-heading"
                >
                  <div className="space-y-0.5">
                    <h3 id="settings-window-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      默认游戏窗口分辨率
                    </h3>
                    <p className="field-hint">启动游戏时的初始窗口尺寸，可在游戏内随时切换全屏。</p>
                  </div>

                  <div className="flex items-center gap-1.5 flex-wrap">
                    {RESOLUTION_PRESETS.map((res) => {
                      const active = windowWidth === res.width && windowHeight === res.height;
                      return (
                        <button
                          key={res.label}
                          type="button"
                          onClick={() => {
                            setWindowWidth(res.width);
                            setWindowHeight(res.height);
                          }}
                          className={`h-7 px-2.5 rounded-[var(--radius-md)] border text-[11px] transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)] font-semibold"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                          }`}
                        >
                          {res.label}
                        </button>
                      );
                    })}
                  </div>

                  <div className="grid grid-cols-2 gap-3">
                    <div className="field">
                      <label htmlFor="settings-win-width" className="field-label">
                        窗口宽度 (px)
                      </label>
                      <input
                        id="settings-win-width"
                        type="number"
                        min={320}
                        step={1}
                        value={windowWidth}
                        onChange={(e) => setWindowWidth(Number(e.target.value))}
                        className="input h-8 font-mono tabular-nums"
                      />
                    </div>
                    <div className="field">
                      <label htmlFor="settings-win-height" className="field-label">
                        窗口高度 (px)
                      </label>
                      <input
                        id="settings-win-height"
                        type="number"
                        min={240}
                        step={1}
                        value={windowHeight}
                        onChange={(e) => setWindowHeight(Number(e.target.value))}
                        className="input h-8 font-mono tabular-nums"
                      />
                    </div>
                  </div>
                </section>

                <section
                  className="space-y-3 pt-5 border-t border-[var(--border-subtle)]"
                  aria-labelledby="settings-jvm-heading"
                >
                  <div className="field">
                    <label htmlFor="settings-extra-jvm" className="field-label">
                      额外 JVM 启动参数
                    </label>
                    <input
                      id="settings-extra-jvm"
                      type="text"
                      value={extraJvmArgs}
                      onChange={(e) => setExtraJvmArgs(e.target.value)}
                      placeholder="例如：-XX:+UseG1GC -XX:+UnlockExperimentalVMOptions"
                      className="input h-8 font-mono text-[11px]"
                    />
                    <p className="field-hint">
                      按空格分隔，将追加至 Java 启动命令行（留空则使用默认优化参数）。
                    </p>
                  </div>

                  <div className="pt-2">
                    <label className="flex items-start gap-2.5 cursor-pointer select-none">
                      <input
                        id="settings-pre-launch-health-check"
                        type="checkbox"
                        checked={preLaunchHealthCheck}
                        disabled={savingLaunch || migrationLocked}
                        onChange={(e) => setPreLaunchHealthCheck(e.target.checked)}
                        className="mt-0.5 size-4 shrink-0 accent-[var(--accent)]"
                      />
                      <span className="min-w-0 space-y-0.5">
                        <span className="block text-xs font-medium text-[var(--text-primary)]">
                          {tHealth(locale, "preLaunchGateLabel")}
                        </span>
                        <span className="block text-[11px] leading-relaxed text-[var(--text-muted)]">
                          {tHealth(locale, "preLaunchGateHint")}
                        </span>
                      </span>
                    </label>
                  </div>

                  <div className="flex items-center justify-between gap-2 pt-1">
                    <button
                      type="button"
                      disabled={savingLaunch}
                      onClick={handleResetLaunchDefaults}
                      className="btn btn-ghost btn-sm text-[var(--text-muted)]"
                    >
                      <RotateCcw />
                      恢复推荐值
                    </button>
                    <button
                      type="button"
                      disabled={savingLaunch || migrationLocked}
                      onClick={() => void handleSaveLaunchProfile()}
                      className="btn btn-primary"
                    >
                      {savingLaunch ? <Loader2 className="animate-spin" /> : <Check />}
                      {savingLaunch ? "保存中..." : launchDirty ? "保存启动配置" : "保存配置"}
                    </button>
                  </div>
                </section>
              </div>
            )}

            {/* ── Tab 3: Mod Sync ── */}
            {activeTab === "sync" && (
              <div className="space-y-5">
                <section className="space-y-3" aria-labelledby="settings-dir-heading">
                  <div className="space-y-0.5">
                    <h3 id="settings-dir-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      默认外部 mods 目录（兼容与扫描用）
                    </h3>
                    <p className="field-hint">用于兼容旧配置和快速扫描外部启动器的模组。</p>
                  </div>
                  <div className="callout callout-info">
                    <FolderSync />
                    <span>现在每个预设都支持独立绑定到各自的游戏版本或 mods 目录，互不覆盖；同一版本下可创建多个预设互相切换。</span>
                  </div>

                  <div className="field">
                    <label htmlFor="settings-mods-dir" className="sr-only">
                      默认外部 mods 目录路径
                    </label>
                    <div className="flex items-center gap-2">
                      <input
                        id="settings-mods-dir"
                        type="text"
                        value={dirInput}
                        onChange={(e) => setDirInput(e.target.value)}
                        placeholder="例如：C:\Users\...\AppData\Roaming\.minecraft\mods"
                        className="input h-8 flex-1 min-w-0 font-mono text-[11px]"
                      />
                      <button type="button" disabled={migrationLocked} onClick={() => void handleBrowse()} className="btn btn-secondary">
                        <FolderOpen />
                        浏览...
                      </button>
                      <button
                        type="button"
                        disabled={!dirInput.trim() || migrationLocked}
                        onClick={() => void handleSaveManual()}
                        className="btn btn-primary"
                      >
                        保存
                      </button>
                    </div>
                  </div>

                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="section-label">
                        <Radar className="w-3.5 h-3.5" />
                        自动探测到的本机目录
                      </span>
                      <button
                        type="button"
                        onClick={() => setDetectNonce((n) => n + 1)}
                        className="btn btn-ghost btn-sm -mr-2"
                      >
                        <RefreshCw className={detecting ? "animate-spin" : ""} />
                        {detecting ? "探测中..." : "重新探测"}
                      </button>
                    </div>
                    {detecting && detected.length === 0 ? (
                      <div className="space-y-1.5" role="status" aria-label="正在探测">
                        <div className="skeleton h-10 w-full rounded-lg" />
                        <div className="skeleton h-10 w-full rounded-lg" />
                      </div>
                    ) : detected.length === 0 ? (
                      <div className="callout text-[11px] leading-relaxed">
                        <Radar />
                        <span>未在常见位置自动发现 .minecraft/mods 目录，请点击上方「浏览...」手动选择。</span>
                      </div>
                    ) : (
                      <div className="space-y-1.5 max-h-36 overflow-y-auto pr-0.5">
                        {detected.map((item) => {
                          const isSelectedDir =
                            config?.gameModsDir != null &&
                            normalizePathForCompare(config.gameModsDir) ===
                              normalizePathForCompare(item.path);
                          return (
                            <button
                              key={item.path}
                              type="button"
                              aria-pressed={isSelectedDir}
                              onClick={async () => {
                                const ok = await setGameDir(item.path);
                                if (ok) setDirInput(item.path);
                              }}
                              className={`w-full text-left px-3 py-2 rounded-[var(--radius-lg)] border transition-colors flex items-center justify-between gap-3 ${
                                isSelectedDir
                                  ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                                  : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                              }`}
                            >
                              <div className="min-w-0">
                                <div className="flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
                                  <span className="truncate">{item.label}</span>
                                  {isSelectedDir && (
                                    <span className="badge badge-accent shrink-0">
                                      <Check />
                                      当前
                                    </span>
                                  )}
                                </div>
                                <div
                                  className="font-mono text-[10px] leading-4 text-[var(--text-muted)] truncate"
                                  title={item.path}
                                >
                                  {item.path}
                                </div>
                              </div>
                              <span className="badge shrink-0 tabular-nums">{item.jarCount} 个 .jar</span>
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </div>

                  {/* One-click scan */}
                  <div className="flex items-center justify-between gap-3 p-3 rounded-[var(--radius-lg)] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                    <div className="flex items-start gap-2.5 min-w-0">
                      <ScanSearch className="w-4 h-4 mt-0.5 shrink-0 text-[var(--text-muted)]" />
                      <div className="min-w-0 space-y-0.5">
                        <div className="font-medium text-[var(--text-primary)]">一键接管现有 mods 文件夹</div>
                        <div className="text-[11px] leading-relaxed text-[var(--text-muted)]">
                          并行扫描目录内全部现有 .jar，自动去重入库并生成一个「目录快照」预设
                        </div>
                      </div>
                    </div>
                    <Tooltip content={!dirInput.trim() && !scanning ? "请先填写或选择 mods 目录" : null}>
                      <span className="inline-flex shrink-0">
                        <button
                          type="button"
                          disabled={scanning || !dirInput.trim() || migrationLocked}
                          onClick={() => void handleScanIntoPreset()}
                          className="btn btn-secondary"
                        >
                          {scanning ? <Loader2 className="animate-spin" /> : <ScanSearch />}
                          {scanning ? "扫描中..." : "扫描并建预设"}
                        </button>
                      </span>
                    </Tooltip>
                  </div>
                </section>

                <section
                  className="space-y-2.5 pt-5 border-t border-[var(--border-subtle)]"
                  aria-labelledby="settings-mode-heading"
                >
                  <div className="space-y-0.5">
                    <h3 id="settings-mode-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      已禁用模组的同步策略
                    </h3>
                    <p className="field-hint">决定预设中被禁用的模组如何出现在游戏目录中，修改后下次同步生效。</p>
                  </div>
                  <div role="radiogroup" aria-labelledby="settings-mode-heading" className="grid grid-cols-2 gap-2.5">
                    {(
                      [
                        {
                          id: "omit",
                          title: "干净模式（推荐）",
                          desc: <>已禁用的模组不放入游戏目录，仅保存在预设清单与仓库中。</>,
                        },
                        {
                          id: "rename_disabled",
                          title: ".disabled 后缀模式",
                          desc: (
                            <>
                              已禁用模组保留在游戏目录中，并自动重命名为{" "}
                              <code className="px-1 rounded bg-[var(--bg-hover)] text-[10px]">.jar.disabled</code>。
                            </>
                          ),
                        },
                      ] as const
                    ).map((opt) => {
                      const active = currentMode === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          role="radio"
                          aria-checked={active}
                          onClick={() => void setDisabledMode(opt.id)}
                          className={`p-3 rounded-[var(--radius-lg)] border text-left flex items-start gap-2.5 transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          <span
                            aria-hidden="true"
                            className={`mt-0.5 w-3.5 h-3.5 rounded-full border-2 shrink-0 grid place-items-center transition-colors ${
                              active ? "border-[var(--accent)]" : "border-[var(--border-strong)]"
                            }`}
                          >
                            {active && <span className="w-1.5 h-1.5 rounded-full bg-[var(--accent)]" />}
                          </span>
                          <span className="min-w-0 space-y-1">
                            <span className="block font-semibold text-[var(--text-primary)]">{opt.title}</span>
                            <span className="block text-[11px] text-[var(--text-secondary)] leading-relaxed">
                              {opt.desc}
                            </span>
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </section>
              </div>
            )}

            {/* ── Tab 4: Downloads & Services ── */}
            {activeTab === "downloads" && (
              <div className="space-y-6">
                <section className="space-y-2.5" aria-labelledby="settings-dl-mirror-heading">
                  <div className="space-y-0.5">
                    <h3 id="settings-dl-mirror-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      {t("settings.downloads.mirrorHeading")}
                    </h3>
                    <p className="field-hint">{t("settings.downloads.mirrorHint")}</p>
                  </div>

                  <div role="radiogroup" aria-labelledby="settings-dl-mirror-heading" className="grid grid-cols-2 gap-2.5">
                    {(
                      [
                        {
                          id: "bmclapi" as const,
                          title: t("settings.downloads.bmclapiTitle"),
                          tag: t("common.recommended"),
                          desc: t("settings.downloads.bmclapiDesc"),
                        },
                        {
                          id: "official" as const,
                          title: t("settings.downloads.officialTitle"),
                          tag: null,
                          desc: t("settings.downloads.officialDesc"),
                        },
                      ] as const
                    ).map((m) => {
                      const active = currentDownloadMirror === m.id;
                      return (
                        <button
                          key={m.id}
                          type="button"
                          role="radio"
                          aria-checked={active}
                          onClick={() => void setDownloadMirror(m.id)}
                          className={`p-3 rounded-[var(--radius-lg)] border text-left flex items-start gap-2.5 transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          <span
                            aria-hidden="true"
                            className={`mt-0.5 w-3.5 h-3.5 rounded-full border-2 shrink-0 grid place-items-center transition-colors ${
                              active ? "border-[var(--accent)]" : "border-[var(--border-strong)]"
                            }`}
                          >
                            {active && <span className="w-1.5 h-1.5 rounded-full bg-[var(--accent)]" />}
                          </span>
                          <span className="min-w-0 space-y-1">
                            <span className="flex items-center gap-1.5 font-semibold text-[var(--text-primary)]">
                              {m.title}
                              {m.tag && <span className="badge badge-accent">{m.tag}</span>}
                            </span>
                            <span className="block text-[11px] text-[var(--text-secondary)] leading-relaxed">
                              {m.desc}
                            </span>
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </section>

                <DownloadPolicySettings />

                <section
                  className="pt-5 border-t border-[var(--border-subtle)]"
                  aria-label="CurseForge API Key 配置"
                >
                  <CurseForgeKeyField />
                </section>
                <ProtocolSettings />
              </div>
            )}

            {/* ── Tab 5: Data & Storage ── */}
            {activeTab === "storage" && (
              <div className="space-y-4">
                <section className="space-y-3" aria-labelledby="settings-data-heading">
                  <div className="space-y-0.5">
                    <h3 id="settings-data-heading" className="text-xs font-semibold text-[var(--text-primary)]">
                      中央模组库与数据库位置
                    </h3>
                    <p className="field-hint">支持迁出 C 盘或切换为便携模式，迁移完成后需重启应用生效。</p>
                  </div>

                  {config?.dataDir ? (
                    <>
                      <div className="well px-3 py-2.5 flex items-center justify-between gap-3">
                        <div className="min-w-0">
                          <div className="text-[11px] text-[var(--text-muted)]">当前数据目录</div>
                          <div
                            className="font-mono text-[11px] text-[var(--text-primary)] truncate select-text"
                            title={config.dataDir}
                          >
                            {config.dataDir}
                          </div>
                        </div>
                        <button
                          type="button"
                          onClick={() =>
                            void api
                              .openFolderInExplorer(config.dataDir)
                              .catch((e) => pushToast("error", `打开目录失败: ${formatAppError(e)}`))
                          }
                          className="btn btn-secondary btn-sm shrink-0"
                        >
                          <ExternalLink />
                          打开目录
                        </button>
                      </div>

                      <div className="flex items-center gap-2 flex-wrap">
                        <button
                          type="button"
                          disabled={migrating || migrationLocked}
                          onClick={() => void handleMigrateDataDir(true)}
                          className="btn btn-soft"
                        >
                          {migrating ? <Loader2 className="animate-spin" /> : <Package />}
                          {migrating ? "正在迁移..." : "迁至当前程序目录（便携模式）"}
                        </button>
                        <button
                          type="button"
                          disabled={migrating || migrationLocked}
                          onClick={() => void handleMigrateDataDir(false)}
                          className="btn btn-secondary"
                        >
                          <FolderInput />
                          迁移到其他磁盘目录...
                        </button>
                      </div>

                      {migrationPendingRestart && (
                        <div className="callout callout-warning flex-col gap-2" role="alert">
                          <div className="w-full flex items-center justify-between gap-3">
                            <span className="flex items-start gap-1.5 min-w-0 text-[11px] text-[var(--text-primary)]">
                              <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5 text-[var(--warning)]" />
                              <span className="min-w-0 space-y-0.5">
                                <span className="block font-semibold">
                                  已迁移待重启 · 当前会话已暂停写入操作
                                </span>
                                <span
                                  className="block truncate font-mono text-[10px] text-[var(--text-secondary)]"
                                  title={migrationPendingRestart.newDataDir}
                                >
                                  新目录：{migrationPendingRestart.newDataDir}（已复制{" "}
                                  {migrationPendingRestart.copiedFiles} 个文件）
                                </span>
                              </span>
                            </span>
                            <button
                              type="button"
                              onClick={() => void handleRestartApp()}
                              className={`btn btn-sm shrink-0 ${
                                awaitingForceRestart
                                  ? "text-white font-semibold bg-amber-500 hover:bg-amber-400"
                                  : "btn-primary"
                              }`}
                            >
                              <RotateCcw />
                              {awaitingForceRestart ? "确认强制重启" : "立即重启生效"}
                            </button>
                          </div>
                          <p className="w-full text-[11px] text-[var(--text-secondary)] leading-relaxed">
                            为防止数据继续写入旧目录导致不一致，重启前已锁定预设、模组库与配置写入。
                          </p>
                          {runningGames.length > 0 && (
                            <div className="w-full flex items-start gap-1.5 text-[11px] leading-relaxed text-amber-600 dark:text-amber-300">
                              <AlertTriangle className="w-3.5 h-3.5 mt-0.5 shrink-0" />
                              <span>
                                当前有 {runningGames.length} 个游戏实例正在运行，重启将中断游戏日志监控，建议先关闭游戏后再重启。
                              </span>
                            </div>
                          )}
                        </div>
                      )}
                    </>
                  ) : (
                    <div className="callout text-[11px]">正在读取数据目录信息...</div>
                  )}
                </section>
              </div>
            )}

            {/* ── Tab 6: App Updates ── */}
            {activeTab === "updates" && !platformCapabilities && (
              <p role="status" className="field-hint">{t("common.loading")}</p>
            )}
            {activeTab === "updates" && platformCapabilities && !platformCapabilities.appUpdaterSupported && (
              <div className="space-y-3">
                <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                  CraftShelf v{config?.appVersion || "—"}
                </h3>
                <ManualUpdateNotice capabilities={platformCapabilities} />
              </div>
            )}
            {activeTab === "updates" && platformCapabilities?.appUpdaterSupported && (
              <div className="space-y-4">
                <div className="space-y-0.5">
                  <h3 className="text-xs font-semibold text-[var(--text-primary)]">应用更新与加速镜像</h3>
                  <p className="field-hint">
                    通过 Ed25519 签名验证与 SHA-256 校验安全升级，支持内置加速源与自定义镜像站。
                  </p>
                </div>

                {/* Version + Check Update + Ignored Version */}
                <div className="well px-3.5 py-2.5 flex items-center justify-between gap-3 flex-wrap">
                  <div className="min-w-0 space-y-1">
                    <div className="flex items-center gap-2 flex-wrap">
                      <span className="font-semibold text-[var(--text-primary)]">
                        CraftShelf v{config?.appVersion || "—"}
                      </span>
                      <span className="badge">{installKindLabel}</span>
                      <span
                        className={`badge ${
                          config?.buildChannel === "ci" ? "badge-warning" : ""
                        }`}
                      >
                        {config?.buildChannel === "ci"
                          ? `CI 构建${config.buildCommit ? ` · ${config.buildCommit}` : ""}`
                          : "稳定版"}
                      </span>
                      {appUpdateInfo?.hasUpdate && (
                        <button
                          type="button"
                          onClick={() => {
                            onClose();
                            openAppUpdateModal();
                          }}
                          className="badge badge-accent hover:opacity-90 transition-opacity"
                        >
                          <Sparkles />
                          新版本 v{appUpdateInfo.latestVersion}
                        </button>
                      )}
                    </div>
                    {config?.updateIgnoredVersion && (
                      <div className="text-[11px] text-[var(--text-muted)]">
                        当前已忽略版本 <span className="font-mono">v{config.updateIgnoredVersion}</span>
                      </div>
                    )}
                  </div>

                  <div className="flex items-center gap-1.5 shrink-0 flex-wrap">
                    {config?.updateIgnoredVersion && (
                      <button
                        type="button"
                        disabled={busy || checkingAppUpdate}
                        onClick={() => void clearIgnoredAppUpdate()}
                        className="btn btn-ghost btn-sm text-[var(--text-secondary)]"
                      >
                        取消忽略 v{config.updateIgnoredVersion}
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={busy || checkingAppUpdate || updatingApp}
                      onClick={() => void handleManualCheckUpdate()}
                      className="btn btn-secondary btn-sm"
                    >
                      {checkingAppUpdate ? (
                        <Loader2 className="animate-spin" />
                      ) : (
                        <RefreshCw />
                      )}
                      {checkingAppUpdate ? "检查中..." : "立即检查更新"}
                    </button>
                  </div>
                </div>

                {/* Auto-check toggle */}
                <div className="flex items-center justify-between gap-3 px-3 py-2.5 rounded-[var(--radius-lg)] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                  <div className="min-w-0 space-y-0.5">
                    <div id="settings-auto-check-label" className="font-medium text-[var(--text-primary)]">
                      启动时自动检查更新
                    </div>
                    <div className="text-[11px] text-[var(--text-muted)]">
                      应用启动后静默检测新版本，失败不打扰，不会影响正常使用
                    </div>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={autoCheckEnabled}
                    aria-labelledby="settings-auto-check-label"
                    disabled={savingUpdateSettings}
                    onClick={() => void handleToggleAutoCheck()}
                    className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors ${
                      autoCheckEnabled ? "bg-[var(--accent)]" : "bg-[var(--border-strong)]"
                    }`}
                  >
                    <span
                      aria-hidden="true"
                      className={`inline-block h-3.5 w-3.5 rounded-full bg-white shadow-sm transition-transform ${
                        autoCheckEnabled ? "translate-x-[18px]" : "translate-x-[3px]"
                      }`}
                    />
                  </button>
                </div>

                {/* Update Channel Selector */}
                <div className="space-y-2">
                  <span className="section-label">更新渠道</span>
                  <div
                    role="radiogroup"
                    aria-label="更新渠道"
                    className="grid grid-cols-1 sm:grid-cols-2 gap-2"
                  >
                    {(
                      [
                        {
                          id: "stable",
                          title: "稳定版 (Stable)",
                          desc: "仅在正式发版（bump version）时推送，经过完整验证，适合日常主力使用",
                        },
                        {
                          id: "ci",
                          title: "CI 预览版 (CI)",
                          desc: "每次 feat / fix 等非文档代码更新自动构建发布，抢先体验最新功能与修复",
                        },
                      ] as const
                    ).map((opt) => {
                      const active = updateChannel === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          role="radio"
                          disabled={savingUpdateSettings}
                          aria-checked={active}
                          onClick={() => void handleSelectUpdateChannel(opt.id)}
                          className={`p-3 rounded-[var(--radius-lg)] border text-left flex items-start gap-2 transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          <span
                            aria-hidden="true"
                            className={`mt-0.5 w-3.5 h-3.5 rounded-full border-2 shrink-0 grid place-items-center transition-colors ${
                              active ? "border-[var(--accent)]" : "border-[var(--border-strong)]"
                            }`}
                          >
                            {active && <span className="w-1.5 h-1.5 rounded-full bg-[var(--accent)]" />}
                          </span>
                          <span className="min-w-0 space-y-1">
                            <span className="block font-semibold text-[var(--text-primary)] leading-snug">
                              {opt.title}
                            </span>
                            <span className="block text-[11px] text-[var(--text-secondary)] leading-relaxed">
                              {opt.desc}
                            </span>
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* 3-option mirror mode cards */}
                <div className="space-y-2">
                  <span className="section-label">更新源与加速策略</span>
                  <div role="radiogroup" aria-label="更新源与加速策略" className="grid grid-cols-1 sm:grid-cols-3 gap-2">
                    {(
                      [
                        {
                          id: "auto",
                          title: "自动加速（推荐）",
                          desc: "内置加速镜像优先，失败自动回退 GitHub 官方",
                        },
                        {
                          id: "official",
                          title: "GitHub 官方直连",
                          desc: "直连 GitHub Releases，自动跟随系统代理",
                        },
                        {
                          id: "custom",
                          title: "自定义加速镜像站",
                          desc: "填写自建或公益加速地址，支持前缀与模板",
                        },
                      ] as const
                    ).map((opt) => {
                      const active = mirrorMode === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          role="radio"
                          disabled={savingUpdateSettings}
                          aria-checked={active}
                          onClick={() => void handleSelectMirrorMode(opt.id)}
                          className={`p-3 rounded-[var(--radius-lg)] border text-left flex items-start gap-2 transition-colors ${
                            active
                              ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                              : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                          }`}
                        >
                          <span
                            aria-hidden="true"
                            className={`mt-0.5 w-3.5 h-3.5 rounded-full border-2 shrink-0 grid place-items-center transition-colors ${
                              active ? "border-[var(--accent)]" : "border-[var(--border-strong)]"
                            }`}
                          >
                            {active && <span className="w-1.5 h-1.5 rounded-full bg-[var(--accent)]" />}
                          </span>
                          <span className="min-w-0 space-y-1">
                            <span className="block font-semibold text-[var(--text-primary)] leading-snug">
                              {opt.title}
                            </span>
                            <span className="block text-[11px] text-[var(--text-secondary)] leading-relaxed">
                              {opt.desc}
                            </span>
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Custom mirror config panel */}
                {mirrorMode === "custom" && (
                  <div className="p-3.5 rounded-[var(--radius-lg)] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3 animate-fade-in">
                    <div className="field">
                      <label htmlFor="settings-custom-mirror" className="field-label">
                        自定义加速镜像站 URL
                      </label>
                      <input
                        id="settings-custom-mirror"
                        type="text"
                        value={customMirrorUrl}
                        onChange={(e) => {
                          setCustomMirrorUrl(e.target.value);
                          setMirrorTestResult(null);
                        }}
                        placeholder="https://gh-proxy.org/ 或 https://mirror.example.com/{path}"
                        className="input h-8 font-mono text-[11px]"
                      />
                      <p className="field-hint leading-relaxed">
                        支持前缀拼接（如 <code className="px-1 rounded bg-[var(--bg-hover)]">https://gh-proxy.org/</code>）、
                        完整模板 <code className="px-1 rounded bg-[var(--bg-hover)]">{"{url}"}</code> 或相对路径模板{" "}
                        <code className="px-1 rounded bg-[var(--bg-hover)]">{"{path}"}</code>。仅允许{" "}
                        <code className="px-1 rounded bg-[var(--bg-hover)]">https://</code>（本地调试支持{" "}
                        <code className="px-1 rounded bg-[var(--bg-hover)]">http://127.0.0.1</code>）。
                      </p>
                    </div>

                    <label className="inline-flex items-center gap-2 text-xs text-[var(--text-secondary)] select-none">
                      <input
                        type="checkbox"
                        checked={customFallback}
                        onChange={(e) => setCustomFallback(e.target.checked)}
                        className="accent-[var(--accent)]"
                      />
                      <span>自定义镜像不可用时自动回退内置源与官方直连</span>
                    </label>

                    <div className="flex items-center gap-2 flex-wrap">
                      <button
                        type="button"
                        disabled={savingUpdateSettings || !customMirrorUrl.trim()}
                        onClick={() => void handleSaveCustomMirror()}
                        className="btn btn-primary btn-sm"
                      >
                        {savingUpdateSettings ? <Loader2 className="animate-spin" /> : <Check />}
                        保存
                      </button>
                      <button
                        type="button"
                        disabled={testingMirror || !customMirrorUrl.trim()}
                        onClick={() => void handleTestMirror()}
                        className="btn btn-secondary btn-sm"
                      >
                        {testingMirror ? <Loader2 className="animate-spin" /> : <Wifi />}
                        {testingMirror ? "测试中..." : "测试连接"}
                      </button>
                    </div>

                    {mirrorTestResult && (
                      <div
                        role="status"
                        className={`callout text-[11px] ${
                          mirrorTestResult.ok ? "callout-success" : "callout-danger"
                        }`}
                      >
                        {mirrorTestResult.ok ? <CheckCircle2 /> : <AlertTriangle />}
                        <div className="min-w-0 space-y-0.5 break-words">
                          {mirrorTestResult.ok ? (
                            <>
                              <div className="font-semibold text-[var(--accent-text)]">
                                连接正常 · 延迟 {mirrorTestResult.latencyMs} ms
                                {mirrorTestResult.latestVersion
                                  ? ` · 检测到 v${mirrorTestResult.latestVersion}`
                                  : ""}
                              </div>
                              <div className="text-[var(--text-secondary)]">
                                命中源：{mirrorTestResult.sourceLabel}（Ed25519 验签通过）
                              </div>
                            </>
                          ) : (
                            <>
                              <div className="font-semibold text-[var(--danger)]">
                                连接失败
                                {mirrorTestResult.latencyMs > 0
                                  ? `（耗时 ${mirrorTestResult.latencyMs} ms）`
                                  : ""}
                              </div>
                              <div className="text-[var(--text-secondary)]">
                                {mirrorTestResult.error || "无法拉取或校验更新清单"}
                              </div>
                            </>
                          )}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
