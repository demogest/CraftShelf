import type { Locale, TranslationParams } from "../index.ts";

export const bisectZh = {
  title: "模组冲突二分排查",
  subtitle: "分组测试已启用的模组，逐步缩小排查范围。",
  close: "关闭",
  closeHint: "关闭 (Esc)",
  entryButton: "排查模组冲突",
  entryHint: "在临时副本中用二分法找出可能引发问题的模组。",

  setupIntro: "每轮测试一组模组。根据原问题是否重现，CraftShelf 会为下一轮选择要测试的模组。",
  safetyNotice: "所有测试都在独立的临时副本中进行，原预设和原实例保持不变。",
  pinnedTitle: "固定已确认正常的模组",
  pinnedHint: "选中的模组会在每轮测试中保持启用，不参与排查。",
  selectCoreHint: "建议只固定你确认正常且游戏运行必需的核心模组。",
  startButton: "开始排查",
  starting: "正在准备临时副本…",
  resumeNotice: "此预设有未完成的排查，可以从上次的进度继续。",
  notEnoughMods: "可供排查的模组不足。请启用更多模组或减少固定的模组。",

  stepProgress: "第 {{step}} 步，预计共 {{estimated}} 步",
  remainingSuspects: "剩余 {{count}} 个待排查模组",
  tempDirLabel: "临时副本目录",
  openTempModsDir: "打开临时模组目录",
  copyTempDir: "复制临时副本路径",
  copied: "已复制",
  testInstructions: "从临时副本启动游戏，重复触发原问题的操作。退出游戏后，选择本轮测试结果。",

  currentTestListTitle: "本轮测试的模组 ({{count}})",
  autoDepsTitle: "自动加入的前置模组 ({{count}})",
  autoDepsHint: "本轮启用的模组需要这些前置模组，CraftShelf 已自动将它们加入临时副本。",
  pinnedModsTitle: "固定启用的模组 ({{count}})",
  excludedModsTitle: "本轮未启用的模组 ({{count}})",

  verdictGood: "问题未重现",
  verdictGoodHint: "已完成相同操作，原问题没有出现。",
  verdictBad: "问题重现",
  verdictBadHint: "出现了与原来相同的问题。",
  verdictSkip: "跳过本轮",
  verdictSkipHint: "遇到了其他问题，或无法判断原问题是否重现。",
  undo: "撤销上一步",
  abort: "中止排查",
  aborting: "正在中止排查…",
  recording: "正在记录测试结果…",

  historyTitle: "测试记录",
  historyEmpty: "暂无测试记录。",
  historyStep: "第 {{step}} 步 · {{verdict}} · 测试了 {{tested}} 个模组 · 剩余 {{remaining}} 个待排查",
  "verdictLabel.good": "未重现",
  "verdictLabel.bad": "已重现",
  "verdictLabel.skip": "已跳过",

  resultCulpritTitle: "已定位可疑模组",
  resultCulpritDesc: "测试结果指向以下模组。可以在预设中禁用它们，再次运行游戏以确认问题是否解决。",
  resultInteractionTitle: "多个模组可能存在冲突",
  resultInteractionDesc: "问题可能只在这些模组同时启用时出现。请尝试每次禁用其中一个，再重复测试。",
  resultNoCulpritTitle: "未能定位问题模组",
  resultNoCulpritDesc: "本次测试未能确定问题与哪个模组有关。请检查固定的模组和复现步骤后重试。",

  disableCulpritsButton: "禁用选中的模组 ({{count}})",
  disableCulpritsHint: "CraftShelf 会先自动创建预设快照，再在原预设中禁用选中的模组。",
  disabling: "正在禁用模组…",
  disabledSuccess: "已在预设中禁用 {{count}} 个模组。",
  finishCleanup: "结束排查并清理临时副本",
  loadError: "无法加载模组排查进度。",
  actionError: "无法完成排查操作，请重试。",
} as const;

export type BisectKey = keyof typeof bisectZh;

