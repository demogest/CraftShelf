import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { InstanceHealthReport } from "../../types/health.ts";
import {
  resolveVersionHealthPresetId,
  shouldOpenPreLaunchHealthModal,
} from "../preLaunchGate.ts";

function makeReport(overrides: Partial<InstanceHealthReport> = {}): InstanceHealthReport {
  return {
    checkedAt: "2026-01-01T00:00:00Z",
    presetId: "p1",
    versionId: "1.21.1",
    canLaunch: true,
    blockingCount: 0,
    warningCount: 0,
    suggestionCount: 0,
    issues: [],
    fixPlan: [],
    ...overrides,
  };
}

describe("shouldOpenPreLaunchHealthModal", () => {
  it("returns false for clean reports or suggestion-only reports", () => {
    assert.equal(shouldOpenPreLaunchHealthModal(makeReport()), false);
    assert.equal(
      shouldOpenPreLaunchHealthModal(
        makeReport({
          suggestionCount: 1,
          issues: [
            {
              id: "1",
              severity: "suggestion",
              category: "java",
              code: "java_non_optimal",
              title: "Better Java",
              detail: "Java 21 recommended",
              affectedModHashes: [],
              fixActionId: null,
            },
          ],
        }),
      ),
      false,
    );
  });

  it("returns true for any blocking issue or warning", () => {
    assert.equal(
      shouldOpenPreLaunchHealthModal(makeReport({ canLaunch: false, blockingCount: 1 })),
      true,
    );
    assert.equal(
      shouldOpenPreLaunchHealthModal(
        makeReport({
          warningCount: 1,
          issues: [
            {
              id: "w1",
              severity: "warning",
              category: "mod",
              code: "mod_discouraged",
              title: "Discouraged",
              detail: "A vs B",
              affectedModHashes: [],
              fixActionId: null,
            },
          ],
        }),
      ),
      true,
    );
  });

  it("ignores preset_out_of_sync warning when launch itself will auto-sync the preset", () => {
    const syncOnlyWarning = makeReport({
      warningCount: 1,
      issues: [
        {
          id: "s1",
          severity: "warning",
          category: "sync",
          code: "preset_out_of_sync",
          title: "Out of sync",
          detail: "Needs sync",
          affectedModHashes: [],
          fixActionId: "fix-sync",
        },
      ],
    });
    assert.equal(shouldOpenPreLaunchHealthModal(syncOnlyWarning, { autoSyncPreset: false }), true);
    assert.equal(shouldOpenPreLaunchHealthModal(syncOnlyWarning, { autoSyncPreset: true }), false);
  });

  it("still opens when autoSyncPreset is true if another warning or blocking issue exists", () => {
    const mixed = makeReport({
      warningCount: 2,
      issues: [
        {
          id: "s1",
          severity: "warning",
          category: "sync",
          code: "preset_out_of_sync",
          title: "Out of sync",
          detail: "Needs sync",
          affectedModHashes: [],
          fixActionId: "fix-sync",
        },
        {
          id: "w2",
          severity: "warning",
          category: "assets",
          code: "asset_index_missing",
          title: "Missing asset index",
          detail: "17.json missing",
          affectedModHashes: [],
          fixActionId: "fix-assets",
        },
      ],
    });
    assert.equal(shouldOpenPreLaunchHealthModal(mixed, { autoSyncPreset: true }), true);
  });
});

describe("resolveVersionHealthPresetId", () => {
  it("returns activePresetId only when the version modsDir matches the bound gameModsDir", () => {
    assert.equal(
      resolveVersionHealthPresetId(
        "C:\\MC\\versions\\1.21.1-fabric\\mods",
        "preset-fabric",
        "c:/mc/versions/1.21.1-fabric/mods/",
      ),
      "preset-fabric",
    );
    assert.equal(
      resolveVersionHealthPresetId(
        "C:\\MC\\versions\\1.20.4\\mods",
        "preset-fabric",
        "C:\\MC\\versions\\1.21.1-fabric\\mods",
      ),
      "",
    );
    assert.equal(resolveVersionHealthPresetId("C:\\MC\\mods", null, "C:\\MC\\mods"), "");
    assert.equal(resolveVersionHealthPresetId("C:\\MC\\mods", "preset-1", null), "");
  });
});
