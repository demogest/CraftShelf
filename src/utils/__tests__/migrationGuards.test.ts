import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  isMigrationLocked,
  MIGRATION_LOCK_MESSAGE,
  shouldBlockLaunch,
  shouldBlockMicrosoftLogin,
  shouldBlockVersionInstall,
} from "../migrationGuards.ts";

const PENDING_MIGRATION = {
  oldDataDir: "C:\\old",
  newDataDir: "D:\\new",
  copiedFiles: 12,
};

describe("migrationGuards", () => {
  it("exposes a non-empty Chinese migration lock message", () => {
    assert.ok(MIGRATION_LOCK_MESSAGE.includes("重启"));
  });

  it("reports lock state only when migrationPendingRestart is truthy", () => {
    assert.equal(isMigrationLocked(null), false);
    assert.equal(isMigrationLocked(undefined), false);
    assert.equal(isMigrationLocked(PENDING_MIGRATION), true);
  });

  it("blocks version install only when migration is pending and createPreset is enabled", () => {
    assert.equal(shouldBlockVersionInstall(null, true), false);
    assert.equal(shouldBlockVersionInstall(null, false), false);
    assert.equal(shouldBlockVersionInstall(PENDING_MIGRATION, false), false);
    assert.equal(shouldBlockVersionInstall(PENDING_MIGRATION, true), true);
  });

  it("blocks launch when migration is pending and syncPresetId is set or Microsoft token needs refresh", () => {
    assert.equal(shouldBlockLaunch(null, { syncPresetId: "preset-1" }), false);
    assert.equal(shouldBlockLaunch(PENDING_MIGRATION, {}), false);
    assert.equal(shouldBlockLaunch(PENDING_MIGRATION, { syncPresetId: null }), false);
    assert.equal(shouldBlockLaunch(PENDING_MIGRATION, { syncPresetId: "" }), false);
    assert.equal(shouldBlockLaunch(PENDING_MIGRATION, { syncPresetId: "   " }), false);
    assert.equal(shouldBlockLaunch(PENDING_MIGRATION, { syncPresetId: "preset-1" }), true);
    assert.equal(
      shouldBlockLaunch(PENDING_MIGRATION, {}, { accountType: "offline", tokenStatus: "offline" }),
      false,
    );
    assert.equal(
      shouldBlockLaunch(PENDING_MIGRATION, {}, { accountType: "microsoft", tokenStatus: "valid" }),
      false,
    );
    assert.equal(
      shouldBlockLaunch(
        PENDING_MIGRATION,
        {},
        { accountType: "microsoft", tokenStatus: "needs_refresh" },
      ),
      true,
    );
    assert.equal(
      shouldBlockLaunch(
        PENDING_MIGRATION,
        {},
        { accountType: "microsoft", tokenStatus: "relogin_required" },
      ),
      true,
    );
    assert.equal(
      shouldBlockLaunch(
        null,
        {},
        { accountType: "microsoft", tokenStatus: "needs_refresh" },
      ),
      false,
    );
  });

  it("blocks every Yggdrasil launch only until migration restart", () => {
    for (const tokenStatus of ["valid", "needs_refresh", "relogin_required"]) {
      const account = { accountType: "yggdrasil", tokenStatus };
      assert.equal(shouldBlockLaunch(PENDING_MIGRATION, {}, account), true);
      assert.equal(shouldBlockLaunch(null, {}, account), false);
    }
  });

  it("blocks Microsoft login whenever migration restart is pending", () => {
    assert.equal(shouldBlockMicrosoftLogin(null), false);
    assert.equal(shouldBlockMicrosoftLogin(undefined), false);
    assert.equal(shouldBlockMicrosoftLogin(PENDING_MIGRATION), true);
  });
});
