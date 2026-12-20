import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../generate-sbom.mjs", import.meta.url));
const checksum = "af".repeat(32);

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "CraftShelf SBOM "));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "src-tauri"));
  const app = { name: "craftshelf", version: "1.2.3", license: "MIT" };
  const packages = {
    "": app,
    "node_modules/foo": { version: "2.0.0", license: "MIT" },
    "node_modules/bar/node_modules/foo": { version: "1.0.0" },
    "node_modules/bar/node_modules/@org/tool": { version: "1.0.0+dev", dev: true, license: "MIT OR ISC" },
    "node_modules/alias": { name: "foo", version: "2.0.0", license: "MIT" },
    "node_modules/link": { link: true, resolved: "packages/link" },
  };
  writeFileSync(join(root, "package.json"), JSON.stringify(app));
  writeFileSync(join(root, "package-lock.json"), JSON.stringify({ lockfileVersion: 3, packages }));
  writeFileSync(join(root, "src-tauri/Cargo.lock"), `# generated
version = 4

[[package]]
name = "craftshelf"
version = "1.2.3"
dependencies = [
 "foo 2.0.0",
]

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://example.org/index"
checksum = "${checksum}"

[[package]]
name = "foo"
version = "1.0.0+build"
`.replaceAll("\n", "\r\n"));
  return root;
}

function run(...args) {
  return spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
}

test("describes the application and deduplicates by ecosystem, package and version", (t) => {
  const result = run("--root", fixture(t));
  assert.equal(result.status, 0, result.stderr);
  const bom = JSON.parse(result.stdout);
  assert.equal(bom.bomFormat, "CycloneDX");
  assert.equal(bom.specVersion, "1.5");
  assert.equal(bom.version, 1);
  const app = bom.metadata.component;
  assert.equal(app.type, "application");
  assert.equal(app.name, "CraftShelf");
  assert.equal(app.version, "1.2.3");
  assert.deepEqual(app.licenses, [{ expression: "MIT" }]);
  assert.deepEqual(bom.components.map((item) => item.purl), [
    "pkg:cargo/foo@1.0.0%2Bbuild",
    "pkg:cargo/foo@2.0.0",
    "pkg:npm/%40org/tool@1.0.0%2Bdev",
    "pkg:npm/foo@1.0.0",
    "pkg:npm/foo@2.0.0",
  ]);
  for (const item of bom.components) {
    assert.equal(item.type, "library");
    assert.equal(item["bom-ref"], item.purl);
    assert.ok(item.name && item.version);
  }
  const [, crate, tool, unlicensed, foo] = bom.components;
  assert.deepEqual(crate.hashes, [{ alg: "SHA-256", content: checksum }]);
  assert.equal(crate.licenses, undefined);
  assert.equal(unlicensed.licenses, undefined);
  assert.deepEqual(tool.licenses, [{ expression: "MIT OR ISC" }]);
  assert.deepEqual(foo.licenses, [{ expression: "MIT" }]);
});

test("--out creates parent directories and produces identical bytes despite input ordering", (t) => {
  const root = fixture(t);
  const first = run("--root", root);
  assert.equal(first.status, 0, first.stderr);
  const path = join(root, "package-lock.json");
  const lock = JSON.parse(readFileSync(path, "utf8"));
  lock.packages = Object.fromEntries(Object.entries(lock.packages).reverse());
  writeFileSync(path, JSON.stringify(lock));
  const out = join(root, "output folder", "report.cdx.json");
  const second = run("--out", out, "--root", root);
  assert.equal(second.status, 0, second.stderr);
  assert.equal(readFileSync(out, "utf8"), first.stdout);
});

test("fails without emitting a partial inventory for missing or malformed lock data", (t) => {
  const root = fixture(t);
  const out = join(root, "report.json");
  const cargo = join(root, "src-tauri/Cargo.lock");
  for (const invalid of ["", '[[package]]\nname = "incomplete"', '[[package]]\nversion = "1.0.0"']) {
    writeFileSync(cargo, invalid);
    const result = run("--root", root, "--out", out);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Cargo\.lock/);
    assert.equal(existsSync(out), false);
  }
  const other = fixture(t);
  for (const lock of [{}, { packages: { "node_modules/foo": {} } }]) {
    writeFileSync(join(other, "package-lock.json"), JSON.stringify(lock));
    const result = run("--root", other, "--out", out);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /package-lock\.json/);
    assert.equal(existsSync(out), false);
  }
});

test("rejects invalid CLI arguments and absent roots", () => {
  for (const args of [["--out"], ["--root"], ["--unknown"], ["--root", script]]) {
    const result = run(...args);
    assert.notEqual(result.status, 0);
    assert.ok(result.stderr);
    assert.equal(result.stdout, "");
  }
});

test("rejects invalid Cargo digests and missing application versions", (t) => {
  const root = fixture(t);
  const cargo = join(root, "src-tauri/Cargo.lock");
  writeFileSync(cargo, readFileSync(cargo, "utf8").replace(checksum, "abc"));
  const badHash = run("--root", root);
  assert.notEqual(badHash.status, 0);
  assert.match(badHash.stderr, /Cargo\.lock checksum/);
  assert.equal(badHash.stdout, "");

  writeFileSync(join(root, "package.json"), JSON.stringify({ name: "craftshelf" }));
  const noVersion = run("--root", root);
  assert.notEqual(noVersion.status, 0);
  assert.match(noVersion.stderr, /version in package\.json/);
  assert.equal(noVersion.stdout, "");
});

test("default CLI invocation inventories the repository lockfiles", () => {
  const root = fileURLToPath(new URL("../../", import.meta.url));
  const app = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
  const result = spawnSync(process.execPath, [script], { cwd: root, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  const { metadata, components } = JSON.parse(result.stdout);
  assert.equal(metadata.component.version, app.version);
  const purls = components.map((item) => item.purl);
  assert.deepEqual(purls, [...new Set(purls)].sort());
  assert.ok(purls.some((url) => url.startsWith("pkg:npm/")));
  assert.ok(purls.some((url) => url.startsWith("pkg:cargo/")));
  assert.ok(!purls.includes(`pkg:cargo/${app.name}@${app.version}`));
});
