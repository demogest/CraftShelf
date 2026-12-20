import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { InstalledVersion, PresetSummary } from "../../types/index.ts";
import {
  buildInstallTargetOptions,
  normalizeMarketLoader,
} from "../installTargets.ts";

function makePreset(overrides: Partial<PresetSummary> = {}): PresetSummary {
  return {
    id: "p1",
    name: "生存整合",
    description: "",
    mcVersion: "1.21.1",
    loader: "Fabric",
    accentColor: "#10B981",
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    totalMods: 5,
    enabledMods: 5,
    totalSize: 1000,
    ...overrides,
  };
}

function makeVersion(overrides: Partial<InstalledVersion> = {}): InstalledVersion {
  return {
    id: "1.20.1-Forge",
    rootPath: "C:\\Games\\.minecraft",
    versionDir: "C:\\Games\\.minecraft\\versions\\1.20.1-Forge",
    modsDir: "C:\\Games\\.minecraft\\versions\\1.20.1-Forge\\mods",
    isIsolated: true,
    mcVersion: "1.20.1",
    versionType: "release",
    mainClass: null,
    addons: [{ kind: "forge", version: "47.2.0", installMode: "version_json", fileName: null }],
    modCount: 12,
    shaderCount: 0,
    resourcepackCount: 0,
    saveCount: 1,
    totalSize: 2000,
    lastModified: null,
    javaCompat: {
      requiredMajor: 17,
      recommendedMajor: 17,
      status: "ok",
      matchedJavaPath: null,
      matchedJavaVersion: null,
      message: "ok",
    },
    ...overrides,
  };
}

describe("normalizeMarketLoader", () => {
  it("normalizes supported loaders and forge-legacy", () => {
    assert.equal(normalizeMarketLoader("  Fabric "), "fabric");
    assert.equal(normalizeMarketLoader("NEOFORGE"), "neoforge");
    assert.equal(normalizeMarketLoader("forge-legacy"), "forge");
    assert.equal(normalizeMarketLoader("Quilt"), "quilt");
  });

  it("maps unknown, mixed, or empty loaders to all", () => {
    assert.equal(normalizeMarketLoader("mixed"), "all");
    assert.equal(normalizeMarketLoader("unknown"), "all");
    assert.equal(normalizeMarketLoader(""), "all");
  });
});

describe("buildInstallTargetOptions", () => {
  it("returns only library option when presets and versions are empty", () => {
    const opts = buildInstallTargetOptions([], []);
    assert.equal(opts.length, 1);
    assert.equal(opts[0].value, "library");
    assert.equal(opts[0].kind, "library");
    assert.equal(opts[0].loader, "all");
  });

  it("maps presets, isolated versions, non-isolated versions, and appends library last", () => {
    const opts = buildInstallTargetOptions(
      [
        makePreset({ id: "p-legacy", name: "老版整合", mcVersion: "1.12.2", loader: "forge-legacy" }),
        makePreset({ id: "p-empty", name: "通用", mcVersion: "", loader: "mixed" }),
      ],
      [
        makeVersion({ id: "iso", isIsolated: true }),
        makeVersion({
          id: "shared",
          isIsolated: false,
          addons: [{ kind: "optifine", version: "HD_U", installMode: "mod_jar", fileName: null }],
        }),
      ],
    );

    assert.equal(opts.length, 5);
    assert.equal(opts[0].value, "preset:p-legacy");
    assert.equal(opts[0].loader, "forge");
    assert.match(opts[0].label, /\(1\.12\.2\)/);

    assert.equal(opts[1].value, "preset:p-empty");
    assert.equal(opts[1].loader, "all");
    assert.equal(opts[1].label, "预设 · 通用");

    assert.equal(opts[2].value, "version:iso");
    assert.equal(opts[2].versionDir, "C:\\Games\\.minecraft\\versions\\1.20.1-Forge");
    assert.equal(opts[2].loader, "forge");

    assert.equal(opts[3].value, "version:shared");
    assert.equal(opts[3].versionDir, "C:\\Games\\.minecraft");
    assert.equal(opts[3].loader, "all");

    assert.equal(opts[4].value, "library");
  });
});
