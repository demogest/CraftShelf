import {
  ArrowLeft,
  ArrowUpCircle,
  CheckCircle2,
  Download,
  FileArchive,
  FolderOpen,
  History,
  Loader2,
  RefreshCw,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type {
  InstalledModpack,
  ModpackUpgradePreview,
  ModpackUpgradeResult,
  PackMod,
} from "../../types";
import {
  resolveInitialUpgradeTarget,
  selectLiveUpgradeProgress,
  summarizeUpgradePreviewDiff,
  type UpgradeBusyTask,
} from "../../utils/modpackSync";
import { SnapshotModal } from "./SnapshotModal";

function describe(mod: PackMod) {
  return [mod.fileName, mod.version, mod.enabled ? "" : "已禁用"].filter(Boolean).join(" · ");
}

function Changes({ title, items }: { title: string; items: string[] }) {
  return (
    <details open={items.length > 0 && items.length <= 5} className="py-1">
      <summary className="cursor-pointer font-medium">
        {title} · {items.length}
      </summary>
      <ul className="pl-5 text-xs break-all text-[var(--text-secondary)]">
        {items.map((item, idx) => (
          <li key={`${item}-${idx}`} className="py-1">
            {item}
          </li>
        ))}
      </ul>
    </details>
  );
}

interface Props {
  presetId?: string;
  initialInstalledId?: string;
  initialPackPath?: string;
  autoPreview?: boolean;
  onSwitchToFreshImport?: (currentPackPath?: string) => void;
  onClose: () => void;
}

export function ModpackUpgradeModal({
  presetId,
  initialInstalledId,
  initialPackPath,
  autoPreview = false,
  onSwitchToFreshImport,
  onClose,
}: Props) {
  const refresh = useAppStore((s) => s.refreshAll);
  const refreshInstalledVersions = useAppStore((s) => s.refreshInstalledVersions);
  const presets = useAppStore((s) => s.presets);
  const frozen = useAppStore((s) => s.migrationPendingRestart);
  const progress = useAppStore((s) => s.progress);
  const pushToast = useAppStore((s) => s.pushToast);

  const [packs, setPacks] = useState<InstalledModpack[]>();
  const [id, setId] = useState(initialInstalledId ?? "");
  const [busy, setBusy] = useState("");
  const [busyTask, setBusyTask] = useState<UpgradeBusyTask | null>(null);
  const [error, setError] = useState("");
  const [info, setInfo] = useState("");
  const [path, setPath] = useState(initialPackPath ?? "");
  const [preview, setPreview] = useState<ModpackUpgradePreview>();
  const [overwrite, setOverwrite] = useState<string[]>([]);
  const [result, setResult] = useState<ModpackUpgradeResult>();
  const [history, setHistory] = useState(false);

  const mountedRef = useRef(true);
  const previewReqRef = useRef(0);
  const autoPreviewRanRef = useRef(false);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const pack = packs?.find((p) => p.id === id);
  const preset = presets.find((p) => p.id === pack?.presetId);
  const locked = !!busy || !!frozen;
  useEscapeKey(onClose, !!busy || history);

  const reset = useCallback(() => {
    setError("");
    setInfo("");
    setPreview(undefined);
    setOverwrite([]);
  }, []);

  const runPreview = useCallback(
    async (targetId: string, file: string) => {
      if (!targetId || !file || useAppStore.getState().migrationPendingRestart) return;
      const reqId = ++previewReqRef.current;
      reset();
      setPath(file);
      setBusyTask("preview-modpack-upgrade");
      setBusy("正在校验目标包并比较本地文件，缺失的模组将自动下载");
      try {
        const nextPreview = await api.previewModpackUpgrade(targetId, file);
        if (!mountedRef.current || reqId !== previewReqRef.current) return;
        setPreview(nextPreview);
      } catch (e) {
        if (!mountedRef.current || reqId !== previewReqRef.current) return;
        setError(String(e));
      } finally {
        if (mountedRef.current && reqId === previewReqRef.current) {
          setBusy("");
          setBusyTask(null);
        }
      }
    },
    [reset],
  );

  useEffect(() => {
    let active = true;
    api
      .listInstalledModpacks()
      .then((rows) => {
        if (!active) return;
        setPacks(rows);
        const { resolvedId, missingRequestedId } = resolveInitialUpgradeTarget(rows, {
          initialInstalledId,
          presetId,
        });
        setId(resolvedId);
        if (missingRequestedId) {
          setError("未找到对应的已安装整合包记录，请重新选择目标实例。");
          return;
        }
        if (
          autoPreview &&
          !autoPreviewRanRef.current &&
          resolvedId &&
          initialPackPath &&
          !useAppStore.getState().migrationPendingRestart
        ) {
          autoPreviewRanRef.current = true;
          void runPreview(resolvedId, initialPackPath);
        }
      })
      .catch((e) => active && setError(String(e)));
    return () => {
      active = false;
    };
  }, [presetId, initialInstalledId, initialPackPath, autoPreview, runPreview]);

  async function prepare(upstream: boolean) {
    if (!pack || useAppStore.getState().migrationPendingRestart) return;
    reset();
    setBusyTask(null);
    setBusy(upstream ? "正在检查兼容版本" : "正在选择整合包");
    try {
      let file: string | null;
      if (upstream) {
        const version = await api.checkModpackUpstreamUpdate(id);
        if (!mountedRef.current || useAppStore.getState().migrationPendingRestart) return;
        if (!version) {
          setInfo("未发现可用的兼容更新。");
          setBusy("");
          setBusyTask(null);
          return;
        }
        if (!version.downloadUrl) {
          throw new Error("上游限制自动下载，请手动下载后选择本地文件。");
        }
        setBusyTask("market-modpack-download");
        setBusy("正在下载 " + version.fileName);
        const downloaded = await api.downloadMarketModpack({
          ...version,
          downloadUrl: version.downloadUrl,
        });
        file = downloaded.filePath;
      } else {
        file = await api.pickImportZip();
      }
      if (!file || !mountedRef.current || useAppStore.getState().migrationPendingRestart) {
        setBusy("");
        setBusyTask(null);
        return;
      }
      await runPreview(id, file);
    } catch (e) {
      if (mountedRef.current) {
        setError(String(e));
        setBusy("");
        setBusyTask(null);
      }
    }
  }

  async function apply() {
    if (!pack || !preview || useAppStore.getState().migrationPendingRestart) return;
    setBusyTask("upgrade-modpack");
    setBusy("正在创建快照并应用升级");
    setError("");
    try {
      const report = await api.applyModpackUpgrade({
        installedId: id,
        newPackPath: path,
        previewId: preview.previewId,
        overwriteConfigs: overwrite,
      });
      if (!mountedRef.current) return;
      setResult(report);
      try {
        const rows = await api.listInstalledModpacks();
        if (!mountedRef.current) return;
        setPacks(rows);
        const updatedPack = rows.find((p) => p.id === id);
        await refresh(updatedPack?.presetId);
        await refreshInstalledVersions();
        pushToast("success", `整合包「${preview.packName || pack.packName}」已同步更新`);
      } catch (e) {
        if (mountedRef.current) {
          setError("升级已完成，刷新预设失败 · " + String(e));
        }
      }
    } catch (e) {
      if (mountedRef.current) {
        setError(String(e));
      }
    } finally {
      if (mountedRef.current) {
        setBusy("");
        setBusyTask(null);
      }
    }
  }

  const diffSummary = useMemo(
    () => (preview ? summarizeUpgradePreviewDiff(preview) : null),
    [preview],
  );

  const liveProgress = busy ? selectLiveUpgradeProgress(progress, busyTask) : null;
  const liveProgressPct =
    liveProgress && liveProgress.total > 0
      ? Math.min(100, Math.round((liveProgress.current / liveProgress.total) * 100))
      : null;

  if (history && preset && result) {
    return (
      <SnapshotModal
        preset={preset}
        initialId={result.snapshotId}
        onClose={() => setHistory(false)}
        onRestored={onClose}
      />
    );
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="upgrade-title"
      data-modpack-upgrade-modal="true"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy && !history) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-2xl">
        <div className="modal-header">
          <div className="flex items-center gap-3">
            <div className="modal-icon">
              <ArrowUpCircle />
            </div>
            <div>
              <h2 id="upgrade-title" className="modal-title">
                整合包同步升级
              </h2>
              <p className="modal-subtitle">比较安装基线、当前文件与目标版本，保留自装模组与配置</p>
            </div>
          </div>
          <button className="modal-close" aria-label="关闭" disabled={!!busy} onClick={onClose}>
            <X />
          </button>
        </div>
        <div className="modal-body space-y-3 text-sm">
          {frozen && <p role="alert">数据目录已迁移，请重启应用后升级。</p>}
          {error && (
            <p role="alert" className="callout callout-danger break-all">
              {error}
            </p>
          )}
          {packs?.length === 0 && (
            <p>没有可升级的安装记录。通过整合包安装功能导入后即可跟踪版本。</p>
          )}
          {!!packs?.length && !result && (
            <>
              <select
                aria-label="已安装整合包"
                className="input w-full"
                value={id}
                disabled={locked}
                onChange={(e) => {
                  reset();
                  setId(e.target.value);
                }}
              >
                <option value="" disabled>
                  当前预设没有安装记录，请选择其他整合包
                </option>
                {packs.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.packName} · {p.packVersion} ·{" "}
                    {p.versionDir ?? presets.find((s) => s.id === p.presetId)?.name}
                  </option>
                ))}
              </select>
              {pack && (
                <>
                  <p className="text-xs text-[var(--text-secondary)] break-all">
                    {pack.source} · MC {pack.mcVersion || "未知"} · {pack.loader || "未知加载器"} ·{" "}
                    {pack.versionDir ?? "仅更新预设"}
                  </p>
                  {path && (
                    <div className="well px-3 py-2 flex items-center gap-2 text-xs">
                      <FileArchive className="w-3.5 h-3.5 text-violet-500 shrink-0" />
                      <span className="text-[var(--text-secondary)] shrink-0">目标整合包：</span>
                      <span className="font-mono text-[11px] text-[var(--text-primary)] truncate">
                        {path}
                      </span>
                    </div>
                  )}
                  <div className="flex gap-2 flex-wrap">
                    {path && !preview && (
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={locked}
                        onClick={() => void runPreview(id, path)}
                      >
                        <RefreshCw className="w-3.5 h-3.5" />
                        对比当前整合包
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-secondary"
                      disabled={locked}
                      onClick={() => void prepare(false)}
                    >
                      <FolderOpen />
                      {path ? "更换 .mrpack / .zip" : "选择 .mrpack / .zip"}
                    </button>
                    {pack.projectId && pack.source !== "local" && (
                      <button
                        type="button"
                        className="btn btn-secondary"
                        disabled={locked}
                        onClick={() => void prepare(true)}
                      >
                        <Download />
                        获取上游更新
                      </button>
                    )}
                  </div>
                </>
              )}
            </>
          )}
          {busy && (
            <div role="status" className="well p-3 space-y-2">
              <div className="flex items-center gap-2 text-xs text-[var(--text-primary)]">
                <Loader2 className="animate-spin w-4 h-4 text-emerald-500 shrink-0" />
                <span className="truncate">{liveProgress?.label || busy}</span>
                {liveProgressPct !== null && (
                  <span className="ml-auto font-mono text-[11px] text-[var(--accent-text)] tabular-nums shrink-0">
                    {liveProgressPct}%
                  </span>
                )}
              </div>
              {liveProgressPct !== null && (
                <div className="h-1.5 rounded-full bg-[var(--bg-elevated)] overflow-hidden">
                  <div
                    className="h-full bg-emerald-500 transition-[width] duration-200"
                    style={{ width: `${Math.max(liveProgressPct, 4)}%` }}
                  />
                </div>
              )}
            </div>
          )}
          {info && <p role="status">{info}</p>}
          {pack && preview && !result && (
            <>
              <h3 className="font-semibold break-all">
                {pack.packName} {pack.packVersion} → {preview.packName} {preview.packVersion}
              </h3>
              {diffSummary && !diffSummary.hasChanges && (
                <div
                  role="status"
                  className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/25 flex items-start gap-2 text-xs text-[var(--text-secondary)]"
                >
                  <CheckCircle2 className="w-4 h-4 text-emerald-500 shrink-0 mt-0.5" />
                  <span>
                    未检测到模组或覆写文件差异，当前实例已与该整合包一致。你仍可继续以更新版本记录与基线。
                  </span>
                </div>
              )}
              <div className="grid grid-cols-2 gap-x-3">
                <Changes title="新增模组" items={preview.addedMods.map(describe)} />
                <Changes title="移除包内模组" items={preview.removedPackMods.map(describe)} />
                <Changes
                  title="更新模组"
                  items={preview.updatedMods.map(
                    (m) => describe(m.old) + " → " + describe(m.new),
                  )}
                />
                <Changes title="保留自装模组" items={preview.preservedUserMods.map(describe)} />
                <Changes
                  title="同步覆写文件"
                  items={preview.updatedOverrides.map((rel) =>
                    preview.deletedOverrides.includes(rel) ? "删除 · " + rel : rel,
                  )}
                />
                <Changes title="保留本地配置" items={preview.preservedUserConfigs} />
              </div>
              {!!preview.skippedMods.length && (
                <Changes title="因本地替换或移除而跳过" items={preview.skippedMods} />
              )}
              {!!preview.configConflicts.length && (
                <fieldset className="space-y-2">
                  <legend className="font-semibold">
                    配置冲突 · {preview.configConflicts.length}
                  </legend>
                  <p className="text-xs text-[var(--text-secondary)]">
                    默认保留本地状态。勾选后会将原文件备份为 .bak，再按目标包覆盖或删除。
                  </p>
                  {preview.configConflicts.map((rel) => (
                    <label key={rel} className="flex items-center gap-2 break-all">
                      <input
                        type="checkbox"
                        checked={overwrite.includes(rel)}
                        disabled={locked}
                        onChange={(e) =>
                          setOverwrite(
                            e.target.checked
                              ? [...overwrite, rel]
                              : overwrite.filter((p) => p !== rel),
                          )
                        }
                      />
                      {preview.deletedOverrides.includes(rel) ? "备份后删除" : "采用新版"} · {rel}
                    </label>
                  ))}
                </fieldset>
              )}
              <p className="text-xs text-[var(--text-secondary)]">
                请先关闭游戏。升级会自动创建预设快照，游戏和加载器版本保持不变。
              </p>
            </>
          )}
          {result && (
            <>
              <h3 className="font-semibold">
                升级完成 · {pack?.packName} {preview?.packVersion}
              </h3>
              <p>
                新增 {result.addedMods}，更新 {result.updatedMods}，移除 {result.removedMods}
                ，保留自装模组 {result.preservedUserMods}。
              </p>
              <p>
                同步覆写文件 {result.updatedOverrides}，保留用户配置 {result.preservedUserConfigs}。
              </p>
              {!!result.failedFiles.length && (
                <Changes title="未完成文件" items={result.failedFiles} />
              )}
            </>
          )}
        </div>
        <div className="modal-footer">
          {onSwitchToFreshImport && !result && (
            <button
              type="button"
              className="btn btn-ghost mr-auto"
              disabled={!!busy}
              onClick={() => onSwitchToFreshImport(path || undefined)}
            >
              <ArrowLeft className="w-3.5 h-3.5" />
              改为全新导入
            </button>
          )}
          <button type="button" className="btn btn-ghost" disabled={!!busy} onClick={onClose}>
            关闭
          </button>
          {result && preset && (
            <button
              type="button"
              className="btn btn-secondary"
              disabled={locked}
              onClick={() => setHistory(true)}
            >
              <History />
              查看 / 回滚快照
            </button>
          )}
          {preview && !result && (
            <button
              type="button"
              className="btn btn-primary"
              disabled={locked}
              onClick={() => void apply()}
            >
              <ArrowUpCircle />
              创建快照并升级
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
