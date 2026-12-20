import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { ModInfo, ModLoader, PresetModItem } from "../../types/index.ts";
import {
  countEnabledBridgedMods,
  getModAllLoaders,
  getPresetLoaderFilterOptions,
  hasSinytraConnector,
  isSinytraConnector,
  matchesPresetLoaderFilter,
  resolvePresetModLoader,
  shouldShowPresetLoaderFilter,
} from "../modLoader.ts";

function makeMod(overrides: Partial<ModInfo> = {}): ModInfo {
  return {
    hash: overrides.hash ?? "hash-default",
    modId: overrides.modId ?? "example_mod",
    name: overrides.name ?? "Example Mod",
    version: overrides.version ?? "1.0.0",
    description: "",
    authors: [],
    loader: overrides.loader ?? "neoforge",
    supportedLoaders: overrides.supportedLoaders,
    mcVersion: "1.21.1",
    license: null,
    homepage: null,
    sources: null,
    fileSize: 1024,
    defaultFileName: "example.jar",
    hasIcon: false,
    dependencies: overrides.dependencies ?? [],
    importedAt: "2026-01-01T00:00:00Z",
    presetCount: 1,
    presetNames: ["Test"],
  };
}

function makeItem(modOverrides: Partial<ModInfo> = {}, enabled = true): PresetModItem {
  const modInfo = makeMod(modOverrides);
  return {
    presetId: "preset-1",
    modHash: modInfo.hash,
    fileName: modInfo.defaultFileName,
    enabled,
    addedAt: "2026-01-01T00:00:00Z",
    modInfo,
  };
}

describe("isSinytraConnector and hasSinytraConnector", () => {
  it("recognizes direct connector mod IDs case-insensitively", () => {
    assert.equal(isSinytraConnector(makeMod({ modId: "connector" })), true);
    assert.equal(isSinytraConnector(makeMod({ modId: " ConnectorMod " })), true);
    assert.equal(isSinytraConnector(makeMod({ modId: "SINYTRA_CONNECTOR" })), true);
    assert.equal(isSinytraConnector(makeMod({ modId: "sodium" })), false);
  });

  it("recognizes connector provided via nested/provides dependency", () => {
    const mod = makeMod({
      modId: "connector_wrapper",
      dependencies: [
        {
          modId: "connector",
          versionRange: "2.0.0",
          mandatory: false,
          kind: "provides",
          loader: "neoforge",
        },
      ],
    });
    assert.equal(isSinytraConnector(mod), true);
  });

  it("only treats enabled connector mods as active in a preset", () => {
    const disabledConnector = makeItem({ hash: "c1", modId: "connector" }, false);
    const enabledConnector = makeItem({ hash: "c2", modId: "connector" }, true);
    assert.equal(hasSinytraConnector([disabledConnector]), false);
    assert.equal(hasSinytraConnector([disabledConnector, enabledConnector]), true);
  });
});

describe("getModAllLoaders", () => {
  it("deduplicates primary and supportedLoaders while dropping unknown when real loaders exist", () => {
    const loaders = getModAllLoaders(
      makeMod({
        loader: "fabric",
        supportedLoaders: ["fabric", "neoforge", "unknown" as ModLoader],
      }),
    );
    assert.deepEqual(loaders, ["fabric", "neoforge"]);
  });

  it("falls back to unknown when no concrete loader is declared", () => {
    assert.deepEqual(getModAllLoaders(makeMod({ loader: "unknown", supportedLoaders: [] })), [
      "unknown",
    ]);
  });
});

describe("resolvePresetModLoader", () => {
  it("resolves multiloader JAR with primary fabric as native NeoForge in a NeoForge preset", () => {
    const universal = makeMod({
      modId: "architectury_mod",
      loader: "fabric",
      supportedLoaders: ["fabric", "neoforge"],
    });
    const res = resolvePresetModLoader(universal, "neoforge", false);
    assert.equal(res.status, "native");
    assert.equal(res.effectiveLoader, "neoforge");
    assert.equal(res.bridgedViaConnector, false);
    assert.equal(res.showBadgeInSingleLoaderPreset, false);
  });

  it("marks Fabric-only mods as Connector-bridged in NeoForge/Forge presets when Connector is active", () => {
    const fabricMod = makeMod({ modId: "tcdcommons", loader: "fabric" });

    const neoRes = resolvePresetModLoader(fabricMod, "neoforge", true);
    assert.equal(neoRes.status, "bridged");
    assert.equal(neoRes.effectiveLoader, "fabric");
    assert.equal(neoRes.bridgedViaConnector, true);
    assert.equal(neoRes.showBadgeInSingleLoaderPreset, true);

    const forgeRes = resolvePresetModLoader(fabricMod, "forge", true);
    assert.equal(forgeRes.status, "bridged");
    assert.equal(forgeRes.bridgedViaConnector, true);

    // Connector bridge does not apply to Fabric or Quilt presets
    const quiltRes = resolvePresetModLoader(fabricMod, "quilt", true);
    assert.equal(quiltRes.status, "mismatch");
    assert.equal(quiltRes.bridgedViaConnector, false);
  });

  it("marks Fabric mods as mismatch in NeoForge preset when Connector is absent or disabled", () => {
    const fabricMod = makeMod({ modId: "tcdcommons", loader: "fabric" });
    const res = resolvePresetModLoader(fabricMod, "neoforge", false);
    assert.equal(res.status, "mismatch");
    assert.equal(res.effectiveLoader, "fabric");
    assert.equal(res.bridgedViaConnector, false);
    assert.equal(res.showBadgeInSingleLoaderPreset, true);
  });

  it("returns neutral status in mixed presets", () => {
    const mod = makeMod({ loader: "fabric" });
    const res = resolvePresetModLoader(mod, "mixed", true);
    assert.equal(res.status, "neutral");
    assert.equal(res.effectiveLoader, "fabric");
    assert.equal(res.bridgedViaConnector, false);
  });
});

