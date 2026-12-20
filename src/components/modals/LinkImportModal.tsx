import { ArrowRight, Settings2 } from "lucide-react";
import { useState } from "react";
import { useAppStore } from "../../store/useAppStore";
import { externalLinkSource } from "../../utils/externalLinks";
import { ProtocolStatusBadge } from "../settings/ProtocolSettings";
import { LinkDialog } from "./LinkDialog";

export function LinkImportModal() {
  const close = useAppStore((s) => s.closeLinkImportModal);
  const resolve = useAppStore((s) => s.handleExternalLink);
  const resolving = useAppStore((s) => s.resolvingExternalUrl);
  const openSettings = useAppStore((s) => s.openSettings);
  const statuses = useAppStore((s) => s.protocolStatuses);
  const [url, setUrl] = useState("");
  const source = externalLinkSource(url);

  // Keep the pasted text available for corrections on failure or cancellation.
  if (resolving) return null;
  return (
    <LinkDialog title="通过链接导入" subtitle="粘贴 Modrinth 或 CurseForge 链接，确认版本后再下载。" onClose={close}>
      <form className="space-y-2" onSubmit={(e) => {
        e.preventDefault();
        if (source) void resolve(url);
      }}>
        <div className="flex items-center justify-between min-h-5">
          <label htmlFor="import-url" className="font-medium">资源链接</label>
          {source ? <span className="badge badge-accent">{source} 链接</span> :
            url.trim() && <span className="badge badge-warning">未识别的平台</span>}
        </div>
        <div className="flex items-center gap-2">
          <input id="import-url" autoFocus spellCheck={false} autoComplete="off" className="input min-w-0"
            value={url} onChange={(e) => setUrl(e.target.value)}
            placeholder="https://modrinth.com/mod/sodium" />
          <button type="submit" className="btn btn-primary shrink-0" disabled={!source}>
            解析链接 <ArrowRight />
          </button>
        </div>
      </form>
      <div className="text-[11px] text-[var(--text-muted)] space-y-1">
        <p>支持项目页、版本页、Modrinth CDN 和协议链接，例如</p>
        <code className="block select-text">modrinth://modpack/fabulously-optimized</code>
        <code className="block select-text">https://www.curseforge.com/minecraft/mc-mods/jei</code>
      </div>
      <div className="well flex items-center flex-wrap gap-2 p-2.5 text-[11px]">
        {statuses.map((s) => (
          <span className="flex gap-1 items-center" key={s.scheme}>
            {s.scheme}:// <ProtocolStatusBadge status={s} />
          </span>
        ))}
        {!statuses.length && "暂未获取协议接管状态"}
        <button type="button" className="btn btn-ghost btn-sm ml-auto" onClick={() => {
          close();
          openSettings("downloads");
        }}>
          <Settings2 /> 设置 → 下载与服务
        </button>
      </div>
    </LinkDialog>
  );
}
