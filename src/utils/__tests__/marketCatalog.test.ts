import assert from "node:assert/strict";
import { test } from "node:test";
import {
  canBatchInstall,
  datapackSaveTarget,
  effectiveMarketLoader,
  matchesMarketFileMode,
  marketProjectModes,
} from "../../types/index.ts";

test("mod dependency resolution skips datapack tags when falling back to a loader", () => {
  assert.equal(effectiveMarketLoader("mod", ["datapack", "fabric"], "all"), "fabric");
  assert.equal(effectiveMarketLoader("mod", ["DataPack", "forge"], "quilt"), "forge");
  assert.equal(effectiveMarketLoader("mod", ["datapack"], "all"), null);
  assert.equal(effectiveMarketLoader("mod", [], "fabric"), null);
});

test("loader selection respects a supported preference and keeps datapack mode intact", () => {
  const loaders = ["datapack", "fabric", "neoforge"];
  assert.equal(effectiveMarketLoader("mod", loaders, "neoforge"), "neoforge");
  assert.equal(effectiveMarketLoader("mod", loaders, "datapack"), "fabric");
  assert.equal(effectiveMarketLoader("datapack", loaders, "all"), "datapack");
});

test("normal queues accept neither modpacks nor datapacks without a save picker", () => {
  for (const kind of ["modpack", "datapack"]) assert.equal(canBatchInstall(kind), false);
  for (const kind of ["mod", "shader", "resourcepack"]) assert.equal(canBatchInstall(kind), true);
});

test("dual mode requires both mod and datapack support on the same Modrinth project", () => {
  const dual = { source: "modrinth", projectType: "mod", loaders: ["fabric", "datapack"] };
  const both = { supportsModMode: true, supportsDatapackMode: true };
  assert.deepEqual(marketProjectModes(dual), both);
  assert.deepEqual(marketProjectModes({ ...dual, projectType: "datapack" }), both);
  assert.deepEqual(marketProjectModes({ ...dual, projectType: "datapack", loaders: ["datapack"] }),
    { supportsModMode: false, supportsDatapackMode: true });
  assert.deepEqual(marketProjectModes({ ...dual, projectType: "modpack" }),
    { supportsModMode: false, supportsDatapackMode: false });
  assert.equal(marketProjectModes({ ...dual, source: "curseforge", projectType: "datapack" }).supportsModMode, false);
});

test("multiple saves require an explicit world or global choice", () => {
  const saves = [{ folderName: "A" }, { folderName: "B" }];
  assert.equal(datapackSaveTarget(saves), undefined);
  assert.equal(datapackSaveTarget(saves, "B"), "B");
  assert.equal(datapackSaveTarget(saves, null), null);
  assert.equal(datapackSaveTarget(saves, "missing"), undefined);
});

test("dual-mode version lists keep only files for the selected installation mode", () => {
  const files = ["world.ZIP", "world.JAR", "world.jar.zip"];
  assert.deepEqual(files.filter((name) => matchesMarketFileMode("mod", name)), ["world.JAR"]);
  assert.deepEqual(files.filter((name) => matchesMarketFileMode("datapack", name)), ["world.ZIP", "world.jar.zip"]);
  assert.equal(matchesMarketFileMode("modpack", "pack.mrpack"), true);
});

test("a pending save scan cannot fall back to global or reuse a previous save", () => {
  assert.equal(datapackSaveTarget(null), undefined);
  assert.equal(datapackSaveTarget(null, "A"), undefined);
  assert.equal(datapackSaveTarget(null, null), undefined);
  assert.equal(datapackSaveTarget([]), null);
  assert.equal(datapackSaveTarget([{ folderName: "A" }]), "A");
  assert.equal(datapackSaveTarget([{ folderName: "A" }], null), null);
});
