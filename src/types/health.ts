export type HealthSeverity = "blocking" | "warning" | "suggestion";
export type HealthCategory = "mod" | "java" | "version" | "assets" | "sync" | "storage";

export interface HealthIssue {
  id: string;
  severity: HealthSeverity;
  category: HealthCategory;
  code: string;
  title: string;
  detail: string;
  affectedModHashes: string[];
  fixActionId: string | null;
}

export type FixActionKind =
  | { type: "disableMods"; presetId: string; modHashes: string[]; modNames: string[] }
  | { type: "syncPreset"; presetId: string; gameModsDir: string }
  | { type: "openMissingDepsModal"; presetId: string }
  | { type: "selectJava"; javaPath: string; majorVersion: number; targetVersionId: string | null }
  | { type: "installJava"; recommendedMajor: number }
  | { type: "verifyVersionAssets"; versionId: string };

export interface FixAction {
  id: string;
  label: string;
  description: string;
  safeAutoApply: boolean;
  destructive: boolean;
  kind: FixActionKind;
}

export interface InstanceHealthReport {
  checkedAt: string;
  presetId: string | null;
  versionId: string | null;
  canLaunch: boolean;
  blockingCount: number;
  warningCount: number;
  suggestionCount: number;
  issues: HealthIssue[];
  fixPlan: FixAction[];
}

export interface ApplyFixPlanRequest {
  presetId: string | null;
  gameRootId: string | null;
  versionId: string | null;
  actionIds: string[];
}

export interface ApplyFixPlanResult {
  appliedActions: string[];
  skippedActions: string[];
  errors: string[];
  refreshedReport: InstanceHealthReport | null;
}

export interface RepairVersionAssetsResult {
  versionId: string;
  repairedVersionJson: boolean;
  repairedParentJsons: number;
  repairedClientJar: boolean;
  repairedAssetIndex: boolean;
  repairedLibrariesDir: boolean;
}