describe("preset loader filter visibility, options, and matching", () => {
  it("hides loader filter when all mods natively support the single preset loader (including multiloader JARs)", () => {
    const mods = [
      makeItem({ hash: "1", loader: "neoforge" }),
      makeItem({ hash: "2", loader: "fabric", supportedLoaders: ["fabric", "neoforge"] }),
    ];
    assert.equal(shouldShowPresetLoaderFilter(mods, "neoforge", false), false);
    assert.deepEqual(getPresetLoaderFilterOptions(mods, "neoforge", false), []);
  });

  it("shows native and connector-bridged filter options in NeoForge + Connector presets", () => {
    const mods = [
      makeItem({ hash: "c", modId: "connector", loader: "neoforge" }),
      makeItem({ hash: "u", modId: "universal", loader: "fabric", supportedLoaders: ["fabric", "neoforge"] }),
      makeItem({ hash: "f", modId: "tcdcommons", loader: "fabric" }),
    ];
    assert.equal(shouldShowPresetLoaderFilter(mods, "neoforge", true), true);

    const options = getPresetLoaderFilterOptions(mods, "neoforge", true);
    assert.deepEqual(
      options.map((o) => o.value),
      ["all", "native", "connector-fabric"],
    );

    assert.equal(matchesPresetLoaderFilter(mods[0], "native", "neoforge", true), true);
    assert.equal(matchesPresetLoaderFilter(mods[1], "native", "neoforge", true), true);
    assert.equal(matchesPresetLoaderFilter(mods[2], "native", "neoforge", true), false);

    assert.equal(matchesPresetLoaderFilter(mods[2], "connector-fabric", "neoforge", true), true);
    assert.equal(matchesPresetLoaderFilter(mods[1], "connector-fabric", "neoforge", true), false);
  });

  it("includes mismatched loader options when truly incompatible mods exist", () => {
    const mods = [
      makeItem({ hash: "n", loader: "neoforge" }),
      makeItem({ hash: "f", loader: "fabric" }),
      makeItem({ hash: "fg", loader: "forge" }),
    ];
    const options = getPresetLoaderFilterOptions(mods, "neoforge", false);
    assert.deepEqual(
      options.map((o) => o.value),
      ["all", "native", "fabric", "forge"],
    );
    assert.equal(matchesPresetLoaderFilter(mods[1], "fabric", "neoforge", false), true);
    assert.equal(matchesPresetLoaderFilter(mods[2], "forge", "neoforge", false), true);
    assert.equal(matchesPresetLoaderFilter(mods[0], "fabric", "neoforge", false), false);
  });

  it("matches multiloader JARs by any supported loader in mixed presets", () => {
    const universal = makeItem({
      hash: "u",
      loader: "fabric",
      supportedLoaders: ["fabric", "neoforge"],
    });
    assert.equal(matchesPresetLoaderFilter(universal, "neoforge", "mixed", false), true);
    assert.equal(matchesPresetLoaderFilter(universal, "fabric", "mixed", false), true);
    assert.equal(matchesPresetLoaderFilter(universal, "forge", "mixed", false), false);
  });

  it("counts only enabled Connector-bridged mods for NeoForge/Forge presets", () => {
    const mods = [
      makeItem({ hash: "c", modId: "connector", loader: "neoforge" }, true),
      makeItem({ hash: "f1", modId: "stendhal", loader: "fabric" }, true),
      makeItem({ hash: "f2", modId: "tcdcommons", loader: "fabric" }, false),
      makeItem(
        { hash: "u", modId: "universal", loader: "fabric", supportedLoaders: ["fabric", "neoforge"] },
        true,
      ),
    ];
    assert.equal(countEnabledBridgedMods(mods, "neoforge", true), 1);
    assert.equal(countEnabledBridgedMods(mods, "neoforge", false), 0);
    assert.equal(countEnabledBridgedMods(mods, "fabric", true), 0);
  });
});
