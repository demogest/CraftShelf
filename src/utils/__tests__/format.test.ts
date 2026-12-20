import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { translate } from "../../i18n/index.ts";
import {
  formatAccountProvider,
  formatBytes,
  formatCount,
  formatDateTime,
  getAvatarGradient,
  getLoaderStyle,
  joinPath,
  normalizePathForCompare,
} from "../format.ts";

describe("formatAccountProvider", () => {
  const zh = (key: string) => translate("zh-CN", key);
  const en = (key: string) => translate("en-US", key);

  it("shows the authentication server only for external accounts", () => {
    const account = { accountType: "yggdrasil", authServerName: " LittleSkin " };
    assert.equal(formatAccountProvider(account, zh), "LittleSkin");
    assert.equal(formatAccountProvider({ ...account, accountType: "microsoft" }, en), "Microsoft");
    assert.equal(formatAccountProvider({ ...account, accountType: "offline" }, en), "Offline");
  });

  it("uses a localized external sign-in label for missing or blank server names", () => {
    for (const authServerName of [undefined, null, "", "   "]) {
      const account = { accountType: "yggdrasil", authServerName };
      assert.equal(formatAccountProvider(account, zh), "外置登录");
      assert.equal(formatAccountProvider(account, en), "External Auth");
    }
  });
});

describe("formatBytes", () => {
  it("formats zero, negative, and non-finite inputs as 0 B", () => {
    assert.equal(formatBytes(0), "0 B");
    assert.equal(formatBytes(-512), "0 B");
    assert.equal(formatBytes(Number.NaN), "0 B");
    assert.equal(formatBytes(Number.POSITIVE_INFINITY), "0 B");
  });

  it("formats B, KB, MB, and GB boundaries", () => {
    assert.equal(formatBytes(500), "500 B");
    assert.equal(formatBytes(1024), "1.0 KB");
    assert.equal(formatBytes(1024 * 120), "120 KB");
    assert.equal(formatBytes(1024 * 1024 * 2.5), "2.5 MB");
    assert.equal(formatBytes(1024 * 1024 * 1024 * 3), "3.0 GB");
  });
});

describe("formatCount", () => {
  it("formats counts across raw, K, and M thresholds", () => {
    assert.equal(formatCount(0), "0");
    assert.equal(formatCount(-1), "0");
    assert.equal(formatCount(Number.NaN), "0");
    assert.equal(formatCount(999), "999");
    assert.equal(formatCount(1000), "1.0K");
    assert.equal(formatCount(12_500), "12.5K");
    assert.equal(formatCount(1_250_000), "1.3M");
  });
});

describe("formatDateTime", () => {
  it("returns raw string for invalid date input", () => {
    assert.equal(formatDateTime("not-a-date"), "not-a-date");
  });

  it("formats valid ISO timestamp", () => {
    const out = formatDateTime("2026-06-15T08:30:00Z");
    assert.match(out, /2026/);
    assert.notEqual(out, "2026-06-15T08:30:00Z");
  });
});

describe("getLoaderStyle", () => {
  it("matches known loaders case-insensitively and falls back to unknown", () => {
    assert.equal(getLoaderStyle("Fabric").label, "Fabric");
    assert.equal(getLoaderStyle("NEOFORGE").label, "NeoForge");
    assert.equal(getLoaderStyle("forge-legacy").label, "Forge 1.12-");
    assert.equal(getLoaderStyle("something-else").label, "未知");
  });
});

describe("getAvatarGradient", () => {
  it("is deterministic for the same seed", () => {
    const first = getAvatarGradient("Steve");
    const second = getAvatarGradient("Steve");
    assert.equal(first, second);
    assert.match(first, /^from-/);
  });
});

describe("joinPath and normalizePathForCompare", () => {
  it("joins Windows paths with backslash and POSIX paths with slash", () => {
    assert.equal(joinPath("C:\\Games\\", "\\.minecraft\\", "mods"), "C:\\Games\\.minecraft\\mods");
    assert.equal(joinPath("/home/user/", "/.minecraft", "mods/"), "/home/user/.minecraft/mods");
    assert.equal(joinPath("C:\\Games", "", "mods"), "C:\\Games\\mods");
  });

  it("normalizes slashes, trailing separators, whitespace, and case", () => {
    assert.equal(
      normalizePathForCompare("  C:\\Games\\\\.minecraft\\mods\\  "),
      normalizePathForCompare("c:/games/.minecraft/mods"),
    );
  });

  it("strips Windows extended-length and UNC prefixes before comparing", () => {
    assert.equal(
      normalizePathForCompare("\\\\?\\C:\\Games\\.minecraft\\"),
      normalizePathForCompare("c:/games/.minecraft"),
    );
    assert.equal(
      normalizePathForCompare("//?/C:/Games/.minecraft/"),
      "c:/games/.minecraft",
    );
    assert.equal(
      normalizePathForCompare("\\\\?\\UNC\\Server\\Share\\.minecraft\\"),
      normalizePathForCompare("\\\\server\\share\\.minecraft"),
    );
    assert.equal(
      normalizePathForCompare("//?/unc/SERVER/Share/.minecraft/"),
      "//server/share/.minecraft",
    );
    assert.equal(normalizePathForCompare("///posix/path/"), "/posix/path");
  });
});
