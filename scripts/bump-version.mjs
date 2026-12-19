#!/usr/bin/env node
/**
 * CraftShelf multi-file SemVer version bumper (zero external dependencies).
 *
 * Updates all 5 version-tracked files atomically (with automatic rollback on error),
 * preserving UTF-8 without BOM, existing line endings, and minimal diffs:
 *   1. package.json ("version")
 *   2. package-lock.json (root "version" and packages[""]["version"])
 *   3. src-tauri/tauri.conf.json ("version")
 *   4. src-tauri/Cargo.toml ([package] version only)
 *   5. src-tauri/Cargo.lock ([[package]] name = "craftshelf" version only)
 */

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const DEFAULT_REPO_ROOT = path.resolve(__dirname, "..");

export const VERSION_FILES = [
  "package.json",
  "package-lock.json",
  "src-tauri/tauri.conf.json",
  "src-tauri/Cargo.toml",
  "src-tauri/Cargo.lock",
];

// Strict SemVer 2.0.0 without build metadata (matches check-version.ps1 / Cargo / Tauri)
const SEMVER_RE =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?$/;

const BUMP_KEYWORDS = new Set(["patch", "minor", "major"]);

function printUsage() {
  console.log(`Usage: node scripts/bump-version.mjs <patch|minor|major|X.Y.Z[-pre]> [options]

Options:
  --dry-run        Preview version bump, file changes, and changelog without modifying files
  --force          Allow same or lower SemVer version (default rejects non-increasing versions)
  --root <dir>     Repository root directory (default: parent of scripts/)
  --verify         Run scripts/check-version.ps1 after writing (rolls back all files on failure)
  --plan-json      Print resolved version plan as JSON and exit without modifying files
  --no-changelog   Skip changelog preview in --dry-run mode
  -h, --help       Show this help message
`);
}

function parseArgs(argv) {
  const opts = {
    target: "",
    dryRun: false,
    force: false,
    root: DEFAULT_REPO_ROOT,
    verify: false,
    planJson: false,
    noChangelog: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--dry-run") {
      opts.dryRun = true;
    } else if (arg === "--force") {
      opts.force = true;
    } else if (arg === "--verify") {
      opts.verify = true;
    } else if (arg === "--plan-json") {
      opts.planJson = true;
    } else if (arg === "--no-changelog") {
      opts.noChangelog = true;
    } else if (arg === "--root") {
      const val = argv[i + 1];
      if (!val || val.startsWith("--")) {
        throw new Error("Missing value for --root");
      }
      opts.root = path.resolve(val);
      i += 1;
    } else if (arg === "-h" || arg === "--help") {
      printUsage();
      process.exit(0);
    } else if (arg.startsWith("-")) {
      throw new Error(`Unknown option: ${arg}`);
    } else if (!opts.target) {
      opts.target = arg;
    } else {
      throw new Error(`Unexpected extra positional argument: ${arg}`);
    }
  }

  if (!opts.target) {
    throw new Error("Missing version argument (expected patch, minor, major, or X.Y.Z[-prerelease]).");
  }

  return opts;
}

export function parseSemVer(raw) {
  const cleaned = String(raw ?? "").trim().replace(/^v/i, "");
  const m = SEMVER_RE.exec(cleaned);
  if (!m) {
    return null;
  }
  return {
    raw: cleaned,
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: Number(m[3]),
    prerelease: m[4] ? m[4].split(".") : [],
  };
}

export function compareSemVer(a, b) {
  const pa = typeof a === "string" ? parseSemVer(a) : a;
  const pb = typeof b === "string" ? parseSemVer(b) : b;
  if (!pa || !pb) {
    throw new Error("Cannot compare invalid SemVer values.");
  }

  if (pa.major !== pb.major) return pa.major - pb.major;
  if (pa.minor !== pb.minor) return pa.minor - pb.minor;
  if (pa.patch !== pb.patch) return pa.patch - pb.patch;

  const aPre = pa.prerelease;
  const bPre = pb.prerelease;
  if (aPre.length === 0 && bPre.length === 0) return 0;
  if (aPre.length === 0) return 1; // release > prerelease
  if (bPre.length === 0) return -1;

  const len = Math.max(aPre.length, bPre.length);
  for (let i = 0; i < len; i += 1) {
    if (i >= aPre.length) return -1;
    if (i >= bPre.length) return 1;
    const ai = aPre[i];
    const bi = bPre[i];
    if (ai === bi) continue;

    const aNum = /^\d+$/.test(ai);
    const bNum = /^\d+$/.test(bi);
    if (aNum && bNum) {
      return Number(ai) - Number(bi);
    }
    if (aNum && !bNum) return -1;
    if (!aNum && bNum) return 1;
    return ai < bi ? -1 : 1;
  }
  return 0;
}

