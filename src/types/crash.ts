export type CrashCategory =
  | "dependency"
  | "mixin"
  | "java"
  | "memory"
  | "graphics"
  | "duplicate_mod"
  | "loader_mismatch"
  | "unknown";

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
}
