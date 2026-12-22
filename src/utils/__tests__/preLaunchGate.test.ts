import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { InstanceHealthReport } from "../../types/health.ts";
import type { PresetSummary } from "../../types/index.ts";
import {
  resolveLaunchHealthTarget,
  resolveVersionHealthPresetId,
  resolveVersionHealthPresetIdFromPresets,
  shouldOpenPreLaunchHealthModal,
  shouldRunPreLaunchHealthCheck,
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

describe("resolveVersionHealthPresetIdFromPresets", () => {
  const activeA: PresetSummary = {
    id: "pack-a",
    name: "Pack A",
    description: "",
    mcVersion: "1.21.1",
    loader: "fabric",
    accentColor: "#abcdef",
    targetModsDir: "/versions/A/mods",
    isActiveInDir: true,
    createdAt: "",
    updatedAt: "",
    totalMods: 0,
    enabledMods: 0,
    totalSize: 0,
  };
  const presets = [
    activeA,
    { ...activeA, id: "pack-b", targetModsDir: "/versions/B/mods" },
    { ...activeA, id: "inactive", targetModsDir: "/versions/C/mods", isActiveInDir: false },
  ];

  it("prefers the active preset for each version even when a legacy preset matches", () => {
    assert.equal(resolveVersionHealthPresetIdFromPresets("/versions/a/MODS/", presets), "pack-a");
    assert.equal(
      resolveVersionHealthPresetIdFromPresets("/versions/B/mods", presets, "legacy", "/versions/B/mods"),
      "pack-b",
    );
  });

  it("uses the legacy preset only for a matching directory without an active preset", () => {
    const dir = "/versions/C/mods";
    assert.equal(resolveVersionHealthPresetIdFromPresets(dir, presets), "");
    assert.equal(resolveVersionHealthPresetIdFromPresets(dir, presets, "legacy", "/other/mods"), "");
    assert.equal(
      resolveVersionHealthPresetIdFromPresets(dir, presets, "legacy", "/versions/c/MODS/"),
      "legacy",
    );
  });
});

describe("shouldRunPreLaunchHealthCheck", () => {
  it("runs only when preLaunchHealthCheck is enabled and not explicitly bypassed", () => {
    assert.equal(shouldRunPreLaunchHealthCheck(null), false);
    assert.equal(shouldRunPreLaunchHealthCheck({ preLaunchHealthCheck: false }), false);
    assert.equal(shouldRunPreLaunchHealthCheck({ preLaunchHealthCheck: true }), true);
    assert.equal(
      shouldRunPreLaunchHealthCheck({ preLaunchHealthCheck: true }, { skipHealthCheck: true }),
      false,
    );
  });
});

describe("resolveLaunchHealthTarget", () => {
  const basePreset: PresetSummary = {
    id: "preset-a",
    name: "Pack A",
    description: "",
    mcVersion: "1.20.1",
    loader: "forge",
    accentColor: "#10B981",
    targetModsDir: "C:\\MC\\versions\\PackA\\mods",
    isActiveInDir: true,
    createdAt: "",
    updatedAt: "",
    totalMods: 10,
    enabledMods: 10,
    totalSize: 1000,
  };
  const ctx = {
    gameRoots: [{ id: "root-1", path: "C:\\MC" }],
    installedVersions: [
      { id: "PackA", rootPath: "C:\\MC", modsDir: "C:\\MC\\versions\\PackA\\mods" },
      { id: "Vanilla", rootPath: "C:\\MC", modsDir: "C:\\MC\\versions\\Vanilla\\mods" },
    ],
    presets: [basePreset],
    activePresetId: "preset-a",
    gameModsDir: "C:\\MC\\versions\\PackA\\mods",
  };

  it("prefers explicit healthPresetId (e.g. ImportModal) over inferred preset", () => {
    assert.deepEqual(
      resolveLaunchHealthTarget(
        { rootPath: "c:/mc/", versionId: "NewPack" },
        ctx,
        "imported-preset",
      ),
      {
        presetId: "imported-preset",
        gameRootId: "root-1",
        autoSyncPreset: false,
      },
    );
  });

  it("uses syncPresetId and marks autoSyncPreset=true when launching from a preset", () => {
    assert.deepEqual(
      resolveLaunchHealthTarget(
        { rootPath: "C:\\MC", versionId: "PackA", syncPresetId: "preset-a" },
        ctx,
      ),
      {
        presetId: "preset-a",
        gameRootId: "root-1",
        autoSyncPreset: true,
      },
    );
  });

  it("infers the active preset for a version directory and leaves unrelated versions version-only", () => {
    assert.deepEqual(
      resolveLaunchHealthTarget({ rootPath: "C:\\MC", versionId: "PackA" }, ctx),
      {
        presetId: "preset-a",
        gameRootId: "root-1",
        autoSyncPreset: false,
      },
    );
    assert.deepEqual(
      resolveLaunchHealthTarget({ rootPath: "C:\\MC", versionId: "Vanilla" }, ctx),
      {
        presetId: "",
        gameRootId: "root-1",
        autoSyncPreset: false,
      },
    );
  });
});
