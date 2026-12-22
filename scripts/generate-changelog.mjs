#!/usr/bin/env node
/**
 * Generate structured Chinese changelog JSON and Markdown release notes from Git history.
 *
 * Parses `git log --no-merges` Conventional Commits between `--from <tag>` (by default
 * auto-detected from the latest published stable GitHub Release that is an ancestor of
 * `--to`, falling back to local `v*` git tags when GitHub API is unavailable) and
 * `--to <ref>` (default `HEAD`).
 *
 * Filters out non-user-facing maintenance commits (ci, chore, docs, style, test, build,
 * merge, and commits whose scopes are all internal such as `fix(tests)` or `perf(ci)`),
 * unless marked as breaking changes.
 *
 * Zero external dependencies (Node.js built-ins only).
 */

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SECTION_DEFS = [
  { kind: "breaking", title: "破坏性变更" },
  { kind: "feat", title: "新功能" },
  { kind: "fix", title: "问题修复" },
  { kind: "perf", title: "性能优化" },
  { kind: "refactor", title: "架构与体验改进" },
  { kind: "other", title: "其他变更" },
];

const IGNORED_TYPES = new Set([
  "ci",
  "chore",
  "docs",
  "style",
  "test",
  "tests",
  "build",
  "merge",
]);

const IGNORED_SCOPES = new Set([
  "ci",
  "test",
  "tests",
  "doc",
  "docs",
  "style",
  "build",
  "release",
  "workflow",
  "workflows",
  "github",
  "lint",
  "fmt",
  "format",
]);

const CONVENTIONAL_RE = /^([a-zA-Z]+)(?:\(([^)]+)\))?(!)?:\s*(.+)$/;
const VERSION_TAG_RE = /^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;
const DEFAULT_API_BASE = "https://api.github.com";
const MAX_RELEASE_PAGES = 5;
const FETCH_TIMEOUT_MS = 10_000;

function printUsage() {
  console.log(`Usage: node scripts/generate-changelog.mjs [options]

Options:
  --version <ver>       Release version (e.g. 1.2.2). Defaults to package.json version.
  --from <tag>          Start tag/ref (exclusive). Defaults to last published GitHub Release.
  --to <ref>            End ref (inclusive). Default: HEAD
  --repo <owner/repo>   GitHub repository for Release lookup and commit/compare links
  --api-base <url>      GitHub API base URL (default: env GITHUB_API_URL or ${DEFAULT_API_BASE})
  --no-github-release   Skip GitHub Releases API lookup and detect previous local v* tag only
  --json-out <path>     Write structured changelog JSON to this file
  --md-out <path>       Write Markdown release notes to this file
  -h, --help            Show this help message
`);
}

