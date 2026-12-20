import { FileArchive, Link2, Loader2, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { useAppStore } from "../../store/useAppStore";
import type { ProtocolHandlerStatus } from "../../types";

export function ProtocolStatusBadge({ status }: { status: ProtocolHandlerStatus }) {
  switch (status.state) {
    case "registered_current":
      return <span className="badge badge-accent">已接管</span>;
    case "registered_stale":
      return <span className="badge badge-warning">路径已变更</span>;
    case "owned_by_other":
      return <span className="badge badge-info">由 {status.ownerLabel || "其他应用"} 接管</span>;
    case "bundle_managed":
      return <span className="badge badge-info">由系统应用包托管</span>;
    case "unregistered":
      return <span className="badge">未启用</span>;
    case "unsupported_os":
      return <span className="badge">当前系统暂不支持</span>;
    default:
      return <span className="badge">状态未知</span>;
  }
}

export function ProtocolSettings() {
  const statuses = useAppStore((s) => s.protocolStatuses);
  const mrpackStatus = useAppStore((s) => s.mrpackAssocStatus);
  const dismissed = useAppStore((s) => s.config?.protocolPromptDismissed);
  const setDismissed = useAppStore((s) => s.setProtocolPromptDismissed);
  const refresh = useAppStore((s) => s.refreshProtocolStatuses);
  const register = useAppStore((s) => s.registerProtocolHandler);
  const unregister = useAppStore((s) => s.unregisterProtocolHandler);
  const refreshMrpack = useAppStore((s) => s.refreshMrpackAssocStatus);
  const registerMrpack = useAppStore((s) => s.registerMrpackAssociation);
  const unregisterMrpack = useAppStore((s) => s.unregisterMrpackAssociation);
  const [busy, setBusy] = useState<string | null>("refresh");

  const refreshAll = useCallback(async () => {
    await Promise.all([refresh(), refreshMrpack()]);
  }, [refresh, refreshMrpack]);

  useEffect(() => {
    void refreshAll().finally(() => setBusy(null));
  }, [refreshAll]);

  const run = async (name: string, action: () => Promise<unknown>) => {
    setBusy(name);
    try {
      await action();
    } finally {
      setBusy(null);
    }
  };

  const canConfigurePrompt = statuses.some(
    (s) => s.state !== "unsupported_os" && s.state !== "bundle_managed",
  );
  const isBundleManaged =
    statuses.some((s) => s.state === "bundle_managed") ||
    mrpackStatus?.state === "bundle_managed";

  return (
    <section className="pt-5 space-y-3 border-t border-[var(--border-subtle)]" aria-labelledby="protocol-settings">
      <div className="flex items-center justify-between">
        <h3 id="protocol-settings" className="flex items-center gap-1.5 text-xs font-semibold">
          <Link2 className="w-4 h-4 text-[var(--accent)]" /> 浏览器链接接管（默认下载应用）
        </h3>
        <button type="button" className="btn btn-sm btn-ghost" disabled={!!busy}
          onClick={() => void run("refresh", refreshAll)}>
          <RefreshCw className={busy === "refresh" ? "animate-spin" : ""} /> 刷新
        </button>
      </div>
      <p className="text-[11px] text-[var(--text-muted)]">
        浏览器打开协议链接时，CraftShelf 会先让你确认下载。普通网页链接可粘贴到「链接导入」。
      </p>
      {statuses.length === 0 && (
        <p role="status">{busy ? "正在读取协议状态…" : "无法读取协议状态，请刷新重试。"}</p>
      )}
      {statuses.map((status) => {
        const { scheme, state, hasBackup, backupOwnerLabel } = status;
        const stale = state === "registered_stale";
        return (
          <div key={scheme} className="well px-3 py-2.5 flex flex-wrap items-center gap-2 text-xs">
            <code className="font-semibold">{scheme}://</code>
            <ProtocolStatusBadge status={status} />
            <div className="ml-auto flex items-center flex-wrap gap-1.5">
              {busy === scheme && <Loader2 aria-label="正在更新" className="w-4 h-4 animate-spin" />}
              {(state === "registered_current" || stale) && (
                <button type="button" className="btn btn-secondary btn-sm" disabled={!!busy}
                  onClick={() => void run(scheme, () => unregister(scheme))}>
                  {hasBackup ? `取消并还原 ${backupOwnerLabel || "原应用"}` : "取消接管"}
                </button>
              )}
              {(stale || state === "unregistered" || state === "owned_by_other") && (
                <button type="button" className="btn btn-primary btn-sm" disabled={!!busy}
                  onClick={() => void run(scheme, () => register(scheme))}>
                  {stale ? "更新路径" : "接管协议"}
                </button>
              )}
            </div>
            {state === "owned_by_other" && (
              <p className="w-full text-[11px] text-[var(--text-muted)]">接管时会自动备份原应用设置，取消时可还原。</p>
            )}
          </div>
        );
      })}
      <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
        <input type="checkbox" className="accent-[var(--accent)]" checked={!dismissed}
          disabled={!!busy || dismissed == null || !canConfigurePrompt}
          onChange={(e) => void run("prompt", () => setDismissed(!e.target.checked))} />
        启动时检查并询问设为默认下载应用
        {busy === "prompt" && <Loader2 className="w-3 h-3 animate-spin" />}
      </label>
      <p className="text-[11px] text-[var(--text-muted)]">已接管的程序路径发生变化时，启动后仍会提示更新。</p>

      <div className="pt-4 space-y-2.5 border-t border-[var(--border-subtle)]" aria-labelledby="mrpack-assoc-heading">
        <h4 id="mrpack-assoc-heading" className="flex items-center gap-1.5 text-xs font-semibold">
          <FileArchive className="w-4 h-4 text-[var(--accent)]" /> 本地 .mrpack 整合包双击关联
        </h4>
        <p className="text-[11px] text-[var(--text-muted)]">
          启用后双击本地 <code>.mrpack</code> 文件可直接打开导入预览。不会接管普通 <code>.zip</code> 或 <code>.mcpreset.zip</code> 文件。
        </p>
        {mrpackStatus ? (
          <div className="well px-3 py-2.5 flex flex-wrap items-center gap-2 text-xs">
            <code className="font-semibold">.mrpack</code>
            <ProtocolStatusBadge status={mrpackStatus} />
            <div className="ml-auto flex items-center flex-wrap gap-1.5">
              {busy === "mrpack" && <Loader2 aria-label="正在更新" className="w-4 h-4 animate-spin" />}
              {(mrpackStatus.state === "registered_current" || mrpackStatus.state === "registered_stale") && (
                <button type="button" className="btn btn-secondary btn-sm" disabled={!!busy}
                  onClick={() => void run("mrpack", () => unregisterMrpack())}>
                  {mrpackStatus.hasBackup ? `取消并还原 ${mrpackStatus.backupOwnerLabel || "原应用"}` : "取消关联"}
                </button>
              )}
              {(mrpackStatus.state === "registered_stale" || mrpackStatus.state === "unregistered" || mrpackStatus.state === "owned_by_other") && (
                <button type="button" className="btn btn-primary btn-sm" disabled={!!busy}
                  onClick={() => void run("mrpack", () => registerMrpack())}>
                  {mrpackStatus.state === "registered_stale" ? "更新路径" : "关联 .mrpack"}
                </button>
              )}
            </div>
            {mrpackStatus.state === "owned_by_other" && (
              <p className="w-full text-[11px] text-[var(--text-muted)]">接管时会自动备份原应用设置，取消时可还原。</p>
            )}
          </div>
        ) : (
          <p role="status" className="text-xs text-[var(--text-muted)]">
            {busy ? "正在读取 .mrpack 关联状态…" : "无法读取 .mrpack 关联状态，请刷新重试。"}
          </p>
        )}
        {isBundleManaged && (
          <p className="text-[11px] text-[var(--text-muted)]">
            macOS 通过应用包 Info.plist 托管协议与 .mrpack 关联；如需调整，请在访达中右键 .mrpack 文件 →「显示简介」→「打开方式」。
          </p>
        )}
      </div>
    </section>
  );
}
