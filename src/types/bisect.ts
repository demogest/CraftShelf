export interface StartBisectRequest {
  presetId: string;
  pinnedGoodHashes: string[];
  versionDir?: string | null;
}

export interface BisectModSummary {
  modHash: string;
  modId: string;
  name: string;
  version: string;
  fileName: string;
}

export type BisectStatus =
  | "running"
  | "culprit_found"
  | "interaction_conflict"
  | "no_culprit";

export type BisectVerdict = "good" | "bad" | "skip";

export interface BisectStepHistoryEntry {
  stepNumber: number;
  verdict: BisectVerdict;
  testedCount: number;
  autoIncludedDepCount: number;
  remainingSuspectCount: number;
  recordedAt: string;
}

export interface BisectSessionState {
  sessionId: string;
  presetId: string;
  presetName: string;
  status: BisectStatus;
  stepNumber: number;
  estimatedTotalSteps: number;
  totalEnabledMods: number;
  tempCopyDir: string;
  tempModsDir: string;
  pinnedGoodMods: BisectModSummary[];
  suspectPool: BisectModSummary[];
  currentTestMods: BisectModSummary[];
  currentAutoDeps: BisectModSummary[];
  excludedMods: BisectModSummary[];
  culpritMods: BisectModSummary[];
  history: BisectStepHistoryEntry[];
  canUndo: boolean;
  summaryMessage: string;
  createdAt: string;
  updatedAt: string;
}

export interface DisableCulpritsResult {
  snapshotId: string;
  disabledHashes: string[];
  disabledNames: string[];
}
