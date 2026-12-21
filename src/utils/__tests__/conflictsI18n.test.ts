import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { conflictsEn, conflictsZh, issueBadge, tConflicts } from "../../i18n/domains/conflicts.ts";

const keys = Object.keys(conflictsZh) as Array<keyof typeof conflictsZh>;

function placeholders(template: string) {
  return Array.from(template.matchAll(/\{\{\s*([\w.-]+)\s*\}\}/g), (match) => match[1]).sort();
}

describe("conflict translations", () => {
  it("has exactly the same keys and nonempty messages in both locales", () => {
    assert.deepEqual(Object.keys(conflictsEn).sort(), [...keys].sort());
    for (const key of keys) {
      assert.ok(conflictsZh[key].trim(), key);
      assert.ok(conflictsEn[key].trim(), key);
      assert.equal(tConflicts("zh-CN", key), conflictsZh[key]);
      assert.equal(tConflicts("en-US", key), conflictsEn[key]);
    }
  });

  it("matches every placeholder name and occurrence count", () => {
    for (const key of keys) {
      const names = placeholders(conflictsZh[key]);
      assert.deepEqual(placeholders(conflictsEn[key]), names, key);
      const params = Object.fromEntries(names.map((name) => [name, "sample"]));
      for (const locale of ["zh-CN", "en-US"] as const) {
        assert.deepEqual(placeholders(tConflicts(locale, key, params)), [], key);
      }
    }
  });

  it("interpolates counts and literal mod names in both locales", () => {
    assert.equal(tConflicts("zh-CN", "presetIssues", { count: 0 }), "当前预设提示（0）");
    assert.equal(tConflicts("en-US", "presetIssues", { count: 0 }), "Preset issues (0)");
    const name = "Mod $& {{count}}";
    assert.equal(tConflicts("zh-CN", "installedMod", { name }), `${name}（已安装）`);
    assert.equal(tConflicts("en-US", "installedMod", { name }), `${name} (installed)`);
    assert.equal(tConflicts("en-US", "installedMod", {}), conflictsEn.installedMod);
    assert.equal(tConflicts("zh-CN", "installedMod", { name: null }), conflictsZh.installedMod);
  });

  it("assigns badge colors by category and falls back to severity for unknown kinds", () => {
    for (const kind of ["mod_conflict", "duplicate_mod_id", "version_conflict"] as const) {
      assert.deepEqual(issueBadge("en-US", { kind, severity: "warning" }), {
        label: conflictsEn[kind], danger: true,
      });
    }
    for (const kind of ["mod_discouraged", "loader_mismatch", "missing_dependency"] as const) {
      assert.deepEqual(issueBadge("zh-CN", { kind, severity: "error" }), {
        label: conflictsZh[kind], danger: false,
      });
    }
    assert.deepEqual(issueBadge("en-US", { kind: "unknown", severity: "error" }), {
      label: "Error", danger: true,
    });
  });
});
