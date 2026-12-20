import {
  AlertTriangle,
  ArrowUpCircle,
  CheckCircle2,
  Copy,
  Edit3,
  FolderOpen,
  Gamepad2,
  Loader2,
  MoreHorizontal,
  Play,
  RefreshCw,
  Share2,
  SlidersHorizontal,
  Sparkles,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { useState } from "react";
import { api } from "../api/tauri";
import { useEscapeKey } from "../hooks/useEscapeKey";
import { useAppStore } from "../store/useAppStore";
import type { InstalledVersion, PresetDetail } from "../types";
import { formatBytes, getLoaderStyle, normalizePathForCompare } from "../utils/format";
import { isMigrationLocked, MIGRATION_LOCK_MESSAGE } from "../utils/migrationGuards";
import { PageHeader } from "./layout/PageHeader";
import { ActionMenu, type ActionMenuItem } from "./ui/ActionMenu";
import { Tooltip } from "./ui/Tooltip";

interface PresetHeaderProps {
  detail: PresetDetail;
  onEditPreset: () => void;
  onOpenSwitchModal: () => void;
  onOpenExportModal: () => void;
  onOpenAddFromLibrary?: () => void;
  onOpenSettings: () => void;
  onOpenUpdateModal: () => void;
  onOpenMissingDepsModal: () => void;
}

export function PresetHeader({
  detail,
  onEditPreset,
  onOpenSwitchModal,
  onOpenExportModal,
  onOpenSettings,
  onOpenUpdateModal,
  onOpenMissingDepsModal,
}: PresetHeaderProps) {
  const { preset, issues } = detail;
  const config = useAppStore((s) => s.config);
  const syncPreview = useAppStore((s) => s.syncPreview);
  const deletePreset = useAppStore((s) => s.deletePreset);
  const clonePreset = useAppStore((s) => s.clonePreset);
  const refreshSyncStatus = useAppStore((s) => s.refreshSyncStatus);
  const pushToast = useAppStore((s) => s.pushToast);
  const installedVersions = useAppStore((s) => s.installedVersions);
  const launchGameVersion = useAppStore((s) => s.launchGameVersion);
  const launchingVersionId = useAppStore((s) => s.launchingVersionId);
  const runningGames = useAppStore((s) => s.runningGames);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);
  const migrationLocked = isMigrationLocked(migrationPendingRestart);
  const setShowConsole = useAppStore((s) => s.setShowConsole);

  const [issuesExpanded, setIssuesExpanded] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  useEscapeKey(() => setConfirmDelete(false), !confirmDelete);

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

  const loaderStyle = getLoaderStyle(preset.loader);
  const isActive = config?.activePresetId === preset.id;
  const matchedSyncPreview = syncPreview?.presetId === preset.id ? syncPreview : null;
  const isInSync = isActive && matchedSyncPreview?.isInSync === true;
  const hasGameDir = Boolean(config?.gameModsDir);
  const errorCount = issues.filter((i) => i.severity === "error").length;
  const hasMissingDeps = issues.some((i) => i.kind === "missing_dependency");

  const overflowItems: ActionMenuItem[] = [
    {
      id: "check-updates",
      label: "检查模组更新",
      icon: <ArrowUpCircle className="w-3.5 h-3.5" />,
      disabled: preset.totalMods === 0,
      onSelect: onOpenUpdateModal,
    },
    ...(hasGameDir
      ? [
          {
            id: "open-dir",
            label: "打开同步目录",
            icon: <FolderOpen className="w-3.5 h-3.5" />,
            onSelect: () => {
              void api
                .openFolderInExplorer(config!.gameModsDir!)
                .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`));
            },
          },
        ]
      : []),
    {
      id: "change-dir",
      label: "更改同步目录",
      icon: <SlidersHorizontal className="w-3.5 h-3.5" />,
      onSelect: onOpenSettings,
    },
    {
      id: "edit-preset",
      label: "编辑预设",
      icon: <Edit3 className="w-3.5 h-3.5" />,
      dividerBefore: true,
      onSelect: onEditPreset,
    },
    {
      id: "clone-preset",
      label: "克隆预设",
      icon: <Copy className="w-3.5 h-3.5" />,
      onSelect: () => {
        void clonePreset(preset.id, `${preset.name} 副本`);
      },
    },
    {
      id: "export-preset",
      label: "导出分享包",
      icon: <Share2 className="w-3.5 h-3.5" />,
      onSelect: onOpenExportModal,
    },
    {
      id: "delete-preset",
      label: "删除预设",
      icon: <Trash2 className="w-3.5 h-3.5" />,
      dividerBefore: true,
      danger: true,
      onSelect: () => setConfirmDelete(true),
    },
  ];

  const renderPrimaryActions = () => {
    if (!hasGameDir && !matchedVersion) {
      return (
        <Tooltip content="尚未绑定游戏 mods 目录，点击前往设置">
          <button type="button" onClick={onOpenSettings} className="btn btn-primary">
            <FolderOpen />
            绑定目录
          </button>
        </Tooltip>
      );
    }

    if (matchedVersion && isMatchedRunning) {
      return (
        <Tooltip content={`游戏版本 ${matchedVersion.id} 正在运行，点击查看实时日志`}>
          <button
            type="button"
            onClick={() => setShowConsole(true)}
            className="btn btn-secondary"
          >
            <span
              className="w-1.5 h-1.5 rounded-full bg-[var(--accent)] animate-pulse"
              aria-hidden="true"
            />
            <Terminal />
            查看日志
          </button>
        </Tooltip>
      );
    }

    if (matchedVersion && isMatchedLaunching) {
      return (
        <Tooltip content={`正在启动游戏版本 ${matchedVersion.id}...`}>
          <span className="inline-flex">
            <button type="button" disabled className="btn btn-primary">
              <Loader2 className="animate-spin" />
              启动中...
            </button>
          </span>
        </Tooltip>
      );
    }

    if (matchedVersion && !isInSync) {
      return (
        <>
          {hasGameDir && (
            <Tooltip content="仅将预设变更同步至游戏目录，暂不启动游戏">
              <button type="button" onClick={onOpenSwitchModal} className="btn btn-secondary">
                仅同步
              </button>
            </Tooltip>
          )}
          <Tooltip
            content={
              migrationLocked
                ? MIGRATION_LOCK_MESSAGE
                : launchingVersionId
                  ? "已有游戏正在启动，请稍候"
                  : `同步本预设并启动游戏版本 ${matchedVersion.id}`
            }
          >
            <span className="inline-flex">
              <button
                type="button"
                disabled={Boolean(launchingVersionId) || migrationLocked}
                onClick={() =>
                  void launchGameVersion({
                    rootPath: matchedVersion.rootPath,
                    versionId: matchedVersion.id,
                    syncPresetId: preset.id,
                  })
                }
                className="btn btn-primary"
              >
                <Play className="fill-current" />
                同步并启动
              </button>
            </span>
          </Tooltip>
        </>
      );
    }

    if (matchedVersion && isInSync) {
      return (
        <Tooltip
          content={
            migrationLocked
              ? MIGRATION_LOCK_MESSAGE
              : launchingVersionId
                ? "已有游戏正在启动，请稍候"
                : `启动游戏版本 ${matchedVersion.id}`
          }
        >
          <span className="inline-flex">
            <button
              type="button"
              disabled={Boolean(launchingVersionId) || migrationLocked}
              onClick={() =>
                void launchGameVersion({
                  rootPath: matchedVersion.rootPath,
                  versionId: matchedVersion.id,
                  syncPresetId: preset.id,
                })
              }
              className="btn btn-primary"
            >
              <Gamepad2 />
              启动游戏
            </button>
          </span>
        </Tooltip>
      );
    }

    if (!isInSync) {
      return (
        <Tooltip
          content={
            isActive
              ? "游戏目录与预设内容不一致，点击预览并同步变更"
              : "将游戏 mods 目录切换为此预设的内容"
          }
        >
          <button type="button" onClick={onOpenSwitchModal} className="btn btn-primary">
            <RefreshCw />
            同步预设
          </button>
        </Tooltip>
      );
    }

    return (
      <div role="status" className="inline-flex items-center gap-0.5 text-xs text-[var(--text-muted)]">
        <span className="inline-flex items-center gap-1.5 px-2 h-8 text-[var(--text-secondary)]">
          <CheckCircle2 className="w-3.5 h-3.5 text-[var(--accent)]" />
          已同步
        </span>
        <Tooltip content="重新检测目录状态">
          <button
            type="button"
            aria-label="重新检测目录状态"
            onClick={() => void refreshSyncStatus(preset.id)}
            className="btn-icon"
          >
            <RefreshCw />
          </button>
        </Tooltip>
      </div>
    );
  };

  return (
    <>
      <PageHeader
        title={
          <span className="inline-flex items-center gap-2 min-w-0 max-w-full">
            <span
              className="w-1.5 h-1.5 rounded-full shrink-0"
              style={{ backgroundColor: preset.accentColor || "#10B981" }}
              aria-hidden="true"
            />
            <span
              className="truncate text-[18px] font-semibold tracking-tight leading-6"
              title={preset.name}
            >
              {preset.name}
            </span>
          </span>
        }
        meta={
          <div className="flex items-center gap-1.5 text-xs text-[var(--text-muted)] min-w-0 overflow-hidden whitespace-nowrap">
            {preset.mcVersion && (
              <>
                <span className="font-mono shrink-0">MC {preset.mcVersion}</span>
                <span aria-hidden="true" className="opacity-45">
                  ·
                </span>
              </>
            )}
            <span className="shrink-0">{loaderStyle.label}</span>
            <span aria-hidden="true" className="opacity-45">
              ·
            </span>
            <span className="tabular-nums shrink-0">
              {preset.enabledMods}/{preset.totalMods} 启用
            </span>
            <span aria-hidden="true" className="opacity-45">
              ·
            </span>
            <span className="tabular-nums shrink-0">{formatBytes(preset.totalSize)}</span>

            {hasGameDir && !isInSync && matchedSyncPreview && !matchedSyncPreview.isInSync && (
              <>
                <span aria-hidden="true" className="opacity-45">
                  ·
                </span>
                <span
                  className="tabular-nums shrink-0 text-[var(--text-secondary)]"
                  title={`新增 ${matchedSyncPreview.toAdd.length} 项，移除 ${matchedSyncPreview.toRemove.length} 项`}
                >
                  待同步 +{matchedSyncPreview.toAdd.length} −{matchedSyncPreview.toRemove.length}
                </span>
              </>
            )}

            {issues.length > 0 && (
              <>
                <span aria-hidden="true" className="opacity-45">
                  ·
                </span>
                <button
                  type="button"
                  onClick={() => setIssuesExpanded((v) => !v)}
                  aria-expanded={issuesExpanded}
                  className={`inline-flex items-center gap-1 px-1.5 py-0.5 -my-0.5 rounded-[var(--radius-sm)] font-medium transition-colors shrink-0 ${
                    errorCount > 0
                      ? "text-[var(--danger)] hover:bg-rose-500/10"
                      : "text-[var(--warning)] hover:bg-amber-500/10"
                  }`}
                >
                  <AlertTriangle className="w-3 h-3 shrink-0" aria-hidden="true" />
                  <span className="tabular-nums">{issues.length} 项问题</span>
                </button>
              </>
            )}
          </div>
        }
        actions={
          <div className="flex items-center gap-1.5 shrink-0">
            {renderPrimaryActions()}
            <ActionMenu
              align="right"
              trigger={<MoreHorizontal className="w-4 h-4" />}
              triggerLabel="更多预设操作"
              triggerTooltip="更多预设操作"
              triggerClassName="btn btn-secondary w-8 px-0 text-[var(--text-secondary)]"
              items={overflowItems}
            />
          </div>
        }
      >
        {issues.length > 0 && issuesExpanded && (
          <div
            className={`mx-5 mb-2.5 rounded-[var(--radius-lg)] border text-xs overflow-hidden animate-fade-in ${
              errorCount > 0
                ? "bg-rose-500/6 border-rose-500/25"
                : "bg-amber-500/6 border-amber-500/25"
            }`}
          >
            <div className="flex items-center justify-between gap-2 px-3 py-1.5 border-b border-[var(--border-subtle)]">
              <span
                className={`flex items-center gap-1.5 font-medium ${
                  errorCount > 0
                    ? "text-rose-700 dark:text-rose-300"
                    : "text-amber-700 dark:text-amber-300"
                }`}
              >
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                检测到 {issues.length} 项模组体检问题
                {errorCount > 0 && `（含 ${errorCount} 项冲突）`}
              </span>
              <div className="flex items-center gap-1.5 shrink-0">
                {hasMissingDeps && (
                  <button
                    type="button"
                    onClick={onOpenMissingDepsModal}
                    className="btn btn-sm btn-soft"
                  >
                    <Sparkles />
                    补全缺失前置
                  </button>
                )}
                <button
                  type="button"
                  aria-label="收起问题列表"
                  onClick={() => setIssuesExpanded(false)}
                  className="btn-icon btn-icon-sm"
                >
                  <X />
                </button>
              </div>
            </div>
            <ul className="px-3 py-2 space-y-1 max-h-40 overflow-y-auto text-[11px] leading-relaxed">
              {issues.map((issue, idx) => (
                <li key={idx} className="flex items-start gap-2">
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
          </div>
        )}
      </PageHeader>

      {confirmDelete && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby="delete-preset-confirm-title"
          onClick={(e) => {
            if (e.target === e.currentTarget) setConfirmDelete(false);
          }}
          className="modal-backdrop"
        >
          <div className="modal-panel max-w-sm">
            <div className="modal-header">
              <div className="min-w-0">
                <h2 id="delete-preset-confirm-title" className="modal-title">
                  <Trash2 className="text-[var(--danger)]" />
                  删除预设「{preset.name}」
                </h2>
              </div>
              <button
                type="button"
                aria-label="关闭"
                onClick={() => setConfirmDelete(false)}
                className="modal-close"
              >
                <X />
              </button>
            </div>
            <div className="modal-body text-[var(--text-secondary)]">
              确认删除此预设吗？中央模组库中的模组文件会被保留，不会从磁盘删除。
            </div>
            <div className="modal-footer">
              <button
                type="button"
                onClick={() => setConfirmDelete(false)}
                className="btn btn-ghost"
              >
                取消
              </button>
              <button
                type="button"
                onClick={() => {
                  setConfirmDelete(false);
                  void deletePreset(preset.id);
                }}
                className="btn btn-danger"
              >
                <Trash2 />
                确认删除
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