function parseArgs(argv) {
  const opts = {
    version: "",
    from: "",
    to: "HEAD",
    repo: "",
    apiBase: "",
    noGitHubRelease: false,
    jsonOut: "",
    mdOut: "",
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const readNext = () => {
      const val = argv[i + 1];
      if (val === undefined || val.startsWith("--")) {
        throw new Error(`Missing value for ${arg}`);
      }
      i += 1;
      return val;
    };

    if (arg === "--version") {
      opts.version = readNext();
    } else if (arg === "--from") {
      opts.from = readNext();
    } else if (arg === "--to") {
      opts.to = readNext();
    } else if (arg === "--repo") {
      opts.repo = readNext();
    } else if (arg === "--api-base") {
      opts.apiBase = readNext();
    } else if (arg === "--no-github-release") {
      opts.noGitHubRelease = true;
    } else if (arg === "--json-out") {
      opts.jsonOut = readNext();
    } else if (arg === "--md-out") {
      opts.mdOut = readNext();
    } else if (arg === "-h" || arg === "--help") {
      printUsage();
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  return opts;
}

function runGit(args) {
  return execFileSync("git", args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 16 * 1024 * 1024,
  });
}

function detectVersionFromPackageJson() {
  const pkgPath = path.resolve("package.json");
  if (!fs.existsSync(pkgPath)) {
    throw new Error("Missing --version and package.json was not found in current directory.");
  }
  const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
  if (!pkg?.version || typeof pkg.version !== "string") {
    throw new Error("Could not determine version from package.json.");
  }
  return pkg.version;
}

function resolveTagCommit(tag) {
  try {
    const sha = runGit(["rev-parse", "--verify", "--quiet", `refs/tags/${tag}^{commit}`]).trim();
    return sha || null;
  } catch {
    return null;
  }
}

function isAncestor(ancestorRef, descendantRef) {
  try {
    runGit(["merge-base", "--is-ancestor", ancestorRef, descendantRef]);
    return true;
  } catch {
    return false;
  }
}

function countCommitsBetween(fromRef, toRef) {
  const raw = runGit(["rev-list", "--count", `${fromRef}..${toRef}`]).trim();
  const count = Number(raw);
  return Number.isFinite(count) ? count : Number.POSITIVE_INFINITY;
}

function detectPreviousLocalTag(toRef, excludedTags) {
  try {
    const raw = runGit(["tag", "--merged", toRef, "--list", "v*", "--sort=-creatordate"]);
    const tags = raw
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter((tag) => tag && VERSION_TAG_RE.test(tag) && !excludedTags.has(tag));

    let best = null;
    for (let idx = 0; idx < tags.length; idx += 1) {
      const tag = tags[idx];
      const commit = resolveTagCommit(tag);
      if (!commit) continue;
      const distance = countCommitsBetween(commit, toRef);
      if (!best || distance < best.distance) {
        best = { tag, distance };
      }
    }
    return best ? best.tag : null;
  } catch {
    return null;
  }
}

function parseNextLink(linkHeader) {
  if (!linkHeader || typeof linkHeader !== "string") return null;
  for (const part of linkHeader.split(",")) {
    const match = /<([^>]+)>\s*;\s*rel="next"/i.exec(part);
    if (match) return match[1];
  }
  return null;
}

async function fetchJsonWithRetry(url, headers) {
  let lastError = null;
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const res = await fetch(url, {
        headers,
        signal: AbortSignal.timeout(FETCH_TIMEOUT_MS),
      });
      if (res.ok) {
        const data = await res.json();
        return { data, nextUrl: parseNextLink(res.headers.get("link")) };
      }
      const err = new Error(`GitHub API HTTP ${res.status} ${res.statusText}`);
      if (res.status < 500 || attempt === 1) {
        throw err;
      }
      lastError = err;
    } catch (err) {
      lastError = err;
      if (attempt === 1) throw err;
    }
  }
  throw lastError;
}

async function fetchPublishedGitHubReleases(repoSlug, apiBase, token) {
  const cleanBase = (apiBase || process.env.GITHUB_API_URL || DEFAULT_API_BASE)
    .trim()
    .replace(/\/+$/, "");
  const headers = {
    Accept: "application/vnd.github+json",
    "User-Agent": "CraftShelf-Changelog",
    "X-GitHub-Api-Version": "2022-11-28",
  };
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }

  const releases = [];
  let nextUrl = `${cleanBase}/repos/${repoSlug}/releases?per_page=100`;

  for (let page = 0; page < MAX_RELEASE_PAGES && nextUrl; page += 1) {
    const { data, nextUrl: followingUrl } = await fetchJsonWithRetry(nextUrl, headers);
    if (!Array.isArray(data)) {
      throw new Error("Unexpected GitHub Releases API response (expected array)");
    }
    releases.push(...data);
    nextUrl = data.length < 100 ? null : followingUrl;
  }

  return releases;
}

function selectPreviousPublishedRelease(releases, toRef, excludedTags) {
  const candidates = [];
  for (const rel of releases) {
    if (!rel || typeof rel !== "object") continue;
    if (rel.draft || rel.prerelease) continue;
    const tag = typeof rel.tag_name === "string" ? rel.tag_name.trim() : "";
    if (!tag || !VERSION_TAG_RE.test(tag) || excludedTags.has(tag)) continue;

    const commit = resolveTagCommit(tag);
    if (!commit || !isAncestor(commit, toRef)) continue;

    const distance = countCommitsBetween(commit, toRef);
    const publishedAt = Date.parse(rel.published_at || rel.created_at || "") || 0;
    candidates.push({ tag, distance, publishedAt });
  }

  candidates.sort((a, b) => {
    if (a.distance !== b.distance) return a.distance - b.distance;
    return b.publishedAt - a.publishedAt;
  });

  return candidates[0]?.tag ?? null;
}