export function resolveTargetVersion(currentRaw, targetArg, force) {
  const current = parseSemVer(currentRaw);
  if (!current) {
    throw new Error(`Current version in package.json is not valid SemVer: "${currentRaw}"`);
  }

  const trimmed = targetArg.trim();
  const lower = trimmed.toLowerCase();
  let targetStr;

  if (BUMP_KEYWORDS.has(lower)) {
    if (lower === "patch") {
      if (current.prerelease.length > 0) {
        targetStr = `${current.major}.${current.minor}.${current.patch}`;
      } else {
        targetStr = `${current.major}.${current.minor}.${current.patch + 1}`;
      }
    } else if (lower === "minor") {
      if (current.prerelease.length > 0 && current.patch === 0) {
        targetStr = `${current.major}.${current.minor}.0`;
      } else {
        targetStr = `${current.major}.${current.minor + 1}.0`;
      }
    } else {
      // major
      if (current.prerelease.length > 0 && current.minor === 0 && current.patch === 0) {
        targetStr = `${current.major}.0.0`;
      } else {
        targetStr = `${current.major + 1}.0.0`;
      }
    }
  } else {
    const parsed = parseSemVer(trimmed);
    if (!parsed) {
      throw new Error(
        `Invalid target version "${targetArg}". Expected patch, minor, major, or SemVer (e.g. 0.2.0, v0.2.0, 0.2.0-beta.1).`
      );
    }
    targetStr = parsed.raw;
  }

  const cmp = compareSemVer(targetStr, current.raw);
  if (cmp <= 0 && !force) {
    const relation = cmp === 0 ? "equals" : "is lower than";
    throw new Error(
      `Target version v${targetStr} ${relation} current version v${current.raw}. Pass -Force / --force to allow.`
    );
  }

  return {
    currentVersion: current.raw,
    targetVersion: targetStr,
    tagName: `v${targetStr}`,
    comparison: cmp,
  };
}

/**
 * Strip optional UTF-8 BOM from text (output is always written UTF-8 without BOM).
 */
function stripBom(text) {
  return text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
}

/**
 * Surgically replace a top-level (depth 1) `"version": "..."` value in a JSON string
 * without reformatting the rest of the file.
 */
function replaceJsonTopLevelVersion(rawText, newVersion, fileLabel) {
  const text = stripBom(rawText);
  let depth = 0;
  let inString = false;
  let escaped = false;
  let matchRange = null;

  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];

    if (inString) {
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (ch === '"') {
        inString = false;
      }
      continue;
    }

    if (ch === "{") {
      depth += 1;
      continue;
    }
    if (ch === "}") {
      depth -= 1;
      continue;
    }
    if (ch === '"') {
      if (depth === 1) {
        // Parse string token
        const start = i;
        let j = i + 1;
        let esc = false;
        while (j < text.length) {
          const c = text[j];
          if (esc) {
            esc = false;
          } else if (c === "\\") {
            esc = true;
          } else if (c === '"') {
            break;
          }
          j += 1;
        }
        const token = text.slice(start + 1, j);
        // Check if followed by colon (i.e. an object key)
        let k = j + 1;
        while (k < text.length && /\s/.test(text[k])) k += 1;
        if (text[k] === ":" && token === "version") {
          let vStart = k + 1;
          while (vStart < text.length && /\s/.test(text[vStart])) vStart += 1;
          if (text[vStart] !== '"') {
            throw new Error(`${fileLabel}: top-level "version" value is not a JSON string.`);
          }
          let vEnd = vStart + 1;
          let vEsc = false;
          while (vEnd < text.length) {
            const c = text[vEnd];
            if (vEsc) {
              vEsc = false;
            } else if (c === "\\") {
              vEsc = true;
            } else if (c === '"') {
              break;
            }
            vEnd += 1;
          }
          if (matchRange !== null) {
            throw new Error(`${fileLabel}: found multiple top-level "version" fields.`);
          }
          matchRange = {
            start: vStart + 1,
            end: vEnd,
            oldValue: text.slice(vStart + 1, vEnd),
          };
          i = vEnd;
          continue;
        }
        i = j;
        continue;
      }
      inString = true;
    }
  }

  if (!matchRange) {
    throw new Error(`${fileLabel}: top-level "version" field not found.`);
  }

  const updated =
    text.slice(0, matchRange.start) + newVersion + text.slice(matchRange.end);

  // Verify structural validity
  const parsed = JSON.parse(updated);
  if (parsed.version !== newVersion) {
    throw new Error(`${fileLabel}: post-update JSON verification failed.`);
  }

  return { updated, oldVersion: matchRange.oldValue };
}

