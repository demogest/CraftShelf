#!/usr/bin/env node
/**
 * Determine whether a push to main/master should trigger a CraftShelf CI channel release build,
 * and compute the monotonic SemVer prerelease version `<next-patch>-ci.<seq>.g<shortSha>`.
 *
 * Rules:
 * - `stable` only publishes on `v*` tags (bump-version).
 * - `ci` publishes on pushes containing non-doc product changes (`feat`, `fix`, `perf`,
 *   `refactor`, `revert`, breaking changes, or non-doc code changes outside `chore(release)` /
 *   `docs` / `style` / `test` / `ci`).
 * - Pure documentation updates (`*.md`, `docs/**`, `LICENSE`) or release-bump-only pushes
 *   (`chore(release): ...`) are skipped.
 *
 * Zero external dependencies (Node.js built-ins only).
 */

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ZERO_SHA = /^0+$/;
const CONVENTIONAL_RE = /^([a-zA-Z]+)(?:\(([^)]+)\))?(!)?:\s*(.+)$/;
const PRODUCT_TYPES = new Set(["feat", "fix", "perf", "refactor", "revert"]);
const SKIP_ONLY_TYPES = new Set(["docs", "style", "test", "ci"]);

function parseArgs(argv) {
  const opts = {
    before: "",
    after: "HEAD",
    force: false,
    githubOutput: "",
    json: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const next = () => {
      const val = argv[i + 1];
      if (val === undefined || val.startsWith("--")) {
        throw new Error(`Missing value for ${arg}`);
      }
      i += 1;
      return val;
    };
    if (arg === "--before") opts.before = next();
    else if (arg === "--after") opts.after = next();
    else if (arg === "--force") opts.force = true;
    else if (arg === "--github-output") opts.githubOutput = next();
    else if (arg === "--json") opts.json = true;
    else throw new Error(`Unknown argument: ${arg}`);
  }
  return opts;
}

function runGit(args) {
  return execFileSync("git", args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 16 * 1024 * 1024,
  }).trim();
}

