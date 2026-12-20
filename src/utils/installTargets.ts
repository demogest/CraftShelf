import type { InstalledVersion, PresetSummary } from "../types";

export function normalizeMarketLoader(raw: string): string {
  const lower = raw.trim().toLowerCase();
  if (lower === "forge-legacy") return "forge";
  if (lower === "fabric" || lower === "neoforge" || lower === "forge" || lower === "quilt") {
    return lower;
  }
  return "all";
}

export interface InstallTargetOption {
  value: string;
  label: string;
  kind: "preset" | "version" | "library";
  presetId: string | null;
  versionDir: string | null;
  modsDir: string | null;
  mcVersion: string;
  loader: string;
}

export function buildInstallTargetOptions(
  presets: PresetSummary[],
  installedVersions: InstalledVersion[],
): InstallTargetOption[] {
  const opts: InstallTargetOption[] = [];
  for (const p of presets) {
    opts.push({
      value: `preset:${p.id}`,
      label: `预设 · ${p.name}${p.mcVersion ? ` (${p.mcVersion})` : ""}`,
      kind: "preset",
      presetId: p.id,
      versionDir: null,
      modsDir: null,
      mcVersion: p.mcVersion || "",
      loader: normalizeMarketLoader(p.loader || "all"),
    });
  }
  for (const v of installedVersions) {
    const mainLoader =
      v.addons.find((a) => ["fabric", "neoforge", "forge", "quilt"].includes(a.kind))?.kind ??
      "all";
    opts.push({
      value: `version:${v.id}`,
      label: `游戏版本 · ${v.id} (MC ${v.mcVersion})`,
      kind: "version",
      presetId: null,
      versionDir: v.isIsolated ? v.versionDir : v.rootPath,
      modsDir: v.modsDir,
      mcVersion: v.mcVersion,
      loader: mainLoader,
    });
  }
  opts.push({
    value: "library",
    label: "仅下载至中央模组库",
    kind: "library",
    presetId: null,
    versionDir: null,
    modsDir: null,
    mcVersion: "",
    loader: "all",
  });
  return opts;
}