async function resolveFromBaseline({
  explicitFrom,
  toRef,
  version,
  isCiBuild,
  repoSlug,
  apiBase,
  noGitHubRelease,
}) {
  if (explicitFrom) {
    return { fromTag: explicitFrom, fromSource: "explicit" };
  }

  const excludedTags = new Set();
  if (!isCiBuild) {
    excludedTags.add(`v${version}`);
  }
  if (toRef !== "HEAD" && VERSION_TAG_RE.test(toRef)) {
    excludedTags.add(toRef);
  }

  if (!noGitHubRelease && repoSlug) {
    const token = (process.env.GH_TOKEN || process.env.GITHUB_TOKEN || "").trim();
    try {
      const releases = await fetchPublishedGitHubReleases(repoSlug, apiBase, token);
      const releaseTag = selectPreviousPublishedRelease(releases, toRef, excludedTags);
      if (releaseTag) {
        return { fromTag: releaseTag, fromSource: "github-release" };
      }
      return { fromTag: null, fromSource: "none" };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      console.warn(
        `[Warn] Failed to resolve last GitHub Release for ${repoSlug} (${msg}); falling back to local v* git tags.`,
      );
    }
  }

  const localTag = detectPreviousLocalTag(toRef, excludedTags);
  return localTag
    ? { fromTag: localTag, fromSource: "git-tag" }
    : { fromTag: null, fromSource: "none" };
}

function isInternalOnlyScope(scope) {
  if (!scope) return false;
  const tokens = scope
    .split(/[,/]/)
    .map((part) => part.trim().toLowerCase())
    .filter(Boolean);
  return tokens.length > 0 && tokens.every((token) => IGNORED_SCOPES.has(token));
}

export function classifyCommit(subject, body) {
  const trimmedSubject = subject.trim();
  const hasBreakingFooter = /^BREAKING[ -]CHANGE:\s*/m.test(body || "");
  const match = CONVENTIONAL_RE.exec(trimmedSubject);

  if (!match) {
    return {
      kind: hasBreakingFooter ? "breaking" : "other",
      scope: null,
      summary: trimmedSubject,
    };
  }

  const rawType = match[1].toLowerCase();
  const rawScope = match[2] ? match[2].trim() : "";
  const isBangBreaking = Boolean(match[3]);
  const summary = match[4].trim();
  const scope = rawScope.length > 0 ? rawScope : null;

  if (isBangBreaking || hasBreakingFooter) {
    return { kind: "breaking", scope, summary };
  }
  if (IGNORED_TYPES.has(rawType)) {
    return null;
  }
  if (isInternalOnlyScope(scope)) {
    return null;
  }
  if (rawType === "feat") {
    return { kind: "feat", scope, summary };
  }
  if (rawType === "fix" || rawType === "revert") {
    return { kind: "fix", scope, summary };
  }
  if (rawType === "perf") {
    return { kind: "perf", scope, summary };
  }
  if (rawType === "refactor") {
    return { kind: "refactor", scope, summary };
  }
  return { kind: "other", scope, summary };
}