export function isDocOrMetaOnlyFile(filePath) {
  const norm = filePath.replace(/\\/g, "/").replace(/^\.\//, "");
  const lower = norm.toLowerCase();
  if (lower.startsWith("docs/")) return true;
  if (lower.endsWith(".md")) return true;
  if (lower === "license" || lower === "license.txt" || lower === ".gitignore") return true;
  return false;
}

export function isRuntimeProductFile(filePath) {
  const norm = filePath.replace(/\\/g, "/").replace(/^\.\//, "");
  return (
    norm.startsWith("src/") ||
    norm.startsWith("src-tauri/src/") ||
    norm.startsWith("src-tauri/capabilities/") ||
    norm.startsWith("src-tauri/icons/") ||
    norm === "src-tauri/Cargo.toml" ||
    norm === "src-tauri/Cargo.lock" ||
    norm === "src-tauri/tauri.conf.json" ||
    norm === "src-tauri/build.rs" ||
    norm === "index.html" ||
    norm === "package.json" ||
    norm === "package-lock.json" ||
    norm === "vite.config.ts" ||
    norm === "tsconfig.json"
  );
}

export function classifyCommitForCi(subject) {
  const trimmed = subject.trim();
  const match = CONVENTIONAL_RE.exec(trimmed);
  if (!match) {
    return { type: "other", scope: "", breaking: false, isReleaseBump: false };
  }
  const type = match[1].toLowerCase();
  const scope = (match[2] || "").trim().toLowerCase();
  const breaking = Boolean(match[3]);
  const summary = match[4].trim().toLowerCase();
  const isReleaseBump =
    type === "chore" && (scope === "release" || summary.startsWith("bump version"));
  return { type, scope, breaking, isReleaseBump };
}

export function computeNextCiVersion(baseVersion, seq, shortSha) {
  const clean = baseVersion.trim().replace(/^v/i, "");
  const m = /^(\d+)\.(\d+)\.(\d+)/.exec(clean);
  if (!m) {
    throw new Error(`Invalid base SemVer version: "${baseVersion}"`);
  }
  const major = Number(m[1]);
  const minor = Number(m[2]);
  const nextPatch = Number(m[3]) + 1;
  const safeSeq = Math.max(1, Number(seq) || 1);
  const safeSha = (shortSha || "0000000").toLowerCase().replace(/[^0-9a-f]/g, "").slice(0, 7) || "0000000";
  return `${major}.${minor}.${nextPatch}-ci.${safeSeq}.g${safeSha}`;
}

export function evaluateCommitsAndFiles(commits, changedFiles) {
  if (commits.length === 0) {
    return { shouldRelease: false, reason: "No commits found in range." };
  }

  const classifiedAll = commits.map((c) => ({ ...c, meta: classifyCommitForCi(c.subject) }));
  const latestReleaseBumpIdx = classifiedAll.findIndex((c) => c.meta.isReleaseBump);

  if (latestReleaseBumpIdx === 0) {
    return {
      shouldRelease: false,
      reason: "Push ends at a release version-bump commit handled by stable tag.",
    };
  }

  const classified =
    latestReleaseBumpIdx > 0 ? classifiedAll.slice(0, latestReleaseBumpIdx) : classifiedAll;

  if (classified.length === 0 || classified.every((c) => c.meta.isReleaseBump)) {
    return {
      shouldRelease: false,
      reason: "Push contains only release version-bump commit(s) handled by stable tag.",
    };
  }

  const nonDocFiles = changedFiles.filter((f) => !isDocOrMetaOnlyFile(f));
  if (changedFiles.length > 0 && nonDocFiles.length === 0) {
    return {
      shouldRelease: false,
      reason: "All changed files are documentation/metadata only.",
    };
  }

  const productCommit = classified.find(
    (c) =>
      !c.meta.isReleaseBump &&
      (c.meta.breaking || PRODUCT_TYPES.has(c.meta.type)),
  );
  if (productCommit) {
    return {
      shouldRelease: true,
      reason: `Matched product commit (${productCommit.meta.type}): ${productCommit.subject}`,
    };
  }

  // For non-conventional / build / chore commits: trigger if they modify runtime app code
  const hasNonSkipCommit = classified.some(
    (c) => !c.meta.isReleaseBump && !SKIP_ONLY_TYPES.has(c.meta.type),
  );
  const touchesRuntime = changedFiles.some(isRuntimeProductFile);
  if (hasNonSkipCommit && touchesRuntime) {
    return {
      shouldRelease: true,
      reason: "Non-doc commit modifies runtime application source files.",
    };
  }

  return {
    shouldRelease: false,
    reason: "Push contains only docs/test/ci/style/chore maintenance commits.",
  };
}

function readPackageVersion() {
  const pkg = JSON.parse(fs.readFileSync(path.resolve("package.json"), "utf8"));
  return String(pkg.version || "").trim();
}

function isAncestor(ancestorRef, descendantRef) {
  try {
    runGit(["merge-base", "--is-ancestor", ancestorRef, descendantRef]);
    return true;
  } catch {
    return false;
  }
}

function getExactStableTagsAt(afterRef) {
  try {
    const raw = runGit(["tag", "--points-at", afterRef, "--list", "v*"]);
    return raw
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean);
  } catch {
    return [];
  }
}

function findLatestReleaseBumpCommit(afterRef, baseVersion, sinceRef) {
  const range = sinceRef ? `${sinceRef}..${afterRef}` : afterRef;
  try {
    const raw = runGit(["log", "--no-merges", "--format=%H%x1f%h%x1f%s%x1e", range]);
    const cleanBase = baseVersion.trim().replace(/^v/i, "");
    let firstAnyBump = null;
    for (const rec of raw.split("\x1e")) {
      const t = rec.replace(/^\r?\n+/, "");
      if (!t) continue;
      const [fullHash, hash, subject] = t.split("\x1f");
      if (!fullHash || !subject) continue;
      const meta = classifyCommitForCi(subject);
      if (!meta.isReleaseBump) continue;
      const item = {
        fullHash: fullHash.trim(),
        hash: (hash || fullHash.slice(0, 7)).trim(),
        subject: subject.trim(),
      };
      if (!firstAnyBump) firstAnyBump = item;
      if (cleanBase && subject.includes(cleanBase)) {
        return item;
      }
    }
    return firstAnyBump;
  } catch {
    return null;
  }
}

function resolveReleaseBaseline(afterRef, baseVersion) {
  const exactTags = getExactStableTagsAt(afterRef);
  if (exactTags.length > 0) {
    return {
      seq: 0,
      lastTag: exactTags[0],
      baselineRef: exactTags[0],
      isExactStableRelease: true,
      exactReleaseReason: `Target commit is already tagged as stable release ${exactTags[0]}.`,
    };
  }

  let lastTag = "";
  try {
    lastTag = runGit(["describe", "--tags", "--abbrev=0", "--match", "v*", afterRef]);
  } catch {
    lastTag = "";
  }

  if (lastTag) {
    const countStr = runGit(["rev-list", "--count", `${lastTag}..${afterRef}`]);
    const n = Number.parseInt(countStr, 10);
    if (Number.isFinite(n) && n === 0) {
      return {
        seq: 0,
        lastTag,
        baselineRef: lastTag,
        isExactStableRelease: true,
        exactReleaseReason: `Target commit is already tagged as stable release ${lastTag}.`,
      };
    }

    const pendingBump = findLatestReleaseBumpCommit(afterRef, baseVersion, lastTag);
    if (pendingBump) {
      const afterBumpCount = Number.parseInt(
        runGit(["rev-list", "--count", `${pendingBump.fullHash}..${afterRef}`]),
        10,
      );
      if (Number.isFinite(afterBumpCount) && afterBumpCount === 0) {
        return {
          seq: 0,
          lastTag,
          baselineRef: pendingBump.fullHash,
          isExactStableRelease: true,
          exactReleaseReason: `Target commit is a release version-bump commit (${pendingBump.subject}) handled by stable tag.`,
        };
      }
      if (Number.isFinite(afterBumpCount) && afterBumpCount >= 1) {
        return {
          seq: afterBumpCount,
          lastTag,
          baselineRef: pendingBump.fullHash,
          isExactStableRelease: false,
          exactReleaseReason: "",
        };
      }
    }

    if (Number.isFinite(n) && n >= 1) {
      return {
        seq: n,
        lastTag,
        baselineRef: lastTag,
        isExactStableRelease: false,
        exactReleaseReason: "",
      };
    }
  }

  const pendingBump = findLatestReleaseBumpCommit(afterRef, baseVersion, "");
  if (pendingBump) {
    const afterBumpCount = Number.parseInt(
      runGit(["rev-list", "--count", `${pendingBump.fullHash}..${afterRef}`]),
      10,
    );
    if (Number.isFinite(afterBumpCount) && afterBumpCount === 0) {
      return {
        seq: 0,
        lastTag: "",
        baselineRef: pendingBump.fullHash,
        isExactStableRelease: true,
        exactReleaseReason: `Target commit is a release version-bump commit (${pendingBump.subject}) handled by stable tag.`,
      };
    }
    if (Number.isFinite(afterBumpCount) && afterBumpCount >= 1) {
      return {
        seq: afterBumpCount,
        lastTag: "",
        baselineRef: pendingBump.fullHash,
        isExactStableRelease: false,
        exactReleaseReason: "",
      };
    }
  }

  try {
    const total = Number.parseInt(runGit(["rev-list", "--count", afterRef]), 10);
    return {
      seq: Number.isFinite(total) && total > 0 ? total : 1,
      lastTag: "",
      baselineRef: "",
      isExactStableRelease: false,
      exactReleaseReason: "",
    };
  } catch {
    return {
      seq: 1,
      lastTag: "",
      baselineRef: "",
      isExactStableRelease: false,
      exactReleaseReason: "",
    };
  }
}

function resolveCommitRange(before, after, baselineRef) {
  let startRef = "";
  if (before && !ZERO_SHA.test(before)) {
    try {
      runGit(["cat-file", "-e", `${before}^{commit}`]);
      startRef = before;
    } catch {
      // Fallback if before commit is missing (e.g. force push)
    }
  }

  if (baselineRef) {
    if (!startRef || isAncestor(startRef, baselineRef)) {
      startRef = baselineRef;
    }
  }

  if (startRef) {
    return `${startRef}..${after}`;
  }

  try {
    runGit(["rev-parse", "--verify", `${after}~1`]);
    return `${after}~1..${after}`;
  } catch {
    return after;
  }
}

function readRangeCommits(range) {
  const raw = runGit(["log", "--no-merges", "--format=%H%x1f%h%x1f%s%x1e", range]);
  const commits = [];
  for (const rec of raw.split("\x1e")) {
    const t = rec.replace(/^\r?\n+/, "");
    if (!t) continue;
    const [fullHash, hash, subject] = t.split("\x1f");
    if (hash && subject) {
      commits.push({ fullHash: fullHash.trim(), hash: hash.trim(), subject: subject.trim() });
    }
  }
  return commits;
}

function readRangeChangedFiles(range) {
  const args = range.includes("..")
    ? ["diff", "--name-only", range]
    : ["diff-tree", "--no-commit-id", "--name-only", "-r", range];
  const raw = runGit(args);
  return raw
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const baseVersion = readPackageVersion();
  const shortSha = runGit(["rev-parse", "--short=7", opts.after]);
  const baseline = resolveReleaseBaseline(opts.after, baseVersion);
  const { seq, lastTag } = baseline;
  const ciVersion = baseline.isExactStableRelease
    ? ""
    : computeNextCiVersion(baseVersion, seq, shortSha);

  let evaluation;
  if (baseline.isExactStableRelease) {
    evaluation = {
      shouldRelease: false,
      reason: opts.force
        ? `Skipped even with --force: ${baseline.exactReleaseReason}`
        : baseline.exactReleaseReason,
    };
  } else if (opts.force) {
    evaluation = { shouldRelease: true, reason: "Forced via workflow_dispatch." };
  } else {
    const range = resolveCommitRange(opts.before, opts.after, baseline.baselineRef);
    const commits = readRangeCommits(range);
    const files = readRangeChangedFiles(range);
    evaluation = evaluateCommitsAndFiles(commits, files);
  }

  const output = {
    shouldRelease: evaluation.shouldRelease,
    reason: evaluation.reason,
    baseVersion,
    ciVersion,
    shortSha,
    seq,
    lastTag,
  };

  if (opts.githubOutput) {
    const lines = [
      `should_release=${output.shouldRelease ? "true" : "false"}`,
      `ci_version=${output.ciVersion}`,
      `short_sha=${output.shortSha}`,
      `seq=${output.seq}`,
      `last_tag=${output.lastTag}`,
      `reason=${output.reason.replace(/\r?\n/g, " ")}`,
    ];
    fs.appendFileSync(opts.githubOutput, lines.join("\n") + "\n", "utf8");
  }

  if (opts.json) {
    process.stdout.write(JSON.stringify(output, null, 2) + "\n");
  } else {
    console.log(
      `CI Release Check: shouldRelease=${output.shouldRelease} | ciVersion=${output.ciVersion} | reason=${output.reason}`,
    );
  }
}

const isDirectRun =
  process.argv[1] &&
  path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));

if (isDirectRun) {
  try {
    main();
  } catch (err) {
    console.error(`Error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
}
