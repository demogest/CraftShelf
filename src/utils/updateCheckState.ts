import type { PresetUpdateCheckResult } from "../types/updates";

export type UpdateCheckStatus = "checking" | "error" | "up_to_date" | "has_updates";

export interface UpdateCheckState<T = unknown> {
  status: UpdateCheckStatus;
  updates: T[];
  error: string | null;
}

const DEFAULT_ERROR_MESSAGE = "检查更新失败，请检查网络连接后重试。";

export function normalizeUpdateCheckError(error: unknown): string {
  if (error === null || error === undefined) {
    return DEFAULT_ERROR_MESSAGE;
  }
  if (error instanceof Error) {
    const msg = error.message.trim();
    return msg || DEFAULT_ERROR_MESSAGE;
  }
  if (typeof error === "object" && "message" in error && typeof error.message === "string") {
    const msg = error.message.trim();
    return msg || DEFAULT_ERROR_MESSAGE;
  }
  const msg = String(error).trim();
  return msg || DEFAULT_ERROR_MESSAGE;
}

export function isCancelledUpdateCheckError(error: unknown): boolean {
  if (typeof error === "object" && error !== null && "code" in error && error.code === "CANCELLED") {
    return true;
  }
  const msg = normalizeUpdateCheckError(error).toLowerCase();
  return msg.includes("已取消") || msg.includes("cancelled") || msg.includes("canceled");
}

export interface UpdateCheckStageInfo {
  step: 1 | 2 | 3;
  title: string;
}

export function describeUpdateCheckStage(stage: string | null | undefined): UpdateCheckStageInfo {
  switch (stage) {
    case "modrinth":
      return { step: 2, title: "Modrinth 批量查询" };
    case "curseforge-fingerprint":
      return { step: 3, title: "CurseForge 指纹匹配" };
    case "curseforge-index":
      return { step: 3, title: "CurseForge 索引查询" };
    case "curseforge-files":
      return { step: 3, title: "CurseForge 更新详情" };
    case "curseforge":
      return { step: 3, title: "CurseForge 深度查询" };
    case "hash":
    default:
      return { step: 1, title: "本地文件指纹" };
  }
}

export function mergeRetryPresetUpdateReport(
  previous: PresetUpdateCheckResult,
  retry: PresetUpdateCheckResult,
  retriedHashes: readonly string[],
  retriedFileNames: readonly string[] = [],
): PresetUpdateCheckResult {
  const retriedSet = new Set(retriedHashes);
  const retriedNamePrefixes = retriedFileNames
    .map((name) => name.trim().toLowerCase())
    .filter(Boolean);

  const updates = [
    ...previous.updates.filter((u) => !retriedSet.has(u.modHash)),
    ...retry.updates,
  ];
  const seenHashes = new Set<string>();
  const dedupedUpdates = updates.filter((u) => {
    if (seenHashes.has(u.modHash)) return false;
    seenHashes.add(u.modHash);
    return true;
  });

  const keptSkipped = previous.skippedMods.filter((entry) => {
    const lower = entry.toLowerCase();
    return !retriedNamePrefixes.some(
      (name) => lower === name || lower.startsWith(`${name} ·`),
    );
  });
  const skippedMods = Array.from(new Set([...keptSkipped, ...retry.skippedMods]));

  const failedModHashes = Array.from(
    new Set([
      ...previous.failedModHashes.filter((h) => !retriedSet.has(h)),
      ...retry.failedModHashes,
    ]),
  );

  return {
    updates: dedupedUpdates,
    skippedMods,
    warnings: retry.warnings,
    failedModHashes,
    checkedCount: previous.checkedCount + retry.checkedCount,
    modrinthChecked: previous.modrinthChecked,
    curseforgeChecked: previous.curseforgeChecked,
  };
}

export function createCheckingState<T = unknown>(): UpdateCheckState<T> {
  return {
    status: "checking",
    updates: [],
    error: null,
  };
}

export function resolveUpdateCheckSuccess<T>(updates: readonly T[]): UpdateCheckState<T> {
  const list = [...updates];
  return {
    status: list.length > 0 ? "has_updates" : "up_to_date",
    updates: list,
    error: null,
  };
}

export function resolveUpdateCheckError<T = unknown>(error: unknown): UpdateCheckState<T> {
  return {
    status: "error",
    updates: [],
    error: normalizeUpdateCheckError(error),
  };
}

export function deriveUpdateCheckStatus<T>(
  checking: boolean,
  error: string | null | undefined,
  updates: readonly T[],
): UpdateCheckStatus {
  if (checking) return "checking";
  if (typeof error === "string" && error.trim().length > 0) return "error";
  return updates.length > 0 ? "has_updates" : "up_to_date";
}
