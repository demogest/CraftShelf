import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { assetUpdatesEn, assetUpdatesZh, tAssetUpdates } from "../../i18n/domains/assetUpdates.ts";

function placeholders(message: string) {
  const pattern = /\{\{\s*([\w.-]+)\s*\}\}/g;
  assert.ok(message.trim());
  assert.doesNotMatch(message.replace(pattern, ""), /\{\{|\}\}/);
  return Array.from(message.matchAll(pattern), (match) => match[1]).sort();
}

describe("asset update translations", () => {
  it("has identical keys in both locales", () => {
    assert.deepEqual(Object.keys(assetUpdatesEn).sort(), Object.keys(assetUpdatesZh).sort());
  });

  it("has non-empty messages with matching placeholders, including repeated parameters", () => {
    for (const key of Object.keys(assetUpdatesZh) as (keyof typeof assetUpdatesZh)[]) {
      assert.deepEqual(placeholders(assetUpdatesEn[key]), placeholders(assetUpdatesZh[key]), key);
    }
  });

  it("interpolates all outcome counts including zero in both locales", () => {
    const counts = { updated: 2, skipped: 1, failed: 0 };
    assert.equal(tAssetUpdates("zh-CN", "outcomeSummary", counts), "已更新 2 项，跳过 1 项，失败 0 项");
    assert.equal(tAssetUpdates("en-US", "outcomeSummary", counts), "Updated 2 · Skipped 1 · Failed 0");
  });

  it("keeps backup filenames literal and leaves missing parameters visible", () => {
    const file = "$& {{file}}.zip";
    assert.equal(tAssetUpdates("zh-CN", "worldBackupCreated", { file }), "世界存档已备份至 $& {{file}}.zip");
    assert.equal(tAssetUpdates("en-US", "worldBackupCreated", { file }), "World backed up to $& {{file}}.zip");
    assert.equal(tAssetUpdates("en-US", "versionTransition", { current: "1.0", latest: null }), "1.0 → {{latest}}");
  });
});
