export interface InstalledModpack {
  id: string;
  presetId: string | null;
  versionDir: string | null;
  packName: string;
  packVersion: string;
  format: string;
  source: "modrinth" | "curseforge" | "local" | null;
  projectId: string | null;
  sourceVersionId: string | null;
  mcVersion: string | null;
  loader: string | null;
  loaderVersion: string | null;
  modBaselineJson: string;
  overrideBaselineJson: string;
  installedAt: string;
  updatedAt: string;
}

export interface PackMod {
  fileName: string;
  sha256: string;
  modId: string;
  version: string;
  enabled: boolean;
}

export interface ModpackUpgradePreview {
  previewId: string;
  packName: string;
  packVersion: string;
  addedMods: PackMod[];
  removedPackMods: PackMod[];
  updatedMods: { old: PackMod; new: PackMod }[];
  preservedUserMods: PackMod[];
  skippedMods: string[];
  updatedOverrides: string[];
  deletedOverrides: string[];
  configConflicts: string[];
  preservedUserConfigs: string[];
}

export interface ModpackUpgradeRequest {
  installedId: string;
  newPackPath: string;
  previewId: string;
  overwriteConfigs: string[];
}

export interface ModpackUpgradeResult {
  snapshotId: string;
  addedMods: number;
  removedMods: number;
  updatedMods: number;
  preservedUserMods: number;
  updatedOverrides: number;
  preservedUserConfigs: number;
  failedFiles: string[];
}
