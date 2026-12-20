import { Link2, Loader2, RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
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
  const dismissed = useAppStore((s) => s.config?.protocolPromptDismissed);
  const setDismissed = useAppStore((s) => s.setProtocolPromptDismissed);
  const refresh = useAppStore((s) => s.refreshProtocolStatuses);
  const register = useAppStore((s) => s.registerProtocolHandler);
  const unregister = useAppStore((s) => s.unregisterProtocolHandler);
  const [busy, setBusy] = useState<string | null>("refresh");

  useEffect(() => {
    void refresh().finally(() => setBusy(null));
  }, [refresh]);

  const run = async (name: string, action: () => Promise<unknown>) => {
    setBusy(name);
    try {
      await action();
    } finally {
      setBusy(null);
    }
  };

  return (
    <section className="pt-5 space-y-3 border-t border-[var(--border-subtle)]" aria-labelledby="protocol-settings">
      <div className="flex items-center justify-between">
        <h3 id="protocol-settings" className="flex items-center gap-1.5 text-xs font-semibold">
          <Link2 className="w-4 h-4 text-[var(--accent)]" /> 浏览器链接接管（默认下载应用）
        </h3>
        <button type="button" className="btn btn-sm btn-ghost" disabled={!!busy}
          onClick={() => void run("refresh", refresh)}>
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
          disabled={!!busy || dismissed == null || !statuses.some((s) => s.state !== "unsupported_os")}
          onChange={(e) => void run("prompt", () => setDismissed(!e.target.checked))} />
        启动时检查并询问设为默认下载应用
        {busy === "prompt" && <Loader2 className="w-3 h-3 animate-spin" />}
      </label>
      <p className="text-[11px] text-[var(--text-muted)]">已接管的程序路径发生变化时，启动后仍会提示更新。</p>
    </section>
  );
}
