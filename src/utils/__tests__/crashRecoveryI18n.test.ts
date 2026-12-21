import assert from "node:assert/strict";
import { test } from "node:test";
import {
  crashRecoveryEn,
  crashRecoveryZh,
  tCrashRecovery,
  type CrashRecoveryKey,
} from "../../i18n/domains/crashRecovery.ts";

const keys = Object.keys(crashRecoveryZh) as CrashRecoveryKey[];

test("crash recovery dictionaries have identical keys and nonempty translations", () => {
  assert.deepEqual(Object.keys(crashRecoveryEn).sort(), [...keys].sort());
  for (const key of keys) {
    assert.ok(crashRecoveryZh[key].trim(), key);
    assert.ok(crashRecoveryEn[key].trim(), key);
  }
});

test("every crash recovery message uses the same placeholder names and counts", () => {
  const placeholders = (text: string) =>
    Array.from(text.matchAll(/\{\{([^{}]+)\}\}/g), ([, name]) => name.trim()).sort();
  for (const key of keys) {
    assert.deepEqual(placeholders(crashRecoveryEn[key]), placeholders(crashRecoveryZh[key]), key);
  }
});

test("crash recovery interpolates each locale, including zero and literal snapshot labels", () => {
  const params = { preset: "Fabric", label: "$& {{preset}}", count: 0, time: "10:15", error: "Oops" };
  for (const key of keys) {
    for (const [locale, messages] of [["zh-CN", crashRecoveryZh], ["en-US", crashRecoveryEn]] as const) {
      assert.equal(tCrashRecovery(locale, key), messages[key]);
      const rendered = tCrashRecovery(locale, key, { ...params, label: "Backup" });
      assert.doesNotMatch(rendered, /[{}]/, key);
    }
  }
  assert.equal(tCrashRecovery("zh-CN", "confirmPreset", params), "将预设「Fabric」回退至快照「$& {{preset}}」？");
  assert.equal(tCrashRecovery("en-US", "confirmPreset", params), "Roll back preset “Fabric” to snapshot “$& {{preset}}”?");
  assert.equal(tCrashRecovery("zh-CN", "more", params), "另有 0 项");
  assert.equal(tCrashRecovery("en-US", "more", params), "0 more");
  assert.equal(tCrashRecovery("en-US", "more", { count: null }), "{{count}} more");
});
