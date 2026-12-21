import type {
  CompleteManualModsResult,
  InstallModpackResult,
  ManualModItem,
} from "../types";
import { getErrorMessage, isCancelledError } from "./errors.ts";

export type ModpackInstallOutcome =
  | "success"
  | "partial_success"
  | "manual_required"
  | "cancelled"
  | "failed";

export interface ModpackOutcomeSummary {
  outcome: ModpackInstallOutcome;
  title: string;
  description: string;
  toastType: "success" | "info" | "error";
  toastMessage: string;
  requiresUserReview: boolean;
  shouldOfferDirectLaunch: boolean;
  failedCount: number;
  manualRequiredCount: number;
}

export function isModpackCancelError(error: unknown): boolean {
  if (error === null || error === undefined) return false;
  if (isCancelledError(error)) return true;
  const msg = getErrorMessage(error, "").trim();
  if (!msg) return false;
  const lower = msg.toLowerCase();
  return msg.includes("已取消") || lower.includes("cancel") || lower.includes("aborted");
}

export function getManualModKey(item: ManualModItem, index: number): string {
  return `${item.projectId ?? "none"}:${item.fileId ?? "none"}:${index}`;
}

function extractBaseName(filePathOrName: string): string {
  const trimmed = filePathOrName.trim();
  const lastSlash = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return lastSlash >= 0 ? trimmed.slice(lastSlash + 1) : trimmed;
}

export function normalizeModFileName(filePathOrName: string): string {
  let base = extractBaseName(filePathOrName);
  try {
    base = decodeURIComponent(base);
  } catch {
    // Keep raw filename when percent-encoding is malformed.
  }
  base = base.trim().toLowerCase();
  if (base.endsWith(".disabled")) {
    base = base.slice(0, -".disabled".length);
  }
  return base;
}

function stripTrailingErrorReason(entry: string): string {
  const trimmed = entry.trim();
  if (!trimmed.endsWith(")")) return trimmed;
  let depth = 0;
  for (let i = trimmed.length - 1; i >= 0; i -= 1) {
    const ch = trimmed[i];
    if (ch === ")") {
      depth += 1;
    } else if (ch === "(") {
      depth -= 1;
      if (depth === 0) {
        if (i > 0 && trimmed[i - 1] === " ") {
          return trimmed.slice(0, i - 1).trim();
        }
        return trimmed;
      }
    }
  }
  return trimmed;
}

function normalizeFullPathForMatch(filePath: string): string {
  return filePath.trim().replace(/\\/g, "/").toLowerCase();
}

export interface ManualModCompletionUpdate {
  nextCompletedKeys: Set<string>;
  newlyMatchedCount: number;
  matchedCount: number;
  remainingCount: number;
  unmatchedSuccessCount: number;
}

/**
 * Reconciles a `completeManualModpackMods` result against the required manual mod list.
 * Only non-failed picked files matching uncompleted `manualRequiredMods` filenames are
 * counted, capped by both the backend success count (`addedCount + reusedCount`) and
 * `manualRequiredMods.length`.
 */
