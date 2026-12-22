import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { ModpackSyncCandidate, ModpackUpgradePreview } from "../../types/modpackUpgrade.ts";
import {
  collectConflictingVersionNames,
  extractGameRootFromVersionDir,
  formatVersionTransition,
  getMatchReasonLabel,
  partitionSyncCandidates,
  resolveInitialUpgradeTarget,
  selectLiveUpgradeProgress,
  suggestNonConflictingVersionName,
  summarizeUpgradePreviewDiff,
} from "../modpackSync.ts";

function makeCandidate(overrides: Partial<ModpackSyncCandidate> = {}): ModpackSyncCandidate {
  return {
    installedId: "pack-1",
    presetId: "preset-1",
    presetName: "Example",
    versionDir: "C:\\Games\\.minecraft\\versions\\Example",
    versionName: "Example",
    packName: "Example",
    packVersion: "1.0.0",
    mcVersion: "1.21.1",
    loader: "fabric",
    source: "local",
    matchReason: "pack_name",
    compatible: true,
    incompatibilityReason: null,
    updatedAt: "2026-01-01T00:00:00Z",
    ...overrides,
  };
}

describe("partitionSyncCandidates", () => {
  it("handles empty or nullish inputs gracefully", () => {
    assert.deepEqual(partitionSyncCandidates(undefined), {
      compatible: [],
      incompatible: [],
      bestCompatible: null,
    });
    assert.deepEqual(partitionSyncCandidates([]), {
      compatible: [],
      incompatible: [],
      bestCompatible: null,
    });
  });

  it("partitions compatible and incompatible candidates preserving backend rank order", () => {
    const c1 = makeCandidate({ installedId: "compat-1", compatible: true });
    const c2 = makeCandidate({ installedId: "compat-2", compatible: true, versionDir: null });
    const i1 = makeCandidate({
      installedId: "incompat-1",
      compatible: false,
      incompatibilityReason: "MC 1.20.1 → 1.21.1",
    });

    const out = partitionSyncCandidates([c1, i1, c2]);
    assert.equal(out.bestCompatible?.installedId, "compat-1");
    assert.deepEqual(
      out.compatible.map((c) => c.installedId),
      ["compat-1", "compat-2"],
    );
    assert.deepEqual(
      out.incompatible.map((c) => c.installedId),
      ["incompat-1"],
    );
  });
});

describe("getMatchReasonLabel", () => {
  it("maps known match reasons and falls back cleanly for unknown reasons", () => {
    assert.equal(getMatchReasonLabel("project_id"), "同项目更新");
    assert.equal(getMatchReasonLabel("pack_name"), "同名整合包");
    assert.equal(getMatchReasonLabel("version_dir"), "同名版本目录");
    assert.equal(getMatchReasonLabel("preset_name"), "同名预设");
    assert.equal(getMatchReasonLabel("file_name"), "同名压缩包");
    assert.equal(getMatchReasonLabel("other"), "已安装整合包");
  });
});

describe("formatVersionTransition", () => {
  it("formats distinct, identical (case-insensitive), and empty versions", () => {
    assert.deepEqual(formatVersionTransition("1.0.0", "1.1.0"), {
      label: "1.0.0 → 1.1.0",
      isSameVersion: false,
    });
    assert.deepEqual(formatVersionTransition("v1.0", "V1.0"), {
      label: "v1.0（同版本号）",
      isSameVersion: true,
    });
    assert.deepEqual(formatVersionTransition("", "2.0"), {
      label: "→ 2.0",
      isSameVersion: false,
    });
    assert.deepEqual(formatVersionTransition("1.0", ""), {
      label: "1.0 → 未标注",
      isSameVersion: false,
    });
    assert.deepEqual(formatVersionTransition("", ""), {
      label: "版本未标注",
      isSameVersion: true,
    });
  });
});

describe("summarizeUpgradePreviewDiff", () => {
  const emptyPreview: Pick<
    ModpackUpgradePreview,
    "addedMods" | "removedPackMods" | "updatedMods" | "updatedOverrides" | "configConflicts"
  > = {
    addedMods: [],
    removedPackMods: [],
    updatedMods: [],
    updatedOverrides: [],
    configConflicts: [],
  };

  it("reports zero changes when preview has no differences", () => {
    assert.deepEqual(summarizeUpgradePreviewDiff(emptyPreview), {
      totalChanges: 0,
      hasChanges: false,
      hasConfigConflicts: false,
    });
  });

  it("aggregates all mod, override, and config conflict changes", () => {
    const mod = { fileName: "a.jar", sha256: "abc", modId: "a", version: "1", enabled: true };
    assert.deepEqual(
      summarizeUpgradePreviewDiff({
        addedMods: [mod],
        removedPackMods: [mod],
        updatedMods: [{ old: mod, new: { ...mod, version: "2" } }],
        updatedOverrides: ["config/a.toml"],
        configConflicts: ["config/b.toml"],
      }),
      {
        totalChanges: 5,
        hasChanges: true,
        hasConfigConflicts: true,
      },
    );
  });
});

