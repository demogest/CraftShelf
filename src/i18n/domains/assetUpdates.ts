import type { Locale, TranslationParams } from "../index.ts";

export const assetUpdatesZh = {
  checkButton: "检查更新",
  checking: "正在检查更新…",
  recheckButton: "重新检查",
  collapse: "收起",
  expand: "展开",

  "title.shaderpacks": "光影包更新",
  "title.resourcepacks": "资源包更新",
  "title.datapacks": "数据包更新",

  "summary.updatesAvailable": "有 {{count}} 项可更新",
  "summary.allUpToDate": "全部已是最新版本",
  "summary.locallyModified": "{{count}} 项已在本地修改",
  "summary.untracked": "{{count}} 项未追踪",

  "status.update_available": "有可用更新",
  "status.up_to_date": "已是最新版本",
  "status.locally_modified": "已在本地修改",
  "status.untracked": "未追踪",
  "status.unsupported_dir": "不支持更新文件夹形式的包",

  protectionNotice: "CraftShelf 不会自动覆盖未追踪或已在本地修改的文件。",
  datapackWarning: "数据包会影响世界存档。发现更新时，CraftShelf 只会提示你。你需要手动勾选要更新的数据包，CraftShelf 会先自动备份世界存档，备份成功后才会应用更新。",
  datapackBackupRequired: "更新数据包前自动备份世界存档（必选）",
  globalDatapackNotice: "全局 datapacks/ 文件夹不属于任何特定世界。请在对应的世界存档中管理该世界的数据包。",

  selectAllAuto: "全选可自动更新的项目",
  clearSelection: "清空选择",
  applySelected: "更新选中项 ({{count}})",
  applying: "正在应用更新…",
  versionTransition: "{{current}} → {{latest}}",
  "sourceLabel.modrinth": "Modrinth",
  "sourceLabel.curseforge": "CurseForge",

  outcomeSummary: "已更新 {{updated}} 项，跳过 {{skipped}} 项，失败 {{failed}} 项",
  worldBackupCreated: "世界存档已备份至 {{file}}",
  checkFailed: "无法检查更新",
  applyFailed: "无法应用更新",
  runningBlocked: "游戏正在运行，请先退出游戏再应用更新。",
} as const;

export type AssetUpdatesKey = keyof typeof assetUpdatesZh;

export const assetUpdatesEn = {
  checkButton: "Check for updates",
  checking: "Checking for updates…",
  recheckButton: "Check again",
  collapse: "Collapse",
  expand: "Expand",

  "title.shaderpacks": "Shader pack updates",
  "title.resourcepacks": "Resource pack updates",
  "title.datapacks": "Datapack updates",

  "summary.updatesAvailable": "Updates available ({{count}})",
  "summary.allUpToDate": "Everything is up to date",
  "summary.locallyModified": "Locally modified ({{count}})",
  "summary.untracked": "Untracked ({{count}})",

  "status.update_available": "Update available",
  "status.up_to_date": "Up to date",
  "status.locally_modified": "Locally modified",
  "status.untracked": "Untracked",
  "status.unsupported_dir": "Cannot update unpacked folders",

  protectionNotice: "CraftShelf never automatically overwrites untracked or locally modified files.",
  datapackWarning: "Datapacks affect your world save. CraftShelf only notifies you when updates are available. You must select each datapack you want to update. CraftShelf automatically backs up your world and applies updates only after the backup succeeds.",
  datapackBackupRequired: "Automatically back up the world before updating datapacks (required)",
  globalDatapackNotice: "The global datapacks/ folder isn’t tied to a specific world. Open a world save to manage its datapacks.",

  selectAllAuto: "Select all eligible for automatic updates",
  clearSelection: "Clear selection",
  applySelected: "Update selected ({{count}})",
  applying: "Applying updates…",
  versionTransition: "{{current}} → {{latest}}",
  "sourceLabel.modrinth": "Modrinth",
  "sourceLabel.curseforge": "CurseForge",

  outcomeSummary: "Updated {{updated}} · Skipped {{skipped}} · Failed {{failed}}",
  worldBackupCreated: "World backed up to {{file}}",
  checkFailed: "Could not check for updates",
  applyFailed: "Could not apply updates",
  runningBlocked: "The game is running. Quit the game before applying updates.",
} as const satisfies Record<AssetUpdatesKey, string>;

export function tAssetUpdates(locale: Locale, key: AssetUpdatesKey, params?: TranslationParams): string {
  const template = locale === "en-US" ? assetUpdatesEn[key] : assetUpdatesZh[key];
  if (!params) return template;
  return template.replace(/\{\{\s*([\w.-]+)\s*\}\}/g, (match, name: string) => {
    if (!Object.hasOwn(params, name) || params[name] == null) return match;
    return String(params[name]);
  });
}