function normalizeRepoSlug(raw) {
  if (!raw || typeof raw !== "string") return "";
  const trimmed = raw.trim().replace(/\.git$/i, "");
  if (/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(trimmed)) {
    return trimmed;
  }
  const urlMatch = /github\.com[:/]([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)$/i.exec(trimmed);
  return urlMatch ? urlMatch[1] : "";
}

function detectRepoSlug(explicitRepo) {
  for (const candidate of [
    explicitRepo,
    process.env.CRAFTSHELF_UPDATER_REPO,
    process.env.GITHUB_REPOSITORY,
  ]) {
    const slug = normalizeRepoSlug(candidate);
    if (slug) return slug;
  }
  try {
    const remoteUrl = runGit(["remote", "get-url", "origin"]).trim();
    return normalizeRepoSlug(remoteUrl);
  } catch {
    return "";
  }
}

function readCommits(fromTag, toRef) {
  const range = fromTag ? `${fromTag}..${toRef}` : toRef;
  const raw = runGit([
    "log",
    "--no-merges",
    "--format=%H%x1f%h%x1f%s%x1f%b%x1e",
    range,
  ]);

  const commits = [];
  for (const record of raw.split("\x1e")) {
    const trimmed = record.replace(/^\r?\n+/, "");
    if (!trimmed) continue;
    const [fullHashRaw, hashRaw, subjectRaw, ...bodyParts] = trimmed.split("\x1f");
    const fullHash = (fullHashRaw || "").trim();
    const hash = (hashRaw || "").trim();
    const subject = (subjectRaw || "").trim();
    const body = bodyParts.join("\x1f").trim();
    if (!hash || !subject) continue;
    commits.push({ fullHash: fullHash || hash, hash, subject, body });
  }
  return commits;
}

export function buildChangelogSections(commits) {
  const buckets = new Map(SECTION_DEFS.map((def) => [def.kind, []]));

  for (const commit of commits) {
    const classified = classifyCommit(commit.subject, commit.body);
    if (!classified) continue;
    const { kind, scope, summary } = classified;
    const list = buckets.get(kind) || buckets.get("other");
    list.push({
      scope,
      summary,
      hash: commit.hash,
      fullHash: commit.fullHash,
    });
  }

  const sections = [];
  for (const def of SECTION_DEFS) {
    const items = buckets.get(def.kind);
    if (items && items.length > 0) {
      sections.push({
        kind: def.kind,
        title: def.title,
        items,
      });
    }
  }
  return sections;
}

function stripInternalFields(sections) {
  return sections.map((section) => ({
    kind: section.kind,
    title: section.title,
    items: section.items.map(({ scope, summary, hash }) => ({
      scope,
      summary,
      hash,
    })),
  }));
}

export function renderMarkdown(version, fromTag, toRef, repoSlug, sections, isCiBuild) {
  const heading = isCiBuild
    ? `## CraftShelf v${version} (CI 预览构建)`
    : `## CraftShelf v${version} 更新日志`;
  const lines = [heading, ""];

  if (fromTag) {
    let compareTo = toRef;
    if (toRef === "HEAD") {
      if (isCiBuild) {
        try {
          compareTo = runGit(["rev-parse", "--short=7", "HEAD"]).trim() || "HEAD";
        } catch {
          compareTo = "HEAD";
        }
      } else {
        compareTo = `v${version}`;
      }
    }
    if (repoSlug) {
      const compareUrl = `https://github.com/${repoSlug}/compare/${fromTag}...${compareTo}`;
      lines.push(`> 变更范围：[\`${fromTag}...${compareTo}\`](${compareUrl})`, "");
    } else {
      lines.push(`> 变更范围：\`${fromTag}..${compareTo}\``, "");
    }
  }

  if (sections.length === 0) {
    lines.push("本次发布暂无面向用户的变更记录。", "");
    return lines.join("\n");
  }

  for (const section of sections) {
    lines.push(`### ${section.title}`, "");
    for (const item of section.items) {
      const scopePrefix = item.scope ? `**${item.scope}**：` : "";
      const hashRef = repoSlug
        ? `[\`${item.hash}\`](https://github.com/${repoSlug}/commit/${item.fullHash || item.hash})`
        : `\`${item.hash}\``;
      lines.push(`- ${scopePrefix}${item.summary} (${hashRef})`);
    }
    lines.push("");
  }

  return lines.join("\n").trimEnd() + "\n";
}

function writeFileEnsureDir(filePath, content) {
  const resolved = path.resolve(filePath);
  fs.mkdirSync(path.dirname(resolved), { recursive: true });
  fs.writeFileSync(resolved, content, "utf8");
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));

  const rawVersion = opts.version || detectVersionFromPackageJson();
  const version = rawVersion.trim().replace(/^v/i, "");
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`Invalid SemVer version: "${rawVersion}"`);
  }

  const toRef = opts.to.trim() || "HEAD";
  const isCiBuild = version.includes("-ci.");
  const repoSlug = detectRepoSlug(opts.repo);
  const { fromTag, fromSource } = await resolveFromBaseline({
    explicitFrom: opts.from.trim(),
    toRef,
    version,
    isCiBuild,
    repoSlug,
    apiBase: opts.apiBase.trim(),
    noGitHubRelease: opts.noGitHubRelease,
  });

  const commits = readCommits(fromTag, toRef);
  const sectionsWithFullHash = buildChangelogSections(commits);
  const notes = renderMarkdown(version, fromTag, toRef, repoSlug, sectionsWithFullHash, isCiBuild);
  const changelogSections = stripInternalFields(sectionsWithFullHash);

  const result = {
    version,
    fromTag,
    fromSource,
    toRef,
    notes,
    changelogSections,
  };

  if (opts.jsonOut) {
    writeFileEnsureDir(opts.jsonOut, JSON.stringify(result, null, 2) + "\n");
  }
  if (opts.mdOut) {
    writeFileEnsureDir(opts.mdOut, notes);
  }
  if (!opts.jsonOut && !opts.mdOut) {
    process.stdout.write(notes);
  } else {
    const totalItems = changelogSections.reduce((acc, s) => acc + s.items.length, 0);
    console.log(
      `Changelog generated for v${version} (${fromTag ? `${fromTag}..${toRef}` : toRef}, source=${fromSource}): ` +
        `${totalItems} user-facing commit(s) across ${changelogSections.length} section(s).`,
    );
  }
}

const isDirectRun =
  process.argv[1] &&
  path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));

if (isDirectRun) {
  main().catch((err) => {
    console.error(`Error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  });
}
