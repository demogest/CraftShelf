export interface WorldVaultConfig {
  vaultDir: string;
  isCustom: boolean;
  backupCount: number;
  totalBytes: number;
}

export interface VaultWorldBackup {
  fileName: string;
  worldName: string;
  sourceVersionId: string | null;
  backupKind: string;
  size: number;
  createdAt: string;
  notes: string | null;
}

export interface PreserveSavesReport {
  vaultDir: string;
  worldsBackedUp: number;
  existingBackupsCopied: number;
  savedFiles: string[];
}

export interface DeleteVersionResult {
  deletedVersionId: string;
  preservedSaves: PreserveSavesReport | null;
}
