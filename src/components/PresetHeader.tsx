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
import { Tooltip } from "./ui/Tooltip";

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
    <div className="shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] px-6 py-3.5 space-y-3">
      {/* Row 1: Preset Title & Primary Sync / Launch Actions */}
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex items-center gap-2 min-w-0">
            <span
              className="w-3 h-3 rounded-full shrink-0 ring-2 ring-[var(--bg-surface)] shadow-[0_0_0_3px_var(--border-subtle)]"
              style={{ backgroundColor: preset.accentColor || "#10B981" }}
              aria-hidden="true"
            />
            <h1
              className="text-lg font-bold tracking-tight leading-7 text-[var(--text-primary)] truncate min-w-0"
              title={preset.name}
            >
              {preset.name}
            </h1>
            {preset.mcVersion && (
              <span className="badge font-mono shrink-0">MC {preset.mcVersion}</span>
            )}
            <span
              className={`badge shrink-0 ${loaderStyle.bg} ${loaderStyle.text} ${loaderStyle.border}`}
            >
              {loaderStyle.label}
            </span>
          </div>
          <div className="flex items-center gap-x-2 gap-y-0.5 pl-5 text-xs text-[var(--text-muted)] min-w-0">
            <span className="tabular-nums shrink-0">
              <span className="font-semibold text-[var(--text-secondary)]">{preset.enabledMods}</span>
              {" / "}
              {preset.totalMods} 启用
            </span>
            <span aria-hidden="true" className="opacity-50">
              ·
            </span>
            <span className="tabular-nums shrink-0">{formatBytes(preset.totalSize)}</span>
            {preset.description && (
              <>
                <span aria-hidden="true" className="opacity-50">
                  ·
                </span>
                <span
                  className="min-w-0 flex-1 truncate text-[var(--text-secondary)]"
                  title={preset.description}
                >
                  {preset.description}
                </span>
              </>
            )}
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0 flex-wrap">
          {!hasGameDir ? (
            <Tooltip content="尚未绑定游戏 mods 目录，点击前往设置">
              <button
                type="button"
                onClick={onOpenSettings}
                className="btn btn-lg bg-amber-500 hover:bg-amber-400 text-white font-semibold shadow-sm"
              >
                <FolderOpen />
                绑定目录以应用预设
              </button>
            </Tooltip>
          ) : isInSync ? (
            <div
              role="status"
              className="h-9 flex items-center gap-1.5 pl-3.5 pr-1.5 rounded-xl text-xs font-semibold bg-[var(--accent-soft)] text-[var(--accent-text)] border border-[var(--accent-border)]"
            >
              <CheckCircle2 className="w-3.5 h-3.5" />
              <span>已同步至游戏目录</span>
              <Tooltip content="重新检测目录状态">
                <button
                  type="button"
                  aria-label="重新检测目录状态"
                  onClick={() => void refreshSyncStatus(preset.id)}
                  className="btn-icon btn-icon-sm ml-0.5 text-current hover:bg-[var(--accent-soft-hover)] hover:text-current"
                >
                  <RefreshCw />
                </button>
              </Tooltip>
            </div>
          ) : (
            <Tooltip
              content={
                isActive
                  ? "游戏目录与预设内容不一致，点击预览并同步变更"
                  : "将游戏 mods 目录切换为此预设的内容"
              }
            >
              <button type="button" onClick={onOpenSwitchModal} className="btn btn-lg btn-primary">
                <Play className="fill-current" />
                {isActive ? "同步变更到游戏目录" : "切换到此预设"}
                {matchedSyncPreview && !matchedSyncPreview.isInSync && (
                  <span
                    className="ml-0.5 px-1.5 py-0.5 rounded-full bg-black/20 text-[10px] leading-none tabular-nums"
                    aria-label={`新增 ${matchedSyncPreview.toAdd.length} 个，移除 ${matchedSyncPreview.toRemove.length} 个`}
                  >
                    +{matchedSyncPreview.toAdd.length} / -{matchedSyncPreview.toRemove.length}
                  </span>
                )}
              </button>
            </Tooltip>
          )}

          {matchedVersion && (
            <Tooltip
              content={
                isMatchedRunning
                  ? `游戏版本 ${matchedVersion.id} 正在运行`
                  : launchingVersionId && !isMatchedLaunching
                    ? "已有游戏正在启动，请稍候"
                    : isMatchedLaunching
                      ? `正在启动 ${matchedVersion.id}...`
                      : `自动同步本预设并启动游戏版本 ${matchedVersion.id}`
              }
            >
              <span className="inline-flex">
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
                  className="btn btn-lg font-semibold text-white bg-gradient-to-r from-emerald-500 to-teal-500 enabled:hover:from-emerald-400 enabled:hover:to-teal-400 shadow-sm shadow-emerald-500/25"
                >
                  {isMatchedLaunching ? (
                    <Loader2 className="animate-spin" />
                  ) : isMatchedRunning ? (
                    <span className="w-2 h-2 rounded-full bg-white animate-pulse" aria-hidden="true" />
                  ) : (
                    <Gamepad2 />
                  )}
                  {isMatchedRunning
                    ? "游戏运行中"
                    : isMatchedLaunching
                      ? "启动中..."
                      : "启动游戏"}
                </button>
              </span>
            </Tooltip>
          )}
        </div>
      </div>

      {/* Row 2: Sync Dir Path & Secondary Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        {config?.gameModsDir ? (
          <div className="flex items-center gap-0.5 text-[11px] text-[var(--text-muted)] min-w-0 flex-1 basis-[240px]">
            <Tooltip content={`在资源管理器中打开：\n${config.gameModsDir}`} side="bottom">
              <button
                type="button"
                onClick={() =>
                  void api
                    .openFolderInExplorer(config.gameModsDir!)
                    .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                }
                className="h-7 flex items-center gap-1.5 min-w-0 px-1.5 -ml-1.5 rounded-lg hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors"
              >
                <FolderOpen className="w-3.5 h-3.5 shrink-0 text-[var(--accent)]" />
                <span className="shrink-0">同步目录</span>
                <span className="truncate font-mono">{config.gameModsDir}</span>
              </button>
            </Tooltip>
            <button
              type="button"
              onClick={onOpenSettings}
              className="h-7 shrink-0 px-1.5 rounded-lg text-[var(--info)] hover:bg-sky-500/10 transition-colors"
            >
              更换
            </button>
          </div>
        ) : (
          <div className="flex items-center gap-1.5 text-[11px] text-[var(--warning)] min-w-0">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">尚未绑定游戏 mods 目录，预设暂时无法应用</span>
          </div>
        )}

        <div className="flex items-center gap-1.5 flex-wrap">
          <button
            type="button"
            onClick={() => setActiveView("discover")}
            className="btn btn-soft"
          >
            <Compass />
            在线搜索下载
          </button>

          <Tooltip content="选择本地 .jar 文件导入到当前预设（也可直接拖入窗口）">
            <button type="button" onClick={() => void handlePickJars()} className="btn btn-secondary">
              <FolderPlus className="text-[var(--accent-text)]" />
              导入 .jar
            </button>
          </Tooltip>

          <Tooltip content="从中央仓库挑选已缓存的模组加入当前预设">
            <button type="button" onClick={onOpenAddFromLibrary} className="btn btn-secondary">
              <Library className="text-sky-600 dark:text-sky-400" />
              从仓库挑选
            </button>
          </Tooltip>

          <span className="w-px h-5 bg-[var(--border-subtle)] mx-0.5" aria-hidden="true" />

          <Tooltip
            content={
              preset.totalMods === 0
                ? "预设中还没有模组"
                : "使用 Modrinth SHA-512 检查当前预设模组更新"
            }
          >
            <span className="inline-flex">
              <button
                type="button"
                onClick={onOpenUpdateModal}
                disabled={preset.totalMods === 0}
                className="btn btn-secondary"
              >
                <ArrowUpCircle className="text-sky-600 dark:text-sky-400" />
                检查更新
              </button>
            </span>
          </Tooltip>

          <button type="button" onClick={onOpenExportModal} className="btn btn-secondary">
            <Share2 className="text-violet-600 dark:text-violet-400" />
            导出分享
          </button>

          <Tooltip content="编辑预设信息">
            <button
              type="button"
              onClick={onEditPreset}
              aria-label="编辑预设信息"
              className="btn btn-secondary w-8 px-0 text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            >
              <Edit3 />
            </button>
          </Tooltip>

          {confirmDelete ? (
            <div
              role="group"
              aria-label="确认删除预设"
              className="h-8 flex items-center gap-0.5 bg-rose-500/10 border border-rose-500/30 rounded-xl px-0.5 animate-fade-in"
            >
              <Tooltip content="删除此预设（中央仓库中的模组文件会保留）">
                <button
                  type="button"
                  onClick={() => {
                    setConfirmDelete(false);
                    void deletePreset(preset.id);
                  }}
                  className="btn btn-sm btn-danger"
                >
                  <Trash2 />
                  确认删除
                </button>
              </Tooltip>
              <button
                type="button"
                onClick={() => setConfirmDelete(false)}
                className="btn btn-sm btn-ghost"
              >
                取消
              </button>
            </div>
          ) : (
            <Tooltip content="删除预设">
              <button
                type="button"
                onClick={() => setConfirmDelete(true)}
                aria-label="删除预设"
                className="btn btn-secondary w-8 px-0 text-[var(--text-secondary)] hover:bg-rose-500/10 hover:border-rose-500/30 hover:text-[var(--danger)]"
              >
                <Trash2 />
              </button>
            </Tooltip>
          )}
        </div>
      </div>

      {/* Diagnostic Banner */}
      {issues.length > 0 && (
        <div
          className={`rounded-xl border text-xs overflow-hidden ${
            errorCount > 0
              ? "bg-rose-500/8 border-rose-500/30 text-rose-700 dark:text-rose-300"
              : "bg-amber-500/8 border-amber-500/30 text-amber-700 dark:text-amber-300"
          }`}
        >
          <div className="flex items-center justify-between gap-2 pl-3.5 pr-1.5 py-1.5">
            <button
              type="button"
              onClick={() => setIssuesExpanded((v) => !v)}
              aria-expanded={issuesExpanded}
              className="flex-1 min-w-0 flex items-center justify-between gap-2 py-0.5 text-left font-medium rounded-md"
            >
              <span className="flex items-center gap-2 min-w-0">
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                <span className="truncate">
                  检测到 {issues.length} 项模组体检提示
                  {errorCount > 0 && `（其中 ${errorCount} 项冲突）`}
                </span>
                <span className="shrink-0 text-[11px] font-normal opacity-75">
                  {issuesExpanded ? "收起" : "查看详情"}
                </span>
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
                className="btn btn-sm btn-primary shrink-0"
              >
                <Sparkles />
                一键搜索补全缺失前置
              </button>
            )}
          </div>
          {issuesExpanded && (
            <ul className="px-3.5 py-2 space-y-1 border-t border-current/15 max-h-48 overflow-y-auto text-[11px] leading-relaxed animate-fade-in">
              {issues.map((issue, i) => (
                <li key={i} className="flex items-start gap-2">
                  <span
                    className={`mt-[5px] w-1.5 h-1.5 rounded-full shrink-0 ${
                      issue.severity === "error" ? "bg-rose-500" : "bg-amber-500"
                    }`}
                    aria-hidden="true"
                  />
                  <span className="min-w-0 break-words text-[var(--text-secondary)]">
                    {issue.message}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}
