import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { InstallModpackResult, PresetSummary } from "../../types/index.ts";
import {
  classifyModpackInstallResult,
  isModpackCancelError,
} from "../modpackOutcome.ts";

function makePreset(overrides: Partial<PresetSummary> = {}): PresetSummary {
  return {
    id: "preset-1",
    name: "测试预设",
    description: "",
    mcVersion: "1.21.1",
    loader: "fabric",
    accentColor: "#10B981",
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    totalMods: 10,
    enabledMods: 10,
    totalSize: 1024,
    ...overrides,
  };
}

function makeResult(overrides: Partial<InstallModpackResult> = {}): InstallModpackResult {
  return {
    mode: "deploy_version",
    format: "mrpack",
    versionId: "MyPack-1.21.1",
    rootPath: "C:\\Games\\.minecraft",
    versionDir: "C:\\Games\\.minecraft\\versions\\MyPack-1.21.1",
    modsDir: "C:\\Games\\.minecraft\\versions\\MyPack-1.21.1\\mods",
    preset: makePreset(),
    bundledModsInstalled: 2,
    reusedFromLibrary: 3,
    downloadedMods: 5,
    overridesExtracted: 4,
    manualRequiredMods: [],
    failedFiles: [],
    notes: [],
    javaCompat: null,
    elapsedMs: 1200,
    ...overrides,
  };
}

describe("isModpackCancelError", () => {
  it("detects Chinese and English cancellation errors", () => {
    assert.equal(isModpackCancelError(new Error("用户已取消安装")), true);
    assert.equal(isModpackCancelError("Install cancelled by user"), true);
    assert.equal(isModpackCancelError("Operation aborted"), true);
  });

  it("returns false for unrelated or empty errors", () => {
    assert.equal(isModpackCancelError(new Error("network timeout")), false);
    assert.equal(isModpackCancelError(""), false);
    assert.equal(isModpackCancelError(null), false);
    assert.equal(isModpackCancelError(undefined), false);
  });
});

