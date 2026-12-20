import {
  AlertTriangle,
  CheckCircle2,
  FolderPlus,
  FolderUp,
  Loader2,
  Package,
  ScanSearch,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { WIZARD_LOADERS, WIZARD_QUICK_MC_VERSIONS } from "../../config/onboarding";
import { useAppStore } from "../../store/useAppStore";
import type { ModpackPreview } from "../../types";
import { formatBytes, getLoaderStyle, PRESET_ACCENT_COLORS } from "../../utils/format";

type PresetActionTab = "scan" | "create" | "import";

interface WizardStepFirstPresetProps {
  onGoToDirectories: () => void;
  onBusyChange: (busy: boolean) => void;
}

export function WizardStepFirstPreset({
  onGoToDirectories,
  onBusyChange,
}: WizardStepFirstPresetProps) {
  const config = useAppStore((s) => s.config);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const presets = useAppStore((s) => s.presets);
  const progress = useAppStore((s) => s.progress);
  const scanCurrentGameDir = useAppStore((s) => s.scanCurrentGameDir);
  const createPreset = useAppStore((s) => s.createPreset);
  const installModpack = useAppStore((s) => s.installModpack);
  const completeOnboarding = useAppStore((s) => s.completeOnboarding);
  const openModpackPreview = useAppStore((s) => s.openModpackPreview);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<PresetActionTab>(() =>
    config?.gameModsDir ? "scan" : "create",
  );
  const [busy, setBusy] = useState(false);

  // Tab 1: Scan existing mods dir
  const defaultStamp = new Date().toLocaleDateString("zh-CN").replace(/\//g, "-");
  const [scanPresetName, setScanPresetName] = useState(`目录快照 (${defaultStamp})`);

  // Tab 2: Create blank preset
  const [newName, setNewName] = useState("");
  const [newMcVersion, setNewMcVersion] = useState("1.21.1");
  const [newLoader, setNewLoader] = useState("fabric");
  const [newColor, setNewColor] = useState<string>(PRESET_ACCENT_COLORS[0]);

  // Tab 3: Inline modpack import preview (supports .mrpack / CurseForge / MCBBS / MultiMC / CraftShelf / generic .zip)
  const [packPreview, setPackPreview] = useState<ModpackPreview | null>(null);
  const [packCustomName, setPackCustomName] = useState("");
  const [packImportMode, setPackImportMode] = useState<"deploy_version" | "preset_only">("deploy_version");

  useEffect(() => {
    onBusyChange(busy);
    return () => onBusyChange(false);
  }, [busy, onBusyChange]);

  const handleScanDir = async () => {
    if (!config?.gameModsDir) return;
    setBusy(true);
    try {
      const name = scanPresetName.trim() || `目录快照 (${defaultStamp})`;
      await scanCurrentGameDir(config.gameModsDir, name);
    } finally {
      setBusy(false);
    }
  };

  const handleCreatePreset = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newName.trim()) return;
    setBusy(true);
    try {
      const created = await createPreset({
        name: newName.trim(),
        mcVersion: newMcVersion.trim(),
        loader: newLoader,
        description: "",
        accentColor: newColor,
      });
      if (created) {
        setNewName("");
      }
    } finally {
      setBusy(false);
    }
  };

  const activeRoot =
    gameRoots.find((r) => r.id === config?.activeGameRootId) ?? gameRoots[0] ?? null;

  const handlePickPack = async () => {
    const filePath = await api.pickImportZip();
    if (!filePath) return;
    setBusy(true);
    try {
      const preview = await api.previewModpack(filePath);
      setPackPreview(preview);
      setPackCustomName(preview.name);
      setPackImportMode(activeRoot && preview.mcVersion ? "deploy_version" : "preset_only");
    } catch (e) {
      pushToast("error", `无法解析整合包: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmImport = async () => {
    if (!packPreview) return;
    const effectiveMode =
      packImportMode === "deploy_version" && activeRoot && packPreview.mcVersion
        ? "deploy_version"
        : "preset_only";
    setBusy(true);
    try {
      const res = await installModpack({
        filePath: packPreview.filePath,
        mode: effectiveMode,
        rootPath: effectiveMode === "deploy_version" ? (activeRoot?.path ?? null) : null,
        versionName: packCustomName.trim() || packPreview.name,
        mcVersion: packPreview.mcVersion,
        loaderKind: packPreview.loader || null,
        loaderVersion: packPreview.loaderVersion || null,
        optifineVersion: packPreview.optifineVersion,
        createPreset: true,
        presetName: packCustomName.trim() || packPreview.name,
        downloadRemoteInPresetMode: true,
      });
      if (res) {
        setPackPreview(null);
        setPackCustomName("");
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      {presets.length > 0 && (
        <div className="p-3 rounded-xl bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs text-[var(--accent-text)] font-medium min-w-0">
            <CheckCircle2 className="w-4 h-4 shrink-0" />
            <span className="truncate">
              当前已有 {presets.length} 套模组预设（如「{presets[0].name}」），可直接点击「下一步」或继续新增
            </span>
          </div>
        </div>
      )}

      {/* 3 Mode Tabs */}
      <div className="grid grid-cols-3 gap-2" role="tablist" aria-label="首个预设创建方式">
        {(
          [
            {
              id: "scan",
              title: "接管现有 mods",
              desc: "扫描已绑定目录",
              icon: <ScanSearch className="w-4 h-4 text-emerald-500" />,
            },
            {
              id: "create",
              title: "新建空白预设",
              desc: "指定版本与加载器",
              icon: <FolderPlus className="w-4 h-4 text-sky-500" />,
            },
            {
              id: "import",
              title: "导入整合包",
              desc: ".mrpack / 多启动器 .zip",
              icon: <FolderUp className="w-4 h-4 text-violet-500" />,
            },
          ] as const
        ).map((item) => {
          const active = tab === item.id;
          return (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={active}
              disabled={busy}
              onClick={() => setTab(item.id)}
              className={`p-2.5 rounded-xl border text-left transition-colors space-y-1 ${
                active
                  ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                  : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
              }`}
            >
              <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                {item.icon}
                <span className="truncate">{item.title}</span>
              </div>
              <div className="text-[11px] text-[var(--text-muted)] truncate">{item.desc}</div>
            </button>
          );
        })}
      </div>

      {/* Tab Content */}
      {tab === "scan" && (
        <div className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3">
          {!config?.gameModsDir ? (
            <div className="space-y-3">
              <div className="callout callout-warning text-xs">
                <AlertTriangle />
                <span>请先在上一步绑定目标游戏 mods 目录，才能自动扫描并接管其中的模组。</span>
              </div>
              <button type="button" onClick={onGoToDirectories} className="btn btn-secondary">
                返回上一步绑定目录
              </button>
            </div>
          ) : (
            <>
              <div className="space-y-1">
                <div className="text-xs font-semibold text-[var(--text-primary)]">
                  一键扫描现有 mods 文件夹
                </div>
                <div
                  className="font-mono text-[11px] text-[var(--text-muted)] truncate"
                  title={config.gameModsDir}
                >
                  目标目录：{config.gameModsDir}
                </div>
              </div>
              <div className="field">
                <label htmlFor="wizard-scan-name" className="field-label">
                  生成的预设名称
                </label>
                <input
                  id="wizard-scan-name"
                  type="text"
                  disabled={busy}
                  value={scanPresetName}
                  onChange={(e) => setScanPresetName(e.target.value)}
                  placeholder="例如：我的原版生存模组"
                  className="input bg-[var(--bg-surface)]"
                />
              </div>
              <div className="flex items-center justify-between gap-2 pt-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  自动提取图标与元数据、按 SHA-256 去重入库，不会删除原文件
                </span>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleScanDir()}
                  className="btn btn-primary shrink-0"
                >
                  {busy ? <Loader2 className="animate-spin" /> : <ScanSearch />}
                  {busy ? "正在扫描..." : "扫描并创建预设"}
                </button>
              </div>
            </>
          )}
        </div>
      )}

      {tab === "create" && (
        <form
          onSubmit={handleCreatePreset}
          className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3"
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div className="field">
              <label htmlFor="wizard-preset-name" className="field-label">
                预设名称 <span className="text-rose-500">*</span>
              </label>
              <input
                id="wizard-preset-name"
                type="text"
                disabled={busy}
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                placeholder="例如：1.21.1 光影优化"
                className="input bg-[var(--bg-surface)]"
              />
            </div>

            <div className="field">
              <label htmlFor="wizard-mc-ver" className="field-label">
                Minecraft 版本
              </label>
              <input
                id="wizard-mc-ver"
                type="text"
                disabled={busy}
                value={newMcVersion}
                onChange={(e) => setNewMcVersion(e.target.value)}
                placeholder="例如：1.21.1"
                className="input bg-[var(--bg-surface)] font-mono"
              />
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <span className="field-hint mr-0.5">常用版本：</span>
            {WIZARD_QUICK_MC_VERSIONS.map((v) => (
              <button
                key={v}
                type="button"
                disabled={busy}
                onClick={() => setNewMcVersion(v)}
                className={`h-6 px-2 rounded-md font-mono text-[11px] border transition-colors ${
                  newMcVersion === v
                    ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)]"
                    : "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                }`}
              >
                {v}
              </button>
            ))}
          </div>

          <div className="field">
            <span className="field-label">模组加载器</span>
            <div className="grid grid-cols-5 gap-1.5">
              {WIZARD_LOADERS.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  disabled={busy}
                  onClick={() => setNewLoader(l.id)}
                  className={`h-8 px-1 rounded-xl text-xs font-medium border truncate transition-colors ${
                    newLoader === l.id
                      ? "bg-[var(--accent)] text-white border-[var(--accent)] shadow-sm"
                      : "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {l.label}
                </button>
              ))}
            </div>
          </div>

          <div className="flex items-center justify-between gap-3 pt-1">
            <div className="flex items-center gap-2">
              <span className="field-hint">标识色</span>
              <div className="flex items-center gap-1.5">
                {PRESET_ACCENT_COLORS.slice(0, 6).map((color) => (
                  <button
                    key={color}
                    type="button"
                    disabled={busy}
                    onClick={() => setNewColor(color)}
                    aria-label={`标识色 ${color}`}
                    className={`w-5 h-5 rounded-full border border-black/10 transition-transform ${
                      newColor === color
                        ? "scale-110 ring-2 ring-offset-2 ring-offset-[var(--bg-elevated)] ring-[var(--accent)]"
                        : "hover:scale-110"
                    }`}
                    style={{ backgroundColor: color }}
                  />
                ))}
              </div>
            </div>

            <button
              type="submit"
              disabled={busy || !newName.trim()}
              className="btn btn-primary shrink-0"
            >
              {busy ? <Loader2 className="animate-spin" /> : <FolderPlus />}
              {busy ? "创建中..." : "创建此预设"}
            </button>
          </div>
        </form>
      )}

      {tab === "import" && (
        <div className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3">
          {!packPreview ? (
            <div className="flex flex-col items-center justify-center py-4 gap-2.5 text-center">
              <div className="w-10 h-10 rounded-xl bg-violet-500/12 text-violet-500 grid place-items-center">
                <Package className="w-5 h-5" />
              </div>
              <div className="space-y-0.5">
                <div className="text-xs font-semibold text-[var(--text-primary)]">
                  导入通用整合包或其他启动器整合包
                </div>
                <p className="text-[11px] text-[var(--text-muted)]">
                  支持 Modrinth (.mrpack)、CurseForge、MCBBS (HMCL/PCL2)、MultiMC/Prism、CraftShelf 及普通 .zip，优先使用包内内置 JAR 一键部署游玩
                </p>
              </div>
              <button
                type="button"
                disabled={busy}
                onClick={() => void handlePickPack()}
                className="btn btn-primary mt-1"
              >
                {busy ? <Loader2 className="animate-spin" /> : <FolderUp />}
                {busy ? "正在解析..." : "选择整合包 (.mrpack / .zip)"}
              </button>
            </div>
          ) : (
            <div className="space-y-3">
              <div className="flex items-start justify-between gap-3">
                <div className="min-w-0 space-y-1">
                  <div className="flex items-center gap-1.5 flex-wrap">
                    <span className="text-xs font-semibold text-[var(--text-primary)]">
                      {packPreview.formatLabel}
                    </span>
                    {packPreview.mcVersion && (
                      <span className="badge font-mono">MC {packPreview.mcVersion}</span>
                    )}
                    {packPreview.loader && (
                      <span className={`badge ${getLoaderStyle(packPreview.loader).text}`}>
                        {getLoaderStyle(packPreview.loader).label}
                      </span>
                    )}
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)]">
                    内置 JAR {packPreview.bundledModCount} · 联网补齐 {packPreview.remoteModCount} ·
                    覆盖配置 {packPreview.overrideFileCount} · {formatBytes(packPreview.totalSize)}
                  </div>
                </div>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => setPackPreview(null)}
                  className="btn btn-ghost btn-sm shrink-0"
                >
                  重选
                </button>
              </div>

              {activeRoot && packPreview.mcVersion && (
                <div className="grid grid-cols-2 gap-1.5 text-xs">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => setPackImportMode("deploy_version")}
                    className={`px-2.5 py-1.5 rounded-lg border text-left transition-colors ${
                      packImportMode === "deploy_version"
                        ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)] font-medium"
                        : "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)]"
                    }`}
                  >
                    一键部署可游玩版本（推荐）
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => setPackImportMode("preset_only")}
                    className={`px-2.5 py-1.5 rounded-lg border text-left transition-colors ${
                      packImportMode === "preset_only"
                        ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)] font-medium"
                        : "bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)]"
                    }`}
                  >
                    仅导入为模组预设
                  </button>
                </div>
              )}

              <div className="field">
                <label htmlFor="wizard-zip-name" className="field-label">
                  {packImportMode === "deploy_version" && activeRoot && packPreview.mcVersion
                    ? "部署后的版本与预设名称"
                    : "导入后的预设名称"}
                </label>
                <input
                  id="wizard-zip-name"
                  type="text"
                  disabled={busy}
                  value={packCustomName}
                  onChange={(e) => setPackCustomName(e.target.value)}
                  className="input bg-[var(--bg-surface)]"
                />
              </div>

              {busy && progress?.label && (
                <div className="text-[11px] text-[var(--accent-text)] truncate">
                  {progress.label}
                </div>
              )}

              {(packPreview.needsMcConfirm || packPreview.needsCurseforgeKey) && (
                <div className="callout callout-warning text-xs flex items-center justify-between gap-2">
                  <span className="min-w-0">
                    {packPreview.needsCurseforgeKey
                      ? "该 CurseForge 整合包含需联网拉取的模组，建议在完整导入窗口配置 Key 或手动补齐。"
                      : "该整合包需确认 MC 版本与加载器，建议在完整导入窗口中精细配置。"}
                  </span>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => {
                      const path = packPreview.filePath;
                      void completeOnboarding(true).then(() => openModpackPreview(path));
                    }}
                    className="btn btn-sm btn-secondary shrink-0"
                  >
                    打开完整导入窗口
                  </button>
                </div>
              )}

              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => {
                    const path = packPreview.filePath;
                    void completeOnboarding(true).then(() => openModpackPreview(path));
                  }}
                  className="btn btn-secondary"
                >
                  高级配置并导入
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleConfirmImport()}
                  className="btn btn-primary"
                >
                  {busy ? <Loader2 className="animate-spin" /> : <FolderUp />}
                  {busy
                    ? "正在部署导入..."
                    : packImportMode === "deploy_version" && activeRoot && packPreview.mcVersion
                      ? "确认部署并创建预设"
                      : "确认导入预设"}
                </button>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
