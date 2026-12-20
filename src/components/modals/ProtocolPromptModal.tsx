import { Loader2 } from "lucide-react";
import { useState } from "react";
import { useAppStore } from "../../store/useAppStore";
import { ProtocolStatusBadge } from "../settings/ProtocolSettings";
import { LinkDialog } from "./LinkDialog";

export function ProtocolPromptModal() {
  const statuses = useAppStore((s) => s.protocolStatuses);
  const close = useAppStore((s) => s.closeProtocolPrompt);
  const register = useAppStore((s) => s.registerProtocolHandler);
  const dismiss = useAppStore((s) => s.setProtocolPromptDismissed);
  const stale = statuses.some((s) => s.state === "registered_stale");
  const [busy, setBusy] = useState(false);
  const [selected, setSelected] = useState(() => statuses
    .filter((s) => s.state === "unregistered" || s.state === "registered_stale")
    .map((s) => s.scheme));

  const save = async (schemes: string[]) => {
    setBusy(true);
    try {
      for (const scheme of schemes) {
        if (!await register(scheme)) return;
        setSelected((prev) => prev.filter((item) => item !== scheme));
      }
      if (await dismiss(true)) close();
    } finally {
      setBusy(false);
    }
  };

  return (
    <LinkDialog
      title={stale ? "更新 CraftShelf 默认链接接管路径" : "将 CraftShelf 设为默认下载应用？"}
      subtitle={stale ? "应用位置已更改。更新后，浏览器才能从新位置启动 CraftShelf。" :
        "从浏览器打开以下协议链接时，先在 CraftShelf 中选择版本并确认下载。"}
      busy={busy}
      onClose={close}
      footer={<>
        <button type="button" className="btn btn-ghost mr-auto" disabled={busy}
          onClick={() => void save([])}>不再提示</button>
        <button type="button" className="btn btn-secondary" disabled={busy} onClick={close}>暂不设置</button>
        <button type="button" className="btn btn-primary" disabled={busy || !selected.length}
          onClick={() => void save(selected)}>
          {busy && <Loader2 className="animate-spin" />} 设为默认接管
        </button>
      </>}
    >
      {statuses.map((status) => {
        const { scheme, state } = status;
        const enabled = ["unregistered", "registered_stale", "owned_by_other"].includes(state);
        return (
          <label key={scheme} className="well flex flex-wrap items-center gap-2.5 px-3.5 py-3">
            <input type="checkbox" checked={state === "registered_current" || selected.includes(scheme)} disabled={!enabled || busy}
              className="accent-[var(--accent)]"
              onChange={({ target: { checked } }) => setSelected((prev) =>
                checked ? [...prev, scheme] : prev.filter((item) => item !== scheme))} />
            <code className="font-semibold mr-auto">{scheme}://</code>
            <ProtocolStatusBadge status={status} />
            {state === "owned_by_other" && (
              <span className="w-full pl-6 text-[11px] text-[var(--text-secondary)]">
                勾选后将备份 {status.ownerLabel || "原应用"} 的设置，随时可在「下载与服务」中还原。
              </span>
            )}
          </label>
        );
      })}
      <p className="text-[11px] text-[var(--text-muted)]">仅接管勾选的协议。普通网页链接仍可通过「链接导入」打开。</p>
    </LinkDialog>
  );
}
