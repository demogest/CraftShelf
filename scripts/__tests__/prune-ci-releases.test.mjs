import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import http from "node:http";
import path from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

import {
  VERSIONED_CI_TAG_RE,
  isManagedCiRelease,
  selectReleasesToPrune,
} from "../prune-ci-releases.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const SCRIPT_PATH = path.resolve(__dirname, "..", "prune-ci-releases.mjs");

function makeCiRelease(num, overrides = {}) {
  const seq = String(num);
  const sha = num.toString(16).padStart(7, "0");
  const day = String(num).padStart(2, "0");
  return {
    id: 1000 + num,
    tag_name: `ci-v1.2.3-ci.${seq}.g${sha}`,
    prerelease: true,
    draft: false,
    published_at: `2026-12-${day}T12:00:00Z`,
    created_at: `2026-12-${day}T11:55:00Z`,
    ...overrides,
  };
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

async function runPruneCli(args, envExtra = {}) {
  return execFileAsync(process.execPath, [SCRIPT_PATH, ...args], {
    encoding: "utf8",
    env: {
      ...process.env,
      GH_TOKEN: "test-token",
      GITHUB_TOKEN: "",
      GITHUB_REPOSITORY: "",
      GITHUB_API_URL: "",
      ...envExtra,
    },
  });
}

describe("isManagedCiRelease", () => {
  it("accepts non-draft versioned CI prereleases matching ci-v<semver>-ci.<seq>.g<sha>", () => {
    assert.equal(VERSIONED_CI_TAG_RE.test("ci-v1.2.3-ci.3.ga8fc4b1"), true);
    assert.equal(
      isManagedCiRelease({
        id: 1,
        tag_name: "ci-v1.2.3-ci.3.ga8fc4b1",
        prerelease: true,
        draft: false,
      }),
      true,
    );
  });

  it("rejects ci-latest, stable tags, unrelated prereleases, drafts, and non-prereleases", () => {
    assert.equal(
      isManagedCiRelease({ id: 1, tag_name: "ci-latest", prerelease: true, draft: false }),
      false,
    );
    assert.equal(
      isManagedCiRelease({ id: 2, tag_name: "v1.2.2", prerelease: false, draft: false }),
      false,
    );
    assert.equal(
      isManagedCiRelease({ id: 3, tag_name: "v1.3.0-beta.1", prerelease: true, draft: false }),
      false,
    );
    assert.equal(
      isManagedCiRelease({
        id: 4,
        tag_name: "ci-v1.2.3-ci.4.ga8fc4b1",
        prerelease: true,
        draft: true,
      }),
      false,
    );
    assert.equal(
      isManagedCiRelease({
        id: 5,
        tag_name: "ci-v1.2.3-ci.5.ga8fc4b1",
        prerelease: false,
        draft: false,
      }),
      false,
    );
    assert.equal(
      isManagedCiRelease({ id: 6, tag_name: "ci-v1.2.3", prerelease: true, draft: false }),
      false,
    );
  });
});

describe("selectReleasesToPrune", () => {
  it("keeps the newest 10 managed CI releases and never touches stable, ci-latest, draft, or other prereleases", () => {
    const ciReleases = Array.from({ length: 12 }, (_, idx) => makeCiRelease(idx + 1));
    const releases = [
      { id: 9001, tag_name: "ci-latest", prerelease: true, draft: false, published_at: "2026-12-20T00:00:00Z" },
      { id: 9002, tag_name: "v1.2.2", prerelease: false, draft: false, published_at: "2026-12-19T00:00:00Z" },
      { id: 9003, tag_name: "v1.2.1", prerelease: false, draft: false, published_at: "2026-12-18T00:00:00Z" },
      { id: 9004, tag_name: "v1.2.0", prerelease: false, draft: false, published_at: "2026-12-17T00:00:00Z" },
      { id: 9005, tag_name: "v1.3.0-beta.1", prerelease: true, draft: false, published_at: "2026-12-01T00:00:00Z" },
      { id: 9006, tag_name: "ci-v1.2.3-ci.99.gfffffff", prerelease: true, draft: true, published_at: "2026-12-01T00:00:00Z" },
      ...ciReleases,
    ];

    const { kept, toDelete } = selectReleasesToPrune(releases, { keep: 10 });

    assert.equal(kept.length, 10);
    assert.equal(toDelete.length, 2);
    assert.deepEqual(
      toDelete.map((r) => r.tag_name),
      ["ci-v1.2.3-ci.2.g0000002", "ci-v1.2.3-ci.1.g0000001"],
    );
    assert.equal(kept[0].tag_name, "ci-v1.2.3-ci.12.g000000c");
  });

  it("tie-breaks identical timestamps by release id descending", () => {
    const sameTime = "2026-12-22T10:00:00Z";
    const releases = [
      makeCiRelease(1, { id: 10, published_at: sameTime }),
      makeCiRelease(2, { id: 30, published_at: sameTime }),
      makeCiRelease(3, { id: 20, published_at: sameTime }),
    ];

    const { kept, toDelete } = selectReleasesToPrune(releases, { keep: 2 });

    assert.deepEqual(
      kept.map((r) => r.id),
      [30, 20],
    );
    assert.deepEqual(
      toDelete.map((r) => r.id),
      [10],
    );
  });

  it("always protects protectTag even when its timestamp is missing or older than 10 newer releases", () => {
    const releases = Array.from({ length: 12 }, (_, idx) => makeCiRelease(idx + 1));
    releases[0].published_at = "";
    releases[0].created_at = "";

    const protectTag = releases[0].tag_name;
    const { kept, toDelete } = selectReleasesToPrune(releases, { keep: 10, protectTag });

    assert.equal(kept.length, 10);
    assert.equal(toDelete.length, 2);
    assert.equal(
      kept.some((r) => r.tag_name === protectTag),
      true,
    );
    assert.equal(
      toDelete.some((r) => r.tag_name === protectTag),
      false,
    );
    assert.deepEqual(
      toDelete.map((r) => r.tag_name),
      ["ci-v1.2.3-ci.3.g0000003", "ci-v1.2.3-ci.2.g0000002"],
    );
  });
});

describe("prune-ci-releases CLI (mock GitHub API)", () => {
  it("paginates releases and deletes only expired CI releases and their git tags", async () => {
    const allCi = Array.from({ length: 12 }, (_, idx) => makeCiRelease(idx + 1));
    const page1 = [
      { id: 9001, tag_name: "ci-latest", prerelease: true, draft: false, published_at: "2026-12-22T00:00:00Z" },
      { id: 9002, tag_name: "v1.2.2", prerelease: false, draft: false, published_at: "2026-12-21T00:00:00Z" },
      ...allCi.slice(6),
    ];
    const page2 = allCi.slice(0, 6);

    const api = await startMockGitHubApi((req, res) => {
      if (req.method === "GET" && req.url === "/repos/demogest/CraftShelf/releases?per_page=100") {
        res.writeHead(200, {
          "content-type": "application/json",
          link: `<${api.baseUrl}/repos/demogest/CraftShelf/releases?per_page=100&page=2>; rel="next"`,
        });
        res.end(JSON.stringify(page1));
        return;
      }
      if (req.method === "GET" && req.url === "/repos/demogest/CraftShelf/releases?per_page=100&page=2") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(page2));
        return;
      }
      if (req.method === "DELETE") {
        res.writeHead(204);
        res.end();
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const { stdout } = await runPruneCli([
        "--repo",
        "demogest/CraftShelf",
        "--keep",
        "10",
        "--keep-tag",
        allCi[11].tag_name,
        "--api-base",
        api.baseUrl,
      ]);

      const deleteReqs = api.requests.filter((r) => r.method === "DELETE");
      assert.deepEqual(
        deleteReqs.map((r) => r.url),
        [
          "/repos/demogest/CraftShelf/releases/1002",
          "/repos/demogest/CraftShelf/git/refs/tags/ci-v1.2.3-ci.2.g0000002",
          "/repos/demogest/CraftShelf/releases/1001",
          "/repos/demogest/CraftShelf/git/refs/tags/ci-v1.2.3-ci.1.g0000001",
        ],
      );
      assert.equal(deleteReqs[0].authorization, "Bearer test-token");
      assert.match(stdout, /kept=10/);
      assert.match(stdout, /deleted=2/);
      assert.match(stdout, /failed=0/);
    } finally {
      await api.close();
    }
  });

  it("treats 422 missing git tag ref as cleanly deleted", async () => {
    const releases = Array.from({ length: 3 }, (_, idx) => makeCiRelease(idx + 1));
    const api = await startMockGitHubApi((req, res) => {
      if (req.method === "GET") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(releases));
        return;
      }
      if (req.method === "DELETE" && req.url.includes("/releases/")) {
        res.writeHead(204);
        res.end();
        return;
      }
      if (req.method === "DELETE" && req.url.includes("/git/refs/tags/")) {
        res.writeHead(422, { "content-type": "application/json" });
        res.end(JSON.stringify({ message: "Reference does not exist" }));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const { stdout } = await runPruneCli([
        "--repo",
        "demogest/CraftShelf",
        "--keep",
        "2",
        "--api-base",
        api.baseUrl,
      ]);
      assert.match(stdout, /deleted=1/);
      assert.match(stdout, /failed=0/);
    } finally {
      await api.close();
    }
  });

  it("warns and continues on partial delete failure by default, and fails with --fail-on-error", async () => {
    const releases = Array.from({ length: 4 }, (_, idx) => makeCiRelease(idx + 1));
    const api = await startMockGitHubApi((req, res) => {
      if (req.method === "GET") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(releases));
        return;
      }
      if (req.method === "DELETE" && req.url.endsWith("/releases/1002")) {
        res.writeHead(500, { "content-type": "application/json" });
        res.end(JSON.stringify({ message: "Server error" }));
        return;
      }
      if (req.method === "DELETE") {
        res.writeHead(204);
        res.end();
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const { stdout, stderr } = await runPruneCli([
        "--repo",
        "demogest/CraftShelf",
        "--keep",
        "2",
        "--api-base",
        api.baseUrl,
      ]);
      assert.match(stdout, /deleted=1/);
      assert.match(stdout, /failed=1/);
      assert.match(stderr, /ci-v1\.2\.3-ci\.2\.g0000002/);

      await assert.rejects(
        () =>
          runPruneCli([
            "--repo",
            "demogest/CraftShelf",
            "--keep",
            "2",
            "--fail-on-error",
            "--api-base",
            api.baseUrl,
          ]),
        (err) => err.code === 1,
      );
    } finally {
      await api.close();
    }
  });

  it("issues zero DELETE requests on --dry-run", async () => {
    const releases = Array.from({ length: 4 }, (_, idx) => makeCiRelease(idx + 1));
    const api = await startMockGitHubApi((req, res) => {
      if (req.method === "GET") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(releases));
        return;
      }
      res.writeHead(500);
      res.end();
    });

    try {
      const { stdout } = await runPruneCli([
        "--repo",
        "demogest/CraftShelf",
        "--keep",
        "2",
        "--dry-run",
        "--api-base",
        api.baseUrl,
      ]);
      const deleteReqs = api.requests.filter((r) => r.method === "DELETE");
      assert.equal(deleteReqs.length, 0);
      assert.match(stdout, /dry-run/i);
    } finally {
      await api.close();
    }
  });

  it("falls back to GITHUB_TOKEN when GH_TOKEN is empty", async () => {
    const releases = Array.from({ length: 3 }, (_, idx) => makeCiRelease(idx + 1));
    const api = await startMockGitHubApi((req, res) => {
      if (req.method === "GET") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(releases));
        return;
      }
      if (req.method === "DELETE") {
        res.writeHead(204);
        res.end();
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      await runPruneCli(
        ["--repo", "demogest/CraftShelf", "--keep", "2", "--api-base", api.baseUrl],
        { GH_TOKEN: "", GITHUB_TOKEN: "fallback-token" },
      );
      assert.equal(api.requests[0].authorization, "Bearer fallback-token");
    } finally {
      await api.close();
    }
  });

  it("rejects invalid --keep values before making any HTTP requests", async () => {
    const api = await startMockGitHubApi((_req, res) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end("[]");
    });

    try {
      for (const badKeep of ["0", "-1", "abc", "1.5"]) {
        await assert.rejects(
          () =>
            runPruneCli([
              "--repo",
              "demogest/CraftShelf",
              "--keep",
              badKeep,
              "--api-base",
              api.baseUrl,
            ]),
          (err) => err.code === 1,
        );
      }
      assert.equal(api.requests.length, 0);
    } finally {
      await api.close();
    }
  });
});
