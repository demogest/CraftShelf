export type InstanceAssetKind =
  | "shaderpacks"
  | "resourcepacks"
  | "datapacks"
  | "screenshots";

export interface AssetListing<T> {
  gameDir: string;
  isIsolated: boolean;
  warning: string | null;
  items: T[];
}

export interface InstanceAssetItem {
  fileName: string;
  enabled: boolean;
  isDir: boolean;
  size: number;
  modifiedAt: string;
}

export interface InstanceFileInfo {
  fileName: string;
  path: string;
  size: number;
  modifiedAt: string;
}

export interface InstanceConfigEntry {
  relPath: string;
  isDir: boolean;
  children: InstanceConfigEntry[];
  size: number;
  modifiedAt: string;
}

export interface WorldSaveDetailed {
  saveName: string;
  hasLevelDat: boolean;
  size: number;
  modifiedAt: string;
  backupCount: number;
}

export interface DeletedWorldResult {
  saveName: string;
  deleted: boolean;
  backup: InstanceFileInfo | null;
}
