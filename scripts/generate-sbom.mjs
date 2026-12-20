#!/usr/bin/env node
// Offline inventory of all locked dependencies, including build and platform-specific packages.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { parseArgs } from "node:util";

function licenses(value) {
  if (typeof value !== "string" || !value.trim()) return {};
  const text = value.trim();
  if (text === "UNLICENSED" || text.startsWith("SEE LICENSE IN ")) {
    return { licenses: [{ license: { name: text } }] };
  }
  return { licenses: [{ expression: text }] };
}

function library(ecosystem, name, version, license) {
  const encoded = name.split("/").map(encodeURIComponent).join("/");
  const purl = `pkg:${ecosystem}/${encoded}@${encodeURIComponent(version)}`;
  return { type: "library", name, version, purl, "bom-ref": purl, ...licenses(license) };
}

function npmLibraries(lock) {
  if (!lock.packages || typeof lock.packages !== "object" || Array.isArray(lock.packages)) {
    throw new Error("Expected a package-lock.json with a packages map (lockfile v2 or v3)");
  }
  const result = [];
  for (const [path, pkg] of Object.entries(lock.packages)) {
    if (!path || pkg.link) continue;
    // Nested installs use the final node_modules segment. Aliases declare their real name.
    const name = pkg.name ?? path.split(/(?:^|\/)node_modules\//).at(-1);
    if (typeof name !== "string" || !name.trim() || typeof pkg.version !== "string" || !pkg.version.trim()) {
      throw new Error(`Missing name or version in package-lock.json at ${path}`);
    }
    result.push(library("npm", name, pkg.version, pkg.license));
  }
  return result;
}

function cargoLibraries(lock, app) {
  // Cargo writes quoted scalar fields in [[package]] tables. Ignore dependency arrays
  // and the top-level numeric lockfile version, which are not package metadata.
  const tables = lock.split(/^[ \t]*\[\[package\]\][ \t]*\r?$/m).slice(1);
  if (!tables.length) throw new Error("No package tables in Cargo.lock");
  const result = [];
  for (const table of tables) {
    const fields = Object.fromEntries(
      [...table.matchAll(/^[ \t]*([a-z]+)[ \t]*=[ \t]*"([^"\r\n]*)"/gm)].map(([, key, value]) => [key, value])
    );
    const { name, version, source, checksum } = fields;
    if (!name?.trim() || !version?.trim()) throw new Error("Missing name or version in Cargo.lock package");
    if (!source && name === app.name && version === app.version) continue;
    const item = library("cargo", name, version, fields.license);
    if (checksum) {
      if (!/^[0-9a-f]{64}$/i.test(checksum)) throw new Error(`Invalid Cargo.lock checksum for ${name}`);
      item.hashes = [{ alg: "SHA-256", content: checksum }];
    }
    result.push(item);
  }
  return result;
}

function generate(root) {
  const read = (file) => readFileSync(join(root, file), "utf8");
  const app = JSON.parse(read("package.json"));
  if (typeof app.version !== "string" || !app.version.trim()) throw new Error("Missing version in package.json");
  const npm = npmLibraries(JSON.parse(read("package-lock.json")));
  const cargo = cargoLibraries(read("src-tauri/Cargo.lock"), app);
  const unique = new Map();
  for (const item of [...npm, ...cargo]) {
    const previous = unique.get(item.purl);
    if (!previous || (!previous.licenses && item.licenses)) unique.set(item.purl, item);
  }
  return {
    bomFormat: "CycloneDX",
    specVersion: "1.5",
    version: 1,
    metadata: {
      component: { type: "application", name: "CraftShelf", version: app.version, ...licenses(app.license) },
    },
    components: [...unique.keys()].sort().map((key) => unique.get(key)),
  };
}

try {
  const { values: { root, out } } = parseArgs({
    options: { root: { type: "string", default: process.cwd() }, out: { type: "string" } },
  });
  const json = JSON.stringify(generate(root), null, 2) + "\n";
  if (out !== undefined) {
    mkdirSync(dirname(out), { recursive: true });
    writeFileSync(out, json);
  } else {
    process.stdout.write(json);
  }
} catch (error) {
  console.error(`SBOM generation failed: ${error.message}`);
  process.exitCode = 1;
}
