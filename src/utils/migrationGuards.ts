import type { AccountSummary, LaunchGameRequest } from "../types";

export const MIGRATION_LOCK_MESSAGE =
  "数据目录已迁移，请先重启应用后再进行写入操作，避免继续写入旧目录导致数据不一致";

export function isMigrationLocked(migrationPendingRestart: unknown): boolean {
  return Boolean(migrationPendingRestart);
}

/**
 * Installing a game version only writes to CraftShelf's SQLite database when
 * `createPreset` is enabled (creating/binding a preset and updating settings).
 */
export function shouldBlockVersionInstall(
  migrationPendingRestart: unknown,
  createPreset: boolean,
): boolean {
  return isMigrationLocked(migrationPendingRestart) && createPreset;
}

/**
 * Launching with `syncPresetId` applies the preset and persists `game_mods_dir`
 * and `active_preset_id` to SQLite. Launching a Microsoft account whose token
 * is not currently valid also triggers `complete_xbox_mc_and_persist` (DB + avatar
 * write). Yggdrasil always validates on launch and may rotate tokens, even
 * when the cached status is valid.
 */
export function shouldBlockLaunch(
  migrationPendingRestart: unknown,
  req: Pick<LaunchGameRequest, "syncPresetId">,
  account?: Pick<AccountSummary, "accountType" | "tokenStatus"> | null,
): boolean {
  if (!isMigrationLocked(migrationPendingRestart)) return false;
  if (typeof req.syncPresetId === "string" && req.syncPresetId.trim().length > 0) {
    return true;
  }
  return account?.accountType === "yggdrasil" ||
    (account?.accountType === "microsoft" && account.tokenStatus !== "valid");
}

/**
 * Microsoft OAuth login persists account records and encrypted tokens to the DB.
 */
export function shouldBlockMicrosoftLogin(migrationPendingRestart: unknown): boolean {
  return isMigrationLocked(migrationPendingRestart);
}
