import { AlertCircle, ExternalLink, Eye, EyeOff, KeyRound, Loader2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { api } from "../../api/tauri";
import { useAppStore } from "../../store/useAppStore";
import { Tooltip } from "../ui/Tooltip";

export interface CurseForgeKeyFieldProps {
  onSaved?: () => void;
}

const CURSEFORGE_CONSOLE_URL = "https://console.curseforge.com/";

export function CurseForgeKeyField({ onSaved }: CurseForgeKeyFieldProps) {
  const config = useAppStore((s) => s.config);
  const setCurseforgeApiKey = useAppStore((s) => s.setCurseforgeApiKey);
  const pushToast = useAppStore((s) => s.pushToast);

  const [keyInput, setKeyInput] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const hasKey = Boolean(config?.hasCurseforgeApiKey);

  const handleSave = async (e?: FormEvent) => {
    e?.preventDefault();
    const trimmed = keyInput.trim();
    if (!trimmed) {
      setError("请输入以 $2a$10$ 开头的 CurseForge Core API Key");
      return;
    }
    setSaving(true);
    setError(null);
    const res = await setCurseforgeApiKey(trimmed);
    setSaving(false);
    if (res.ok) {
      setKeyInput("");
      setShowKey(false);
      onSaved?.();
    } else {
      setError(res.error ?? "API Key 验证失败，请检查后重试");
    }
  };

  const handleClear = async () => {
    setClearing(true);
    setError(null);
    const res = await setCurseforgeApiKey(null);
    setClearing(false);
    if (res.ok) {
      setKeyInput("");
      setShowKey(false);
      onSaved?.();
    } else {
      setError(res.error ?? "清除失败");
    }
  };

  const handleOpenConsole = () => {
    void api
      .openExternalUrl(CURSEFORGE_CONSOLE_URL)
      .catch((e) => pushToast("error", `无法打开链接: ${String(e)}`));
  };

  return (
    <div className="space-y-2.5 text-xs">
      <div className="flex items-center justify-between gap-2 flex-wrap">
        <div className="min-w-0">
          <div className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
            <KeyRound className="w-3.5 h-3.5 text-orange-500 shrink-0" />
            <span>CurseForge Core API Key</span>
            {hasKey ? (
              <span className="badge badge-accent">已配置</span>
            ) : (
              <span className="badge">未配置</span>
            )}
          </div>
          <p className="mt-0.5 text-[11px] text-[var(--text-muted)]">
            配置后解锁资源市场中的 CurseForge 聚合搜索与直接下载
          </p>
        </div>

        <button
          type="button"
          onClick={handleOpenConsole}
          className="btn btn-sm btn-ghost text-sky-600 dark:text-sky-400"
        >
          前往 Console 申请
          <ExternalLink />
        </button>
      </div>

      <form onSubmit={(e) => void handleSave(e)} className="flex items-center gap-2 flex-wrap">
        <div className="relative flex-1 min-w-[220px]">
          <input
            type={showKey ? "text" : "password"}
            value={keyInput}
            onChange={(e) => {
              setKeyInput(e.target.value);
              if (error) setError(null);
            }}
            placeholder={
              hasKey
                ? "已通过系统加密保存（输入新 Key 可覆盖）"
                : "粘贴以 $2a$10$ 开头的 60 位 Core API Key"
            }
            aria-label="CurseForge Core API Key"
            aria-invalid={error ? true : undefined}
            autoComplete="off"
            spellCheck={false}
            className="input h-8 pr-9 font-mono text-[11px]"
          />
          <Tooltip content={showKey ? "隐藏密钥" : "明文查看"}>
            <button
              type="button"
              onClick={() => setShowKey((v) => !v)}
              aria-label={showKey ? "隐藏密钥" : "明文查看"}
              className="btn-icon btn-icon-sm absolute right-1.5 top-1/2 -translate-y-1/2"
            >
              {showKey ? <EyeOff /> : <Eye />}
            </button>
          </Tooltip>
        </div>

        <button type="submit" disabled={saving || clearing} className="btn btn-primary">
          {saving && <Loader2 className="animate-spin" />}
          {saving ? "验证中..." : "验证并保存"}
        </button>

        {hasKey && (
          <button
            type="button"
            disabled={saving || clearing}
            onClick={() => void handleClear()}
            className="btn btn-danger-soft"
          >
            {clearing && <Loader2 className="animate-spin" />}
            清除
          </button>
        )}
      </form>

      <p className="text-[11px] leading-relaxed text-[var(--text-muted)]">
        须从 <code>console.curseforge.com → API Keys</code> 复制以{" "}
        <code>$2a$10$</code> 开头的 60 位 Core API Key（非网页账号{" "}
        <code>curseforge.com/account/api-tokens</code> 中的 UUID 上传 Token）。
      </p>

      {error && (
        <div role="alert" className="callout callout-danger text-[11px] leading-relaxed select-text">
          <AlertCircle />
          <span className="min-w-0 break-words">{error}</span>
        </div>
      )}
    </div>
  );
}
