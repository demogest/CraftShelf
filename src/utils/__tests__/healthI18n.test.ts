import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { healthEn, healthIssueTitle, healthZh, tHealth } from "../../i18n/domains/health.ts";

function placeholders(message: string) {
  const pattern = /\{\{\s*([\w.-]+)\s*\}\}/g;
  assert.ok(message.trim());
  assert.doesNotMatch(message.replace(pattern, ""), /\{\{|\}\}/);
  return Array.from(message.matchAll(pattern), (match) => match[1]).sort();
}

describe("health check translations", () => {
  it("has identical keys in both locales", () => {
    assert.deepEqual(Object.keys(healthEn).sort(), Object.keys(healthZh).sort());
  });

  it("matches every placeholder, including repeated parameters", () => {
    for (const key of Object.keys(healthZh) as (keyof typeof healthZh)[]) {
      assert.deepEqual(placeholders(healthEn[key]), placeholders(healthZh[key]), key);
    }
  });

  it("interpolates all outcome counts including zero in both locales", () => {
    const counts = { applied: 2, skipped: 1, errors: 0 };
    assert.equal(tHealth("zh-CN", "outcome", counts), "已应用 2 项，跳过 1 项，错误 0 项");
    assert.equal(tHealth("en-US", "outcome", counts), "Applied 2 · Skipped 1 · Errors 0");
  });

  it("keeps user values literal and leaves missing parameters visible", () => {
    const version = "$& {{version}}";
    assert.equal(tHealth("en-US", "versionLabel", { version }), "Version · $& {{version}}");
    assert.equal(tHealth("zh-CN", "versionLabel", { version }), "版本 · $& {{version}}");
    assert.equal(tHealth("en-US", "versionLabel", { version: null }), "Version · {{version}}");
  });

  it("localizes known issue codes and preserves new backend titles", () => {
    assert.equal(healthIssueTitle("en-US", "mod_conflict", "fallback"), "Mod conflict");
    assert.equal(healthIssueTitle("zh-CN", "mod_conflict", "fallback"), "模组冲突");
    assert.equal(healthIssueTitle("en-US", "new_code", "Diagnostic title"), "Diagnostic title");
  });
});
