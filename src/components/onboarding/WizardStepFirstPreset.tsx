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
import type { ImportPreview } from "../../types";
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
  const presets = useAppStore((s) => s.presets);
  const scanCurrentGameDir = useAppStore((s) => s.scanCurrentGameDir);
  const createPreset = useAppStore((s) => s.createPreset);
  const confirmImportZip = useAppStore((s) => s.confirmImportZip);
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

  // Tab 3: Inline zip import preview (avoids stacking ImportModal over SetupWizardModal)
  const [zipPreview, setZipPreview] = useState<ImportPreview | null>(null);
  const [zipCustomName, setZipCustomName] = useState("");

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

  const handlePickZip = async () => {
    const zipPath = await api.pickImportZip();
    if (!zipPath) return;
    setBusy(true);
    try {
      const preview = await api.previewImportZip(zipPath);
      setZipPreview(preview);
      setZipCustomName(preview.name);
    } catch (e) {
      pushToast("error", `无法解析分享包: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmImport = async () => {
    if (!zipPreview) return;
    setBusy(true);
    try {
      const ok = await confirmImportZip(
        zipPreview.zipPath,
        zipCustomName.trim() || zipPreview.name,
      );
      if (ok) {
        setZipPreview(null);
        setZipCustomName("");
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
              title: "导入分享包",
              desc: ".mcpreset.zip",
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
          {!zipPreview ? (
            <div className="flex flex-col items-center justify-center py-4 gap-2.5 text-center">
              <div className="w-10 h-10 rounded-xl bg-violet-500/12 text-violet-500 grid place-items-center">
                <Package className="w-5 h-5" />
              </div>
              <div className="space-y-0.5">
                <div className="text-xs font-semibold text-[var(--text-primary)]">
                  选择好友分享的 .mcpreset.zip 预设包
                </div>
                <p className="text-[11px] text-[var(--text-muted)]">
                  导入前会先展示模组数量与本地仓库复用率，确认后一键还原
                </p>
              </div>
              <button
                type="button"
                disabled={busy}
                onClick={() => void handlePickZip()}
                className="btn btn-primary mt-1"
              >
                {busy ? <Loader2 className="animate-spin" /> : <FolderUp />}
                {busy ? "正在解析..." : "选择 .mcpreset.zip 文件"}
              </button>
            </div>
          ) : (
            <div className="space-y-3">
              <div className="flex items-start justify-between gap-3">
                <div className="min-w-0 space-y-1">
                  <div className="flex items-center gap-1.5 flex-wrap">
                    <span className="text-xs font-semibold text-[var(--text-primary)]">
                      分享包解析完成
                    </span>
                    {zipPreview.mcVersion && (
                      <span className="badge font-mono">MC {zipPreview.mcVersion}</span>
                    )}
                    <span className={`badge ${getLoaderStyle(zipPreview.loader).text}`}>
                      {getLoaderStyle(zipPreview.loader).label}
                    </span>
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)]">
                    共 {zipPreview.totalMods} 个模组（新增 {zipPreview.newToLibrary}，复用{" "}
                    {zipPreview.alreadyInLibrary}） · {formatBytes(zipPreview.totalSize)}
                  </div>
                </div>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => setZipPreview(null)}
                  className="btn btn-ghost btn-sm shrink-0"
                >
                  重选
                </button>
              </div>

              <div className="field">
                <label htmlFor="wizard-zip-name" className="field-label">
                  导入后的预设名称
                </label>
                <input
                  id="wizard-zip-name"
                  type="text"
                  disabled={busy}
                  value={zipCustomName}
                  onChange={(e) => setZipCustomName(e.target.value)}
                  className="input bg-[var(--bg-surface)]"
                />
              </div>

              <div className="flex justify-end">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleConfirmImport()}
                  className="btn btn-primary"
                >
                  {busy ? <Loader2 className="animate-spin" /> : <FolderUp />}
                  {busy ? "正在导入..." : "确认导入预设"}
                </button>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
