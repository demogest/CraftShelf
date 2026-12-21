import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { bisectEn, bisectZh, tBisect } from "../../i18n/domains/bisect.ts";

function placeholders(message: string) {
  const pattern = /\{\{\s*([\w.-]+)\s*\}\}/g;
  assert.ok(message.trim());
  assert.doesNotMatch(message.replace(pattern, ""), /\{\{|\}\}/);
  return Array.from(message.matchAll(pattern), (match) => match[1]).sort();
}

describe("mod conflict bisect translations", () => {
  it("has identical keys in both locales", () => {
    assert.deepEqual(Object.keys(bisectEn).sort(), Object.keys(bisectZh).sort());
  });

  it("has non-empty messages with matching placeholders, including repeated parameters", () => {
    for (const key of Object.keys(bisectZh) as (keyof typeof bisectZh)[]) {
      assert.deepEqual(placeholders(bisectEn[key]), placeholders(bisectZh[key]), key);
    }
  });

  it("interpolates step progress in both locales", () => {
    const progress = { step: 2, estimated: 5 };
    assert.equal(tBisect("zh-CN", "stepProgress", progress), "第 2 步，预计共 5 步");
    assert.equal(tBisect("en-US", "stepProgress", progress), "Step 2 of about 5");
  });

  it("interpolates localized verdicts and zero remaining suspects in both locales", () => {
    const counts = { step: 3, tested: 2, remaining: 0 };
    assert.equal(
      tBisect("zh-CN", "historyStep", { ...counts, verdict: tBisect("zh-CN", "verdictLabel.bad") }),
      "第 3 步 · 已重现 · 测试了 2 个模组 · 剩余 0 个待排查",
    );
    assert.equal(
      tBisect("en-US", "historyStep", { ...counts, verdict: tBisect("en-US", "verdictLabel.bad") }),
      "Step 3 · Reproduced · Tested: 2 · Remaining: 0",
    );
  });

  it("keeps values literal and leaves missing parameters visible", () => {
    const params = { step: "$& {{step}}", estimated: null };
    assert.equal(tBisect("zh-CN", "stepProgress", params), "第 $& {{step}} 步，预计共 {{estimated}} 步");
    assert.equal(tBisect("en-US", "stepProgress", params), "Step $& {{step}} of about {{estimated}}");
  });
});
