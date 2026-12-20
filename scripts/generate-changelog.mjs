#!/usr/bin/env node
/**
 * Generate structured Chinese changelog JSON and Markdown release notes from Git history.
 *
 * Parses `git log --no-merges` Conventional Commits between `--from <tag>` (auto-detected
 * previous `v*` tag if omitted) and `--to <ref>` (default `HEAD`).
 *
 * Zero external dependencies (Node.js built-ins only).
 */

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const SECTION_DEFS = [
  { kind: "breaking", title: "破坏性变更" },
  { kind: "feat", title: "新功能" },
  { kind: "fix", title: "问题修复" },
  { kind: "perf", title: "性能优化" },
  { kind: "refactor", title: "架构与体验改进" },
  { kind: "chore", title: "维护与构建" },
  { kind: "other", title: "其他变更" },
];

const CHORE_TYPES = new Set(["docs", "build", "ci", "chore", "test", "style"]);
const CONVENTIONAL_RE = /^([a-zA-Z]+)(?:\(([^)]+)\))?(!)?:\s*(.+)$/;

function printUsage() {
  console.log(`Usage: node scripts/generate-changelog.mjs [options]

Options:
  --version <ver>     Release version (e.g. 0.2.0). Defaults to package.json version.
  --from <tag>        Start tag/ref (exclusive). Auto-detects previous v* tag if omitted.
  --to <ref>          End ref (inclusive). Default: HEAD
  --repo <owner/repo> GitHub repository for clickable commit/compare links (auto-detected if omitted)
  --json-out <path>   Write structured changelog JSON to this file
  --md-out <path>     Write Markdown release notes to this file
  -h, --help          Show this help message
`);
}

function parseArgs(argv) {
  const opts = {
    version: "",
    from: "",
    to: "HEAD",
    repo: "",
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

function detectPreviousTag(toRef) {
  try {
    const tag = runGit([
      "describe",
      "--tags",
      "--abbrev=0",
      "--match",
      "v*",
      `${toRef}^`,
    ]).trim();
    return tag || null;
  } catch {
    // First release, shallow repo without prior tags, or root commit without parent
    return null;
  }
}

function classifyCommit(subject, body) {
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
  if (rawType === "feat") {
    return { kind: "feat", scope, summary };
  }
  if (rawType === "fix") {
    return { kind: "fix", scope, summary };
  }
  if (rawType === "perf") {
    return { kind: "perf", scope, summary };
  }
  if (rawType === "refactor") {
    return { kind: "refactor", scope, summary };
  }
  if (CHORE_TYPES.has(rawType)) {
    return { kind: "chore", scope, summary };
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

function buildChangelogSections(commits) {
  const buckets = new Map(SECTION_DEFS.map((def) => [def.kind, []]));

  for (const commit of commits) {
    const { kind, scope, summary } = classifyCommit(commit.subject, commit.body);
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

function renderMarkdown(version, fromTag, toRef, repoSlug, sections, isCiBuild) {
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
    lines.push("本次发布暂无新增代码提交记录。", "");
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

function main() {
  const opts = parseArgs(process.argv.slice(2));

  const rawVersion = opts.version || detectVersionFromPackageJson();
  const version = rawVersion.trim().replace(/^v/i, "");
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`Invalid SemVer version: "${rawVersion}"`);
  }

  const toRef = opts.to.trim() || "HEAD";
  const fromTag = opts.from.trim() ? opts.from.trim() : detectPreviousTag(toRef);
  const repoSlug = detectRepoSlug(opts.repo);

  const commits = readCommits(fromTag, toRef);
  const sectionsWithFullHash = buildChangelogSections(commits);
  const isCiBuild = version.includes("-ci.");
  const notes = renderMarkdown(version, fromTag, toRef, repoSlug, sectionsWithFullHash, isCiBuild);
  const changelogSections = stripInternalFields(sectionsWithFullHash);

  const result = {
    version,
    fromTag,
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
      `Changelog generated for v${version} (${fromTag ? `${fromTag}..${toRef}` : toRef}): ` +
        `${totalItems} commit(s) across ${changelogSections.length} section(s).`
    );
  }
}

try {
  main();
} catch (err) {
  console.error(`Error: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
