import type { Locale, TranslationParams } from "../index.ts";

export const crashRecoveryZh = {
  thisLaunch: "本次启动",
  localAnalysis: "本地分析",
  evidence: "关键证据",
  preview: "脱敏诊断报告预览 · Markdown",
  review: "分享前请检查预览，确认没有需要保密的内容。",
  save: "保存为文件",
  copy: "一键复制脱敏报告",
  saved: "报告已保存",
  copied: "已复制脱敏报告",
  copyFailed: "复制失败，请在预览中手动复制。",
  saveFailed: "保存失败，请检查文件路径和写入权限。",
  recentChanges: "距上次成功启动后的变更",
  lastGoodAt: "上次成功启动于 {{time}}",
  addedMods: "新增模组",
  updatedMods: "更新模组",
  removedMods: "移除模组",
  toggledMods: "启用状态变更",
  changedConfigs: "变更的配置文件",
  more: "另有 {{count}} 项",
  snapshot: "推荐快照「{{label}}」",
  rollback: "回退至最近可用预设快照",
  scope: "回退会用快照中的模组列表替换预设当前的模组列表，不会改动世界存档。",
  confirmPreset: "将预设「{{preset}}」回退至快照「{{label}}」？",
  confirmSnapshot: "回退至快照「{{label}}」？",
  confirm: "确认回退",
  checking: "正在查找快照…",
  restoring: "正在回退…",
  restored: "已恢复预设快照。",
  restoredSynced: "已恢复预设快照并同步到游戏目录。",
  unavailable: "找不到推荐快照，请重新诊断或检查预设快照列表。",
  locked: "数据目录已迁移，请重启应用后再回退。",
  failed: "回退未完成，请检查预设。{{error}}",
  refreshFailed: "预设列表刷新失败，请重新加载。",
} as const;

export type CrashRecoveryKey = keyof typeof crashRecoveryZh;

export const crashRecoveryEn = {
  thisLaunch: "This launch",
  localAnalysis: "Local analysis",
  evidence: "Key Evidence",
  preview: "Sanitized report preview · Markdown",
  review: "Check the preview for sensitive information before sharing.",
  save: "Save to File",
  copy: "Copy Sanitized Report",
  saved: "Report saved",
  copied: "Sanitized report copied",
  copyFailed: "Copy failed. Copy the text from the preview manually.",
  saveFailed: "Save failed. Check the file path and write permissions.",
  recentChanges: "Recent Changes Since Last Successful Launch",
  lastGoodAt: "Last successful launch at {{time}}",
  addedMods: "Added mods",
  updatedMods: "Updated mods",
  removedMods: "Removed mods",
  toggledMods: "Toggled mods",
  changedConfigs: "Changed config files",
  more: "{{count}} more",
  snapshot: "Recommended snapshot “{{label}}”",
  rollback: "Rollback to Latest Safe Snapshot",
  scope: "Rollback replaces the preset’s current mod list with the snapshot’s mod list. World saves are untouched.",
  confirmPreset: "Roll back preset “{{preset}}” to snapshot “{{label}}”?",
  confirmSnapshot: "Roll back to snapshot “{{label}}”?",
  confirm: "Confirm Rollback",
  checking: "Looking up snapshot…",
  restoring: "Rolling back…",
  restored: "Preset snapshot restored.",
  restoredSynced: "Preset snapshot restored and synced to the game directory.",
  unavailable: "Recommended snapshot not found. Run diagnostics again or check the preset’s snapshots.",
  locked: "Restart the app after data migration to enable rollback.",
  failed: "Rollback did not finish. Check the preset. {{error}}",
  refreshFailed: "Could not refresh the preset list. Please reload it.",
} as const satisfies Record<CrashRecoveryKey, string>;

export function tCrashRecovery(locale: Locale, key: CrashRecoveryKey, params?: TranslationParams): string {
  const template = (locale === "en-US" ? crashRecoveryEn : crashRecoveryZh)[key];
  if (!params) return template;
  return template.replace(/\{\{\s*([\w.-]+)\s*\}\}/g, (token, name: string) =>
    Object.hasOwn(params, name) && params[name] != null ? String(params[name]) : token,
  );
}
