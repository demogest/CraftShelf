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
  it("recognizes the v1.0.2 combined bump only with all five version files", () => {
    const commits = [{ subject: "fix(deps): upgrade ed25519-dalek and bump v1.0.2" }];
    const files = [
      "package.json", "package-lock.json", "src-tauri/Cargo.toml",
      "src-tauri/Cargo.lock", "src-tauri/tauri.conf.json",
    ];
    assert.equal(evaluateCommitsAndFiles(commits, files).shouldRelease, false);
    assert.equal(evaluateCommitsAndFiles(commits, ["src-tauri/Cargo.toml"]).shouldRelease, true);
    assert.equal(evaluateCommitsAndFiles(commits, [...files, "src/app.ts"]).shouldRelease, true);
  });

  it("keeps runtime changes eligible even when the subject looks like a release", () => {
    for (const subject of ["chore(release): adjust updater", "chore(release): bump version to v1.1.0"]) {
      const result = evaluateCommitsAndFiles([{ subject }], ["package.json", "src-tauri/src/lib.rs"]);
      assert.equal(result.shouldRelease, true, subject);
    }
  });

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
  it("recognizes a lightweight v* tag on a product commit but ignores ci-latest", () => {
    const dir = initTempRepo();
    try {
      const before = writeAndCommit(dir, { "package.json": '{"version":"1.1.0"}' }, "init");
      writeAndCommit(dir, { "src/app.ts": "change\n" }, "fix: correct updater");
      git(dir, ["tag", "ci-latest"]);
      assert.equal(runTriggerJson(dir, ["--before", before]).shouldRelease, true);

      git(dir, ["tag", "v1.1.0"]);
      const result = runTriggerJson(dir, ["--before", before]);
      assert.equal(result.shouldRelease, false);
      assert.equal(result.lastTag, "v1.1.0");
      assert.equal(result.ciVersion, "");
      assert.equal(result.seq, 0);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("does not reset the CI sequence for a bump that also changes runtime code", () => {
    const dir = initTempRepo();
    try {
      const before = writeAndCommit(dir, { "package.json": '{"version":"1.0.0"}' }, "init");
      git(dir, ["tag", "v1.0.0"]);
      writeAndCommit(dir, { "src/app.ts": "first\n" }, "feat: add app");
      writeAndCommit(
        dir,
        { "package.json": '{"version":"1.1.0"}', "src/app.ts": "second\n" },
        "chore(release): bump version to v1.1.0",
      );
      const result = runTriggerJson(dir, ["--before", before]);
      assert.equal(result.shouldRelease, true);
      assert.equal(result.seq, 2);
      assert.match(result.ciVersion, /^1\.1\.1-ci\.2\.g[0-9a-f]{7}$/);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("allows --force on an ordinary docs commit following a version-only release", () => {
    const dir = initTempRepo();
    try {
      const before = writeAndCommit(dir, { "package.json": '{"version":"1.0.0"}' }, "init");
      writeAndCommit(
        dir,
        {
          "package.json": '{"version":"1.1.0"}',
          "package-lock.json": "{}",
          "src-tauri/Cargo.toml": 'version = "1.1.0"',
          "src-tauri/Cargo.lock": 'version = "1.1.0"',
          "src-tauri/tauri.conf.json": '{"version":"1.1.0"}',
        },
        "chore(release): bump version to v1.1.0",
      );
      const bump = runTriggerJson(dir, ["--before", before]);
      assert.equal(bump.shouldRelease, false);
      assert.equal(bump.ciVersion, "");

      writeAndCommit(dir, { "README.md": "notes\n" }, "docs: add release notes");
      assert.equal(runTriggerJson(dir, ["--before", before]).shouldRelease, false);
      const forced = runTriggerJson(dir, ["--force"]);
      assert.equal(forced.shouldRelease, true);
      assert.equal(forced.seq, 1);
      assert.match(forced.ciVersion, /^1\.1\.1-ci\.1\.g[0-9a-f]{7}$/);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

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
