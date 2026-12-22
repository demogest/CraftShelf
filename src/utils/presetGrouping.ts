import type { InstalledVersion, PresetSummary } from "../types/index.ts";
import { normalizePathForCompare } from "./format.ts";

export interface PresetTargetGroup {
  key: string;
  kind: "version" | "custom_dir" | "unbound";
  label: string;
  targetModsDir: string | null;
  version: InstalledVersion | null;
  presets: PresetSummary[];
  activePresetId: string | null;
}

export function inferDirGroupLabel(modsDir: string): string {
  const path = modsDir.trim();
  const parts = path.split(/[\\/]+/).filter(Boolean);
  const leaf = parts.at(-1);
  return (leaf?.toLowerCase() === "mods" ? parts.at(-2) : leaf) ?? path;
}

export function getPresetsForVersion(
  presets: readonly PresetSummary[],
  versionModsDir: string | null | undefined,
): PresetSummary[] {
  if (!versionModsDir?.trim()) return [];
  const key = normalizePathForCompare(versionModsDir);
  return presets.filter(
    ({ targetModsDir }) => targetModsDir?.trim() && normalizePathForCompare(targetModsDir) === key,
  );
}

export function getActivePresetForVersion(
  presets: readonly PresetSummary[],
  versionModsDir: string | null | undefined,
): PresetSummary | null {
  return getPresetsForVersion(presets, versionModsDir).find((p) => p.isActiveInDir === true) ?? null;
}

export function getSiblingPresets(
  presets: readonly PresetSummary[],
  preset: Pick<PresetSummary, "targetModsDir"> | null | undefined,
): PresetSummary[] {
  return getPresetsForVersion(presets, preset?.targetModsDir);
}

export function groupPresetsByTarget(
  presets: readonly PresetSummary[],
  installedVersions: readonly InstalledVersion[],
): PresetTargetGroup[] {
  const versionsByDir = new Map<string, InstalledVersion>();
  for (const version of installedVersions) {
    const key = normalizePathForCompare(version.modsDir);
    if (!versionsByDir.has(key)) versionsByDir.set(key, version);
  }

  const groups = new Map<string, PresetTargetGroup>();
  const unbound: PresetSummary[] = [];
  for (const preset of presets) {
    const targetModsDir = preset.targetModsDir?.trim();
    if (!targetModsDir) {
      unbound.push(preset);
      continue;
    }

    const key = normalizePathForCompare(targetModsDir);
    let group = groups.get(key);
    if (!group) {
      const version = versionsByDir.get(key) ?? null;
      group = {
        key,
        kind: version ? "version" : "custom_dir",
        label: version?.id ?? inferDirGroupLabel(targetModsDir),
        targetModsDir,
        version,
        presets: [],
        activePresetId: null,
      };
      groups.set(key, group);
    }
    group.presets.push(preset);
    if (preset.isActiveInDir === true) group.activePresetId ??= preset.id;
  }

  const result = Array.from(groups.values());
  if (unbound.length > 0) {
    result.push({
      key: "__unbound__",
      kind: "unbound",
      label: "",
      targetModsDir: null,
      version: null,
      presets: unbound,
      activePresetId: null,
    });
  }
  return result;
}
