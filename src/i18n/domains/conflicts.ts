import type { Locale, TranslationParams } from "../index.ts";
import type { PresetIssue } from "../../types/index.ts";

export const conflictsZh = {
  healthCheck: "健康检查",
  mod_conflict: "显式冲突",
  mod_discouraged: "不建议共存",
  duplicate_mod_id: "重复 ID",
  version_conflict: "版本冲突",
  loader_mismatch: "加载器",
  missing_dependency: "缺少前置",
  error: "错误",
  warning: "警告",
  presetIssues: "当前预设提示（{{count}}）",
  declarations: "冲突声明",
  enabled: "已启用",
  incompatibleMods: "此版本与以下模组不兼容",
  installedConflict: "与当前预设中已安装的模组不兼容",
  installedMod: "{{name}}（已安装）",
  inBatchMod: "{{name}}（在当前批量队列中）",
  batchConflictSummary: "批量队列中有 {{count}} 项存在不兼容冲突（与已安装模组或队列内其他模组冲突），请核对后再安装。",
  batchDeclaredOnly: "已声明不兼容：{{names}}",
  excludedRequired: "已从安装列表排除 {{count}} 个不兼容的必需前置。此模组可能无法运行。",
} as const;

type ConflictKey = keyof typeof conflictsZh;

export const conflictsEn = {
  healthCheck: "Health Check",
  mod_conflict: "Conflict",
  mod_discouraged: "Discouraged",
  duplicate_mod_id: "Duplicate",
  version_conflict: "Version",
  loader_mismatch: "Loader",
  missing_dependency: "Missing Dep",
  error: "Error",
  warning: "Warning",
  presetIssues: "Preset issues ({{count}})",
  declarations: "Declared Conflicts / Incompatibilities",
  enabled: "Enabled",
  incompatibleMods: "This version is incompatible with the following mods",
  installedConflict: "Incompatible with an installed mod in your preset",
  installedMod: "{{name}} (installed)",
  inBatchMod: "{{name}} (in this batch)",
  batchConflictSummary: "{{count}} item(s) in this batch declare incompatibilities with installed mods or other queued items. Review before installing.",
  batchDeclaredOnly: "Declared incompatible: {{names}}",
  excludedRequired: "Required mods skipped due to conflicts ({{count}}). This mod may not work.",
} as const satisfies Record<ConflictKey, string>;

export function tConflicts(locale: Locale, key: ConflictKey, params?: TranslationParams): string {
  const template = locale === "en-US" ? conflictsEn[key] : conflictsZh[key];
  if (!params) return template;
  return template.replace(/\{\{\s*([A-Za-z0-9_.-]+)\s*\}\}/g, (match, name: string) =>
    Object.hasOwn(params, name) && params[name] != null ? String(params[name]) : match,
  );
}

// Category colors are stable even when the analyzer varies an issue's severity.
export function issueBadge(locale: Locale, { kind, severity }: Pick<PresetIssue, "kind" | "severity">) {
  switch (kind) {
    case "mod_conflict":
    case "duplicate_mod_id":
    case "version_conflict":
      return { label: tConflicts(locale, kind), danger: true };
    case "mod_discouraged":
    case "loader_mismatch":
    case "missing_dependency":
      return { label: tConflicts(locale, kind), danger: false };
    default:
      const danger = severity === "error";
      return { label: tConflicts(locale, danger ? "error" : "warning"), danger };
  }
}