describe("suggestNonConflictingVersionName", () => {
  it("returns baseName unchanged when no collision exists", () => {
    assert.equal(suggestNonConflictingVersionName("MyPack", "1.21.1", "2.0", ["OtherPack"]), "MyPack");
  });

  it("prefers packVersion, then mcVersion, then sequential suffix (case-insensitive)", () => {
    assert.equal(
      suggestNonConflictingVersionName("MyPack", "1.21.1", "2.0", ["mypack"]),
      "MyPack-2.0",
    );
    assert.equal(
      suggestNonConflictingVersionName("MyPack", "1.21.1", "2.0", ["mypack", "MYPACK-2.0"]),
      "MyPack-1.21.1",
    );
    assert.equal(
      suggestNonConflictingVersionName("MyPack", "1.21.1", "2.0", [
        "mypack",
        "mypack-2.0",
        "mypack-1.21.1",
        "mypack-1.21.1-2.0",
      ]),
      "MyPack (2)",
    );
    assert.equal(
      suggestNonConflictingVersionName("MyPack", "", "", ["MyPack", "MyPack (2)"]),
      "MyPack (3)",
    );
  });

  it("sanitizes illegal Windows path characters and trailing dots in packVersion and baseName", () => {
    assert.equal(
      suggestNonConflictingVersionName("MyPack", "1.21.1", "v2.0/beta:1.", ["mypack"]),
      "MyPack-v2.0_beta_1",
    );
    assert.equal(
      suggestNonConflictingVersionName("My:Pack...", "1.21.1", "", []),
      "My_Pack",
    );
  });
});

describe("collectConflictingVersionNames", () => {
  it("scopes matching installed pack conflicts to the selected game root", () => {
    assert.equal(
      extractGameRootFromVersionDir("C:\\Games\\MC1\\.minecraft\\versions\\Example"),
      "c:/games/mc1/.minecraft",
    );
    assert.equal(extractGameRootFromVersionDir(null), null);

    const matching = [
      makeCandidate({
        versionDir: "C:\\Games\\MC1\\.minecraft\\versions\\Example",
        versionName: "Example",
      }),
    ];
    const installed = [
      { id: "Other", rootPath: "D:\\Games\\MC2\\.minecraft" },
      { id: "Example", rootPath: "C:\\Games\\MC1\\.minecraft" },
    ];

    assert.deepEqual(
      collectConflictingVersionNames(installed, matching, "D:\\Games\\MC2\\.minecraft"),
      ["Other"],
    );
    assert.deepEqual(
      collectConflictingVersionNames(installed, matching, "C:\\Games\\MC1\\.minecraft\\"),
      ["Example", "Example"],
    );
  });
});

describe("resolveInitialUpgradeTarget", () => {
  const rows = [
    { id: "pack-1", presetId: "preset-1" },
    { id: "pack-2", presetId: "preset-2" },
  ];

  it("never falls back to rows[0] when an explicit initialInstalledId is missing", () => {
    assert.deepEqual(resolveInitialUpgradeTarget(rows, { initialInstalledId: "deleted-id" }), {
      resolvedId: "",
      missingRequestedId: true,
    });
    assert.deepEqual(resolveInitialUpgradeTarget(rows, { initialInstalledId: "pack-2" }), {
      resolvedId: "pack-2",
      missingRequestedId: false,
    });
  });

  it("resolves by presetId or defaults to first row only when no explicit ID was requested", () => {
    assert.deepEqual(resolveInitialUpgradeTarget(rows, { presetId: "preset-2" }), {
      resolvedId: "pack-2",
      missingRequestedId: false,
    });
    assert.deepEqual(resolveInitialUpgradeTarget(rows, { presetId: "missing-preset" }), {
      resolvedId: "",
      missingRequestedId: false,
    });
    assert.deepEqual(resolveInitialUpgradeTarget(rows, {}), {
      resolvedId: "pack-1",
      missingRequestedId: false,
    });
  });
});

describe("selectLiveUpgradeProgress", () => {
  it("matches only active non-terminal progress for the expected task", () => {
    const running = {
      task: "preview-modpack-upgrade",
      current: 40,
      total: 100,
      label: "downloading",
      status: "running" as const,
    };
    const completed = { ...running, current: 100, status: "completed" as const };

    assert.equal(selectLiveUpgradeProgress(running, "preview-modpack-upgrade"), running);
    assert.equal(selectLiveUpgradeProgress(completed, "preview-modpack-upgrade"), null);
    assert.equal(selectLiveUpgradeProgress(running, "upgrade-modpack"), null);
    assert.equal(selectLiveUpgradeProgress(running, null), null);
  });
});
