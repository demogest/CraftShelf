import {
  AlertTriangle,
  ArrowUpCircle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Compass,
  Edit3,
  FolderOpen,
  FolderPlus,
  Gamepad2,
  Library,
  Loader2,
  Play,
  RefreshCw,
  Share2,
  Sparkles,
  Trash2,
} from "lucide-react";
import { useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import type { InstalledVersion, PresetDetail } from "../types";
import { formatBytes, getLoaderStyle, normalizePathForCompare } from "../utils/format";

interface PresetHeaderProps {
  detail: PresetDetail;
  onEditPreset: () => void;
  onOpenSwitchModal: () => void;
  onOpenExportModal: () => void;
  onOpenAddFromLibrary: () => void;
  onOpenSettings: () => void;
  onOpenUpdateModal: () => void;
  onOpenMissingDepsModal: () => void;
}

export function PresetHeader({
  detail,
  onEditPreset,
  onOpenSwitchModal,
  onOpenExportModal,
  onOpenAddFromLibrary,
  onOpenSettings,
  onOpenUpdateModal,
  onOpenMissingDepsModal,
}: PresetHeaderProps) {
  const { preset, issues } = detail;
  const config = useAppStore((s) => s.config);
  const syncPreview = useAppStore((s) => s.syncPreview);
  const importJars = useAppStore((s) => s.importJars);
  const deletePreset = useAppStore((s) => s.deletePreset);
  const refreshSyncStatus = useAppStore((s) => s.refreshSyncStatus);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const pushToast = useAppStore((s) => s.pushToast);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const launchingVersionId = useAppStore((s) => s.launchingVersionId);
  const runningGames = useAppStore((s) => s.runningGames);

  const isVersionCompatible = (v: InstalledVersion) => {
    if (preset.mcVersion && v.mcVersion.toLowerCase() !== preset.mcVersion.toLowerCase()) {
      return false;
    }
    const presetLoader = preset.loader.toLowerCase();
    if (presetLoader && presetLoader !== "mixed" && presetLoader !== "unknown") {
      const expectedLoader = presetLoader === "forge-legacy" ? "forge" : presetLoader;
      const hasLoader = v.addons.some((a) => a.kind.toLowerCase() === expectedLoader);
      if (!hasLoader) return false;
    }
    return true;
  };

  const matchedVersion =
    (config?.gameModsDir
      ? installedVersions.find(
          (v) =>
            normalizePathForCompare(v.modsDir) === normalizePathForCompare(config.gameModsDir!) &&
            isVersionCompatible(v),
        )
      : undefined) ??
    installedVersions.find(
      (v) => v.id.toLowerCase() === preset.name.toLowerCase() && isVersionCompatible(v),
    ) ??
    null;
  const isMatchedLaunching = matchedVersion != null && launchingVersionId === matchedVersion.id;
  const isMatchedRunning =
    matchedVersion != null &&
    runningGames.some(
      (g) =>
        g.versionId === matchedVersion.id &&
        normalizePathForCompare(g.rootPath) === normalizePathForCompare(matchedVersion.rootPath),
    );

  const [issuesExpanded, setIssuesExpanded] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const loaderStyle = getLoaderStyle(preset.loader);
  const isActive = config?.activePresetId === preset.id;
  const matchedSyncPreview = syncPreview?.presetId === preset.id ? syncPreview : null;
  const isInSync = isActive && matchedSyncPreview?.isInSync === true;
  const hasGameDir = Boolean(config?.gameModsDir);
  const errorCount = issues.filter((i) => i.severity === "error").length;
  const hasMissingDeps = issues.some((i) => i.kind === "missing_dependency");

  const handlePickJars = async () => {
    const paths = await api.pickJarFiles();
    if (paths.length > 0) {
      await importJars(paths, preset.id);
    }
  };

  return (
    <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-3.5 space-y-2.5">
      {/* Row 1: Preset Title & Primary Sync / Launch Actions */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex items-center gap-2 flex-wrap">
            <span
              className="w-3.5 h-3.5 rounded-full shrink-0 shadow-sm"
              style={{ backgroundColor: preset.accentColor || "#10B981" }}
            />
            <h1 className="text-lg font-bold tracking-tight text-[var(--text-primary)] truncate">
              {preset.name}
            </h1>
            {preset.mcVersion && (
              <span className="px-2 py-0.5 rounded-md text-xs font-mono font-medium bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)] shrink-0">
                MC {preset.mcVersion}
              </span>
            )}
            <span
              className={`px-2 py-0.5 rounded-md text-xs font-medium border shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
            >
              {loaderStyle.label}
            </span>
            <span className="text-xs text-[var(--text-muted)] tabular-nums shrink-0">
              {preset.enabledMods} / {preset.totalMods} 启用 · {formatBytes(preset.totalSize)}
            </span>
          </div>
          {preset.description && (
            <p className="text-xs text-[var(--text-secondary)] line-clamp-1 pl-6">
              {preset.description}
            </p>
          )}
        </div>

        <div className="flex items-center gap-2 shrink-0 flex-wrap">
          {!hasGameDir ? (
            <button
              type="button"
              onClick={onOpenSettings}
              className="flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-amber-500 hover:bg-amber-400 text-white shadow-sm transition-colors"
            >
              <Play className="w-3.5 h-3.5" />
              绑定目录以应用预设
            </button>
          ) : isInSync ? (
            <div className="flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-emerald-500/15 text-emerald-700 dark:text-emerald-300 border border-emerald-500/30">
              <CheckCircle2 className="w-3.5 h-3.5" />
              <span>已同步至游戏目录</span>
              <button
                type="button"
                title="重新检测目录状态"
                aria-label="重新检测目录状态"
                onClick={() => void refreshSyncStatus(preset.id)}
                className="ml-1 p-0.5 rounded hover:bg-emerald-500/20"
              >
                <RefreshCw className="w-3 h-3" />
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={onOpenSwitchModal}
              className="flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shadow-md shadow-emerald-500/25 transition-all active:scale-[0.98]"
            >
              <Play className="w-3.5 h-3.5 fill-current" />
              {isActive ? "同步变更到游戏目录" : "切换到此预设"}
              {matchedSyncPreview && !matchedSyncPreview.isInSync && (
                <span className="ml-1 px-1.5 py-0.5 rounded-full bg-black/20 text-[10px] tabular-nums">
                  +{matchedSyncPreview.toAdd.length} / -{matchedSyncPreview.toRemove.length}
                </span>
              )}
            </button>
          )}

          {matchedVersion && (
            <button
              type="button"
              disabled={Boolean(launchingVersionId) || isMatchedRunning}
              onClick={() =>
                void launchGameVersion({
                  rootPath: matchedVersion.rootPath,
                  versionId: matchedVersion.id,
                  syncPresetId: preset.id,
                })
              }
              title={`自动同步本预设并启动游戏版本 ${matchedVersion.id}`}
              className="flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-gradient-to-r from-emerald-500 to-teal-500 hover:from-emerald-400 hover:to-teal-400 text-white shadow-sm shadow-emerald-500/25 disabled:opacity-55 transition-all"
            >
              {isMatchedLaunching ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Gamepad2 className="w-3.5 h-3.5" />
              )}
              {isMatchedRunning
                ? "游戏运行中"
                : isMatchedLaunching
                  ? "启动中..."
                  : "启动游戏"}
            </button>
          )}
        </div>
      </div>

      {/* Row 2: Sync Dir Path & Secondary Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
        {config?.gameModsDir ? (
          <div className="flex items-center gap-2 text-[11px] text-[var(--text-muted)] min-w-0 max-w-full">
            <button
              type="button"
              onClick={() =>
                void api
                  .openFolderInExplorer(config.gameModsDir!)
                  .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
              }
              title={`点击在资源管理器中打开：${config.gameModsDir}`}
              className="flex items-center gap-1 hover:text-emerald-500 transition-colors min-w-0 truncate font-mono"
            >
              <FolderOpen className="w-3.5 h-3.5 shrink-0 text-emerald-500/80" />
              <span className="truncate">同步目录：{config.gameModsDir}</span>
            </button>
            <button
              type="button"
              onClick={onOpenSettings}
              className="shrink-0 text-sky-500 hover:underline"
            >
              更换
            </button>
          </div>
        ) : (
          <div />
        )}

        <div className="flex items-center gap-1.5 flex-wrap">
          <button
            type="button"
            onClick={() => setActiveView("discover")}
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-xs font-medium bg-emerald-500/12 hover:bg-emerald-500/20 border border-emerald-500/30 text-emerald-700 dark:text-emerald-300 transition-colors"
          >
            <Compass className="w-3.5 h-3.5" />
            在线搜索下载
          </button>

          <button
            type="button"
            onClick={onOpenUpdateModal}
            disabled={preset.totalMods === 0}
            title="使用 Modrinth SHA-512 检查当前预设模组更新"
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] disabled:opacity-45 transition-colors"
          >
            <ArrowUpCircle className="w-3.5 h-3.5 text-sky-600 dark:text-sky-400" />
            检查更新
          </button>

          <button
            type="button"
            onClick={() => void handlePickJars()}
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] transition-colors"
          >
            <FolderPlus className="w-3.5 h-3.5 text-emerald-600 dark:text-emerald-400" />
            导入 .jar
          </button>

          <button
            type="button"
            onClick={onOpenAddFromLibrary}
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] transition-colors"
          >
            <Library className="w-3.5 h-3.5 text-sky-600 dark:text-sky-400" />
            从仓库挑选
          </button>

          <button
            type="button"
            onClick={onOpenExportModal}
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-primary)] transition-colors"
          >
            <Share2 className="w-3.5 h-3.5 text-violet-600 dark:text-violet-400" />
            导出分享
          </button>

          <button
            type="button"
            onClick={onEditPreset}
            title="编辑预设信息"
            aria-label="编辑预设信息"
            className="p-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
          >
            <Edit3 className="w-3.5 h-3.5" />
          </button>

          {confirmDelete ? (
            <div className="flex items-center gap-1 bg-rose-500/15 border border-rose-500/30 rounded-xl px-2 py-1">
              <button
                type="button"
                onClick={() => {
                  setConfirmDelete(false);
                  void deletePreset(preset.id);
                }}
                className="text-xs font-semibold text-rose-600 dark:text-rose-400 hover:underline px-1"
              >
                确认删除
              </button>
              <button
                type="button"
                onClick={() => setConfirmDelete(false)}
                className="text-xs text-[var(--text-muted)] hover:text-[var(--text-primary)] px-1"
              >
                取消
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => setConfirmDelete(true)}
              title="删除预设"
              aria-label="删除预设"
              className="p-1.5 rounded-xl bg-[var(--bg-elevated)] hover:bg-rose-500/15 border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-rose-600 dark:hover:text-rose-400 transition-colors"
            >
              <Trash2 className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
      </div>

      {/* Diagnostic Banner */}
      {issues.length > 0 && (
        <div
          className={`rounded-xl border px-3.5 py-2 text-xs ${
            errorCount > 0
              ? "bg-rose-500/10 border-rose-500/30 text-rose-500 dark:text-rose-300"
              : "bg-amber-500/10 border-amber-500/30 text-amber-700 dark:text-amber-300"
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <button
              type="button"
              onClick={() => setIssuesExpanded((v) => !v)}
              className="flex-1 flex items-center justify-between gap-2 text-left font-medium"
            >
              <span className="flex items-center gap-2">
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                检测到 {issues.length} 项模组体检提示（{errorCount > 0 ? `${errorCount} 项冲突，` : ""}
                点击{issuesExpanded ? "收起" : "查看详情"}）
              </span>
              {issuesExpanded ? (
                <ChevronUp className="w-3.5 h-3.5 shrink-0" />
              ) : (
                <ChevronDown className="w-3.5 h-3.5 shrink-0" />
              )}
            </button>
            {hasMissingDeps && (
              <button
                type="button"
                onClick={onOpenMissingDepsModal}
                className="flex items-center gap-1 px-2.5 py-1 rounded-lg text-[11px] font-semibold bg-emerald-500 hover:bg-emerald-400 text-white shrink-0 transition-colors"
              >
                <Sparkles className="w-3 h-3" />
                一键搜索补全缺失前置
              </button>
            )}
          </div>
          {issuesExpanded && (
            <ul className="mt-2 space-y-1 pl-5 list-disc text-[11px] opacity-90">
              {issues.map((issue, i) => (
                <li key={i}>{issue.message}</li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}
