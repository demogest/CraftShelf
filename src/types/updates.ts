export type ReleaseChannel = "release" | "beta" | "alpha";

export interface UpdateSelection {
  modHash: string;
  source: "modrinth" | "curseforge";
  projectId: string;
  versionId: string;
  channel: ReleaseChannel;
}

export interface ModUpdateV2 extends UpdateSelection {
  modName: string;
  currentVersion: string;
  latestVersion: string;
  latestFileName: string;
  fileSize: number;
  changelogPreview: string | null;
}

export interface PresetUpdateCheckResult {
  updates: ModUpdateV2[];
  skippedMods: string[];
  warnings: string[];
  failedModHashes: string[];
  checkedCount: number;
  modrinthChecked: number;
  curseforgeChecked: number;
}

export interface ApplyUpdatesResultV2 {
  updatedCount: number;
  failedItems: string[];
  snapshotId: string | null;
  syncedToGame: boolean;
  syncError: string | null;
}

export interface PresetSnapshot {
  id: string;
  label: string;
  reason: string;
  mcVersion: string;
  loader: string;
  createdAt: string;
  modCount: number;
}

export interface SnapshotDiff {
  added: string[];
  removed: string[];
  changed: string[];
  toggled: string[];
}
