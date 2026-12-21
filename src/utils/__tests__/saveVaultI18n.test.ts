import assert from "node:assert/strict";
import test from "node:test";
import { saveVaultEn, saveVaultZh, tSaveVault, type SaveVaultKey } from "../../i18n/domains/saveVault.ts";

const keys = Object.keys(saveVaultZh) as SaveVaultKey[];

test("save vault messages have exactly the same non-empty keys in both languages", () => {
  assert.deepEqual([...keys].sort(), Object.keys(saveVaultEn).sort());
  for (const key of keys) {
    assert.ok(saveVaultZh[key].trim(), key);
    assert.ok(saveVaultEn[key].trim(), key);
  }
});

test("each save vault message uses the same placeholders with the same multiplicity", () => {
  const placeholders = (message: string) =>
    Array.from(message.matchAll(/\{\{([^{}]+)\}\}/g), (m) => m[1].trim()).sort();
  for (const key of keys) {
    assert.deepEqual(placeholders(saveVaultZh[key]), placeholders(saveVaultEn[key]), key);
  }
});

test("save vault interpolation preserves literal names and zero counts in both languages", () => {
  const params = { version: "MC $&", worlds: 0, backups: 3 };
  assert.equal(tSaveVault("zh-CN", "preserved", params),
    "已删除版本「MC $&」，独立备份库已保留 0 个世界和 3 个已有备份。");
  assert.equal(tSaveVault("en-US", "preserved", params),
    "Deleted “MC $&”. Saved to the vault: 0 worlds and 3 existing backups.");
  for (const locale of ["zh-CN", "en-US"] as const) {
    assert.match(tSaveVault(locale, "summary", { count: 0 }), /\{\{size\}\}/);
    assert.doesNotMatch(tSaveVault(locale, "summary", { count: 0, size: "0 B" }), /[{}]/);
  }
});
