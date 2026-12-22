import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { InstalledVersion, PresetSummary } from "../../types/index.ts";
import {
  getActivePresetForVersion,
  getPresetsForVersion,
  getSiblingPresets,
  groupPresetsByTarget,
  inferDirGroupLabel,
} from "../presetGrouping.ts";

function preset(id: string, targetModsDir: string | null, isActiveInDir = false): PresetSummary {
  return {
    id,
    name: id,
    description: "",
    mcVersion: "1.21.1",
    loader: "fabric",
    accentColor: "#abcdef",
    targetModsDir,
    isActiveInDir,
    createdAt: "",
    updatedAt: "",
    totalMods: 0,
    enabledMods: 0,
    totalSize: 0,
  };
}

function version(id: string, versionDir: string): InstalledVersion {
  return {
    id,
    rootPath: "/game",
    versionDir,
    modsDir: versionDir + "/mods",
    isIsolated: true,
    mcVersion: "1.21.1",
    versionType: "release",
    mainClass: null,
    addons: [],
    modCount: 0,
    shaderCount: 0,
    resourcepackCount: 0,
    saveCount: 0,
    totalSize: 0,
    lastModified: null,
    javaCompat: {
      requiredMajor: 21,
      recommendedMajor: 21,
      status: "missing",
      matchedJavaPath: null,
      matchedJavaVersion: null,
      message: "",
    },
  };
}

describe("groupPresetsByTarget", () => {
  it("keeps isolated packs in first-seen order with independent active presets", () => {
    const a = version("Pack A", "/game/versions/a");
    const b = version("Pack B", "/game/versions/b");
    const standard = preset("standard", "/Game/Versions/B/MODS/");
    const activeA = preset("active-a", a.modsDir, true);
    const activeB = preset("active-b", b.modsDir, true);

    assert.deepEqual(groupPresetsByTarget([standard, activeA, activeB], [a, b]), [
      {
        key: "/game/versions/b/mods",
        kind: "version",
        label: "Pack B",
        targetModsDir: standard.targetModsDir,
        version: b,
        presets: [standard, activeB],
        activePresetId: "active-b",
      },
      {
        key: "/game/versions/a/mods",
        kind: "version",
        label: "Pack A",
        targetModsDir: a.modsDir,
        version: a,
        presets: [activeA],
        activePresetId: "active-a",
      },
    ]);
  });

  it("matches Windows paths across case, separators and trailing slashes", () => {
    const pack = version("Modpack", "E:/Minecraft/versions/Pack");
    const first = preset("first", "E:\\Minecraft\\versions\\Pack\\mods\\");
    const second = preset("second", "e:/minecraft/versions/PACK/MODS", true);
    const groups = groupPresetsByTarget([first, second], [pack]);
    assert.equal(groups.length, 1);
    assert.equal(groups[0].version, pack);
    assert.equal(groups[0].key, "e:/minecraft/versions/pack/mods");
    assert.deepEqual(groups[0].presets, [first, second]);
  });

  it("labels custom targets using the parent of mods or the non-mods leaf", () => {
    const external = preset("external", "E:\\Minecraft\\versions\\熔解群星：无音残响\\MoDs\\");
    const loose = preset("loose", "/external/LooseFiles/", true);
    const groups = groupPresetsByTarget([external, loose], []);
    assert.deepEqual(groups.map(({ kind, label, version, activePresetId }) =>
      [kind, label, version, activePresetId]), [
      ["custom_dir", "熔解群星：无音残响", null, null],
      ["custom_dir", "LooseFiles", null, "loose"],
    ]);
    assert.equal(inferDirGroupLabel(" /game/versions/Pack/mods/ "), "Pack");
    assert.equal(inferDirGroupLabel(" /mods "), "/mods");
  });

  it("collects null and blank targets last without assigning an active preset", () => {
    const unbound = preset("unbound", null, true);
    const blank = preset("blank", "   ");
    const bound = preset("bound", "/game/mods");
    const groups = groupPresetsByTarget([unbound, bound, blank], []);
    assert.equal(groups.length, 2);
    assert.deepEqual(groups[0].presets, [bound]);
    assert.deepEqual(groups[1], {
      key: "__unbound__",
      kind: "unbound",
      label: "",
      targetModsDir: null,
      version: null,
      presets: [unbound, blank],
      activePresetId: null,
    });
    assert.deepEqual(groupPresetsByTarget([], []), []);
  });
});

describe("preset lookups", () => {
  const first = preset("first", "C:\\Pack\\mods");
  const other = preset("other", "/other/mods", true);
  const active = preset("active", "c:/pack/MODS/", true);
  const unbound = preset("unbound", null, true);
  const presets = [first, other, active, unbound];

  it("returns all siblings including the selected preset and only that directory's active preset", () => {
    assert.deepEqual(getPresetsForVersion(presets, "C:/PACK/mods"), [first, active]);
    assert.deepEqual(getSiblingPresets(presets, active), [first, active]);
    assert.equal(getActivePresetForVersion(presets, first.targetModsDir), active);
    assert.equal(getActivePresetForVersion([first, other], first.targetModsDir), null);
  });

  it("does not treat missing or blank directories as shared targets", () => {
    for (const dir of [null, undefined, "   ", ""]) {
      assert.deepEqual(getPresetsForVersion(presets, dir), []);
      assert.equal(getActivePresetForVersion(presets, dir), null);
    }
    assert.deepEqual(getSiblingPresets(presets, unbound), []);
    assert.deepEqual(getSiblingPresets(presets, null), []);
  });
});
