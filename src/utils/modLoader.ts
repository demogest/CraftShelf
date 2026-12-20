import type { ModInfo, ModLoader, PresetModItem } from "../types";

const CONNECTOR_MOD_IDS = new Set([
  "connector",
  "connectormod",
  "sinytra_connector",
]);

const STANDARD_LOADER_ORDER: readonly ModLoader[] = [
  "fabric",
  "neoforge",
  "forge",
  "quilt",
  "forge-legacy",
  "unknown",
];

export type PresetModLoaderStatus = "native" | "bridged" | "mismatch" | "neutral";

export interface PresetModLoaderResolution {
  status: PresetModLoaderStatus;
  effectiveLoader: ModLoader;
  allLoaders: ModLoader[];
  bridgedViaConnector: boolean;
  isMultiLoader: boolean;
  showBadgeInSingleLoaderPreset: boolean;
}

export type PresetLoaderFilterValue = "all" | "native" | "connector-fabric" | ModLoader;

export interface PresetLoaderFilterOption {
  value: PresetLoaderFilterValue;
  kind: "all" | "native" | "bridged" | "loader";
  loader?: ModLoader;
}

function normalizeLoader(loader: string | null | undefined): string {
  return (loader ?? "").trim().toLowerCase();
}

export function isSinytraConnector(
  mod: Pick<ModInfo, "modId" | "dependencies">,
): boolean {
  const id = mod.modId.trim().toLowerCase();
  if (CONNECTOR_MOD_IDS.has(id)) {
    return true;
  }
  return mod.dependencies.some(
    (dep) =>
      dep.kind === "provides" &&
      CONNECTOR_MOD_IDS.has(dep.modId.trim().toLowerCase()),
  );
}

export function hasSinytraConnector(
  mods: ReadonlyArray<Pick<PresetModItem, "enabled" | "modInfo">>,
): boolean {
  return mods.some((item) => item.enabled && isSinytraConnector(item.modInfo));
}

export function allowsFabricBridge(
  presetLoader: string,
  hasConnector: boolean,
): boolean {
  if (!hasConnector) return false;
  const target = normalizeLoader(presetLoader);
  return target === "neoforge" || target === "forge";
}

export function isSingleTargetPresetLoader(presetLoader: string): boolean {
  const target = normalizeLoader(presetLoader);
  return (
    target !== "" &&
    target !== "mixed" &&
    target !== "all" &&
    target !== "unknown"
  );
}

export function getModAllLoaders(
  mod: Pick<ModInfo, "loader" | "supportedLoaders">,
): ModLoader[] {
  const result: ModLoader[] = [];
  const pushUnique = (loader: ModLoader | undefined) => {
    if (!loader || loader === "unknown") return;
    if (!result.includes(loader)) {
      result.push(loader);
    }
  };
  pushUnique(mod.loader);
  for (const extra of mod.supportedLoaders ?? []) {
    pushUnique(extra);
  }
  return result.length > 0 ? result : ["unknown"];
}

export function resolvePresetModLoader(
  mod: Pick<ModInfo, "loader" | "supportedLoaders">,
  presetLoader: string,
  hasConnector: boolean,
): PresetModLoaderResolution {
  const allLoaders = getModAllLoaders(mod);
  const concreteLoaders = allLoaders.filter((l) => l !== "unknown");
  const isMultiLoader = concreteLoaders.length > 1;
  const target = normalizeLoader(presetLoader);

  if (!isSingleTargetPresetLoader(target)) {
    return {
      status: "neutral",
      effectiveLoader: mod.loader,
      allLoaders,
      bridgedViaConnector: false,
      isMultiLoader,
      showBadgeInSingleLoaderPreset: false,
    };
  }

  if (concreteLoaders.some((l) => l === target)) {
    return {
      status: "native",
      effectiveLoader: target as ModLoader,
      allLoaders,
      bridgedViaConnector: false,
      isMultiLoader,
      showBadgeInSingleLoaderPreset: false,
    };
  }

  if (
    allowsFabricBridge(target, hasConnector) &&
    concreteLoaders.includes("fabric")
  ) {
    return {
      status: "bridged",
      effectiveLoader: "fabric",
      allLoaders,
      bridgedViaConnector: true,
      isMultiLoader,
      showBadgeInSingleLoaderPreset: true,
    };
  }

  return {
    status: "mismatch",
    effectiveLoader: mod.loader,
    allLoaders,
    bridgedViaConnector: false,
    isMultiLoader,
    showBadgeInSingleLoaderPreset: true,
  };
}

