import type { InstanceHealthReport } from "../types/health.ts";
import type { PresetSummary } from "../types/index.ts";
import { normalizePathForCompare } from "./format.ts";
import { getActivePresetForVersion } from "./presetGrouping.ts";

export interface PreLaunchGateOptions {
  /** True when the launch call itself will sync the preset before starting the game. */
  autoSyncPreset?: boolean;
}

/**
 * Resolve the presetId to pass to `check_instance_health` for a specific game version in VersionsView.
 * Only attaches `activePresetId` when the version's `modsDir` matches the preset's bound `gameModsDir`;
 * otherwise returns `""` so the backend runs a version-only check without falsely blocking on an
 * unrelated active preset.
 */
export function resolveVersionHealthPresetId(
  versionModsDir: string | null | undefined,
  activePresetId: string | null | undefined,
  gameModsDir: string | null | undefined,
): string {
  const pid = activePresetId?.trim();
  const boundDir = gameModsDir?.trim();
  const verDir = versionModsDir?.trim();
  if (!pid || !boundDir || !verDir) {
    return "";
  }
  return normalizePathForCompare(verDir) === normalizePathForCompare(boundDir) ? pid : "";
}

export function resolveVersionHealthPresetIdFromPresets(
  versionModsDir: string | null | undefined,
  presets: readonly PresetSummary[],
  fallbackActivePresetId?: string | null,
  fallbackGameModsDir?: string | null,
): string {
  return (
    getActivePresetForVersion(presets, versionModsDir)?.id ??
    resolveVersionHealthPresetId(versionModsDir, fallbackActivePresetId, fallbackGameModsDir)
  );
}

/**
 * Decide whether the optional pre-launch health check gate should open the
 * interactive HealthCheckModal instead of proceeding straight to launch.
 * Never silently modifies any state — purely inspects the report.
 */
export function shouldOpenPreLaunchHealthModal(
  report: InstanceHealthReport,
  options: PreLaunchGateOptions = {},
): boolean {
  if (!report.canLaunch || report.blockingCount > 0) {
    return true;
  }
  const relevantWarnings = report.issues.filter((issue) => {
    if (issue.severity !== "warning") return false;
    if (options.autoSyncPreset && issue.code === "preset_out_of_sync") {
      return false;
    }
    return true;
  });
  return relevantWarnings.length > 0;
}
