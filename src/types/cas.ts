export type PresetSyncMode = "hardlink" | "copy";

export interface AffectedPresetRef {
  presetId: string;
  presetName: string;
  enabled: boolean;
}

export interface RepairSourceInfo {
  source: string;
  projectId: string;
  versionId: string | null;
  fileId: string | null;
  sha512: string | null;
  canRedownload: boolean;
}

export type CasBlobIssueKind =
  | { type: "missing" }
  | { type: "hashMismatch"; expected: string; actual: string }
  | { type: "unreadable"; error: string };

export interface CasBlobIssue {
  hash: string;
  name: string;
  kind: CasBlobIssueKind;
  affectedPresets: AffectedPresetRef[];
  repairSources: RepairSourceInfo[];
}

export interface DanglingBlobInfo {
  path: string;
  logicalBytes: number;
}

export interface CasAuditReport {
  totalModsChecked: number;
  healthyCount: number;
  corruptedCount: number;
  missingCount: number;
  danglingCount: number;
  issues: CasBlobIssue[];
  danglingFiles: DanglingBlobInfo[];
  scanErrors: string[];
}

export interface QuarantinedBlob {
  hash: string;
  actual: string;
  path: string;
}

export interface CasQuarantineResult {
  quarantined: QuarantinedBlob[];
  skippedHealthy: string[];
  errors: string[];
}

export interface RepairedBlob {
  hash: string;
  source: string;
  projectId: string;
  quarantinedPath: string | null;
}

export interface CasRepairResult {
  repaired: RepairedBlob[];
  skippedHealthy: string[];
  errors: string[];
}

export interface GcOrphanMod {
  hash: string;
  logicalBytes: number;
  linkCount: number | null;
}

export interface CasGcPreview {
  orphanCount: number;
  logicalBytes: number;
  estimatedReclaimableBytes: number;
  hardlinkedElsewhereCount: number;
  protectedBySnapshotsCount: number;
  protectedByRollbacksCount: number;
  pendingRetryDeletions: number;
  orphans: GcOrphanMod[];
}

export interface CasGcResult {
  removedMods: number;
  deletedBlobs: number;
  pendingRetryDeletions: number;
  errors: string[];
}
