import type { MarketDependency, MarketProject, MarketVersionFile } from "../types/index.ts";

export interface BatchRowLike {
  key: string;
  project: Pick<MarketProject, "source" | "id" | "name" | "projectType">;
  phase: string;
  versions: MarketVersionFile[];
  selectedVersionId: string | null;
}

export interface BatchIncompatibleEntry {
  dep: MarketDependency;
  displayName: string;
  alreadyInstalled: boolean;
  inBatch: boolean;
}

export interface BatchRowIncompatibility {
  entries: BatchIncompatibleEntry[];
  hasInstalledConflict: boolean;
  hasInBatchConflict: boolean;
}

export interface BatchIncompatibilitySummary {
  byRowKey: Map<string, BatchRowIncompatibility>;
  activeConflictRowCount: number;
}

export function analyzeBatchIncompatibilities(rows: BatchRowLike[]): BatchIncompatibilitySummary {
  const activeModProjectKeys = new Map<string, { key: string; name: string }>();
  const doneModProjectKeys = new Map<string, { key: string; name: string }>();
  for (const row of rows) {
    if (row.project.projectType !== "mod" || row.phase === "unavailable") {
      continue;
    }
    const projectKey = `${row.project.source}:${row.project.id}`;
    if (row.phase === "done") {
      doneModProjectKeys.set(projectKey, { key: row.key, name: row.project.name });
    } else {
      activeModProjectKeys.set(projectKey, { key: row.key, name: row.project.name });
    }
  }

  const byRowKey = new Map<string, BatchRowIncompatibility>();
  let activeConflictRowCount = 0;

  for (const row of rows) {
    if (row.project.projectType !== "mod" || row.phase === "unavailable" || row.phase === "done") {
      continue;
    }
    const chosen =
      row.versions.find((v) => v.versionId === row.selectedVersionId) ?? row.versions[0] ?? null;
    if (!chosen) continue;

    const rawIncompatible = chosen.dependencies.filter(
      (dep) => dep.dependencyType === "incompatible",
    );
    if (rawIncompatible.length === 0) continue;

    const entries: BatchIncompatibleEntry[] = rawIncompatible.map((dep) => {
      const targetKey = dep.projectId ? `${dep.source}:${dep.projectId}` : null;
      const peer = targetKey ? activeModProjectKeys.get(targetKey) : undefined;
      const donePeer = targetKey ? doneModProjectKeys.get(targetKey) : undefined;
      const inBatch = Boolean(peer && peer.key !== row.key);
      const alreadyInstalled = Boolean(dep.alreadyInstalled || (donePeer && donePeer.key !== row.key));
      const displayName =
        dep.name || peer?.name || donePeer?.name || dep.projectId || dep.versionId || dep.source;
      return {
        dep,
        displayName,
        alreadyInstalled,
        inBatch,
      };
    });

    entries.sort(
      (a, b) =>
        Number(b.alreadyInstalled || b.inBatch) - Number(a.alreadyInstalled || a.inBatch) ||
        Number(b.alreadyInstalled) - Number(a.alreadyInstalled),
    );

    const hasInstalledConflict = entries.some((e) => e.alreadyInstalled);
    const hasInBatchConflict = entries.some((e) => e.inBatch);
    if (hasInstalledConflict || hasInBatchConflict) {
      activeConflictRowCount++;
    }

    byRowKey.set(row.key, {
      entries,
      hasInstalledConflict,
      hasInBatchConflict,
    });
  }

  return { byRowKey, activeConflictRowCount };
}
