import {
  AlertTriangle,
  ExternalLink,
  FolderOpen,
  HardDrive,
  Radar,
  RefreshCw,
  ScanSearch,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { DetectedMcDir } from "../../types";
import { normalizePathForCompare } from "../../utils/format";

interface SettingsModalProps {
  onClose: () => void;
}

export function SettingsModal({ onClose }: SettingsModalProps) {
  const config = useAppStore((s) => s.config);
  const runningGames = useAppStore((s) => s.runningGames);
  const setGameDir = useAppStore((s) => s.setGameDir);
  const setDisabledMode = useAppStore((s) => s.setDisabledMode);
  const scanCurrentGameDir = useAppStore((s) => s.scanCurrentGameDir);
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

  return (
    <div
      role="dialog"
      aria-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !scanning && !migrating) onClose();
      }}
      className="fixed inset-0 z-40 bg-black/50 backdrop-blur-xs flex items-center justify-center p-4"
    >
      <div className="w-full max-w-xl max-h-[88vh] flex flex-col rounded-2xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-2xl overflow-hidden animate-fade-in">
        <div className="shrink-0 px-5 py-4 border-b border-[var(--border-subtle)] flex items-center justify-between">
          <h2 className="text-sm font-bold text-[var(--text-primary)]">游戏目录与偏好设置</h2>
          <button
            type="button"
            aria-label="关闭"
            onClick={onClose}
            className="p-1 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto p-5 space-y-5 text-xs">
          {/* Game mods dir */}
          <div className="space-y-2.5">
            <label className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
              <FolderOpen className="w-4 h-4 text-emerald-500" />
              目标游戏 mods 目录
            </label>
            <div className="flex items-center gap-2">
              <input
                type="text"
                value={dirInput}
                onChange={(e) => setDirInput(e.target.value)}
                placeholder="例如：C:\Users\...\AppData\Roaming\.minecraft\mods"
                className="flex-1 px-3 py-2 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[11px] text-[var(--text-primary)] focus:outline-none focus:border-emerald-500"
              />
              <button
                type="button"
                onClick={() => void handleBrowse()}
                className="px-3 py-2 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-medium shrink-0"
              >
                浏览...
              </button>
              <button
                type="button"
                onClick={() => void handleSaveManual()}
                className="px-3 py-2 rounded-xl bg-emerald-500 hover:bg-emerald-400 text-white font-semibold shrink-0"
              >
                保存
              </button>
            </div>

            {/* One-click scan */}
            <div className="flex items-center justify-between p-3 rounded-xl bg-emerald-500/8 border border-emerald-500/25">
              <div className="space-y-0.5">
                <div className="font-medium text-[var(--text-primary)]">
                  一键接管现有 mods 文件夹
                </div>
                <div className="text-[11px] text-[var(--text-secondary)]">
                  并行扫描目录内全部现有 .jar，自动去重入库并生成一个「目录快照」预设
                </div>
              </div>
              <button
                type="button"
                disabled={scanning || !dirInput.trim()}
                onClick={() => void handleScanIntoPreset()}
                className="flex items-center gap-1.5 px-3 py-2 rounded-xl font-semibold bg-emerald-500 hover:bg-emerald-400 text-white disabled:opacity-45 shrink-0"
              >
                <ScanSearch className="w-3.5 h-3.5" />
                {scanning ? "扫描中..." : "扫描并建预设"}
              </button>
            </div>

            {/* Auto-detected paths */}
            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-[11px] text-[var(--text-muted)]">
                <span className="flex items-center gap-1">
                  <Radar className="w-3.5 h-3.5" />
                  自动探测到的本机 Minecraft 目录
                </span>
                <button
                  type="button"
                  onClick={() => setDetectNonce((n) => n + 1)}
                  className="flex items-center gap-1 hover:text-[var(--text-primary)]"
                >
                  <RefreshCw className={`w-3 h-3 ${detecting ? "animate-spin" : ""}`} />
                  重新探测
                </button>
              </div>
              {detected.length === 0 ? (
                <div className="p-3 rounded-xl bg-[var(--bg-elevated)] text-[var(--text-muted)] text-[11px]">
                  未在常见位置自动发现 .minecraft/mods 目录，请点击上方「浏览...」手动选择。
                </div>
              ) : (
                <div className="space-y-1.5 max-h-32 overflow-y-auto">
                  {detected.map((item) => {
                    const isSelectedDir =
                      config?.gameModsDir != null &&
                      normalizePathForCompare(config.gameModsDir) ===
                        normalizePathForCompare(item.path);
                    return (
                      <button
                        key={item.path}
                        type="button"
                        onClick={async () => {
                          const ok = await setGameDir(item.path);
                          if (ok) setDirInput(item.path);
                        }}
                        className={`w-full text-left px-3 py-2 rounded-xl border transition-colors flex items-center justify-between gap-2 ${
                          isSelectedDir
                            ? "bg-emerald-500/12 border-emerald-500/40"
                            : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                        }`}
                      >
                        <div className="min-w-0">
                          <div className="font-medium text-[var(--text-primary)] truncate">
                            {item.label}
                          </div>
                          <div className="font-mono text-[10px] text-[var(--text-muted)] truncate">
                            {item.path}
                          </div>
                        </div>
                        <span className="text-[11px] px-2 py-0.5 rounded-md bg-[var(--bg-surface)] text-[var(--text-secondary)] shrink-0">
                          {item.jarCount} 个 .jar
                        </span>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          </div>

          {/* Disabled mod sync strategy */}
          <div className="space-y-2 pt-3 border-t border-[var(--border-subtle)]">
            <div className="font-semibold text-[var(--text-primary)]">
              已禁用模组的同步策略
            </div>
            <div className="grid grid-cols-2 gap-2.5">
              <button
                type="button"
                onClick={() => void setDisabledMode("omit")}
                className={`p-3 rounded-xl border text-left space-y-1 transition-colors ${
                  (config?.disabledMode ?? "omit") === "omit"
                    ? "bg-emerald-500/12 border-emerald-500/45"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="font-semibold text-[var(--text-primary)]">干净模式（推荐）</div>
                <p className="text-[11px] text-[var(--text-secondary)] leading-relaxed">
                  已禁用的模组不放入游戏目录，仅保存在预设清单与仓库中。
                </p>
              </button>
              <button
                type="button"
                onClick={() => void setDisabledMode("rename_disabled")}
                className={`p-3 rounded-xl border text-left space-y-1 transition-colors ${
                  config?.disabledMode === "rename_disabled"
                    ? "bg-emerald-500/12 border-emerald-500/45"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="font-semibold text-[var(--text-primary)]">.disabled 后缀模式</div>
                <p className="text-[11px] text-[var(--text-secondary)] leading-relaxed">
                  已禁用模组保留在游戏目录中，并自动重命名为 <code>.jar.disabled</code>。
                </p>
              </button>
            </div>
          </div>

          {/* Local Data Vault Location (Portable / Custom Drive Migration) */}
          {config?.dataDir && (
            <div className="pt-3 border-t border-[var(--border-subtle)] space-y-2.5">
              <div className="flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                    <HardDrive className="w-3.5 h-3.5 text-emerald-500" />
                    中央模组仓库与数据库位置（支持迁出 C 盘 / 便携模式）
                  </div>
                  <div className="font-mono text-[10px] text-[var(--text-muted)] truncate mt-0.5">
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
                  className="flex items-center gap-1 px-3 py-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] shrink-0"
                >
                  <ExternalLink className="w-3.5 h-3.5" />
                  打开
                </button>
              </div>
              <div className="flex items-center gap-2 flex-wrap">
                <button
                  type="button"
                  disabled={migrating}
                  onClick={() => void handleMigrateDataDir(true)}
                  className="px-3 py-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-emerald-500/15 border border-emerald-500/30 text-emerald-600 dark:text-emerald-300 font-medium disabled:opacity-50"
                >
                  {migrating ? "正在迁移..." : "迁至当前程序目录（便携模式）"}
                </button>
                <button
                  type="button"
                  disabled={migrating}
                  onClick={() => void handleMigrateDataDir(false)}
                  className="px-3 py-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] font-medium disabled:opacity-50"
                >
                  迁移到其他磁盘目录...
                </button>
              </div>
              {migratedPath && (
                <div className="p-2.5 rounded-xl bg-emerald-500/12 border border-emerald-500/35 space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] text-emerald-600 dark:text-emerald-300 truncate">
                      已迁至：{migratedPath}（重启后切换生效）
                    </span>
                    <button
                      type="button"
                      onClick={() => void handleRestartApp()}
                      className={`px-3 py-1 rounded-lg text-white font-semibold shrink-0 transition-colors ${
                        confirmRestartWithGames
                          ? "bg-amber-500 hover:bg-amber-400"
                          : "bg-emerald-500 hover:bg-emerald-400"
                      }`}
                    >
                      {confirmRestartWithGames ? "确认强制重启" : "立即重启生效"}
                    </button>
                  </div>
                  {runningGames.length > 0 && (
                    <div className="flex items-center gap-1.5 text-[11px] text-amber-600 dark:text-amber-300">
                      <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                      <span>
                        当前有 {runningGames.length} 个游戏实例正在运行，重启将中断游戏日志监控，建议先关闭游戏后再重启。
                      </span>
                    </div>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
