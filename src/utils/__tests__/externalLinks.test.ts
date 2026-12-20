import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { externalLinkSource, isSupportedExternalLink } from "../externalLinks.ts";

describe("externalLinks", () => {
  it("recognizes Modrinth URLs and protocol links", () => {
    assert.equal(externalLinkSource("modrinth://mod/sodium"), "Modrinth");
    assert.equal(externalLinkSource("https://modrinth.com/mod/sodium"), "Modrinth");
    assert.equal(externalLinkSource("https://www.modrinth.com/shader/bsl-shaders"), "Modrinth");
    assert.equal(externalLinkSource("https://cdn.modrinth.com/data/abc/file.jar"), "Modrinth");
    assert.equal(isSupportedExternalLink("MODRINTH://mod/lithium"), true);
  });

  it("recognizes CurseForge URLs and protocol links", () => {
    assert.equal(externalLinkSource("curseforge://install?addonId=238222&fileId=1"), "CurseForge");
    assert.equal(externalLinkSource("https://www.curseforge.com/minecraft/mc-mods/jei"), "CurseForge");
    assert.equal(externalLinkSource("https://legacy.curseforge.com/minecraft/mc-mods/jei"), "CurseForge");
    assert.equal(isSupportedExternalLink("http://curseforge.com/minecraft/mc-mods/create"), true);
  });

  it("trims surrounding whitespace, quotes, and angle brackets", () => {
    assert.equal(externalLinkSource('  "https://modrinth.com/mod/fabric-api"  '), "Modrinth");
    assert.equal(externalLinkSource("<https://www.curseforge.com/minecraft/mc-mods/jei>"), "CurseForge");
  });

  it("rejects empty strings, plain search terms, and spoofed/unrelated hosts", () => {
    assert.equal(externalLinkSource(""), null);
    assert.equal(externalLinkSource("sodium"), null);
    assert.equal(externalLinkSource("https://evil.example/modrinth.com/mod/sodium"), null);
    assert.equal(externalLinkSource("https://modrinth.com.evil.example/mod/sodium"), null);
    assert.equal(externalLinkSource("https://github.com/demogest/CraftShelf"), null);
    assert.equal(isSupportedExternalLink("ftp://modrinth.com/mod/sodium"), false);
  });
});
