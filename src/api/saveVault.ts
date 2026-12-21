import { invoke } from "@tauri-apps/api/core";
import type { WorldSaveDetailed as World } from "../types/assets";
import type { DeleteVersionResult, VaultWorldBackup, WorldVaultConfig } from "../types/saveVault";

export const getWorldBackupVaultConfig = () =>
  invoke<WorldVaultConfig>("get_world_backup_vault_config");

export const setWorldBackupVaultDir = (customDir: string | null) =>
  invoke<WorldVaultConfig>("set_world_backup_vault_dir", { customDir });

export const listVaultWorldBackups = () =>
  invoke<VaultWorldBackup[]>("list_vault_world_backups");

export const backupWorldToVault = (
  gameDir: string,
  worldFolder: string,
  sourceVersionId: string | null = null,
  notes: string | null = null,
) => invoke<VaultWorldBackup>("backup_world_to_vault", {
  gameDir, worldFolder, sourceVersionId, notes,
});

export const restoreVaultWorldBackup = (
  gameDir: string,
  backupFileName: string,
  targetWorldName: string | null = null,
) => invoke<World>("restore_vault_world_backup", { gameDir, backupFileName, targetWorldName });

export const deleteVaultWorldBackup = (backupFileName: string) =>
  invoke<void>("delete_vault_world_backup", { backupFileName });

export const deleteGameVersionSafe = (gameRootId: string, versionId: string, preserveSaves: boolean) =>
  invoke<DeleteVersionResult>("delete_game_version_safe", { gameRootId, versionId, preserveSaves });
