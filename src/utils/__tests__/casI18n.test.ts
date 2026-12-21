import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { casEn, casZh, tCas, type CasKey } from "../../i18n/domains/cas.ts";

const keys = Object.keys(casZh) as CasKey[];
const placeholders = (value: string) =>
  Array.from(value.matchAll(/\{\{\s*([\w.-]+)\s*\}\}/g), (match) => match[1]).sort();

describe("CAS translations", () => {
  it("provides the same non-empty keys in both locales", () => {
    assert.ok(keys.length > 0);
    assert.deepEqual(Object.keys(casEn).sort(), [...keys].sort());
    for (const key of keys) {
      assert.ok(casZh[key].trim(), key);
      assert.ok(casEn[key].trim(), key);
    }
  });

  it("matches placeholder names and occurrences for every key", () => {
    for (const key of keys) {
      assert.deepEqual(placeholders(casEn[key]), placeholders(casZh[key]), key);
    }
  });

  it("interpolates every template in the selected locale", () => {
    for (const key of keys) {
      const params = Object.fromEntries(placeholders(casZh[key]).map((name) => [name, "[" + name + "]"]));
      for (const locale of ["zh-CN", "en-US"] as const) {
        const template = (locale === "zh-CN" ? casZh : casEn)[key];
        assert.equal(tCas(locale, key), template);
        const rendered = tCas(locale, key, params);
        assert.doesNotMatch(rendered, /[{}]/, key);
        for (const value of Object.values(params)) assert.ok(rendered.includes(value), key);
      }
    }
    const params = { count: 0, skipped: 2 };
    assert.equal(tCas("zh-CN", "quarantineResult", params), "已隔离 0 个文件，跳过 2 个正常文件。");
    assert.equal(tCas("en-US", "quarantineResult", params), "Files quarantined 0 · Healthy files skipped 2");
    assert.equal(tCas("en-US", "links", { count: null }), "Links {{count}}");
  });
});