/**
 * Surgically update BOTH root `"version"` and `packages[""]["version"]` in package-lock.json
 * without touching any dependency package versions or formatting.
 */
function replacePackageLockVersions(rawText, newVersion) {
  const { updated: afterRoot, oldVersion: oldRootVersion } = replaceJsonTopLevelVersion(
    rawText,
    newVersion,
    "package-lock.json"
  );

  // Locate `"packages"` at depth 1, then `""` at depth 2, then `"version"` at depth 3.
  const text = afterRoot;
  let depth = 0;
  let inPackages = false;
  let inRootPkg = false;
  let pkgRange = null;

  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];

    if (ch === "{") {
      depth += 1;
      continue;
    }
    if (ch === "}") {
      if (inRootPkg && depth === 3) {
        inRootPkg = false;
      }
      if (inPackages && depth === 2) {
        inPackages = false;
      }
      depth -= 1;
      continue;
    }
    if (ch === '"') {
      const start = i;
      let j = i + 1;
      let esc = false;
      while (j < text.length) {
        const c = text[j];
        if (esc) {
          esc = false;
        } else if (c === "\\") {
          esc = true;
        } else if (c === '"') {
          break;
        }
        j += 1;
      }
      const token = text.slice(start + 1, j);
      let k = j + 1;
      while (k < text.length && /\s/.test(text[k])) k += 1;
      const isKey = text[k] === ":";

      if (isKey) {
        let vStart = k + 1;
        while (vStart < text.length && /\s/.test(text[vStart])) vStart += 1;

        if (depth === 1 && token === "packages" && text[vStart] === "{") {
          inPackages = true;
          i = j;
          continue;
        }
        if (inPackages && depth === 2 && token === "" && text[vStart] === "{") {
          inRootPkg = true;
          i = j;
          continue;
        }
        if (inRootPkg && depth === 3 && token === "version") {
          if (text[vStart] !== '"') {
            throw new Error('package-lock.json: packages[""].version is not a JSON string.');
          }
          let vEnd = vStart + 1;
          let vEsc = false;
          while (vEnd < text.length) {
            const c = text[vEnd];
            if (vEsc) {
              vEsc = false;
            } else if (c === "\\") {
              vEsc = true;
            } else if (c === '"') {
              break;
            }
            vEnd += 1;
          }
          if (pkgRange !== null) {
            throw new Error('package-lock.json: found multiple packages[""].version fields.');
          }
          pkgRange = {
            start: vStart + 1,
            end: vEnd,
            oldValue: text.slice(vStart + 1, vEnd),
          };
          i = vEnd;
          continue;
        }
      }

      i = j;
    }
  }

  if (!pkgRange) {
    throw new Error('package-lock.json: packages[""].version field not found.');
  }

  const updated = text.slice(0, pkgRange.start) + newVersion + text.slice(pkgRange.end);
  const parsed = JSON.parse(updated);
  if (parsed.version !== newVersion || parsed.packages?.[""]?.version !== newVersion) {
    throw new Error("package-lock.json: post-update JSON verification failed.");
  }

  return {
    updated,
    oldVersion:
      oldRootVersion === pkgRange.oldValue
        ? oldRootVersion
        : `${oldRootVersion} / ${pkgRange.oldValue}`,
  };
}

/**
 * Update ONLY `version = "..."` inside `[package]` of src-tauri/Cargo.toml,
 * preserving line endings and never touching dependencies.
 */
function replaceCargoTomlVersion(rawText, newVersion) {
  const text = stripBom(rawText);
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const lines = text.split(/\r?\n/);

  let inPackageSection = false;
  let oldVersion = null;
  let replacedCount = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    const sectionMatch = /^\s*\[([^\]]+)\]\s*(?:#.*)?$/.exec(line);
    if (sectionMatch) {
      inPackageSection = sectionMatch[1].trim() === "package";
      continue;
    }

    if (inPackageSection) {
      const verMatch = /^(\s*version\s*=\s*")([^"]+)(".*)$/.exec(line);
      if (verMatch) {
        oldVersion = verMatch[2];
        lines[i] = `${verMatch[1]}${newVersion}${verMatch[3]}`;
        replacedCount += 1;
      }
    }
  }

  if (replacedCount !== 1 || oldVersion === null) {
    throw new Error(
      `src-tauri/Cargo.toml: expected exactly 1 version field under [package], found ${replacedCount}.`
    );
  }

  return { updated: lines.join(eol), oldVersion };
}

