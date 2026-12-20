import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

import { evaluateCommitsAndFiles } from "../check-ci-release-trigger.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const SCRIPT_PATH = path.resolve(__dirname, "..", "check-ci-release-trigger.mjs");

function git(cwd, args) {
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

function initTempRepo() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "craftshelf-ci-trigger-"));
  git(dir, ["init", "-b", "master"]);
  git(dir, ["config", "user.name", "Test Bot"]);
  git(dir, ["config", "user.email", "test@example.com"]);
  git(dir, ["config", "commit.gpgsign", "false"]);
  git(dir, ["config", "tag.gpgsign", "false"]);
  return dir;
}

function writeAndCommit(dir, files, message) {
  for (const [rel, content] of Object.entries(files)) {
    const abs = path.join(dir, rel);
    fs.mkdirSync(path.dirname(abs), { recursive: true });
    fs.writeFileSync(abs, content, "utf8");
  }
  git(dir, ["add", "-A"]);
  git(dir, ["commit", "-m", message]);
  return git(dir, ["rev-parse", "HEAD"]);
}

function runTriggerJson(dir, args) {
  const stdout = execFileSync(process.execPath, [SCRIPT_PATH, ...args, "--json"], {
    cwd: dir,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  return JSON.parse(stdout);
}

describe("evaluateCommitsAndFiles", () => {
  it("skips when push range contains feature commits ending with a release bump commit", () => {
    const commits = [
      { fullHash: "7818988000", hash: "7818988", subject: "chore(release): bump version to v0.5.0" },
      { fullHash: "71c218d000", hash: "71c218d", subject: "feat(links): add link import" },
      { fullHash: "0d7e080000", hash: "0d7e080", subject: "fix(deps): support NeoForge provides" },
    ];
    const files = ["package.json", "src/App.tsx", "src-tauri/src/main.rs"];
    const result = evaluateCommitsAndFiles(commits, files);
    assert.equal(result.shouldRelease, false);
  });

  it("skips when only doc commits follow a release bump commit in the same push", () => {
    const commits = [
      { fullHash: "aaaaaaa000", hash: "aaaaaaa", subject: "docs: update changelog note" },
      { fullHash: "7818988000", hash: "7818988", subject: "chore(release): bump version to v0.5.0" },
      { fullHash: "71c218d000", hash: "71c218d", subject: "feat(links): add link import" },
    ];
    const files = ["README.md"];
    const result = evaluateCommitsAndFiles(commits, files);
    assert.equal(result.shouldRelease, false);
  });

  it("triggers when a product commit follows a release bump commit in the same push", () => {
    const commits = [
      { fullHash: "da550b2000", hash: "da550b2", subject: "fix(mods): fix multiloader badge" },
      { fullHash: "7b60f3c000", hash: "7b60f3c", subject: "chore(release): bump version to v1.0.0" },
      { fullHash: "8839001000", hash: "8839001", subject: "fix(export): earlier fix" },
    ];
    const files = ["src/components/ModList.tsx"];
    const result = evaluateCommitsAndFiles(commits, files);
    assert.equal(result.shouldRelease, true);
  });
});

describe("check-ci-release-trigger CLI git integration", () => {
  it("skips CI release and does not fall back to total commit count when HEAD is tagged v0.5.0", () => {
    const dir = initTempRepo();
    try {
      const c1 = writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.4.0" }), "src/app.ts": "v1\n" },
        "chore(release): bump version to v0.4.0",
      );
      git(dir, ["tag", "-a", "v0.4.0", "-m", "Release v0.4.0"]);

      writeAndCommit(dir, { "src/app.ts": "v2\n" }, "feat(links): add protocol import");
      writeAndCommit(dir, { "src/app.ts": "v3\n" }, "fix(deps): handle multiloader");
      writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.5.0" }) },
        "chore(release): bump version to v0.5.0",
      );
      git(dir, ["tag", "-a", "v0.5.0", "-m", "Release v0.5.0"]);

      const res = runTriggerJson(dir, ["--before", c1, "--after", "HEAD"]);
      assert.equal(res.shouldRelease, false);
      assert.equal(res.seq, 0);
      assert.equal(res.ciVersion, "");

      // Even with --force on an exact stable tag, must not publish a duplicate CI build
      const forced = runTriggerJson(dir, ["--after", "HEAD", "--force"]);
      assert.equal(forced.shouldRelease, false);
      assert.equal(forced.seq, 0);
      assert.equal(forced.ciVersion, "");
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("skips CI release when branch push arrives before stable tag is pushed", () => {
    const dir = initTempRepo();
    try {
      const c1 = writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.4.0" }), "src/app.ts": "v1\n" },
        "chore(release): bump version to v0.4.0",
      );
      git(dir, ["tag", "-a", "v0.4.0", "-m", "Release v0.4.0"]);

      writeAndCommit(dir, { "src/app.ts": "v2\n" }, "feat(links): add protocol import");
      writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.5.0" }) },
        "chore(release): bump version to v0.5.0",
      );
      // Intentionally NO v0.5.0 tag yet (simulates git push origin master before git push origin v0.5.0)

      const res = runTriggerJson(dir, ["--before", c1, "--after", "HEAD"]);
      assert.equal(res.shouldRelease, false);
      assert.equal(res.seq, 0);
      assert.equal(res.ciVersion, "");
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("computes seq=1 for first product commit after release bump even before tag arrives", () => {
    const dir = initTempRepo();
    try {
      const c1 = writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.4.0" }), "src/app.ts": "v1\n" },
        "chore(release): bump version to v0.4.0",
      );
      git(dir, ["tag", "-a", "v0.4.0", "-m", "Release v0.4.0"]);

      writeAndCommit(dir, { "src/app.ts": "v2\n" }, "feat(links): add protocol import");
      writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.5.0" }) },
        "chore(release): bump version to v0.5.0",
      );
      const fixSha = writeAndCommit(dir, { "src/app.ts": "v3\n" }, "fix(mods): fix post-release bug");
      const shortSha = fixSha.slice(0, 7);

      const res = runTriggerJson(dir, ["--before", c1, "--after", "HEAD"]);
      assert.equal(res.shouldRelease, true);
      assert.equal(res.seq, 1);
      assert.equal(res.ciVersion, `0.5.1-ci.1.g${shortSha}`);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("skips CI release when only doc changes follow a tagged stable release in a multi-commit push", () => {
    const dir = initTempRepo();
    try {
      const c1 = writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.4.0" }), "src/app.ts": "v1\n" },
        "chore(release): bump version to v0.4.0",
      );
      git(dir, ["tag", "-a", "v0.4.0", "-m", "Release v0.4.0"]);

      writeAndCommit(dir, { "src/app.ts": "v2\n" }, "feat(links): add protocol import");
      writeAndCommit(
        dir,
        { "package.json": JSON.stringify({ version: "0.5.0" }) },
        "chore(release): bump version to v0.5.0",
      );
      git(dir, ["tag", "-a", "v0.5.0", "-m", "Release v0.5.0"]);
      writeAndCommit(dir, { "README.md": "# docs\n" }, "docs: update README");

      const res = runTriggerJson(dir, ["--before", c1, "--after", "HEAD"]);
      assert.equal(res.shouldRelease, false);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
