#!/usr/bin/env node
/**
 * Prune expired versioned CraftShelf CI pre-releases (`ci-v<semver>-ci.<seq>.g<sha>`)
 * and their backing Git tags, keeping the newest N builds (default: 10) for rollback.
 *
 * Safety invariants:
 * - Only touches non-draft prereleases whose `tag_name` strictly matches `VERSIONED_CI_TAG_RE`.
 * - Never touches `ci-latest`, stable `v*` releases, drafts, or unrelated prereleases.
 * - Always protects `--keep-tag` when supplied.
 *
 * Zero external dependencies (Node.js built-ins only).
 */

import path from "node:path";
import { fileURLToPath } from "node:url";

export const VERSIONED_CI_TAG_RE = /^ci-v\d+\.\d+\.\d+-ci\.\d+\.g[0-9a-f]+$/i;

const DEFAULT_API_BASE = "https://api.github.com";
const DEFAULT_KEEP = 10;
const MAX_RELEASE_PAGES = 10;
const FETCH_TIMEOUT_MS = 10_000;

function printUsage() {
  console.log(`Usage: node scripts/prune-ci-releases.mjs [options]

Options:
  --repo <owner/repo>   GitHub repository (default: env GITHUB_REPOSITORY or CRAFTSHELF_UPDATER_REPO)
  --keep <count>        Number of versioned CI pre-releases to keep (positive integer, default: ${DEFAULT_KEEP})
  --keep-tag <tag>      Always protect this versioned CI tag from pruning
  --api-base <url>      GitHub API base URL (default: env GITHUB_API_URL or ${DEFAULT_API_BASE})
  --dry-run             List releases that would be pruned without sending DELETE requests
  --fail-on-error       Exit non-zero if any individual release/tag deletion fails
  -h, --help            Show this help message
`);
}

function parsePositiveInteger(raw, flagName) {
  const trimmed = String(raw ?? "").trim();
  if (!/^\d+$/.test(trimmed)) {
    throw new Error(`Invalid ${flagName} value "${raw}": expected a positive integer.`);
  }
  const value = Number(trimmed);
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new Error(`Invalid ${flagName} value "${raw}": expected an integer >= 1.`);
  }
  return value;
}

function parseArgs(argv) {
  const opts = {
    repo: "",
    keep: DEFAULT_KEEP,
    keepTag: "",
    apiBase: "",
    dryRun: false,
    failOnError: false,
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

    if (arg === "--repo") {
      opts.repo = readNext();
    } else if (arg === "--keep") {
      opts.keep = parsePositiveInteger(readNext(), "--keep");
    } else if (arg === "--keep-tag") {
      opts.keepTag = readNext().trim();
    } else if (arg === "--api-base") {
      opts.apiBase = readNext().trim();
    } else if (arg === "--dry-run") {
      opts.dryRun = true;
    } else if (arg === "--fail-on-error") {
      opts.failOnError = true;
    } else if (arg === "-h" || arg === "--help") {
      printUsage();
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  return opts;
}

function normalizeRepoSlug(raw) {
  const trimmed = String(raw || "")
    .trim()
    .replace(/^\/+|\/+$/g, "")
    .replace(/\.git$/i, "");
  if (/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(trimmed)) {
    return trimmed;
  }
  return "";
}

export function isManagedCiRelease(release) {
  if (!release || typeof release !== "object") return false;
  if (release.prerelease !== true || release.draft !== false) return false;
  if (typeof release.tag_name !== "string") return false;
  return VERSIONED_CI_TAG_RE.test(release.tag_name.trim());
}

function releaseTimestampMs(release) {
  const raw = release.published_at || release.created_at || "";
  const parsed = Date.parse(raw);
  return Number.isFinite(parsed) ? parsed : 0;
}

export function selectReleasesToPrune(releases, options = {}) {
  const keep = options.keep === undefined ? DEFAULT_KEEP : options.keep;
  if (!Number.isSafeInteger(keep) || keep < 1) {
    throw new Error(`Invalid keep value "${keep}": expected an integer >= 1.`);
  }
  const protectTagLower =
    typeof options.protectTag === "string" ? options.protectTag.trim().toLowerCase() : "";

  const managed = (Array.isArray(releases) ? releases : [])
    .filter(isManagedCiRelease)
    .slice()
    .sort((a, b) => {
      const tsDiff = releaseTimestampMs(b) - releaseTimestampMs(a);
      if (tsDiff !== 0) return tsDiff;
      return (Number(b.id) || 0) - (Number(a.id) || 0);
    });

  if (!protectTagLower) {
    return {
      kept: managed.slice(0, keep),
      toDelete: managed.slice(keep),
    };
  }

  const protectedReleases = [];
  const otherReleases = [];
  for (const rel of managed) {
    if (rel.tag_name.trim().toLowerCase() === protectTagLower) {
      protectedReleases.push(rel);
    } else {
      otherReleases.push(rel);
    }
  }

  const remainingSlots = Math.max(0, keep - protectedReleases.length);
  const kept = [...protectedReleases, ...otherReleases.slice(0, remainingSlots)].sort((a, b) => {
    const tsDiff = releaseTimestampMs(b) - releaseTimestampMs(a);
    if (tsDiff !== 0) return tsDiff;
    return (Number(b.id) || 0) - (Number(a.id) || 0);
  });
  const toDelete = otherReleases.slice(remainingSlots);
  return { kept, toDelete };
}

function parseNextLink(linkHeader) {
  if (!linkHeader || typeof linkHeader !== "string") return null;
  for (const part of linkHeader.split(",")) {
    const match = /<([^>]+)>\s*;\s*rel="next"/i.exec(part);
    if (match) return match[1];
  }
  return null;
}

function buildHeaders(token) {
  const headers = {
    Accept: "application/vnd.github+json",
    "User-Agent": "CraftShelf-CI-Pruner",
    "X-GitHub-Api-Version": "2022-11-28",
  };
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }
  return headers;
}

async function fetchWithRetry(url, init) {
  let lastError = null;
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const res = await fetch(url, {
        ...init,
        signal: AbortSignal.timeout(FETCH_TIMEOUT_MS),
      });
      if (res.status < 500 || attempt === 1) {
        return res;
      }
      lastError = new Error(`GitHub API HTTP ${res.status} ${res.statusText}`);
    } catch (err) {
      lastError = err;
      if (attempt === 1) throw err;
    }
  }
  throw lastError;
}

