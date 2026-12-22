import { ExternalLink, Loader2, RefreshCw } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import { api } from "../../api/tauri";
import { useAppStore } from "../../store/useAppStore";
import { buildInstallTargetOptions } from "../../utils/installTargets";
import { CurseForgeKeyField } from "../settings/CurseForgeKeyField";
import { LinkDialog } from "./LinkDialog";
import { ProjectDetailModal } from "./ProjectDetailModal";

export function ExternalLinkModal() {
  const link = useAppStore((s) => s.activeExternalLink);
  const resolving = useAppStore((s) => s.resolvingExternalUrl);
  const close = useAppStore((s) => s.clearActiveExternalLink);
  const resolve = useAppStore((s) => s.handleExternalLink);
  const pushToast = useAppStore((s) => s.pushToast);
  const config = useAppStore((s) => s.config);
  const selectedPresetId = useAppStore((s) => s.selectedPresetId);
  const presets = useAppStore((s) => s.presets);
  const versions = useAppStore((s) => s.installedVersions);
  const options = useMemo(() => buildInstallTargetOptions(presets, versions), [presets, versions]);
  const hasKey = !!config?.hasCurseforgeApiKey;
  const hadKey = useRef(hasKey);

  useEffect(() => {
    if (!hadKey.current && hasKey && link?.needsCurseforgeKey) void resolve(link.rawUrl);
    hadKey.current = hasKey;
  }, [link, hasKey, resolve]);

  if (resolving) {
    return (
      <LinkDialog title="正在解析链接" onClose={close}>
        <div className="well flex gap-3 items-center p-3" role="status">
          <Loader2 className="w-4 h-4 shrink-0 animate-spin text-[var(--accent)]" />
          <code className="line-clamp-2 break-all text-[var(--text-secondary)]">{resolving}</code>
        </div>
      </LinkDialog>
    );
  }
  if (!link) return null;
  if (link.needsCurseforgeKey) {
    return (
      <LinkDialog title="配置 CurseForge 下载服务" subtitle="验证并保存密钥后，将自动重新解析此链接。" onClose={close}
        footer={<button type="button" className="btn btn-primary" onClick={() => void resolve(link.rawUrl)}>
          <RefreshCw /> 重新解析链接
        </button>}>
        <code className="block truncate text-[var(--text-muted)]" title={link.rawUrl}>{link.rawUrl}</code>
        <CurseForgeKeyField />
      </LinkDialog>
    );
  }

  const { project } = link;
  if (!link.supported || !project) {
    const page = project?.pageUrl || (/^https?:\/\//i.test(link.rawUrl) ? link.rawUrl :
      link.source === "curseforge" ? "https://www.curseforge.com/minecraft" : "https://modrinth.com/");
    return (
      <LinkDialog title="暂不支持自动安装" onClose={close}
        footer={<button type="button" className="btn btn-secondary" onClick={() =>
          void api.openExternalUrl(page).catch((e) => pushToast("error", `无法打开链接：${String(e)}`))}>
          <ExternalLink /> 在浏览器中打开
        </button>}>
        {project && (
          <div className="well flex items-center gap-3 p-3">
            {project.iconUrl && <img className="w-10 h-10 rounded-lg" src={project.iconUrl} alt="" />}
            <div className="min-w-0">
              <h3 className="truncate font-semibold">{project.name} · {project.author}</h3>
              <p className="line-clamp-2 text-[var(--text-muted)]">{project.summary}</p>
            </div>
          </div>
        )}
        <p className="callout callout-warning">{link.unsupportedReason || "请前往原站查看此资源。"}</p>
      </LinkDialog>
    );
  }

  const activeInDirId = presets.find((p) => p.isActiveInDir)?.id;
  const target = (project.projectType === "mod"
    ? options.find((o) => o.kind === "preset" && o.presetId === selectedPresetId) ??
      options.find((o) => o.kind === "preset" && o.presetId === activeInDirId) ??
      options.find((o) => o.kind === "preset" && o.presetId === config?.activePresetId) ??
      options.find((o) => o.kind === "preset")
    : options.find((o) => o.kind === "version")) ?? options[0];

  return (
    <ProjectDetailModal
      project={project}
      target={target}
      defaultMcVersion={target.mcVersion}
      defaultLoader={target.loader}
      allowTargetSwitch
      initialVersionId={link.pinnedVersionId}
      pinnedVersion={link.pinnedVersion}
      supportsModMode={link.supportsModMode}
      supportsDatapackMode={link.supportsDatapackMode}
      onClose={close}
    />
  );
}