export const bisectEn = {
  title: "Mod conflict bisect",
  subtitle: "Test enabled mods in groups to narrow down the cause.",
  close: "Close",
  closeHint: "Close (Esc)",
  entryButton: "Troubleshoot mod conflicts",
  entryHint: "Use a binary search in a temporary copy to find mods that may be causing the issue.",

  setupIntro: "Test one group of mods at a time. CraftShelf chooses the next group based on whether the original issue returns.",
  safetyNotice: "All tests run in an isolated temporary copy. Your original preset and instance stay unchanged.",
  pinnedTitle: "Pin known good mods",
  pinnedHint: "Pinned mods stay enabled in every test and are excluded from the list of suspects.",
  selectCoreHint: "Pin only core mods that the game needs and that you know work correctly.",
  startButton: "Start bisect",
  starting: "Preparing temporary copy…",
  resumeNotice: "This preset has an unfinished bisect. You can pick up where you left off.",
  notEnoughMods: "Too few mods are available to test. Enable more mods or unpin some of them.",

  stepProgress: "Step {{step}} of about {{estimated}}",
  remainingSuspects: "Remaining suspects: {{count}}",
  tempDirLabel: "Temporary copy folder",
  openTempModsDir: "Open temporary mods folder",
  copyTempDir: "Copy temporary folder path",
  copied: "Copied",
  testInstructions: "Launch the game from the temporary copy and repeat the steps that triggered the issue. Exit the game, then choose the result below.",

  currentTestListTitle: "Mods under test ({{count}})",
  autoDepsTitle: "Automatically included dependencies ({{count}})",
  autoDepsHint: "CraftShelf added these mods to the temporary copy because the mods enabled for this test require them.",
  pinnedModsTitle: "Pinned mods ({{count}})",
  excludedModsTitle: "Mods excluded from this test ({{count}})",

  verdictGood: "Issue did not return",
  verdictGoodHint: "You completed the same steps without seeing the original issue.",
  verdictBad: "Issue returned",
  verdictBadHint: "You saw the same issue as before.",
  verdictSkip: "Skip this test",
  verdictSkipHint: "You ran into a different problem or could not tell whether the original issue returned.",
  undo: "Undo last step",
  abort: "Stop bisect",
  aborting: "Stopping bisect…",
  recording: "Recording test result…",

  historyTitle: "Test history",
  historyEmpty: "No test results yet.",
  historyStep: "Step {{step}} · {{verdict}} · Tested: {{tested}} · Remaining: {{remaining}}",
  "verdictLabel.good": "Not reproduced",
  "verdictLabel.bad": "Reproduced",
  "verdictLabel.skip": "Skipped",

  resultCulpritTitle: "Likely cause found",
  resultCulpritDesc: "The test results point to the mods below. Disable them in the preset and run the game again to see if the issue is resolved.",
  resultInteractionTitle: "Possible conflict between mods",
  resultInteractionDesc: "The issue may occur only when these mods are enabled together. Try disabling one at a time and repeating the test.",
  resultNoCulpritTitle: "No culprit identified",
  resultNoCulpritDesc: "The tests could not link the issue to a specific mod. Check your pinned mods and the steps to reproduce the issue before trying again.",

  disableCulpritsButton: "Disable selected mods ({{count}})",
  disableCulpritsHint: "CraftShelf automatically takes a preset snapshot before disabling the selected mods in your original preset.",
  disabling: "Disabling mods…",
  disabledSuccess: "Mods disabled in the preset: {{count}}.",
  finishCleanup: "Finish and remove temporary copy",
  loadError: "Could not load the bisect session.",
  actionError: "Could not complete this bisect action. Please try again.",
} as const satisfies Record<BisectKey, string>;

export function tBisect(locale: Locale, key: BisectKey, params?: TranslationParams): string {
  const template = locale === "en-US" ? bisectEn[key] : bisectZh[key];
  if (!params) return template;
  return template.replace(/\{\{\s*([\w.-]+)\s*\}\}/g, (match, name: string) => {
    if (!Object.hasOwn(params, name) || params[name] == null) return match;
    return String(params[name]);
  });
}