export function countEnabledBridgedMods(
  mods: ReadonlyArray<Pick<PresetModItem, "enabled" | "modInfo">>,
  presetLoader: string,
  hasConnector: boolean,
): number {
  if (!allowsFabricBridge(presetLoader, hasConnector)) return 0;
  let count = 0;
  for (const item of mods) {
    if (
      item.enabled &&
      resolvePresetModLoader(item.modInfo, presetLoader, hasConnector).status ===
        "bridged"
    ) {
      count += 1;
    }
  }
  return count;
}

export function shouldShowPresetLoaderFilter(
  mods: ReadonlyArray<Pick<PresetModItem, "modInfo">>,
  presetLoader: string,
  hasConnector: boolean,
): boolean {
  if (mods.length === 0) return false;
  const target = normalizeLoader(presetLoader);
  if (!isSingleTargetPresetLoader(target)) {
    const distinctLoaders = new Set(
      mods.map((m) => normalizeLoader(m.modInfo.loader)),
    );
    return distinctLoaders.size > 1 || target === "mixed";
  }
  return mods.some(
    (m) =>
      resolvePresetModLoader(m.modInfo, target, hasConnector).status !==
      "native",
  );
}

export function getPresetLoaderFilterOptions(
  mods: ReadonlyArray<Pick<PresetModItem, "modInfo">>,
  presetLoader: string,
  hasConnector: boolean,
): PresetLoaderFilterOption[] {
  if (!shouldShowPresetLoaderFilter(mods, presetLoader, hasConnector)) {
    return [];
  }

  const target = normalizeLoader(presetLoader);
  if (!isSingleTargetPresetLoader(target)) {
    return [
      { value: "all", kind: "all" },
      ...STANDARD_LOADER_ORDER.map(
        (loader): PresetLoaderFilterOption => ({
          value: loader,
          kind: "loader",
          loader,
        }),
      ),
    ];
  }

  let hasBridged = false;
  const mismatchedLoaders = new Set<ModLoader>();
  for (const item of mods) {
    const resolved = resolvePresetModLoader(item.modInfo, target, hasConnector);
    if (resolved.status === "bridged") {
      hasBridged = true;
    } else if (resolved.status === "mismatch") {
      mismatchedLoaders.add(resolved.effectiveLoader);
    }
  }

  const options: PresetLoaderFilterOption[] = [
    { value: "all", kind: "all" },
    { value: "native", kind: "native", loader: target as ModLoader },
  ];
  if (hasBridged) {
    options.push({
      value: "connector-fabric",
      kind: "bridged",
      loader: "fabric",
    });
  }
  for (const loader of STANDARD_LOADER_ORDER) {
    if (mismatchedLoaders.has(loader)) {
      options.push({ value: loader, kind: "loader", loader });
    }
  }
  return options;
}

export function matchesPresetLoaderFilter(
  item: Pick<PresetModItem, "modInfo">,
  filterValue: string,
  presetLoader: string,
  hasConnector: boolean,
): boolean {
  if (filterValue === "all") return true;
  const resolved = resolvePresetModLoader(
    item.modInfo,
    presetLoader,
    hasConnector,
  );
  if (filterValue === "native") {
    return resolved.status === "native";
  }
  if (filterValue === "connector-fabric") {
    return resolved.status === "bridged";
  }
  if (isSingleTargetPresetLoader(presetLoader)) {
    return (
      resolved.status === "mismatch" && resolved.effectiveLoader === filterValue
    );
  }
  return resolved.allLoaders.includes(filterValue as ModLoader);
}
