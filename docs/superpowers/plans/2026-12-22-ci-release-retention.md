# CI Release Retention Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Preserve the latest 10 historical CI builds as immutable versioned GitHub Pre-releases (`ci-v<ci_version>`) for rollback while keeping `ci-latest` as a lightweight updater pointer compatible with existing clients.

**Architecture:** `sign-and-package` signs `update-manifest.json` against the immutable tag `ci-v<ci_version>`. `publish-ci` publishes `ci-v<ci_version>` with full assets first, then updates `ci-latest` with only `update-manifest.json` and pointer notes (cleaning legacy binaries), and finally invokes a zero-dependency Node.js script `scripts/prune-ci-releases.mjs` to delete versioned CI pre-releases (and their tags) beyond the latest 10. Rust updater validation adds defense-in-depth against spoofed `ci-v*` tags on the `stable` channel.

**Tech Stack:** GitHub Actions (`windows.yml`), Node.js 22 ESM + `node:test`, GitHub REST API (`fetch`), Rust (`cargo test`).

**Spec:** `docs/superpowers/specs/2026-12-22-ci-release-retention-design.md`

## Global Constraints

- Versioned CI pre-release tag format is `ci-v<ci_version>` matching `/^ci-v\d+\.\d+\.\d+-ci\.\d+\.g[0-9a-f]+$/i` (never `v*`, never containing `/`, `\`, `..`, or whitespace).
- `ci-latest` must remain the fixed prerelease tag hosting `update-manifest.json` so existing installed clients keep working with zero upgrades.
- Retention count is `10` versioned CI pre-releases, always protecting the just-published tag; deleting an expired CI release must also delete its backing Git tag `refs/tags/<tag>`.
- Zero external npm dependencies in `scripts/prune-ci-releases.mjs` (Node.js built-ins only).
- Do not modify or commit unrelated dirty files in the workspace.

## Review Focus

1. **Protected non-CI releases & tags**: Stable `v*` releases, `ci-latest`, drafts, and unrelated prereleases (e.g. `v1.3.0-beta.1`) must never be selected for deletion even when total releases exceed 10.
2. **Current-release protection under skewed timestamps**: `--keep-tag` must never be pruned even if its `published_at` is missing or older than 10 existing CI releases, while total kept still respects `keep` (when `keep >= 1`).
3. **Multi-page GitHub Releases pagination**: When releases span multiple API pages (`Link: <...>; rel="next"`), pruning must evaluate the full collected set rather than only page 1.
4. **Partial failure & already-gone tag idempotency**: `404`/`422` when deleting a Git tag ref must be treated as already deleted; a `500` deleting one old release must log a warning and continue pruning remaining old releases without failing the already-published workflow step (unless `--fail-on-error` is passed).
5. **Invalid CLI arguments & dry-run safety**: `--keep 0`, negative, or non-integer values must exit non-zero before issuing any HTTP request; `--dry-run` must issue zero `DELETE` requests.

---

### Task 1: Rolling CI Release Pruning Script & Tests

**Files:**
- Create: `scripts/prune-ci-releases.mjs`
- Test: `scripts/__tests__/prune-ci-releases.test.mjs`

**Interfaces:**
- Produces in `scripts/prune-ci-releases.mjs`:
  - `export const VERSIONED_CI_TAG_RE = /^ci-v\d+\.\d+\.\d+-ci\.\d+\.g[0-9a-f]+$/i;`
  - `export function isManagedCiRelease(release): boolean`
  - `export function selectReleasesToPrune(releases, options?: { keep?: number; protectTag?: string }): { kept: object[]; toDelete: object[] }`
  - `export async function pruneCiReleases(options: { repo: string; keep?: number; protectTag?: string; apiBase?: string; token?: string; dryRun?: boolean }): Promise<{ kept: string[]; deleted: string[]; failed: Array<{ tag: string; error: string }> }>`
  - CLI: `node scripts/prune-ci-releases.mjs --repo <owner/repo> [--keep 10] [--keep-tag <tag>] [--api-base <url>] [--dry-run] [--fail-on-error]`

- [ ] **Step 1: Write failing tests in `scripts/__tests__/prune-ci-releases.test.mjs`**

Create `scripts/__tests__/prune-ci-releases.test.mjs` using `node:test`, `node:assert/strict`, and an embedded `http.createServer` mock GitHub API (matching `scripts/__tests__/generate-changelog.test.mjs`) with tests covering:
- `isManagedCiRelease`: accepts `{ prerelease: true, draft: false, tag_name: "ci-v1.2.3-ci.3.ga8fc4b1" }`; rejects `ci-latest`, `v1.2.2`, `v1.3.0-beta.1`, drafts (`draft: true`), and non-prereleases (`prerelease: false`).
- `selectReleasesToPrune`:
  - Given 12 managed CI releases + 3 stable `v*` releases + `ci-latest` + 1 draft + 1 `v1.3.0-beta.1` prerelease and `{ keep: 10 }`: keeps newest 10 managed CI releases (sorted by `published_at || created_at` desc, tie-break `id` desc), marks oldest 2 managed CI releases in `toDelete`, never touches non-managed releases.
  - Given `{ keep: 10, protectTag: "ci-v1.2.3-ci.1.g0000001" }` where `protectTag` is the oldest of 12 releases: `protectTag` is in `kept`, `kept.length === 10`, and `toDelete.length === 2` (excluding `protectTag`).
- CLI + mock GitHub API end-to-end:
  - Pagination across 2 pages (`Link: <...page=2>; rel="next"`) with 12 managed CI releases + `--keep 10 --keep-tag ci-v1.2.3-ci.12.g0000012`: sends `DELETE /repos/o/r/releases/<id>` and `DELETE /repos/o/r/git/refs/tags/<encodedTag>` for the oldest 2 only, exits 0.
  - Tag ref returning `422` (`Reference does not exist`) after release deletion still counts as cleanly deleted.
  - Release deletion returning `500` on one item logs a warning, continues deleting the second item, and exits 0 by default (exits non-zero with `--fail-on-error`).
  - `--dry-run` performs only `GET` requests and zero `DELETE` requests.
  - `--keep 0` and `--keep abc` exit non-zero before making any HTTP request.

- [ ] **Step 2: Run test to verify it fails**

Run: `node --test scripts/__tests__/prune-ci-releases.test.mjs`
Expected: FAIL (`ERR_MODULE_NOT_FOUND` for `../prune-ci-releases.mjs`).

- [ ] **Step 3: Implement `scripts/prune-ci-releases.mjs`**

Implement exported `VERSIONED_CI_TAG_RE`, `isManagedCiRelease`, `selectReleasesToPrune`, `pruneCiReleases`, and direct-run CLI entrypoint:
- Use Node.js built-ins only (`fetch`, `AbortSignal.timeout(10_000)`, `node:path`, `node:url`).
- Reuse the pagination (`Link: rel="next"`, max 10 pages, `per_page=100`) and retry-on-5xx pattern from `scripts/generate-changelog.mjs`.
- Read auth token from `options.token || process.env.GH_TOKEN || process.env.GITHUB_TOKEN`.
- For each release in `toDelete`, `DELETE /repos/${repo}/releases/${rel.id}` (treat 204/404 as success) followed by `DELETE /repos/${repo}/git/refs/tags/${encodeURIComponent(tag)}` (treat 204/404/422 as success).
- Catch per-item errors into `failed`, print a clear summary, and exit 0 unless `--fail-on-error` is set and `failed.length > 0`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `node --test scripts/__tests__/prune-ci-releases.test.mjs`
Expected: All tests PASS.

---

### Task 2: Update Windows CI Workflow for Versioned Pre-releases + Pointer + Pruning

**Files:**
- Modify: `.github/workflows/windows.yml:454-465`
- Modify: `.github/workflows/windows.yml:576-674`

**Interfaces:**
- Consumes: `scripts/prune-ci-releases.mjs` CLI (`--repo`, `--keep 10`, `--keep-tag`)
- Produces:
  - Signed `update-manifest.json` with `tag: "ci-v<effective_version>"` for CI builds.
  - Immutable GitHub Pre-release `ci-v<ci_version>` holding full release assets (`*.exe`, `*.zip`, `*-sbom.cdx.json`, `update-manifest.json`, `SHA256SUMS.txt`).
  - Lightweight rolling pre-release `ci-latest` holding only `update-manifest.json` and pointer release notes.

- [ ] **Step 1: Update manifest tag in `sign-and-package` (`.github/workflows/windows.yml:457-463`)**

Change the CI branch of `$releaseTag` from `"ci-latest"` to `"ci-v$env:EFFECTIVE_VERSION"`.

- [ ] **Step 2: Update `publish-ci` job in `.github/workflows/windows.yml:576-674`**

1. Update job name to `Publish CI Pre-release (ci-v* + ci-latest pointer)`.
2. Add lightweight checkout of `scripts/prune-ci-releases.mjs` (`actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` with `sparse-checkout: scripts/prune-ci-releases.mjs`, `persist-credentials: false`) and `actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce` (`node-version: "22"`, `package-manager-cache: false`).
3. Replace the publish step so it executes in strict two-phase order:
   - **Phase 1**: Publish/update `VERSION_TAG="ci-v${CI_VERSION}"` with title `"CraftShelf CI v${CI_VERSION}"`, `--prerelease`, `--target "$TARGET_SHA"`, `release-meta/release-notes.md` (or `--generate-notes` fallback), and all `assets/*`. If `gh release view "$VERSION_TAG"` already exists (workflow re-run), upload `assets/* --clobber` and `gh release edit --prerelease`.
   - **Phase 2**: Publish/update `POINTER_TAG="ci-latest"` with title `"CraftShelf CI Latest (v${CI_VERSION})"` and generated pointer notes referencing `https://github.com/${GH_REPO}/releases/tag/${VERSION_TAG}` (plus the changelog body when present), uploading ONLY `assets/update-manifest.json` (`--clobber`). When `ci-latest` already exists, force-move `refs/tags/ci-latest` to `$TARGET_SHA` and delete any existing asset whose name is not `update-manifest.json`.
4. Add step `Prune old CI pre-releases (keep latest 10)` running:
   ```bash
   node scripts/prune-ci-releases.mjs \
     --repo "$GH_REPO" \
     --keep 10 \
     --keep-tag "ci-v${CI_VERSION}"
   ```
   with `GH_TOKEN: ${{ github.token }}`, `GH_REPO: ${{ github.repository }}`, `CI_VERSION: ${{ needs.prepare-and-frontend.outputs.ci_version }}`.

- [ ] **Step 3: Validate workflow syntax and shell script logic**

Run `bash -n` on the extracted `publish-ci` shell block (if bash is available) and verify YAML structure parses cleanly with Node/PowerShell or inspect diff carefully.

---

### Task 3: Rust Updater Defense-in-Depth & Documentation Sync

**Files:**
- Modify: `src-tauri/src/core/app_updater.rs:262-286`
- Modify: `src-tauri/src/core/app_updater.rs:560-571`
- Modify: `src-tauri/src/core/app_updater.rs:1645-1684`
- Modify: `docs/configuration.md:68-75`
- Modify: `README.md:94,343`
- Modify: `README_EN.md:94,343`

**Interfaces:**
- Consumes: versioned CI tag convention `ci-v<ci_version>` and rolling pointer tag `ci-latest`.
- Produces: helper `is_ci_release_tag(tag: &str) -> bool` in `src-tauri/src/core/app_updater.rs` rejecting both `ci-latest` and `ci-v*` on the `stable` channel.

- [ ] **Step 1: Add failing unit tests in `src-tauri/src/core/app_updater.rs`**

Extend `test_manifest_channel_strict_enforcement` with assertions:
- `sample_payload_with_channel(Some("ci"), "ci-v1.2.3-ci.3.ga8fc4b1")` passes `"ci"` and `"CI"`, fails `"stable"`.
- `sample_payload_with_channel(Some("stable"), "ci-v1.2.3-ci.3.ga8fc4b1")` fails both `"stable"` and `"ci"`.

- [ ] **Step 2: Run targeted Rust test to verify the new spoofed `ci-v*` assertion fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml --locked test_manifest_channel_strict_enforcement`
Expected: FAIL on spoofed `stable` channel with `ci-v1.2.3-ci.3.ga8fc4b1` tag.

- [ ] **Step 3: Implement `is_ci_release_tag` in `src-tauri/src/core/app_updater.rs`**

Add `fn is_ci_release_tag(tag: &str) -> bool` returning true when `trimmed.eq_ignore_ascii_case("ci-latest") || trimmed.to_ascii_lowercase().starts_with("ci-v")`. Use it in `validate_manifest_channel` (rejecting on `stable`) and `manifest_to_update_info_with_running`.

- [ ] **Step 4: Run Rust updater tests**

Run: `cargo test --manifest-path src-tauri/Cargo.toml --locked app_updater`
Expected: All `app_updater` tests PASS.

- [ ] **Step 5: Update documentation**

Update `docs/configuration.md`, `README.md`, and `README_EN.md` to document:
- Each qualifying CI build publishes an immutable versioned pre-release (`ci-v<ci_version>`) with full assets and automatically retains the latest 10 CI pre-releases for rollback.
- `ci-latest` acts as the lightweight rolling updater pointer hosting `update-manifest.json` and linking to the latest `ci-v*` release.

- [ ] **Step 6: Run full frontend/script test suite and Rust verification**

Run:
- `npm test`
- `cargo test --manifest-path src-tauri/Cargo.toml --locked app_updater`
- `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` (note: check only touched file or confirm formatting on `app_updater.rs`)
Expected: All tests PASS with 0 failures.
