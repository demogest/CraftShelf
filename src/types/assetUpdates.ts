export type AssetUpdateKind = "shaderpacks" | "resourcepacks" | "datapacks";

export type AssetUpdateChannel = "release" | "beta" | "alpha";

export type AssetUpdateStatus =
  | "update_available"
  | "up_to_date"
  | "locally_modified"
  | "untracked"
  | "unsupported_dir";

export interface CheckAssetUpdatesRequest {
  gameDir: string;
  kind: AssetUpdateKind;
  saveName?: string | null;
  mcVersion?: string | null;
  channel?: AssetUpdateChannel | null;
}

export interface AssetUpdateEntry {
  fileName: string;
  displayName: string;
  kind: AssetUpdateKind;
  saveName: string | null;
  status: AssetUpdateStatus;
  currentSha256: string;
  source: "modrinth" | "curseforge" | null;
  projectId: string | null;
  currentVersion: string | null;
  latestVersion: string | null;
  latestVersionId: string | null;
  latestFileName: string | null;
  fileSize: number | null;
  changelogPreview: string | null;
  canAutoUpdate: boolean;
  requiresWorldBackup: boolean;
  reason: string | null;
}

export interface AssetUpdateCheckReport {
  checkedAt: string;
  gameDir: string;
  kind: AssetUpdateKind;
  saveName: string | null;
  mcVersion: string | null;
  entries: AssetUpdateEntry[];
  updateAvailableCount: number;
  locallyModifiedCount: number;
  untrackedCount: number;
  warnings: string[];
}

export interface ApplyAssetUpdateItem {
  fileName: string;
  expectedCurrentSha256: string;
  source: "modrinth" | "curseforge";
  projectId: string;
  targetVersionId: string;
}

export interface ApplyAssetUpdatesRequest {
  gameDir: string;
  kind: AssetUpdateKind;
  saveName?: string | null;
  items: ApplyAssetUpdateItem[];
  backupWorldFirst: boolean;
}

export interface AssetUpdateOutcomeItem {
  fileName: string;
  newFileName: string | null;
  status: "updated" | "skipped_modified" | "skipped_untracked" | "failed";
  message: string;
}

export interface ApplyAssetUpdatesResult {
  updatedCount: number;
  skippedCount: number;
  failedCount: number;
  worldBackupFile: string | null;
  items: AssetUpdateOutcomeItem[];
}
