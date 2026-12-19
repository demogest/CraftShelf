import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Compass,
  ExternalLink,
  FolderInput,
  FolderOpen,
  HardDrive,
  HelpCircle,
  Loader2,
  Package,
  Radar,
  RefreshCw,
  RotateCcw,
  ScanSearch,
  Settings2,
  ToggleRight,
  Wand2,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { DetectedMcDir } from "../../types";
import { normalizePathForCompare } from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";

interface SettingsModalProps {
  onClose: () => void;
}

export function SettingsModal({ onClose }: SettingsModalProps) {
  const config = useAppStore((s) => s.config);
  const runningGames = useAppStore((s) => s.runningGames);
  const setGameDir = useAppStore((s) => s.setGameDir);
  const setDisabledMode = useAppStore((s) => s.setDisabledMode);
  const scanCurrentGameDir = useAppStore((s) => s.scanCurrentGameDir);
  const startFeatureTour = useAppStore((s) => s.startFeatureTour);
  const startSetupWizard = useAppStore((s) => s.startSetupWizard);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dirInput, setDirInput] = useState(config?.gameModsDir ?? "");
  const [detected, setDetected] = useState<DetectedMcDir[]>([]);
  const [detecting, setDetecting] = useState(false);
  const [detectNonce, setDetectNonce] = useState(0);
  const [scanning, setScanning] = useState(false);
  const [migrating, setMigrating] = useState(false);
  const [migratedPath, setMigratedPath] = useState<string | null>(null);
  const [confirmRestartWithGames, setConfirmRestartWithGames] = useState(false);

  useEscapeKey(onClose, scanning || migrating);

  useEffect(() => {
    let cancelled = false;
    setDetecting(true);
    api
      .detectMinecraftDirs()
      .then((list) => {
        if (!cancelled) setDetected(list);
      })
      .catch((e) => {
        if (!cancelled) pushToast("error", `探测 Minecraft 目录失败: ${String(e)}`);
      })
      .finally(() => {
        if (!cancelled) setDetecting(false);
      });
    return () => {
      cancelled = true;
    };
  }, [detectNonce, pushToast]);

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

  const handleRestartApp = async () => {
    if (runningGames.length > 0 && !confirmRestartWithGames) {
      setConfirmRestartWithGames(true);
      return;
    }
    try {
      await api.restartApp();
    } catch (e) {
      pushToast("error", `重启应用失败: ${String(e)}`);
    }
  };

  const handleMigrateDataDir = async (usePortable: boolean) => {
    let targetDir: string | null = null;
    if (!usePortable) {
      targetDir = await api.pickFolder("选择新的 CraftShelf 数据与模组仓库目录（可放在 D:/E: 盘）");
      if (!targetDir) return;
    }
    setMigrating(true);
    try {
      const res = await api.migrateDataDir(targetDir, usePortable);
      setMigratedPath(res.newDataDir);
      pushToast(
        "success",
        `已迁移 ${res.copiedFiles} 个仓库与数据库文件至 ${res.newDataDir}，点击「立即重启」即可生效`,
      );
    } catch (e) {
      pushToast("error", `迁移失败: ${String(e)}`);
    } finally {
      setMigrating(false);
    }
  };

  const busy = scanning || migrating;
  const currentMode = config?.disabledMode ?? "omit";

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !scanning && !migrating) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-xl">
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Settings2 />
            </div>
            <div className="min-w-0">
              <h2 id="settings-title" className="modal-title">
                <span className="truncate">游戏目录与偏好设置</span>
              </h2>
              <p className="modal-subtitle">绑定同步目标目录、选择禁用策略，并管理本地数据仓库位置</p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" aria-label="关闭" onClick={onClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        <div className="modal-body space-y-6">
          {/* ── Section: Game mods dir ── */}
          <section className="space-y-3" aria-labelledby="settings-dir-heading">
            <div className="space-y-0.5">
              <h3
                id="settings-dir-heading"
                className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]"
              >
                <FolderOpen className="w-4 h-4 text-[var(--accent)]" />
                目标游戏 mods 目录
              </h3>
              <p className="field-hint pl-5.5">切换预设时，模组文件会同步写入此目录。</p>
            </div>

            <div className="field">
              <label htmlFor="settings-mods-dir" className="sr-only">
                目标游戏 mods 目录路径
              </label>
              <div className="flex items-center gap-2">
                <input
                  id="settings-mods-dir"
                  type="text"
                  value={dirInput}
                  onChange={(e) => setDirInput(e.target.value)}
                  placeholder="例如：C:\Users\...\AppData\Roaming\.minecraft\mods"
                  className="input flex-1 min-w-0 font-mono text-[11px]"
                />
                <button type="button" onClick={() => void handleBrowse()} className="btn btn-secondary h-9">
                  <FolderOpen />
                  浏览...
                </button>
                <button
                  type="button"
                  disabled={!dirInput.trim()}
                  onClick={() => void handleSaveManual()}
                  className="btn btn-primary h-9"
                >
                  保存
                </button>
              </div>
              <p className="field-hint">手动输入的路径需点击「保存」生效；通过「浏览...」或下方探测结果选择则立即绑定。</p>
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
                  <div className="skeleton h-11 w-full rounded-xl" />
                  <div className="skeleton h-11 w-full rounded-xl" />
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
                        className={`w-full text-left px-3 py-2 rounded-xl border transition-colors flex items-center justify-between gap-3 ${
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
                          <div className="font-mono text-[10px] leading-4 text-[var(--text-muted)] truncate" title={item.path}>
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
            <div className="flex items-center justify-between gap-3 p-3 rounded-xl bg-[var(--accent-soft)] border border-[var(--accent-border)]">
              <div className="flex items-start gap-2.5 min-w-0">
                <ScanSearch className="w-4 h-4 mt-0.5 shrink-0 text-[var(--accent)]" />
                <div className="min-w-0 space-y-0.5">
                  <div className="font-medium text-[var(--text-primary)]">一键接管现有 mods 文件夹</div>
                  <div className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                    并行扫描目录内全部现有 .jar，自动去重入库并生成一个「目录快照」预设
                  </div>
                </div>
              </div>
              <Tooltip content={!dirInput.trim() && !scanning ? "请先填写或选择 mods 目录" : null}>
                <span className="inline-flex shrink-0">
                  <button
                    type="button"
                    disabled={scanning || !dirInput.trim()}
                    onClick={() => void handleScanIntoPreset()}
                    className="btn btn-primary"
                  >
                    {scanning ? <Loader2 className="animate-spin" /> : <ScanSearch />}
                    {scanning ? "扫描中..." : "扫描并建预设"}
                  </button>
                </span>
              </Tooltip>
            </div>
          </section>

          {/* ── Section: Disabled mod sync strategy ── */}
          <section className="space-y-3 pt-5 border-t border-[var(--border-subtle)]" aria-labelledby="settings-mode-heading">
            <div className="space-y-0.5">
              <h3
                id="settings-mode-heading"
                className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]"
              >
                <ToggleRight className="w-4 h-4 text-[var(--accent)]" />
                已禁用模组的同步策略
              </h3>
              <p className="field-hint pl-5.5">决定预设中被禁用的模组如何出现在游戏目录里，修改后下次同步生效。</p>
            </div>
            <div role="group" aria-labelledby="settings-mode-heading" className="grid grid-cols-2 gap-2.5">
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
                    aria-pressed={active}
                    onClick={() => void setDisabledMode(opt.id)}
                    className={`p-3 rounded-xl border text-left flex items-start gap-2.5 transition-colors ${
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

          {/* ── Section: Local Data Vault Location (Portable / Custom Drive Migration) ── */}
          {config?.dataDir && (
            <section className="space-y-3 pt-5 border-t border-[var(--border-subtle)]" aria-labelledby="settings-data-heading">
              <div className="space-y-0.5">
                <h3
                  id="settings-data-heading"
                  className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]"
                >
                  <HardDrive className="w-4 h-4 text-[var(--accent)]" />
                  中央模组仓库与数据库位置
                </h3>
                <p className="field-hint pl-5.5">支持迁出 C 盘或切换为便携模式，迁移完成后需重启应用生效。</p>
              </div>

              <div className="well px-3 py-2.5 flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="text-[11px] text-[var(--text-muted)]">当前位置</div>
                  <div className="font-mono text-[11px] text-[var(--text-primary)] truncate" title={config.dataDir}>
                    {config.dataDir}
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() =>
                    void api
                      .openFolderInExplorer(config.dataDir)
                      .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                  }
                  className="btn btn-secondary btn-sm shrink-0"
                >
                  <ExternalLink />
                  打开
                </button>
              </div>

              <div className="flex items-center gap-2 flex-wrap">
                <button
                  type="button"
                  disabled={migrating}
                  onClick={() => void handleMigrateDataDir(true)}
                  className="btn btn-soft"
                >
                  {migrating ? <Loader2 className="animate-spin" /> : <Package />}
                  {migrating ? "正在迁移..." : "迁至当前程序目录（便携模式）"}
                </button>
                <button
                  type="button"
                  disabled={migrating}
                  onClick={() => void handleMigrateDataDir(false)}
                  className="btn btn-secondary"
                >
                  <FolderInput />
                  迁移到其他磁盘目录...
                </button>
              </div>

              {migratedPath && (
                <div className="callout callout-success flex-col gap-2" role="status">
                  <div className="w-full flex items-center justify-between gap-3">
                    <span className="flex items-center gap-1.5 min-w-0 text-[11px] text-[var(--accent-text)]">
                      <CheckCircle2 className="w-4 h-4 shrink-0" />
                      <span className="truncate" title={migratedPath}>
                        已迁至：{migratedPath}（重启后切换生效）
                      </span>
                    </span>
                    <button
                      type="button"
                      onClick={() => void handleRestartApp()}
                      className={`btn btn-sm shrink-0 ${
                        confirmRestartWithGames
                          ? "text-white font-semibold bg-amber-500 hover:bg-amber-400"
                          : "btn-primary"
                      }`}
                    >
                      <RotateCcw />
                      {confirmRestartWithGames ? "确认强制重启" : "立即重启生效"}
                    </button>
                  </div>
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
            </section>
          )}

          {/* ── Section: Onboarding Guide & Setup Wizard ── */}
          <section className="space-y-3 pt-5 border-t border-[var(--border-subtle)]" aria-labelledby="settings-guide-heading">
            <div className="space-y-0.5">
              <h3
                id="settings-guide-heading"
                className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]"
              >
                <HelpCircle className="w-4 h-4 text-[var(--accent)]" />
                新手引导与初始化向导
              </h3>
              <p className="field-hint pl-5.5">随时重新体验界面功能导览，或重新运行 4 步配置向导。</p>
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
                <Compass className="text-[var(--accent)]" />
                重看功能导览
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  onClose();
                  startSetupWizard();
                }}
                className="btn btn-soft"
              >
                <Wand2 />
                打开全套配置向导
              </button>
            </div>
          </section>
        </div>

        <div className="modal-footer">
          <button type="button" disabled={busy} onClick={onClose} className="btn btn-ghost">
            关闭
          </button>
        </div>
      </div>
    </div>
  );
}
