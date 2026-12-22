import type {
  InstalledModpack,
  ModpackSyncCandidate,
  ModpackUpgradePreview,
} from "../types/modpackUpgrade.ts";
import type { ProgressEvent } from "../types/index.ts";

export interface PartitionedSyncCandidates {
  compatible: ModpackSyncCandidate[];
  incompatible: ModpackSyncCandidate[];
  bestCompatible: ModpackSyncCandidate | null;
}

export function partitionSyncCandidates(
  candidates: readonly ModpackSyncCandidate[] | null | undefined,
): PartitionedSyncCandidates {
  const compatible: ModpackSyncCandidate[] = [];
  const incompatible: ModpackSyncCandidate[] = [];
  for (const item of candidates ?? []) {
    if (item.compatible) {
      compatible.push(item);
    } else {
      incompatible.push(item);
    }
  }
  return {
    compatible,
    incompatible,
    bestCompatible: compatible[0] ?? null,
  };
}

export function getMatchReasonLabel(reason: string): string {
  switch (reason) {
    case "project_id":
      return "同项目更新";
    case "pack_name":
      return "同名整合包";
    case "version_dir":
      return "同名版本目录";
    case "preset_name":
      return "同名预设";
    case "file_name":
      return "同名压缩包";
    default:
      return "已安装整合包";
  }
}

export interface VersionTransition {
  label: string;
  isSameVersion: boolean;
}

export function formatVersionTransition(
  currentVersion: string | null | undefined,
  nextVersion: string | null | undefined,
): VersionTransition {
  const cur = (currentVersion ?? "").trim();
  const next = (nextVersion ?? "").trim();
  if (!cur && !next) {
    return { label: "版本未标注", isSameVersion: true };
  }
  if (!cur) {
    return { label: `→ ${next}`, isSameVersion: false };
  }
  if (!next) {
    return { label: `${cur} → 未标注`, isSameVersion: false };
  }
  if (cur.toLowerCase() === next.toLowerCase()) {
    return { label: `${cur}（同版本号）`, isSameVersion: true };
  }
  return { label: `${cur} → ${next}`, isSameVersion: false };
}

export interface UpgradePreviewDiffSummary {
  totalChanges: number;
  hasChanges: boolean;
  hasConfigConflicts: boolean;
}

export function summarizeUpgradePreviewDiff(
  preview: Pick<
    ModpackUpgradePreview,
    "addedMods" | "removedPackMods" | "updatedMods" | "updatedOverrides" | "configConflicts"
  >,
): UpgradePreviewDiffSummary {
  const totalChanges =
    preview.addedMods.length +
    preview.removedPackMods.length +
    preview.updatedMods.length +
    preview.updatedOverrides.length +
    preview.configConflicts.length;
  return {
    totalChanges,
    hasChanges: totalChanges > 0,
    hasConfigConflicts: preview.configConflicts.length > 0,
  };
}

function sanitizeVersionSegment(raw: string): string {
  return raw
    .trim()
    .replace(/[\x00-\x1f<>:"/\\|?*]/g, "_")
    .replace(/[.\s]+$/, "")
    .replace(/^\s+/, "");
}

export function suggestNonConflictingVersionName(
  baseName: string,
  mcVersion: string | null | undefined,
  packVersion: string | null | undefined,
  existingNames: Iterable<string>,
): string {
  const trimmedBase = sanitizeVersionSegment(baseName) || "ImportedModpack";
  const taken = new Set<string>();
  for (const name of existingNames) {
    const k = name.trim().toLowerCase();
    if (k) taken.add(k);
  }
  if (!taken.has(trimmedBase.toLowerCase())) {
    return trimmedBase;
  }

  const candidates: string[] = [];
  const ver = sanitizeVersionSegment(packVersion ?? "");
  const mc = sanitizeVersionSegment(mcVersion ?? "");
  if (ver) candidates.push(`${trimmedBase}-${ver}`);
  if (mc) candidates.push(`${trimmedBase}-${mc}`);
  if (mc && ver) candidates.push(`${trimmedBase}-${mc}-${ver}`);

  for (const candidate of candidates) {
    const clean = sanitizeVersionSegment(candidate);
    if (clean && !taken.has(clean.toLowerCase())) {
      return clean;
    }
  }

  for (let i = 2; i < 1000; i += 1) {
    const numbered = `${trimmedBase} (${i})`;
    if (!taken.has(numbered.toLowerCase())) {
      return numbered;
    }
  }
  return `${trimmedBase}-${Date.now()}`;
}

function normalizePathForCompare(path: string): string {
  return path.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
}

/**
 * Given a deployed version directory (`<root>/versions/<versionName>`), return the
 * normalized `<root>` path, or `null` if the path does not follow that layout.
 */
export function extractGameRootFromVersionDir(versionDir: string | null | undefined): string | null {
  if (!versionDir) return null;
  const norm = normalizePathForCompare(versionDir);
  if (!norm) return null;
  const lastSlash = norm.lastIndexOf("/");
  if (lastSlash <= 0) return null;
  const versionsDir = norm.slice(0, lastSlash);
  if (!versionsDir.endsWith("/versions")) return null;
  const root = versionsDir.slice(0, -"/versions".length);
  return root || null;
}

export function collectConflictingVersionNames(
  installedVersions: ReadonlyArray<{ id: string; rootPath: string }>,
  matchingPacks: ReadonlyArray<Pick<ModpackSyncCandidate, "versionDir" | "versionName">> | null | undefined,
  selectedRootPath: string,
): string[] {
  const names: string[] = [];
  const normRoot = normalizePathForCompare(selectedRootPath);
  for (const v of installedVersions) {
    const vRoot = normalizePathForCompare(v.rootPath);
    if (!normRoot || vRoot === normRoot) {
      names.push(v.id);
    }
  }
  for (const c of matchingPacks ?? []) {
    if (!c.versionName) continue;
    if (!normRoot) {
      names.push(c.versionName);
      continue;
    }
    const candidateRoot = extractGameRootFromVersionDir(c.versionDir);
    if (candidateRoot && candidateRoot === normRoot) {
      names.push(c.versionName);
    }
  }
  return names;
}

export interface InitialUpgradeTargetResolution {
  resolvedId: string;
  missingRequestedId: boolean;
}

export function resolveInitialUpgradeTarget(
  rows: ReadonlyArray<Pick<InstalledModpack, "id" | "presetId">>,
  options: { initialInstalledId?: string; presetId?: string },
): InitialUpgradeTargetResolution {
  if (options.initialInstalledId) {
    if (rows.some((p) => p.id === options.initialInstalledId)) {
      return { resolvedId: options.initialInstalledId, missingRequestedId: false };
    }
    return { resolvedId: "", missingRequestedId: true };
  }
  if (options.presetId) {
    return {
      resolvedId: rows.find((p) => p.presetId === options.presetId)?.id ?? "",
      missingRequestedId: false,
    };
  }
  return {
    resolvedId: rows[0]?.id ?? "",
    missingRequestedId: false,
  };
}

export type UpgradeBusyTask =
  | "preview-modpack-upgrade"
  | "upgrade-modpack"
  | "market-modpack-download";

export function selectLiveUpgradeProgress(
  progress: ProgressEvent | null | undefined,
  expectedTask: UpgradeBusyTask | null,
): ProgressEvent | null {
  if (!progress || !expectedTask) return null;
  if (progress.task !== expectedTask) return null;
  if (
    progress.status === "completed" ||
    progress.status === "failed" ||
    progress.status === "cancelled"
  ) {
    return null;
  }
  return progress;
}