describe("classifyModpackInstallResult", () => {
  it("classifies clean deploy_version result as success", () => {
    const summary = classifyModpackInstallResult(makeResult());
    assert.equal(summary.outcome, "success");
    assert.equal(summary.toastType, "success");
    assert.equal(summary.requiresUserReview, false);
    assert.equal(summary.shouldOfferDirectLaunch, true);
    assert.equal(summary.failedCount, 0);
    assert.equal(summary.manualRequiredCount, 0);
    assert.match(summary.title, /MyPack-1\.21\.1/);
  });

  it("classifies clean preset_only result as success", () => {
    const summary = classifyModpackInstallResult(
      makeResult({
        mode: "preset_only",
        versionId: null,
        rootPath: null,
        versionDir: null,
        modsDir: null,
      }),
    );
    assert.equal(summary.outcome, "success");
    assert.equal(summary.toastType, "success");
    assert.equal(summary.shouldOfferDirectLaunch, true);
    assert.match(summary.toastMessage, /测试预设/);
  });

  it("classifies manual_required mods without failed files and never emits success toast", () => {
    const summary = classifyModpackInstallResult(
      makeResult({
        manualRequiredMods: [
          {
            name: "Restricted Mod",
            fileName: "restricted.jar",
            projectId: 123,
            fileId: 456,
            downloadPageUrl: "https://www.curseforge.com/minecraft/mc-mods/test",
            reason: "作者禁止第三方下载",
          },
        ],
      }),
    );
    assert.equal(summary.outcome, "manual_required");
    assert.notEqual(summary.toastType, "success");
    assert.equal(summary.requiresUserReview, true);
    assert.equal(summary.shouldOfferDirectLaunch, false);
    assert.equal(summary.manualRequiredCount, 1);
    assert.equal(summary.failedCount, 0);
  });

  it("classifies failed files alongside installed content as partial_success", () => {
    const summary = classifyModpackInstallResult(
      makeResult({
        failedFiles: ["foo-1.0.jar", "bar-2.0.jar"],
      }),
    );
    assert.equal(summary.outcome, "partial_success");
    assert.notEqual(summary.toastType, "success");
    assert.equal(summary.requiresUserReview, true);
    assert.equal(summary.shouldOfferDirectLaunch, false);
    assert.equal(summary.failedCount, 2);
    assert.match(summary.description, /2 个文件/);
  });

  it("classifies both failedFiles and manualRequiredMods as partial_success mentioning both", () => {
    const summary = classifyModpackInstallResult(
      makeResult({
        failedFiles: ["broken.jar"],
        manualRequiredMods: [
          {
            name: "Manual Mod",
            fileName: "manual.jar",
            projectId: 1,
            fileId: 2,
            downloadPageUrl: "https://www.curseforge.com/minecraft/mc-mods/manual",
            reason: "restricted",
          },
        ],
      }),
    );
    assert.equal(summary.outcome, "partial_success");
    assert.notEqual(summary.toastType, "success");
    assert.equal(summary.shouldOfferDirectLaunch, false);
    assert.equal(summary.failedCount, 1);
    assert.equal(summary.manualRequiredCount, 1);
    assert.match(summary.description, /1 个文件/);
    assert.match(summary.description, /1 个受限模组/);
  });

  it("classifies result with only failures and nothing installed as failed", () => {
    const summary = classifyModpackInstallResult(
      makeResult({
        versionId: null,
        rootPath: null,
        versionDir: null,
        modsDir: null,
        preset: null,
        bundledModsInstalled: 0,
        reusedFromLibrary: 0,
        downloadedMods: 0,
        overridesExtracted: 0,
        failedFiles: ["only-file.jar"],
      }),
    );
    assert.equal(summary.outcome, "failed");
    assert.equal(summary.toastType, "error");
    assert.equal(summary.requiresUserReview, true);
    assert.equal(summary.shouldOfferDirectLaunch, false);
  });

  it("classifies real Rust deploy_version and preset_only payloads as failed when zero files were installed", () => {
    const deployFailure = classifyModpackInstallResult(
      makeResult({
        mode: "deploy_version",
        versionId: "BrokenPack-1.21.1",
        preset: makePreset({ name: "BrokenPack", totalMods: 0, enabledMods: 0, totalSize: 0 }),
        bundledModsInstalled: 0,
        reusedFromLibrary: 0,
        downloadedMods: 0,
        overridesExtracted: 0,
        failedFiles: ["a.jar", "b.jar"],
      }),
    );
    assert.equal(deployFailure.outcome, "failed");
    assert.equal(deployFailure.toastType, "error");
    assert.equal(deployFailure.shouldOfferDirectLaunch, false);
    assert.equal(deployFailure.failedCount, 2);

    const presetFailure = classifyModpackInstallResult(
      makeResult({
        mode: "preset_only",
        versionId: null,
        rootPath: null,
        versionDir: null,
        modsDir: null,
        preset: makePreset({ name: "EmptyPreset", totalMods: 0, enabledMods: 0, totalSize: 0 }),
        bundledModsInstalled: 0,
        reusedFromLibrary: 0,
        downloadedMods: 0,
        overridesExtracted: 0,
        failedFiles: ["only.jar"],
        manualRequiredMods: [
          {
            name: "Restricted",
            fileName: "restricted.jar",
            projectId: 10,
            fileId: 20,
            downloadPageUrl: "https://www.curseforge.com/minecraft/mc-mods/restricted",
            reason: "restricted",
          },
        ],
      }),
    );
    assert.equal(presetFailure.outcome, "failed");
    assert.equal(presetFailure.toastType, "error");
    assert.equal(presetFailure.manualRequiredCount, 1);
    assert.match(presetFailure.description, /1 个自动下载文件失败/);
    assert.match(presetFailure.description, /1 个受限模组/);
  });

  it("classifies cancelled error as cancelled", () => {
    const summary = classifyModpackInstallResult(null, "已取消整合包部署");
    assert.equal(summary.outcome, "cancelled");
    assert.equal(summary.toastType, "info");
    assert.equal(summary.requiresUserReview, false);
    assert.equal(summary.shouldOfferDirectLaunch, false);
  });

  it("classifies non-cancel error or null result as failed", () => {
    const errSummary = classifyModpackInstallResult(null, new Error("HTTP 502 Bad Gateway"));
    assert.equal(errSummary.outcome, "failed");
    assert.equal(errSummary.toastType, "error");
    assert.match(errSummary.description, /HTTP 502/);

    const nullSummary = classifyModpackInstallResult(null);
    assert.equal(nullSummary.outcome, "failed");
    assert.equal(nullSummary.toastType, "error");
  });
});
