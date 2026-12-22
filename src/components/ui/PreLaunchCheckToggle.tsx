import { Loader2, ShieldCheck } from "lucide-react";
import { tHealth } from "../../i18n/domains/health";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import { isMigrationLocked, MIGRATION_LOCK_MESSAGE } from "../../utils/migrationGuards";
import { Tooltip } from "./Tooltip";

export interface PreLaunchCheckToggleProps {
  variant?: "pill" | "bar";
  disabled?: boolean;
}

export function PreLaunchCheckToggle({
  variant = "pill",
  disabled = false,
}: PreLaunchCheckToggleProps) {
  const { locale } = useTranslation();
  const t = tHealth.bind(null, locale);
  const enabled = Boolean(useAppStore((s) => s.launchProfile?.preLaunchHealthCheck));
  const saving = useAppStore((s) => s.savingPreLaunchHealthCheck);
  const setPreLaunchHealthCheck = useAppStore((s) => s.setPreLaunchHealthCheck);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);
  const migrationLocked = isMigrationLocked(migrationPendingRestart);
  const isDisabled = disabled || saving || migrationLocked;

  const handleToggle = () => {
    if (isDisabled) return;
    void setPreLaunchHealthCheck(!enabled);
  };

  if (variant === "bar") {
    return (
      <div className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-2.5">
        <div className="flex min-w-0 items-start gap-2.5">
          <ShieldCheck
            aria-hidden="true"
            className={`mt-0.5 size-4 shrink-0 ${
              enabled ? "text-emerald-600 dark:text-emerald-400" : "text-[var(--text-muted)]"
            }`}
          />
          <div className="min-w-0 space-y-0.5">
            <div className="text-xs font-semibold text-[var(--text-primary)]">
              {t("preLaunchGateLabel")}
            </div>
            <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
              {t(enabled ? "preLaunchGateStatusOn" : "preLaunchGateStatusOff")}
            </p>
          </div>
        </div>
        <Tooltip
          content={
            migrationLocked
              ? MIGRATION_LOCK_MESSAGE
              : t(enabled ? "preLaunchGateTooltipOn" : "preLaunchGateTooltipOff")
          }
          side="left"
        >
          <button
            type="button"
            role="switch"
            aria-checked={enabled}
            aria-label={t("preLaunchGateLabel")}
            disabled={isDisabled}
            onClick={handleToggle}
            className={`relative w-8 h-[18px] rounded-full border transition-colors shrink-0 disabled:opacity-50 ${
              enabled
                ? "bg-[#059669] hover:bg-[#047857] dark:bg-[var(--accent)] dark:hover:bg-emerald-400 border-transparent"
                : "bg-slate-300/70 hover:bg-slate-300 dark:bg-slate-700/80 dark:hover:bg-slate-600 border-[var(--border-strong)]"
            }`}
          >
            <span
              className={`absolute top-[1px] left-[1px] w-3.5 h-3.5 rounded-full bg-white shadow-sm transition-transform ${
                enabled ? "translate-x-3.5" : "translate-x-0"
              }`}
            />
          </button>
        </Tooltip>
      </div>
    );
  }

  return (
    <Tooltip
      content={
        migrationLocked
          ? MIGRATION_LOCK_MESSAGE
          : t(enabled ? "preLaunchGateTooltipOn" : "preLaunchGateTooltipOff")
      }
      side="bottom"
    >
      <button
        type="button"
        role="switch"
        aria-checked={enabled}
        aria-label={t("preLaunchGateLabel")}
        disabled={isDisabled}
        onClick={handleToggle}
        className={`btn btn-sm btn-secondary gap-1.5 whitespace-nowrap ${
          enabled
            ? "!border-emerald-500/35 !bg-emerald-500/8 text-[var(--text-primary)]"
            : "text-[var(--text-secondary)]"
        }`}
      >
        {saving ? (
          <Loader2 className="size-3.5 animate-spin text-[var(--accent)]" aria-hidden="true" />
        ) : (
          <ShieldCheck
            aria-hidden="true"
            className={`size-3.5 ${
              enabled ? "text-emerald-600 dark:text-emerald-400" : "text-[var(--text-muted)]"
            }`}
          />
        )}
        <span>{t("preLaunchGateShort")}</span>
        <span
          aria-hidden="true"
          className={`relative inline-flex w-7 h-4 rounded-full border transition-colors shrink-0 ${
            enabled
              ? "bg-[#059669] dark:bg-[var(--accent)] border-transparent"
              : "bg-slate-300/80 dark:bg-slate-700/80 border-[var(--border-strong)]"
          }`}
        >
          <span
            className={`absolute top-[1px] left-[1px] w-3 h-3 rounded-full bg-white shadow-sm transition-transform ${
              enabled ? "translate-x-3" : "translate-x-0"
            }`}
          />
        </span>
      </button>
    </Tooltip>
  );
}
