import { invoke } from "@tauri-apps/api/core";
import type {
  ApplyFixPlanRequest,
  ApplyFixPlanResult,
  InstanceHealthReport,
  RepairVersionAssetsResult,
} from "../types/health";

export function checkInstanceHealth(
  presetId: string | null = null,
  gameRootId: string | null = null,
  versionId: string | null = null,
): Promise<InstanceHealthReport> {
  return invoke<InstanceHealthReport>("check_instance_health", { presetId, gameRootId, versionId });
}

export function applyHealthFixPlan(request: ApplyFixPlanRequest): Promise<ApplyFixPlanResult> {
  return invoke<ApplyFixPlanResult>("apply_health_fix_plan", { request });
}

export function repairVersionAssets(
  gameRootId: string | null,
  versionId: string,
): Promise<RepairVersionAssetsResult> {
  return invoke<RepairVersionAssetsResult>("repair_version_assets", { gameRootId, versionId });
}
