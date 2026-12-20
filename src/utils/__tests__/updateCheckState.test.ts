import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  createCheckingState,
  deriveUpdateCheckStatus,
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
});
