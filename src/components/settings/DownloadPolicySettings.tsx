import { Check, Loader2, RotateCcw } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { useTaskStore } from "../../store/useTaskStore";
import type { DownloadPolicy } from "../../types";
import { getErrorMessage as formatAppError } from "../../utils/errors";

const DEFAULT_POLICY: DownloadPolicy = {
  maxConcurrency: 6,
  speedLimitKbps: null,
  proxyMode: "system",
  customProxyUrl: null,
  enableResume: true,
  maxRetries: 3,
};

function isValidProxy(value: string) {
  if (!/^https?:\/\/[^/\\]/i.test(value) || /[\s?#\\]/.test(value)) return false;
  try {
    const url = new URL(value);
    return Boolean(url.hostname) && url.port !== "0";
  } catch {
    return false;
  }
}

export function DownloadPolicySettings() {
  const { t } = useTranslation();
  const downloadPolicy = useTaskStore((s) => s.downloadPolicy);
  const saveDownloadPolicy = useTaskStore((s) => s.saveDownloadPolicy);
  const pushToast = useAppStore((s) => s.pushToast);
  const [draft, setDraft] = useState<DownloadPolicy | null>(null);
  const [saving, setSaving] = useState(false);

  if (!downloadPolicy) return <p role="status" className="field-hint">{t("common.loading")}</p>;

  const policy = draft ?? downloadPolicy;
  const update = (changes: Partial<DownloadPolicy>) => setDraft({ ...policy, ...changes });
  const speed = policy.speedLimitKbps;
  const invalidSpeed = speed !== null && (!Number.isSafeInteger(speed) || speed <= 0);
  const proxy = policy.customProxyUrl?.trim() ?? "";
  const invalidProxy = policy.proxyMode === "custom" && !isValidProxy(proxy);

  const save = async () => {
    if (saving || invalidSpeed || invalidProxy) return;
    setSaving(true);
    try {
      await saveDownloadPolicy({
        ...policy,
        customProxyUrl: policy.proxyMode === "custom" ? proxy : null,
      });
      setDraft(null);
      pushToast("success", t("downloadPolicy.savedToast"));
    } catch (error) {
      pushToast("error", t("downloadPolicy.saveFailedToast", { error: formatAppError(error) }));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      aria-labelledby="download-policy-heading"
      className="pt-5 border-t border-[var(--border-subtle)] space-y-3"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <div className="space-y-0.5">
        <h3 id="download-policy-heading" className="text-xs font-semibold text-[var(--text-primary)]">
          {t("downloadPolicy.title")}
        </h3>
        <p className="field-hint">{t("downloadPolicy.subtitle")}</p>
      </div>
      <fieldset disabled={saving} className="min-w-0 space-y-4">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          {([
            ["maxConcurrency", 1, 16, t("downloadPolicy.concurrencyLabel"), t("downloadPolicy.concurrencyHint")],
            ["maxRetries", 0, 10, t("downloadPolicy.maxRetriesLabel"), t("downloadPolicy.maxRetriesHint")],
          ] as const).map(([key, min, max, label, hint]) => (
            <div key={key} className="field">
              <div className="flex items-center justify-between gap-2">
                <label className="field-label" htmlFor={key}>{label}</label>
                <output htmlFor={key} className="badge badge-accent tabular-nums">{policy[key]}</output>
              </div>
              <input
                id={key}
                type="range"
                min={min}
                max={max}
                value={policy[key]}
                onChange={(e) => update({ [key]: e.target.valueAsNumber })}
                className="w-full accent-[var(--accent)]"
              />
              <p className="field-hint">{hint}</p>
            </div>
          ))}
        </div>

        <div className="space-y-2">
          <div className="flex items-center justify-between gap-2">
            <span className="field-label">{t("downloadPolicy.speedLimitLabel")}</span>
            <label className="inline-flex items-center gap-2 text-xs cursor-pointer">
              <input
                type="checkbox"
                role="switch"
                checked={speed === null}
                onChange={(e) => update({
                  speedLimitKbps: e.target.checked ? null : downloadPolicy.speedLimitKbps ?? 4096,
                })}
                className="accent-[var(--accent)]"
              />
              {t("downloadPolicy.speedLimitUnlimited")}
            </label>
          </div>
          {speed !== null && (
            <div className="flex flex-wrap items-center gap-2">
              <label htmlFor="speedLimitKbps" className="field-label">{t("downloadPolicy.speedLimitCustom")}</label>
              <input
                id="speedLimitKbps"
                type="number"
                min={1}
                required
                aria-invalid={invalidSpeed}
                value={Number.isNaN(speed) ? "" : speed}
                placeholder={t("downloadPolicy.speedLimitPlaceholder")}
                onChange={(e) => update({ speedLimitKbps: e.target.valueAsNumber })}
                className="input h-8 flex-1 min-w-36 font-mono"
              />
              {invalidSpeed ? (
                <span role="alert" className="text-xs text-[var(--danger)]">{t("downloadPolicy.invalidSpeedError")}</span>
              ) : (
                <output htmlFor="speedLimitKbps" className="field-hint tabular-nums">
                  {t("downloadPolicy.speedLimitApprox", { mb: (speed / 1024).toFixed(speed < 10 ? 3 : 2) })}
                </output>
              )}
            </div>
          )}
        </div>

        <fieldset className="space-y-2">
          <legend className="field-label">{t("downloadPolicy.proxyModeLabel")}</legend>
          <div className="flex flex-wrap gap-x-4 gap-y-2">
            {([
              ["system", t("downloadPolicy.proxySystem")],
              ["direct", t("downloadPolicy.proxyDirect")],
              ["custom", t("downloadPolicy.proxyCustom")],
            ] as const).map(([mode, label]) => (
              <label key={mode} className="inline-flex items-center gap-2 text-xs cursor-pointer">
                <input
                  type="radio"
                  name="proxyMode"
                  value={mode}
                  checked={policy.proxyMode === mode}
                  onChange={() => update({ proxyMode: mode })}
                  className="accent-[var(--accent)]"
                />
                {label}
              </label>
            ))}
          </div>
          {policy.proxyMode === "custom" && (
            <div className="field">
              <label htmlFor="customProxyUrl" className="field-label">{t("downloadPolicy.customProxyLabel")}</label>
              <input
                id="customProxyUrl"
                type="url"
                required
                autoComplete="off"
                spellCheck={false}
                aria-invalid={invalidProxy}
                value={policy.customProxyUrl ?? ""}
                placeholder={t("downloadPolicy.customProxyPlaceholder")}
                onChange={(e) => update({ customProxyUrl: e.target.value })}
                className="input h-8 font-mono text-xs"
              />
              {invalidProxy && (
                <p role="alert" className="text-xs text-[var(--danger)]">{t("downloadPolicy.invalidProxyError")}</p>
              )}
            </div>
          )}
        </fieldset>

        <div className="space-y-0.5">
          <label className="inline-flex items-center gap-2 field-label cursor-pointer">
            <input
              type="checkbox"
              role="switch"
              checked={policy.enableResume}
              onChange={(e) => update({ enableResume: e.target.checked })}
              className="accent-[var(--accent)]"
            />
            {t("downloadPolicy.enableResumeLabel")}
          </label>
          <p className="field-hint">{t("downloadPolicy.enableResumeDesc")}</p>
        </div>
        <div className="flex flex-wrap gap-2">
          <button type="submit" disabled={invalidSpeed || invalidProxy} className="btn btn-primary btn-sm">
            {saving ? <Loader2 className="animate-spin" /> : <Check />}
            {t(saving ? "downloadPolicy.savingBtn" : "downloadPolicy.saveBtn")}
          </button>
          <button type="button" onClick={() => setDraft(DEFAULT_POLICY)} className="btn btn-secondary btn-sm">
            <RotateCcw />
            {t("downloadPolicy.resetBtn")}
          </button>
        </div>
      </fieldset>
    </form>
  );
}
