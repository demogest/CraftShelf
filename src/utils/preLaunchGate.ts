import type { InstanceHealthReport } from "../types/health.ts";
import type { PresetSummary } from "../types/index.ts";
import { normalizePathForCompare } from "./format.ts";
import { getActivePresetForVersion } from "./presetGrouping.ts";

export interface PreLaunchGateOptions {
  /** True when the launch call itself will sync the preset before starting the game. */
  autoSyncPreset?: boolean;
}

export interface LaunchHealthCheckOptions {
  /** True when resuming launch from an already-verified HealthCheckModal. */
  skipHealthCheck?: boolean;
}

export interface LaunchHealthTargetRequest {
  rootPath: string;
  versionId: string;
  syncPresetId?: string | null;
}

export interface LaunchHealthTargetContext {
  gameRoots: ReadonlyArray<{ id: string; path: string }>;
  installedVersions: ReadonlyArray<{ id: string; rootPath: string; modsDir: string }>;
  presets: readonly PresetSummary[];
  activePresetId?: string | null;
  gameModsDir?: string | null;
}

export interface ResolvedLaunchHealthTarget {
  presetId: string;
  gameRootId: string | null;
  autoSyncPreset: boolean;
}

export function shouldRunPreLaunchHealthCheck(
  launchProfile: { preLaunchHealthCheck?: boolean } | null | undefined,
  options?: LaunchHealthCheckOptions,
): boolean {
  return Boolean(launchProfile?.preLaunchHealthCheck) && !options?.skipHealthCheck;
}

export function resolveLaunchHealthTarget(
  req: LaunchHealthTargetRequest,
  ctx: LaunchHealthTargetContext,
  explicitPresetId?: string | null,
): ResolvedLaunchHealthTarget {
  const rootKey = normalizePathForCompare(req.rootPath);
  const gameRootId =
    ctx.gameRoots.find((r) => normalizePathForCompare(r.path) === rootKey)?.id ?? null;
  const syncPresetId = req.syncPresetId?.trim() ?? "";
  const explicit = explicitPresetId?.trim() ?? "";

  let presetId = explicit || syncPresetId;
  if (!presetId) {
    const matchedVersion = ctx.installedVersions.find(
      (v) => v.id === req.versionId && normalizePathForCompare(v.rootPath) === rootKey,
    );
    presetId = matchedVersion
      ? resolveVersionHealthPresetIdFromPresets(
          matchedVersion.modsDir,
          ctx.presets,
          ctx.activePresetId,
          ctx.gameModsDir,
        )
      : "";
  }

  return {
    presetId,
    gameRootId,
    autoSyncPreset: Boolean(syncPresetId),
  };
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
