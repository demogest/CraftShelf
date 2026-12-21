export type CrashCategory =
  | "dependency"
  | "mixin"
  | "java"
  | "memory"
  | "graphics"
  | "duplicate_mod"
  | "loader_mismatch"
  | "mod_conflict"
  | "unknown";

export interface ModChangeEntry {
  modId: string;
  name: string;
  oldVersion: string | null;
  newVersion: string | null;
  oldHash: string | null;
  newHash: string | null;
}

export interface RecentChangesSummary {
  lastGoodAt: string;
  addedMods: ModChangeEntry[];
  removedMods: ModChangeEntry[];
  updatedMods: ModChangeEntry[];
  toggledMods: ModChangeEntry[];
  changedConfigs: string[];
  recommendedSnapshotId: string | null;
  recommendedSnapshotLabel: string | null;
}

export interface CrashAnalysisReport {
  category: CrashCategory;
  title: string;
  confidence: "high" | "medium" | "low";
  summary: string;
  suspectMods: string[];
  evidenceLines: string[];
  suggestions: string[];
  versionId: string | null;
  sanitizedMarkdown: string;
  recentChanges?: RecentChangesSummary | null;
}
