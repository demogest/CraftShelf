import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

import {
  buildChangelogSections,
  classifyCommit,
  renderMarkdown,
} from "../generate-changelog.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const SCRIPT_PATH = path.resolve(__dirname, "..", "generate-changelog.mjs");

function git(cwd, args) {
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

function initTempRepo() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "craftshelf-changelog-"));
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

async function startMockGitHubApi(handler) {
  const requests = [];
  const server = http.createServer((req, res) => {
    requests.push({
      method: req.method,
      url: req.url,
      authorization: req.headers.authorization || "",
    });
    handler(req, res);
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  return {
    baseUrl: `http://127.0.0.1:${port}`,
    requests,
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}

async function runChangelogCli(dir, args, envExtra = {}) {
  const jsonPath = path.join(dir, ".tmp-changelog.json");
  const mdPath = path.join(dir, ".tmp-release-notes.md");
  const { stdout } = await execFileAsync(
    process.execPath,
    [SCRIPT_PATH, ...args, "--json-out", jsonPath, "--md-out", mdPath],
    {
      cwd: dir,
      encoding: "utf8",
      env: {
        ...process.env,
        GH_TOKEN: "",
        GITHUB_TOKEN: "",
        GITHUB_REPOSITORY: "",
        CRAFTSHELF_UPDATER_REPO: "",
        GITHUB_API_URL: "",
        ...envExtra,
      },
    },
  );
  return {
    stdout,
    json: JSON.parse(fs.readFileSync(jsonPath, "utf8")),
    md: fs.readFileSync(mdPath, "utf8"),
  };
}

describe("classifyCommit & buildChangelogSections (user-facing filter)", () => {
  it("keeps user-facing conventional commits", () => {
    assert.deepEqual(classifyCommit("feat(phase7): add save vault", ""), {
      kind: "feat",
      scope: "phase7",
      summary: "add save vault",
    });
    assert.deepEqual(classifyCommit("fix(downloads): add mirror router", ""), {
      kind: "fix",
      scope: "downloads",
      summary: "add mirror router",
    });
    assert.deepEqual(classifyCommit("fix(deps): upgrade ed25519-dalek to v3", ""), {
      kind: "fix",
      scope: "deps",
      summary: "upgrade ed25519-dalek to v3",
    });
    assert.deepEqual(classifyCommit("perf(ui): virtualize mod list", ""), {
      kind: "perf",
      scope: "ui",
      summary: "virtualize mod list",
    });
    assert.deepEqual(classifyCommit("refactor(core): split db migrations", ""), {
      kind: "refactor",
      scope: "core",
      summary: "split db migrations",
    });
    assert.deepEqual(classifyCommit("revert(mods): restore previous loader matching", ""), {
      kind: "fix",
      scope: "mods",
      summary: "restore previous loader matching",
    });
  });

  it("filters out non-user-facing commit types (ci, chore, docs, style, test, build, merge)", () => {
    const ignoredSubjects = [
      "ci(security): add vulnerability scanning workflow",
      "chore(release): bump version to v1.2.2",
      "chore(deps): bump vitest",
      "docs: sync README and configuration guide",
      "style(rust): apply cargo fmt",
      "test(updater): add signature test",
      "build(nsis): adjust installer compression",
      "merge: integrate roadmap Phase 0-4 into master",
    ];
    for (const subject of ignoredSubjects) {
      assert.equal(classifyCommit(subject, ""), null, `expected ignored: ${subject}`);
    }
  });

  it("filters out user-facing types when all scopes are internal (ci, tests, docs, build, release, workflow)", () => {
    const internalScoped = [
      "fix(tests): canonicalize mock Java path in health_check for Windows 8.3 temp dirs",
      "perf(ci): switch release profile to ThinLTO and parallelize CI jobs",
      "refactor(ci,build): deduplicate packaging scripts",
      "fix(docs): fix broken anchor in README",
      "feat(workflow): add manual dispatch input",
      "fix(release): quote version tag",
    ];
    for (const subject of internalScoped) {
      assert.equal(classifyCommit(subject, ""), null, `expected ignored: ${subject}`);
    }
  });

  it("keeps multi-scope commits when at least one scope is user-facing", () => {
    assert.deepEqual(classifyCommit("fix(platform,ci): fix Linux keyring readback", ""), {
      kind: "fix",
      scope: "platform,ci",
      summary: "fix Linux keyring readback",
    });
    assert.deepEqual(classifyCommit("fix(export,i18n): localize export toast", ""), {
      kind: "fix",
      scope: "export,i18n",
      summary: "localize export toast",
    });
  });

  it("always keeps breaking changes even for chore/ci types or internal scopes", () => {
    assert.deepEqual(classifyCommit("chore(ci)!: drop Windows 7 support", ""), {
      kind: "breaking",
      scope: "ci",
      summary: "drop Windows 7 support",
    });
    assert.deepEqual(
      classifyCommit("build(core): switch config schema", "BREAKING CHANGE: old config removed"),
      {
        kind: "breaking",
        scope: "core",
        summary: "switch config schema",
      },
    );
  });

  it("builds only user-facing sections without maintenance/chore noise", () => {
    const commits = [
      { fullHash: "11111110", hash: "1111111", subject: "chore(release): bump version to v1.2.2", body: "" },
      { fullHash: "22222220", hash: "2222222", subject: "fix(tests): fix windows 8.3 path", body: "" },
      { fullHash: "33333330", hash: "3333333", subject: "style(rust): cargo fmt", body: "" },
      { fullHash: "44444440", hash: "4444444", subject: "feat(phase7): add health check and save vault", body: "" },
      { fullHash: "55555550", hash: "5555555", subject: "ci(security): add cargo-audit", body: "" },
      { fullHash: "66666660", hash: "6666666", subject: "fix(downloads): add multi-mirror router", body: "" },
      { fullHash: "77777770", hash: "7777777", subject: "perf(ci): switch to ThinLTO", body: "" },
    ];
    const sections = buildChangelogSections(commits);
    assert.deepEqual(
      sections.map((s) => ({ kind: s.kind, count: s.items.length })),
      [
        { kind: "feat", count: 1 },
        { kind: "fix", count: 1 },
      ],
    );
    assert.equal(sections[0].items[0].summary, "add health check and save vault");
    assert.equal(sections[1].items[0].summary, "add multi-mirror router");
  });

  it("renders empty user-facing message while keeping compare link when all commits are filtered", () => {
    const md = renderMarkdown("1.2.2", "v1.1.0", "HEAD", "demogest/CraftShelf", [], false);
    assert.match(md, /compare\/v1\.1\.0\.\.\.v1\.2\.2/);
    assert.match(md, /本次发布暂无/);
  });
});

describe("generate-changelog CLI GitHub Release baseline integration", () => {
  it("uses the last published stable GitHub Release instead of intermediate failed v* tags", async () => {
    const dir = initTempRepo();
    const api = await startMockGitHubApi((req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify([
          { tag_name: "ci-latest", draft: false, prerelease: true, published_at: "2026-12-21T10:00:00Z" },
          { tag_name: "v1.2.1", draft: true, prerelease: false, published_at: null },
          { tag_name: "v1.2.0-beta.1", draft: false, prerelease: true, published_at: "2026-12-20T10:00:00Z" },
          { tag_name: "v1.1.0", draft: false, prerelease: false, published_at: "2026-12-10T10:00:00Z" },
          { tag_name: "v1.0.0", draft: false, prerelease: false, published_at: "2026-12-01T10:00:00Z" },
        ]),
      );
    });

    try {
      writeAndCommit(dir, { "package.json": '{"version":"1.0.0"}' }, "feat: initial release");
      git(dir, ["tag", "-a", "v1.0.0", "-m", "v1.0.0"]);

      writeAndCommit(dir, { "package.json": '{"version":"1.1.0"}' }, "feat: add task center");
      git(dir, ["tag", "-a", "v1.1.0", "-m", "v1.1.0"]);

      // Commits after v1.1.0, followed by failed v1.2.0 and v1.2.1 tags
      writeAndCommit(dir, { "src/a.ts": "1\n" }, "perf(ci): switch release profile to ThinLTO");
      writeAndCommit(dir, { "src/b.ts": "1\n" }, "fix(downloads): add multi-mirror reachability router");
      writeAndCommit(dir, { "src/c.ts": "1\n" }, "ci(security): add vulnerability scanning");
      writeAndCommit(dir, { "src/d.ts": "1\n" }, "feat(phase7): add health check and save vault");
      writeAndCommit(dir, { "package.json": '{"version":"1.2.0"}' }, "chore(release): bump version to v1.2.0");
      git(dir, ["tag", "-a", "v1.2.0", "-m", "v1.2.0"]);

      writeAndCommit(dir, { "src/e.ts": "1\n" }, "style(rust): format log");
      writeAndCommit(dir, { "package.json": '{"version":"1.2.1"}' }, "chore(release): bump version to v1.2.1");
      git(dir, ["tag", "-a", "v1.2.1", "-m", "v1.2.1"]);

      writeAndCommit(dir, { "src/f.ts": "1\n" }, "fix(tests): canonicalize mock Java path");
      writeAndCommit(dir, { "package.json": '{"version":"1.2.2"}' }, "chore(release): bump version to v1.2.2");
      git(dir, ["tag", "-a", "v1.2.2", "-m", "v1.2.2"]);

      const { json, md } = await runChangelogCli(
        dir,
        ["--version", "1.2.2", "--to", "HEAD", "--repo", "demogest/CraftShelf", "--api-base", api.baseUrl],
        { GH_TOKEN: "test-token-123" },
      );

      assert.equal(json.fromTag, "v1.1.0");
      assert.equal(json.fromSource, "github-release");
      assert.deepEqual(
        json.changelogSections.map((s) => ({ kind: s.kind, summaries: s.items.map((i) => i.summary) })),
        [
          { kind: "feat", summaries: ["add health check and save vault"] },
          { kind: "fix", summaries: ["add multi-mirror reachability router"] },
        ],
      );
      assert.match(md, /compare\/v1\.1\.0\.\.\.v1\.2\.2/);
      assert.doesNotMatch(md, /ThinLTO|vulnerability scanning|format log|canonicalize mock Java|bump version/);
      assert.equal(api.requests.length, 1);
      assert.equal(api.requests[0].authorization, "Bearer test-token-123");
    } finally {
      await api.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("excludes current release tag when re-running on an already-published tag", async () => {
    const dir = initTempRepo();
    const api = await startMockGitHubApi((_req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify([
          { tag_name: "v1.2.2", draft: false, prerelease: false, published_at: "2026-12-22T00:00:00Z" },
          { tag_name: "v1.1.0", draft: false, prerelease: false, published_at: "2026-12-10T00:00:00Z" },
        ]),
      );
    });

    try {
      writeAndCommit(dir, { "package.json": '{"version":"1.1.0"}' }, "feat: v1.1.0");
      git(dir, ["tag", "v1.1.0"]);
      writeAndCommit(dir, { "src/a.ts": "1\n" }, "feat(ui): add dark theme");
      writeAndCommit(dir, { "package.json": '{"version":"1.2.2"}' }, "chore(release): bump version to v1.2.2");
      git(dir, ["tag", "v1.2.2"]);

      const { json } = await runChangelogCli(dir, [
        "--version",
        "1.2.2",
        "--to",
        "HEAD",
        "--repo",
        "demogest/CraftShelf",
        "--api-base",
        api.baseUrl,
      ]);

      assert.equal(json.fromTag, "v1.1.0");
      assert.equal(json.changelogSections.length, 1);
      assert.equal(json.changelogSections[0].items[0].summary, "add dark theme");
    } finally {
      await api.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("ignores published releases on unrelated branches and picks nearest ancestor", async () => {
    const dir = initTempRepo();
    const api = await startMockGitHubApi((_req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify([
          // Newer published backport on a side branch (NOT ancestor of master HEAD)
          { tag_name: "v1.0.1", draft: false, prerelease: false, published_at: "2026-12-21T00:00:00Z" },
          // Older timestamp than v1.0.0 (e.g. edited release) but closer ancestor on master
          { tag_name: "v1.0.0", draft: false, prerelease: false, published_at: "2026-12-20T00:00:00Z" },
          { tag_name: "v1.1.0", draft: false, prerelease: false, published_at: "2026-12-15T00:00:00Z" },
        ]),
      );
    });

    try {
      writeAndCommit(dir, { "package.json": '{"version":"1.0.0"}' }, "feat: base");
      git(dir, ["tag", "v1.0.0"]);

      // Create side branch backport v1.0.1
      git(dir, ["checkout", "-b", "release-1.0"]);
      writeAndCommit(dir, { "src/hotfix.ts": "1\n" }, "fix: hotfix on 1.0");
      git(dir, ["tag", "v1.0.1"]);

      // Back to master -> v1.1.0 -> v1.2.0
      git(dir, ["checkout", "master"]);
      writeAndCommit(dir, { "src/f1.ts": "1\n" }, "feat: v1.1 feature");
      git(dir, ["tag", "v1.1.0"]);
      writeAndCommit(dir, { "src/f2.ts": "1\n" }, "feat: v1.2 feature");

      const { json } = await runChangelogCli(dir, [
        "--version",
        "1.2.0",
        "--to",
        "HEAD",
        "--repo",
        "demogest/CraftShelf",
        "--api-base",
        api.baseUrl,
      ]);

      assert.equal(json.fromTag, "v1.1.0");
      assert.equal(json.changelogSections.length, 1);
      assert.equal(json.changelogSections[0].items[0].summary, "v1.2 feature");
    } finally {
      await api.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("includes full history when GitHub API confirms no prior published releases exist", async () => {
    const dir = initTempRepo();
    const api = await startMockGitHubApi((_req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify([]));
    });

    try {
      writeAndCommit(dir, { "src/a.ts": "1\n" }, "feat: first feature");
      git(dir, ["tag", "v1.0.0"]); // Failed first release tag, never published on GitHub
      writeAndCommit(dir, { "src/b.ts": "1\n" }, "fix: second commit");
      git(dir, ["tag", "v1.0.1"]);

      const { json } = await runChangelogCli(dir, [
        "--version",
        "1.0.1",
        "--to",
        "HEAD",
        "--repo",
        "demogest/CraftShelf",
        "--api-base",
        api.baseUrl,
      ]);

      assert.equal(json.fromTag, null);
      assert.equal(json.fromSource, "none");
      assert.deepEqual(
        json.changelogSections.map((s) => s.kind),
        ["feat", "fix"],
      );
    } finally {
      await api.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("falls back to local v* git tag when GitHub API is unreachable", async () => {
    const dir = initTempRepo();
    const api = await startMockGitHubApi((_req, res) => {
      res.writeHead(500, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ message: "Internal Server Error" }));
    });

    try {
      writeAndCommit(dir, { "src/a.ts": "1\n" }, "feat: v1.0 feature");
      git(dir, ["tag", "v1.0.0"]);
      writeAndCommit(dir, { "src/b.ts": "1\n" }, "feat: v1.1 feature");

      const { json } = await runChangelogCli(dir, [
        "--version",
        "1.1.0",
        "--to",
        "HEAD",
        "--repo",
        "demogest/CraftShelf",
        "--api-base",
        api.baseUrl,
      ]);

      assert.equal(json.fromTag, "v1.0.0");
      assert.equal(json.fromSource, "git-tag");
      assert.equal(json.changelogSections[0].items[0].summary, "v1.1 feature");
    } finally {
      await api.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("skips GitHub API when --from is explicitly passed", async () => {
    const dir = initTempRepo();
    const api = await startMockGitHubApi((_req, res) => {
      res.writeHead(500);
      res.end();
    });

    try {
      writeAndCommit(dir, { "src/a.ts": "1\n" }, "feat: v1.0");
      git(dir, ["tag", "v1.0.0"]);
      writeAndCommit(dir, { "src/b.ts": "1\n" }, "feat: v1.1");

      const { json } = await runChangelogCli(dir, [
        "--version",
        "1.1.0",
        "--from",
        "v1.0.0",
        "--to",
        "HEAD",
        "--repo",
        "demogest/CraftShelf",
        "--api-base",
        api.baseUrl,
      ]);

      assert.equal(json.fromTag, "v1.0.0");
      assert.equal(json.fromSource, "explicit");
      assert.equal(api.requests.length, 0);
    } finally {
      await api.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("uses the last published stable Release for CI preview builds and keeps user-facing commits only", async () => {
    const dir = initTempRepo();
    const api = await startMockGitHubApi((_req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify([
          { tag_name: "ci-latest", draft: false, prerelease: true, published_at: "2026-12-21T10:00:00Z" },
          { tag_name: "v1.1.0", draft: false, prerelease: false, published_at: "2026-12-10T10:00:00Z" },
        ]),
      );
    });

    try {
      writeAndCommit(dir, { "package.json": '{"version":"1.1.0"}' }, "feat: v1.1.0");
      git(dir, ["tag", "v1.1.0"]);
      writeAndCommit(dir, { "src/a.ts": "1\n" }, "feat(mods): add conflict bisect");
      writeAndCommit(dir, { "package.json": '{"version":"1.2.0"}' }, "chore(release): bump version to v1.2.0");
      git(dir, ["tag", "v1.2.0"]); // Failed unpublished release tag
      const headSha = writeAndCommit(dir, { "src/b.ts": "1\n" }, "fix(updater): improve retry");
      const shortSha = headSha.slice(0, 7);

      const { json, md } = await runChangelogCli(dir, [
        "--version",
        `1.2.1-ci.1.g${shortSha}`,
        "--to",
        "HEAD",
        "--repo",
        "demogest/CraftShelf",
        "--api-base",
        api.baseUrl,
      ]);

      assert.equal(json.fromTag, "v1.1.0");
      assert.equal(json.fromSource, "github-release");
      assert.deepEqual(
        json.changelogSections.map((s) => ({ kind: s.kind, summaries: s.items.map((i) => i.summary) })),
        [
          { kind: "feat", summaries: ["add conflict bisect"] },
          { kind: "fix", summaries: ["improve retry"] },
        ],
      );
      assert.match(md, new RegExp(`compare/v1\\.1\\.0\\.\\.\\.${shortSha}`));
    } finally {
      await api.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