export function reconcileManualModCompletion(
  manualRequiredMods: ManualModItem[],
  completedKeys: ReadonlySet<string>,
  pickedPaths: string[],
  result: CompleteManualModsResult,
): ManualModCompletionUpdate {
  const validKeys = new Set(manualRequiredMods.map((item, idx) => getManualModKey(item, idx)));
  const nextCompletedKeys = new Set<string>();
  for (const k of completedKeys) {
    if (validKeys.has(k)) nextCompletedKeys.add(k);
  }

  const added = Number.isFinite(result.addedCount) ? Math.max(0, Math.floor(result.addedCount)) : 0;
  const reused = Number.isFinite(result.reusedCount) ? Math.max(0, Math.floor(result.reusedCount)) : 0;
  const successBudget = added + reused;

  const failedFullCounts = new Map<string, number>();
  const failedBaseCounts = new Map<string, number>();
  for (const entry of result.failedFiles ?? []) {
    const prefix = stripTrailingErrorReason(entry);
    if (!prefix) continue;
    if (prefix.includes("/") || prefix.includes("\\")) {
      const key = normalizeFullPathForMatch(prefix);
      failedFullCounts.set(key, (failedFullCounts.get(key) ?? 0) + 1);
    } else {
      const baseKey = normalizeModFileName(prefix);
      if (baseKey) {
        failedBaseCounts.set(baseKey, (failedBaseCounts.get(baseKey) ?? 0) + 1);
      }
    }
  }

  let newlyMatchedCount = 0;
  if (successBudget > 0 && manualRequiredMods.length > 0) {
    // Consume exact full-path failures first so a bad copy in one directory never
    // masks a valid copy with the same basename in another directory.
    const survivingPaths: string[] = [];
    for (const rawPath of pickedPaths) {
      const fullKey = normalizeFullPathForMatch(rawPath);
      const fullFailCount = failedFullCounts.get(fullKey) ?? 0;
      if (fullFailCount > 0) {
        failedFullCounts.set(fullKey, fullFailCount - 1);
        continue;
      }
      survivingPaths.push(rawPath);
    }

    for (const rawPath of survivingPaths) {
      if (newlyMatchedCount >= successBudget) break;
      const normBase = normalizeModFileName(rawPath);
      if (!normBase) continue;
      const baseFailCount = failedBaseCounts.get(normBase) ?? 0;
      if (baseFailCount > 0) {
        failedBaseCounts.set(normBase, baseFailCount - 1);
        continue;
      }

      const matchIdx = manualRequiredMods.findIndex((item, idx) => {
        const key = getManualModKey(item, idx);
        if (nextCompletedKeys.has(key)) return false;
        return normalizeModFileName(item.fileName) === normBase;
      });
      if (matchIdx >= 0) {
        nextCompletedKeys.add(getManualModKey(manualRequiredMods[matchIdx], matchIdx));
        newlyMatchedCount += 1;
      }
    }
  }

  const matchedCount = Math.min(manualRequiredMods.length, nextCompletedKeys.size);
  const remainingCount = Math.max(0, manualRequiredMods.length - matchedCount);
  const unmatchedSuccessCount = Math.max(0, successBudget - newlyMatchedCount);

  return {
    nextCompletedKeys,
    newlyMatchedCount,
    matchedCount,
    remainingCount,
    unmatchedSuccessCount,
  };
}

function getTargetLabel(result: InstallModpackResult): string {
  if (result.mode === "deploy_version" && result.versionId) {
    return `整合包「${result.versionId}」`;
  }
  if (result.preset?.name) {
    return `预设「${result.preset.name}」`;
  }
  return "整合包";
}

function hasAnyInstalledContent(result: InstallModpackResult): boolean {
  // Rust always populates versionId (deploy_version) or preset (preset_only),
  // so only actual installed/extracted counts reflect real progress.
  return (
    result.bundledModsInstalled > 0 ||
    result.reusedFromLibrary > 0 ||
    result.downloadedMods > 0 ||
    result.overridesExtracted > 0
  );
}