/**
 * Update ONLY `version = "..."` inside the `[[package]]` entry with `name = "craftshelf"`
 * in src-tauri/Cargo.lock.
 */
function replaceCargoLockVersion(rawText, newVersion) {
  const text = stripBom(rawText);
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const lines = text.split(/\r?\n/);

  let inPackageBlock = false;
  let isTargetPackage = false;
  let blockHasSource = false;
  let blockVersionLineIdx = -1;
  let blockOldVersion = null;
  let matchedPackages = 0;
  let finalOldVersion = null;

  const flushBlock = () => {
    if (inPackageBlock && isTargetPackage && !blockHasSource) {
      if (blockVersionLineIdx < 0 || blockOldVersion === null) {
        throw new Error('src-tauri/Cargo.lock: [[package]] "craftshelf" is missing a version field.');
      }
      const line = lines[blockVersionLineIdx];
      const verMatch = /^(\s*version\s*=\s*")([^"]+)(".*)$/.exec(line);
      lines[blockVersionLineIdx] = `${verMatch[1]}${newVersion}${verMatch[3]}`;
      finalOldVersion = blockOldVersion;
      matchedPackages += 1;
    }
  };

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    const trimmed = line.trim();

    if (trimmed === "[[package]]") {
      flushBlock();
      inPackageBlock = true;
      isTargetPackage = false;
      blockHasSource = false;
      blockVersionLineIdx = -1;
      blockOldVersion = null;
      continue;
    }

    // Any other top-level table header ends the [[package]] block
    if (/^\[/.test(trimmed)) {
      flushBlock();
      inPackageBlock = false;
      isTargetPackage = false;
      blockHasSource = false;
      blockVersionLineIdx = -1;
      blockOldVersion = null;
      continue;
    }

    if (inPackageBlock) {
      const nameMatch = /^\s*name\s*=\s*"([^"]+)"\s*$/.exec(line);
      if (nameMatch) {
        isTargetPackage = nameMatch[1] === "craftshelf";
        continue;
      }
      if (/^\s*source\s*=/.test(line)) {
        blockHasSource = true;
        continue;
      }
      const verMatch = /^(\s*version\s*=\s*")([^"]+)(".*)$/.exec(line);
      if (verMatch && blockVersionLineIdx < 0) {
        blockVersionLineIdx = i;
        blockOldVersion = verMatch[2];
      }
    }
  }
  flushBlock();

  if (matchedPackages !== 1 || finalOldVersion === null) {
    throw new Error(
      `src-tauri/Cargo.lock: expected exactly 1 [[package]] with name = "craftshelf", found ${matchedPackages}.`
    );
  }

  return { updated: lines.join(eol), oldVersion: finalOldVersion };
}

function prepareAllUpdates(rootDir, targetArg, force) {
  const pkgPath = path.join(rootDir, "package.json");
  if (!fs.existsSync(pkgPath)) {
    throw new Error(`package.json not found under ${rootDir}`);
  }
  const pkgJson = JSON.parse(stripBom(fs.readFileSync(pkgPath, "utf8")));
  const plan = resolveTargetVersion(pkgJson.version, targetArg, force);

  const entries = [];
  for (const relPath of VERSION_FILES) {
    const absPath = path.join(rootDir, relPath);
    if (!fs.existsSync(absPath)) {
      throw new Error(`Required version file not found: ${absPath}`);
    }
    const originalBuffer = fs.readFileSync(absPath);
    const originalText = originalBuffer.toString("utf8");

    let result;
    if (relPath === "package.json" || relPath === "src-tauri/tauri.conf.json") {
      result = replaceJsonTopLevelVersion(originalText, plan.targetVersion, relPath);
    } else if (relPath === "package-lock.json") {
      result = replacePackageLockVersions(originalText, plan.targetVersion);
    } else if (relPath === "src-tauri/Cargo.toml") {
      result = replaceCargoTomlVersion(originalText, plan.targetVersion);
    } else if (relPath === "src-tauri/Cargo.lock") {
      result = replaceCargoLockVersion(originalText, plan.targetVersion);
    } else {
      throw new Error(`Unhandled file: ${relPath}`);
    }

    entries.push({
      relPath,
      absPath,
      originalBuffer,
      oldVersion: result.oldVersion,
      newVersion: plan.targetVersion,
      updatedBuffer: Buffer.from(result.updated, "utf8"),
    });
  }

  return { plan, entries };
}

