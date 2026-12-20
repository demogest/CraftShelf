import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { InstallModpackResult, ManualModItem, PresetSummary } from "../../types/index.ts";
import {
  classifyModpackInstallResult,
  getManualModKey,
  isModpackCancelError,
  normalizeModFileName,
  reconcileManualModCompletion,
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

describe("reconcileManualModCompletion", () => {
  const manualMods: ManualModItem[] = [
    {
      name: "Mod A",
      fileName: "Mod-A-1.0.jar",
      projectId: 101,
      fileId: 201,
      downloadPageUrl: "https://example.com/a",
      reason: "restricted",
    },
    {
      name: "Mod B",
      fileName: "Mod B 2.0.jar",
      projectId: 102,
      fileId: 202,
      downloadPageUrl: "https://example.com/b",
      reason: "restricted",
    },
  ];

  it("normalizes paths, case, URL encoding, and .disabled suffix", () => {
    assert.equal(normalizeModFileName("C:\\Downloads\\Mod-A-1.0.jar.disabled"), "mod-a-1.0.jar");
    assert.equal(normalizeModFileName("/tmp/Mod%20B%202.0.jar"), "mod b 2.0.jar");
    assert.equal(normalizeModFileName("bad%E0%A4%A.jar"), "bad%e0%a4%a.jar");
  });

  it("matches only valid non-failed required mods and never exceeds manualRequiredMods.length", () => {
    const first = reconcileManualModCompletion(
      manualMods,
      new Set(),
      [
        "C:\\Downloads\\mod-a-1.0.jar",
        "C:\\Downloads\\extra-1.jar",
        "C:\\Downloads\\extra-2.jar",
      ],
      { addedCount: 3, reusedCount: 0, failedFiles: [] },
    );
    assert.equal(first.newlyMatchedCount, 1);
    assert.equal(first.matchedCount, 1);
    assert.equal(first.remainingCount, 1);
    assert.equal(first.unmatchedSuccessCount, 2);

    // Re-picking the same file does not double-count or complete Mod B.
    const dup = reconcileManualModCompletion(
      manualMods,
      first.nextCompletedKeys,
      ["C:\\Downloads\\Mod-A-1.0.jar"],
      { addedCount: 0, reusedCount: 1, failedFiles: [] },
    );
    assert.equal(dup.newlyMatchedCount, 0);
    assert.equal(dup.matchedCount, 1);
    assert.equal(dup.remainingCount, 1);

    // Completing Mod B clears remainingCount to 0.
    const second = reconcileManualModCompletion(
      manualMods,
      first.nextCompletedKeys,
      ["/Users/demo/Downloads/Mod%20B%202.0.jar.disabled"],
      { addedCount: 1, reusedCount: 0, failedFiles: [] },
    );
    assert.equal(second.newlyMatchedCount, 1);
    assert.equal(second.matchedCount, 2);
    assert.equal(second.remainingCount, 0);
    assert.equal(second.unmatchedSuccessCount, 0);
  });

  it("excludes failed files and respects backend success budget", () => {
    const failed = reconcileManualModCompletion(
      manualMods,
      new Set(),
      ["C:\\Downloads\\Mod-A-1.0.jar", "C:\\Downloads\\Mod B 2.0.jar"],
      {
        addedCount: 1,
        reusedCount: 0,
        failedFiles: ["Mod-A-1.0.jar (JAR 损坏)"],
      },
    );
    assert.equal(failed.newlyMatchedCount, 1);
    assert.equal(failed.nextCompletedKeys.has(getManualModKey(manualMods[0], 0)), false);
    assert.equal(failed.nextCompletedKeys.has(getManualModKey(manualMods[1], 1)), true);

    const zeroBudget = reconcileManualModCompletion(
      manualMods,
      new Set(),
      ["C:\\Downloads\\Mod-A-1.0.jar"],
      { addedCount: 0, reusedCount: 0, failedFiles: [] },
    );
    assert.equal(zeroBudget.matchedCount, 0);
    assert.equal(zeroBudget.remainingCount, 2);
  });

  it("matches valid duplicate-basename copy when another copy fails and handles parentheses in paths/reasons", () => {
    const dupFullPath = reconcileManualModCompletion(
      manualMods,
      new Set(),
      ["C:\\bad\\Mod-A-1.0.jar", "D:\\good\\Mod-A-1.0.jar"],
      {
        addedCount: 1,
        reusedCount: 0,
        failedFiles: ["C:\\bad\\Mod-A-1.0.jar (文件不存在)"],
      },
    );
    assert.equal(dupFullPath.newlyMatchedCount, 1);
    assert.equal(dupFullPath.nextCompletedKeys.has(getManualModKey(manualMods[0], 0)), true);
    assert.equal(dupFullPath.remainingCount, 1);

    const dupBaseOnly = reconcileManualModCompletion(
      manualMods,
      new Set(),
      ["C:\\bad\\Mod-A-1.0.jar", "D:\\good\\Mod-A-1.0.jar"],
      {
        addedCount: 1,
        reusedCount: 0,
        failedFiles: ["Mod-A-1.0.jar (JAR 损坏)"],
      },
    );
    assert.equal(dupBaseOnly.newlyMatchedCount, 1);
    assert.equal(dupBaseOnly.nextCompletedKeys.has(getManualModKey(manualMods[0], 0)), true);
    assert.equal(dupBaseOnly.unmatchedSuccessCount, 0);

    const parensInPath = reconcileManualModCompletion(
      manualMods,
      new Set(),
      [
        "C:\\Users\\Player (Home)\\Downloads\\Mod-A-1.0.jar",
        "D:\\Downloads\\Mod B 2.0.jar",
      ],
      {
        addedCount: 1,
        reusedCount: 0,
        failedFiles: ["C:\\Users\\Player (Home)\\Downloads\\Mod-A-1.0.jar (文件不存在)"],
      },
    );
    assert.equal(parensInPath.newlyMatchedCount, 1);
    assert.equal(parensInPath.nextCompletedKeys.has(getManualModKey(manualMods[0], 0)), false);
    assert.equal(parensInPath.nextCompletedKeys.has(getManualModKey(manualMods[1], 1)), true);

    const nestedReasonMods: ManualModItem[] = [
      {
        name: "Mod Copy",
        fileName: "Mod-A-1.0 (1).jar",
        projectId: 103,
        fileId: 203,
        downloadPageUrl: "https://example.com/copy",
        reason: "restricted",
      },
      manualMods[1],
    ];
    const nestedParens = reconcileManualModCompletion(
      nestedReasonMods,
      new Set(),
      ["C:\\Downloads\\Mod-A-1.0 (1).jar", "C:\\Downloads\\Mod B 2.0.jar"],
      {
        addedCount: 1,
        reusedCount: 0,
        failedFiles: ["Mod-A-1.0 (1).jar (IO error (os error 2))"],
      },
    );
    assert.equal(nestedParens.newlyMatchedCount, 1);
    assert.equal(nestedParens.nextCompletedKeys.has(getManualModKey(nestedReasonMods[0], 0)), false);
    assert.equal(nestedParens.nextCompletedKeys.has(getManualModKey(nestedReasonMods[1], 1)), true);
  });

  it("keeps risk confirmation active when failedFiles exist even if all manual mods match", () => {
    const allMatched = reconcileManualModCompletion(
      manualMods,
      new Set(),
      ["C:\\Downloads\\Mod-A-1.0.jar", "C:\\Downloads\\Mod B 2.0.jar"],
      { addedCount: 2, reusedCount: 0, failedFiles: [] },
    );
    assert.equal(allMatched.remainingCount, 0);

    const remainingWithInstallFailure = manualMods.filter(
      (m, idx) => !allMatched.nextCompletedKeys.has(getManualModKey(m, idx)),
    );
    const outcomeWithFailure = classifyModpackInstallResult(
      makeResult({
        manualRequiredMods: remainingWithInstallFailure,
        failedFiles: ["missing.jar"],
      }),
    );
    assert.equal(outcomeWithFailure.outcome, "partial_success");
    assert.equal(outcomeWithFailure.shouldOfferDirectLaunch, false);

    const outcomeClean = classifyModpackInstallResult(
      makeResult({
        manualRequiredMods: remainingWithInstallFailure,
        failedFiles: [],
      }),
    );
    assert.equal(outcomeClean.outcome, "success");
    assert.equal(outcomeClean.shouldOfferDirectLaunch, true);
  });
});
