import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { MarketVersionFile } from "../../types/index.ts";
import { analyzeBatchIncompatibilities, type BatchRowLike } from "../batchConflicts.ts";

function makeVersion(
  versionId: string,
  dependencies: MarketVersionFile["dependencies"] = [],
): MarketVersionFile {
  return {
    source: "modrinth",
    projectId: "proj",
    versionId,
    name: versionId,
    versionNumber: versionId,
    releaseType: "release",
    fileName: `${versionId}.jar`,
    downloadUrl: "https://cdn.modrinth.com/data/test.jar",
    fileSize: 1024,
    sha512: null,
    datePublished: "2026-01-01T00:00:00Z",
    gameVersions: ["1.21.1"],
    loaders: ["fabric"],
    dependencies,
  };
}

describe("analyzeBatchIncompatibilities", () => {
  it("detects installed and in-batch peer incompatibilities and sorts active conflicts first", () => {
    const rows: BatchRowLike[] = [
      {
        key: "modrinth:sodium",
        project: { source: "modrinth", id: "sodium", name: "Sodium", projectType: "mod" },
        phase: "ready",
        selectedVersionId: "v1",
        versions: [
          makeVersion("v1", [
            {
              source: "modrinth",
              projectId: "optifine-alt",
              versionId: null,
              name: "OptiFine Alt",
              iconUrl: null,
              dependencyType: "incompatible",
              alreadyInstalled: false,
            },
            {
              source: "modrinth",
              projectId: "vulkanmod",
              versionId: null,
              name: "VulkanMod",
              iconUrl: null,
              dependencyType: "incompatible",
              alreadyInstalled: true,
            },
            {
              source: "modrinth",
              projectId: "indium-broken",
              versionId: null,
              name: "",
              iconUrl: null,
              dependencyType: "incompatible",
              alreadyInstalled: false,
            },
          ]),
        ],
      },
      {
        key: "modrinth:indium-broken",
        project: {
          source: "modrinth",
          id: "indium-broken",
          name: "Old Indium",
          projectType: "mod",
        },
        phase: "ready",
        selectedVersionId: "v2",
        versions: [makeVersion("v2")],
      },
    ];

    const summary = analyzeBatchIncompatibilities(rows);
    assert.equal(summary.activeConflictRowCount, 1);
    const sodium = summary.byRowKey.get("modrinth:sodium");
    assert.ok(sodium);
    assert.equal(sodium.hasInstalledConflict, true);
    assert.equal(sodium.hasInBatchConflict, true);
    assert.equal(sodium.entries.length, 3);
    assert.equal(sodium.entries[0].displayName, "VulkanMod");
    assert.equal(sodium.entries[0].alreadyInstalled, true);
    assert.equal(sodium.entries[1].displayName, "Old Indium");
    assert.equal(sodium.entries[1].inBatch, true);
    assert.equal(sodium.entries[2].displayName, "OptiFine Alt");
  });

  it("ignores non-mod rows and unavailable/done rows", () => {
    const rows: BatchRowLike[] = [
      {
        key: "modrinth:shader-1",
        project: { source: "modrinth", id: "shader-1", name: "BSL", projectType: "shader" },
        phase: "ready",
        selectedVersionId: "s1",
        versions: [
          makeVersion("s1", [
            {
              source: "modrinth",
              projectId: "other",
              versionId: null,
              name: "Other",
              iconUrl: null,
              dependencyType: "incompatible",
              alreadyInstalled: true,
            },
          ]),
        ],
      },
      {
        key: "modrinth:done-mod",
        project: { source: "modrinth", id: "done-mod", name: "Done", projectType: "mod" },
        phase: "done",
        selectedVersionId: "d1",
        versions: [
          makeVersion("d1", [
            {
              source: "modrinth",
              projectId: "other",
              versionId: null,
              name: "Other",
              iconUrl: null,
              dependencyType: "incompatible",
              alreadyInstalled: true,
            },
          ]),
        ],
      },
    ];

    const summary = analyzeBatchIncompatibilities(rows);
    assert.equal(summary.activeConflictRowCount, 0);
    assert.equal(summary.byRowKey.size, 0);
  });

  it("does not count declared-only incompatibilities as active conflicts when neither installed nor queued", () => {
    const rows: BatchRowLike[] = [
      {
        key: "modrinth:iris",
        project: { source: "modrinth", id: "iris", name: "Iris", projectType: "mod" },
        phase: "ready",
        selectedVersionId: "i1",
        versions: [
          makeVersion("i1", [
            {
              source: "modrinth",
              projectId: "optifine",
              versionId: null,
              name: "OptiFine",
              iconUrl: null,
              dependencyType: "incompatible",
              alreadyInstalled: false,
            },
          ]),
        ],
      },
    ];

    const summary = analyzeBatchIncompatibilities(rows);
    assert.equal(summary.activeConflictRowCount, 0);
    const iris = summary.byRowKey.get("modrinth:iris");
    assert.ok(iris);
    assert.equal(iris.hasInstalledConflict, false);
    assert.equal(iris.hasInBatchConflict, false);
    assert.equal(iris.entries.length, 1);
  });

  it("still flags a remaining row as installed-conflict when its incompatible peer already finished in a partial run", () => {
    const rows: BatchRowLike[] = [
      {
        key: "modrinth:sodium",
        project: { source: "modrinth", id: "sodium", name: "Sodium", projectType: "mod" },
        phase: "done",
        selectedVersionId: "s1",
        versions: [makeVersion("s1")],
      },
      {
        key: "modrinth:vulkanmod",
        project: { source: "modrinth", id: "vulkanmod", name: "VulkanMod", projectType: "mod" },
        phase: "error",
        selectedVersionId: "v1",
        versions: [
          makeVersion("v1", [
            {
              source: "modrinth",
              projectId: "sodium",
              versionId: null,
              name: "",
              iconUrl: null,
              dependencyType: "incompatible",
              alreadyInstalled: false,
            },
          ]),
        ],
      },
    ];

    const summary = analyzeBatchIncompatibilities(rows);
    assert.equal(summary.activeConflictRowCount, 1);
    const vulkan = summary.byRowKey.get("modrinth:vulkanmod");
    assert.ok(vulkan);
    assert.equal(vulkan.hasInstalledConflict, true);
    assert.equal(vulkan.hasInBatchConflict, false);
    assert.equal(vulkan.entries[0].displayName, "Sodium");
    assert.equal(vulkan.entries[0].alreadyInstalled, true);
  });
});