async function fetchAllReleases(repoSlug, apiBase, headers) {
  const releases = [];
  let nextUrl = `${apiBase}/repos/${repoSlug}/releases?per_page=100`;

  for (let page = 0; page < MAX_RELEASE_PAGES && nextUrl; page += 1) {
    const res = await fetchWithRetry(nextUrl, { method: "GET", headers });
    if (!res.ok) {
      throw new Error(`Failed to list releases: GitHub API HTTP ${res.status} ${res.statusText}`);
    }
    const data = await res.json();
    if (!Array.isArray(data)) {
      throw new Error("Unexpected GitHub Releases API response (expected array).");
    }
    releases.push(...data);
    if (data.length === 0) break;
    nextUrl = parseNextLink(res.headers.get("link"));
  }

  return releases;
}

async function deleteReleaseAndTag(repoSlug, apiBase, headers, release) {
  const tag = release.tag_name.trim();
  const relRes = await fetchWithRetry(`${apiBase}/repos/${repoSlug}/releases/${release.id}`, {
    method: "DELETE",
    headers,
  });
  if (!relRes.ok && relRes.status !== 404) {
    throw new Error(`DELETE release #${release.id} failed: HTTP ${relRes.status} ${relRes.statusText}`);
  }

  const tagRes = await fetchWithRetry(
    `${apiBase}/repos/${repoSlug}/git/refs/tags/${encodeURIComponent(tag)}`,
    {
      method: "DELETE",
      headers,
    },
  );
  if (!tagRes.ok && tagRes.status !== 404 && tagRes.status !== 422) {
    throw new Error(`DELETE tag ${tag} failed: HTTP ${tagRes.status} ${tagRes.statusText}`);
  }
}

export async function pruneCiReleases(options) {
  const repoSlug = normalizeRepoSlug(
    options.repo || process.env.GITHUB_REPOSITORY || process.env.CRAFTSHELF_UPDATER_REPO || "",
  );
  if (!repoSlug) {
    throw new Error("Missing or invalid --repo (expected owner/repo).");
  }

  const keep = options.keep === undefined ? DEFAULT_KEEP : options.keep;
  if (!Number.isSafeInteger(keep) || keep < 1) {
    throw new Error(`Invalid keep value "${keep}": expected an integer >= 1.`);
  }

  const cleanBase = (options.apiBase || process.env.GITHUB_API_URL || DEFAULT_API_BASE)
    .trim()
    .replace(/\/+$/, "");
  const token =
    [options.token, process.env.GH_TOKEN, process.env.GITHUB_TOKEN]
      .find((value) => typeof value === "string" && value.trim().length > 0)
      ?.trim() || "";
  const headers = buildHeaders(token);

  const releases = await fetchAllReleases(repoSlug, cleanBase, headers);
  const { kept, toDelete } = selectReleasesToPrune(releases, {
    keep,
    protectTag: options.protectTag || "",
  });

  const deleted = [];
  const failed = [];

  if (options.dryRun) {
    return {
      kept: kept.map((r) => r.tag_name),
      deleted: toDelete.map((r) => r.tag_name),
      failed,
    };
  }

  for (const rel of toDelete) {
    const tag = rel.tag_name.trim();
    try {
      await deleteReleaseAndTag(repoSlug, cleanBase, headers, rel);
      deleted.push(tag);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      console.error(`[Warn] Failed to prune ${tag}: ${msg}`);
      failed.push({ tag, error: msg });
    }
  }

  return {
    kept: kept.map((r) => r.tag_name),
    deleted,
    failed,
  };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const result = await pruneCiReleases({
    repo: opts.repo,
    keep: opts.keep,
    protectTag: opts.keepTag,
    apiBase: opts.apiBase,
    dryRun: opts.dryRun,
  });

  if (opts.dryRun) {
    console.log(
      `CI Release Prune (dry-run): kept=${result.kept.length} would_delete=${result.deleted.length} ` +
        (result.deleted.length > 0 ? `[${result.deleted.join(", ")}]` : "[]"),
    );
    return;
  }

  console.log(
    `CI Release Prune: kept=${result.kept.length} deleted=${result.deleted.length} failed=${result.failed.length}`,
  );
  if (result.deleted.length > 0) {
    console.log(`Deleted expired CI releases: ${result.deleted.join(", ")}`);
  }

  if (opts.failOnError && result.failed.length > 0) {
    process.exit(1);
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