function writeAtomicBuffer(absPath, buffer) {
  const dir = path.dirname(absPath);
  const tmpPath = path.join(
    dir,
    `.${path.basename(absPath)}.bump.${process.pid}.${Date.now()}.tmp`
  );
  try {
    fs.writeFileSync(tmpPath, buffer);
    fs.renameSync(tmpPath, absPath);
  } catch (err) {
    try {
      if (fs.existsSync(tmpPath)) fs.unlinkSync(tmpPath);
    } catch {
      // ignore temp cleanup failure
    }
    throw err;
  }
}

function applyAllWithRollback(entries, verifyFn) {
  const written = [];
  try {
    for (const entry of entries) {
      writeAtomicBuffer(entry.absPath, entry.updatedBuffer);
      written.push(entry);
    }
    if (verifyFn) {
      verifyFn();
    }
  } catch (err) {
    console.error("Error occurred during version bump; rolling back modified files...");
    for (const entry of written.reverse()) {
      try {
        writeAtomicBuffer(entry.absPath, entry.originalBuffer);
      } catch (rollbackErr) {
        console.error(
          `CRITICAL: failed to roll back ${entry.relPath}: ${
            rollbackErr instanceof Error ? rollbackErr.message : String(rollbackErr)
          }`
        );
      }
    }
    throw err;
  }
}

function printChangelogPreview(rootDir, targetVersion) {
  const changelogScript = path.join(rootDir, "scripts", "generate-changelog.mjs");
  if (!fs.existsSync(changelogScript)) {
    return;
  }
  console.log("\n--- Changelog 预览（scripts/generate-changelog.mjs）---");
  try {
    const output = execFileSync(
      process.execPath,
      [changelogScript, "--version", targetVersion, "--to", "HEAD"],
      {
        cwd: rootDir,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
      }
    );
    process.stdout.write(output.trimEnd() + "\n");
  } catch (err) {
    console.warn(
      `[Warn] Changelog 预览失败（不影响版本更新）：${
        err instanceof Error ? err.message : String(err)
      }`
    );
  }
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const { plan, entries } = prepareAllUpdates(opts.root, opts.target, opts.force);

  if (opts.planJson) {
    const out = {
      currentVersion: plan.currentVersion,
      targetVersion: plan.targetVersion,
      tagName: plan.tagName,
      files: entries.map((e) => ({
        path: e.relPath,
        oldVersion: e.oldVersion,
        newVersion: e.newVersion,
      })),
    };
    process.stdout.write(JSON.stringify(out, null, 2) + "\n");
    return;
  }

  const modeLabel = opts.dryRun ? "[DryRun] " : "";
  console.log(`${modeLabel}CraftShelf 版本变更：v${plan.currentVersion} -> v${plan.targetVersion}`);
  console.log("\n涉及文件（共 5 处）：");
  for (const e of entries) {
    const detail =
      e.relPath === "package-lock.json"
        ? " (root + packages[\"\"])"
        : e.relPath === "src-tauri/Cargo.toml"
        ? " ([package])"
        : e.relPath === "src-tauri/Cargo.lock"
        ? ' ([[package]] craftshelf)'
        : "";
    console.log(`  - ${e.relPath}${detail}: ${e.oldVersion} -> ${e.newVersion}`);
  }

  if (opts.dryRun) {
    if (!opts.noChangelog) {
      printChangelogPreview(opts.root, plan.targetVersion);
    }
    console.log("\n[DryRun] 未修改任何文件。");
    return;
  }

  const verifyFn = opts.verify
    ? () => {
        const checkScript = path.join(opts.root, "scripts", "check-version.ps1");
        if (!fs.existsSync(checkScript)) {
          throw new Error(`Verification script not found: ${checkScript}`);
        }
        console.log("\n正在运行版本号一致性与 Cargo --locked 校验...");
        execFileSync("pwsh", ["-NoProfile", "-File", checkScript], {
          cwd: opts.root,
          stdio: "inherit",
        });
      }
    : null;

  applyAllWithRollback(entries, verifyFn);
  console.log(`\n已完成 5 个版本文件的更新（UTF-8 无 BOM，保留原换行符）：v${plan.targetVersion}`);
}

const isMain =
  process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename);

if (isMain) {
  try {
    main();
  } catch (err) {
    console.error(`Error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
}