export function classifyModpackInstallResult(
  result: InstallModpackResult | null,
  error?: unknown,
): ModpackOutcomeSummary {
  if (error !== undefined && error !== null) {
    const rawMsg = getErrorMessage(error, "未知错误");
    if (isModpackCancelError(error)) {
      return {
        outcome: "cancelled",
        title: "已取消整合包部署",
        description: rawMsg,
        toastType: "info",
        toastMessage: rawMsg,
        requiresUserReview: false,
        shouldOfferDirectLaunch: false,
        failedCount: 0,
        manualRequiredCount: 0,
      };
    }
    return {
      outcome: "failed",
      title: "整合包部署失败",
      description: rawMsg,
      toastType: "error",
      toastMessage: `整合包安装失败: ${rawMsg}`,
      requiresUserReview: true,
      shouldOfferDirectLaunch: false,
      failedCount: 0,
      manualRequiredCount: 0,
    };
  }

  if (!result) {
    return {
      outcome: "failed",
      title: "整合包部署失败",
      description: "未收到有效的部署结果。",
      toastType: "error",
      toastMessage: "整合包安装失败: 未收到有效的部署结果",
      requiresUserReview: true,
      shouldOfferDirectLaunch: false,
      failedCount: 0,
      manualRequiredCount: 0,
    };
  }

  const failedCount = result.failedFiles?.length ?? 0;
  const manualRequiredCount = result.manualRequiredMods?.length ?? 0;
  const targetLabel = getTargetLabel(result);

  if (failedCount > 0 && !hasAnyInstalledContent(result)) {
    const details =
      manualRequiredCount > 0
        ? `全部 ${failedCount} 个自动下载文件失败，且另有 ${manualRequiredCount} 个受限模组待手动补齐，未能完成安装。`
        : `全部 ${failedCount} 个文件处理失败，未能完成安装。`;
    return {
      outcome: "failed",
      title: "整合包部署失败",
      description: details,
      toastType: "error",
      toastMessage:
        manualRequiredCount > 0
          ? `${targetLabel}安装失败：${failedCount} 个文件失败，另有 ${manualRequiredCount} 个待手动补齐`
          : `${targetLabel}安装失败：${failedCount} 个文件未能处理`,
      requiresUserReview: true,
      shouldOfferDirectLaunch: false,
      failedCount,
      manualRequiredCount,
    };
  }

  if (failedCount > 0) {
    const details =
      manualRequiredCount > 0
        ? `有 ${failedCount} 个文件拉取失败，且另有 ${manualRequiredCount} 个受限模组待手动补齐`
        : `有 ${failedCount} 个文件未能自动拉取`;
    return {
      outcome: "partial_success",
      title:
        result.mode === "deploy_version" && result.versionId
          ? `版本「${result.versionId}」部分部署完成`
          : `${targetLabel}部分导入完成`,
      description: `${details}。请先核查下方清单，确认无缺失关键模组后再启动游戏。`,
      toastType: "info",
      toastMessage: `${targetLabel}部分完成：${details}`,
      requiresUserReview: true,
      shouldOfferDirectLaunch: false,
      failedCount,
      manualRequiredCount,
    };
  }

  if (manualRequiredCount > 0) {
    return {
      outcome: "manual_required",
      title: "需要手动补齐受限模组",
      description: `仍有 ${manualRequiredCount} 个受限模组需手动下载并补齐，直接启动可能导致缺少模组或崩溃。`,
      toastType: "info",
      toastMessage: `${targetLabel}已导入，但有 ${manualRequiredCount} 个受限模组待手动补齐`,
      requiresUserReview: true,
      shouldOfferDirectLaunch: false,
      failedCount,
      manualRequiredCount,
    };
  }

  if (result.mode === "deploy_version" && result.versionId) {
    return {
      outcome: "success",
      title: `版本「${result.versionId}」已部署完毕`,
      description: "所有整合包文件已完整部署，可直接启动游玩。",
      toastType: "success",
      toastMessage: `整合包「${result.versionId}」已部署完成`,
      requiresUserReview: false,
      shouldOfferDirectLaunch: true,
      failedCount: 0,
      manualRequiredCount: 0,
    };
  }

  return {
    outcome: "success",
    title: result.preset?.name ? `预设「${result.preset.name}」已导入完成` : "整合包已导入完成",
    description: "所有模组已完整导入。",
    toastType: "success",
    toastMessage: result.preset
      ? `已导入预设「${result.preset.name}」（内置 ${result.bundledModsInstalled}，复用 ${result.reusedFromLibrary}，下载 ${result.downloadedMods}）`
      : "整合包已导入完成",
    requiresUserReview: false,
    shouldOfferDirectLaunch: true,
    failedCount: 0,
    manualRequiredCount: 0,
  };
}
