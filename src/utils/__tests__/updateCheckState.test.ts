import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  createCheckingState,
  deriveUpdateCheckStatus,
  describeUpdateCheckStage,
  isCancelledUpdateCheckError,
  mergeRetryPresetUpdateReport,
  normalizeUpdateCheckError,
  resolveUpdateCheckError,
  resolveUpdateCheckSuccess,
} from "../updateCheckState.ts";

describe("updateCheckState", () => {
  it("starts in checking state with empty updates and no error", () => {
    const state = createCheckingState<{ id: string }>();
    assert.equal(state.status, "checking");
    assert.deepEqual(state.updates, []);
    assert.equal(state.error, null);
  });

  it("resolves empty update list to up_to_date when no error occurred", () => {
    const state = resolveUpdateCheckSuccess([]);
    assert.equal(state.status, "up_to_date");
    assert.deepEqual(state.updates, []);
    assert.equal(state.error, null);
  });

  it("resolves non-empty update list to has_updates and clones input array", () => {
    const input = [{ id: "sodium" }, { id: "iris" }];
    const state = resolveUpdateCheckSuccess(input);
    assert.equal(state.status, "has_updates");
    assert.equal(state.updates.length, 2);
    assert.equal(state.error, null);
    input.push({ id: "lithium" });
    assert.equal(state.updates.length, 2);
  });

  it("never falls into up_to_date when check fails", () => {
    const state = resolveUpdateCheckError(new Error("Modrinth API 超时"));
    assert.equal(state.status, "error");
    assert.notEqual(state.status, "up_to_date");
    assert.deepEqual(state.updates, []);
    assert.equal(state.error, "Modrinth API 超时");
  });

  it("normalizes empty, null, undefined, and whitespace errors to a readable fallback", () => {
    const fallback = normalizeUpdateCheckError(null);
    assert.ok(fallback.length > 0);
    assert.equal(normalizeUpdateCheckError(undefined), fallback);
    assert.equal(normalizeUpdateCheckError("   "), fallback);
    assert.equal(normalizeUpdateCheckError(new Error("  ")), fallback);
    assert.equal(normalizeUpdateCheckError("DNS error"), "DNS error");
  });

  it("derives status prioritizing checking > error > has_updates > up_to_date", () => {
    assert.equal(deriveUpdateCheckStatus(true, "boom", []), "checking");
    assert.equal(deriveUpdateCheckStatus(false, "boom", []), "error");
    assert.equal(deriveUpdateCheckStatus(false, "boom", [{ id: 1 }]), "error");
    assert.equal(deriveUpdateCheckStatus(false, "   ", []), "up_to_date");
    assert.equal(deriveUpdateCheckStatus(false, null, []), "up_to_date");
    assert.equal(deriveUpdateCheckStatus(false, null, [{ id: 1 }]), "has_updates");
  });

  it("detects cancelled update check errors from string or structured DTO", () => {
    assert.equal(isCancelledUpdateCheckError({ code: "CANCELLED", message: "任务已取消" }), true);
    assert.equal(isCancelledUpdateCheckError("任务已取消"), true);
    assert.equal(isCancelledUpdateCheckError(new Error("Modrinth 连接失败")), false);
  });

  it("maps backend check stages into ordered 3-step progress phases", () => {
    assert.equal(describeUpdateCheckStage("hash").step, 1);
    assert.equal(describeUpdateCheckStage("modrinth").step, 2);
    assert.equal(describeUpdateCheckStage("curseforge-fingerprint").step, 3);
    assert.equal(describeUpdateCheckStage("curseforge-index").step, 3);
    assert.equal(describeUpdateCheckStage("curseforge-files").step, 3);
    assert.equal(describeUpdateCheckStage("curseforge").step, 3);
  });

  it("merges targeted retry results cleanly into previous report", () => {
    const previous = {
      updates: [
        {
          modHash: "h1",
          source: "modrinth" as const,
          projectId: "p1",
          versionId: "v2",
          channel: "release" as const,
          modName: "Mod 1",
          currentVersion: "1.0",
          latestVersion: "2.0",
          latestFileName: "mod1-2.0.jar",
          fileSize: 100,
          changelogPreview: null,
        },
      ],
      skippedMods: ["mod2.jar · Modrinth 查询失败，且 CurseForge 未命中", "local.jar · 未能匹配平台文件"],
      warnings: ["Modrinth 查询失败（1 项）：请求超时"],
      failedModHashes: ["h2"],
      checkedCount: 1,
      modrinthChecked: 3,
      curseforgeChecked: 2,
    };
    const retry = {
      updates: [
        {
          modHash: "h2",
          source: "modrinth" as const,
          projectId: "p2",
          versionId: "v3",
          channel: "release" as const,
          modName: "Mod 2",
          currentVersion: "1.0",
          latestVersion: "1.5",
          latestFileName: "mod2-1.5.jar",
          fileSize: 200,
          changelogPreview: null,
        },
      ],
      skippedMods: [],
      warnings: [],
      failedModHashes: [],
      checkedCount: 1,
      modrinthChecked: 1,
      curseforgeChecked: 0,
    };

    const merged = mergeRetryPresetUpdateReport(previous, retry, ["h2"], ["mod2.jar"]);
    assert.equal(merged.updates.length, 2);
    assert.deepEqual(merged.failedModHashes, []);
    assert.deepEqual(merged.warnings, []);
    assert.deepEqual(merged.skippedMods, ["local.jar · 未能匹配平台文件"]);
    assert.equal(merged.checkedCount, 2);
  });
});
