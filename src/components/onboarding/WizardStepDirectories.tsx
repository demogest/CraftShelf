import {
  Check,
  CheckCircle2,
  FolderOpen,
  FolderPlus,
  Gamepad2,
  Radar,
  RefreshCw,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useAppStore } from "../../store/useAppStore";
import type { DetectedMcDir } from "../../types";
import { joinPath, normalizePathForCompare } from "../../utils/format";

const LAUNCHER_LABELS: Record<string, string> = {
  pcl2: "PCL2",
  hmcl: "HMCL",
  official: "官方启动器",
  prism: "Prism / MultiMC",
  modrinth: "Modrinth App",
  custom: "自定义",
};

export function WizardStepDirectories() {
  const config = useAppStore((s) => s.config);
  const gameRoots = useAppStore((s) => s.gameRoots);
  const envLoading = useAppStore((s) => s.envLoading);
  const selectGameRoot = useAppStore((s) => s.selectGameRoot);
  const addGameRoot = useAppStore((s) => s.addGameRoot);
  const setGameDir = useAppStore((s) => s.setGameDir);
  const refreshEnvironment = useAppStore((s) => s.refreshEnvironment);
  const pushToast = useAppStore((s) => s.pushToast);

  const [detectedMods, setDetectedMods] = useState<DetectedMcDir[]>([]);
  const [detectingMods, setDetectingMods] = useState(false);
  const [detectNonce, setDetectNonce] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setDetectingMods(true);
    api
      .detectMinecraftDirs()
      .then((list) => {
        if (!cancelled) setDetectedMods(list);
      })
      .catch(() => {
        if (!cancelled) setDetectedMods([]);
      })
      .finally(() => {
        if (!cancelled) setDetectingMods(false);
      });
    return () => {
      cancelled = true;
    };
  }, [detectNonce]);

  const activeRoot =
    gameRoots.find((r) => r.id === config?.activeGameRootId) ?? gameRoots[0] ?? null;
  const activeRootModsPath = activeRoot ? joinPath(activeRoot.path, "mods") : null;
  const isBoundToActiveRootMods =
    activeRootModsPath != null &&
    config?.gameModsDir != null &&
    normalizePathForCompare(config.gameModsDir) === normalizePathForCompare(activeRootModsPath);

  const handleAddGameRoot = async () => {
    const picked = await api.pickFolder("选择 Minecraft 游戏根目录（如 .minecraft）");
    if (!picked) return;
    const segments = picked.split(/[\\/]/).filter(Boolean);
    const label = segments.slice(-2).join(" / ") || "自定义游戏目录";
    try {
      await addGameRoot(label, picked);
    } catch (e) {
      pushToast("error", `添加游戏根目录失败: ${String(e)}`);
    }
  };

  const handleBrowseModsDir = async () => {
    const picked = await api.pickFolder("选择 Minecraft 游戏的 mods 文件夹");
    if (picked) {
      await setGameDir(picked);
    }
  };

  return (
    <div className="space-y-5">
      {/* Section 1: Game Roots */}
      <section className="space-y-2.5">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
            <Gamepad2 className="w-4 h-4 text-[var(--accent)]" />
            游戏根目录（识别版本与一键启动）
          </div>
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => void handleAddGameRoot()}
              className="btn btn-ghost btn-sm text-[var(--accent-text)]"
            >
              <FolderPlus />
              手动添加
            </button>
            <button
              type="button"
              disabled={envLoading}
              onClick={() => {
                void refreshEnvironment();
                setDetectNonce((n) => n + 1);
              }}
              className="btn btn-ghost btn-sm"
            >
              <RefreshCw className={envLoading ? "animate-spin" : ""} />
              重新扫描
            </button>
          </div>
        </div>

        {gameRoots.length === 0 ? (
          <div className="callout text-[11px] leading-relaxed">
            <Radar />
            <span>
              未自动发现 PCL2 / HMCL / 官方 <code className="font-mono">.minecraft</code> 目录，可点击右上角「手动添加」，或稍后在「运行环境与目录」页配置。
            </span>
          </div>
        ) : (
          <div className="space-y-1.5 max-h-36 overflow-y-auto pr-0.5">
            {gameRoots.map((root) => {
              const selected = root.id === activeRoot?.id;
              return (
                <button
                  key={root.id}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => void selectGameRoot(root.id)}
                  className={`w-full text-left px-3 py-2 rounded-xl border transition-colors flex items-center justify-between gap-3 ${
                    selected
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--text-primary)]">
                      <span className="truncate">{root.name}</span>
                      <span className="badge shrink-0">
                        {LAUNCHER_LABELS[root.launcherType] ?? root.launcherType}
                      </span>
                      {selected && (
                        <span className="badge badge-accent shrink-0">
                          <Check />
                          当前
                        </span>
                      )}
                    </div>
                    <div
                      className="font-mono text-[10px] leading-4 text-[var(--text-muted)] truncate"
                      title={root.path}
                    >
                      {root.path}
                    </div>
                  </div>
                  <span className="badge shrink-0 tabular-nums">{root.versionCount} 个版本</span>
                </button>
              );
            })}
          </div>
        )}
      </section>

      {/* Section 2: Target mods directory */}
      <section className="space-y-2.5 pt-4 border-t border-[var(--border-subtle)]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
            <FolderOpen className="w-4 h-4 text-[var(--accent)]" />
            目标 mods 同步目录
          </div>
          <button
            type="button"
            onClick={() => void handleBrowseModsDir()}
            className="btn btn-secondary btn-sm"
          >
            <FolderOpen />
            浏览选择...
          </button>
        </div>

        {config?.gameModsDir ? (
          <div className="p-3 rounded-xl bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <CheckCircle2 className="w-4 h-4 text-[var(--accent)] shrink-0" />
              <div className="min-w-0">
                <div className="text-[11px] font-semibold text-[var(--accent-text)]">已绑定同步目录</div>
                <div
                  className="font-mono text-[11px] text-[var(--text-primary)] truncate"
                  title={config.gameModsDir}
                >
                  {config.gameModsDir}
                </div>
              </div>
            </div>
          </div>
        ) : (
          <div className="callout callout-warning text-[11px] flex items-center justify-between gap-3">
            <span>尚未绑定 mods 同步目录，请从下方自动探测结果点选，或点击右上角「浏览选择」。</span>
          </div>
        )}

        {activeRootModsPath && !isBoundToActiveRootMods && (
          <button
            type="button"
            onClick={() => void setGameDir(activeRootModsPath)}
            className="w-full px-3 py-2 rounded-xl border border-dashed border-[var(--accent-border)] bg-[var(--bg-elevated)] hover:bg-[var(--accent-soft)] text-left flex items-center justify-between gap-2 transition-colors"
          >
            <span className="text-[11px] text-[var(--accent-text)] font-medium truncate">
              一键使用当前根目录的 mods 文件夹：{activeRootModsPath}
            </span>
            <span className="badge badge-accent shrink-0">一键绑定</span>
          </button>
        )}

        {detectingMods && detectedMods.length === 0 ? (
          <div className="space-y-1.5">
            <div className="skeleton h-11 w-full rounded-xl" />
          </div>
        ) : detectedMods.length > 0 ? (
          <div className="space-y-1.5 max-h-36 overflow-y-auto pr-0.5">
            {detectedMods.map((item) => {
              const isSelected =
                config?.gameModsDir != null &&
                normalizePathForCompare(config.gameModsDir) === normalizePathForCompare(item.path);
              return (
                <button
                  key={item.path}
                  type="button"
                  aria-pressed={isSelected}
                  onClick={() => void setGameDir(item.path)}
                  className={`w-full text-left px-3 py-2 rounded-xl border transition-colors flex items-center justify-between gap-3 ${
                    isSelected
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--text-primary)]">
                      <span className="truncate">{item.label}</span>
                      {isSelected && (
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
        ) : null}
      </section>
    </div>
  );
}
