export const TOUR_ANCHORS = {
  titlebarDir: "titlebar-dir",
  titlebarHelp: "titlebar-help",
  navDiscover: "nav-discover",
  navVersions: "nav-versions",
  navEnvironment: "nav-environment",
  sidebarPresets: "sidebar-presets",
  navLibrary: "nav-library",
} as const;

export type TourAnchorKey = keyof typeof TOUR_ANCHORS;

export function tourSelector(anchor: (typeof TOUR_ANCHORS)[TourAnchorKey]): string {
  return `[data-tour="${anchor}"]`;
}

export interface FeatureTourStepDef {
  id: string;
  anchor?: (typeof TOUR_ANCHORS)[TourAnchorKey];
  title: string;
  description: string;
  side?: "top" | "right" | "bottom" | "left";
  align?: "start" | "center" | "end";
  showWizardCta?: boolean;
  nextBtnText?: string;
}

export const FEATURE_TOUR_STEPS: readonly FeatureTourStepDef[] = [
  {
    id: "welcome",
    title: "欢迎使用 CraftShelf",
    description:
      "首次使用可先花 30 秒快速认识界面各功能区，或直接进入全套配置向导完成 Java、游戏目录与首个预设初始化。",
    showWizardCta: true,
    nextBtnText: "开始功能导览 →",
  },
  {
    id: "titlebar-dir",
    anchor: TOUR_ANCHORS.titlebarDir,
    title: "目标游戏 mods 目录",
    description:
      "这里始终显示当前绑定的游戏 mods 目录。点击即可快速切换目录、一键扫描接管现有模组，或迁移本地数据仓库位置。",
    side: "bottom",
    align: "center",
  },
  {
    id: "nav-discover",
    anchor: TOUR_ANCHORS.navDiscover,
    title: "在线模组市场",
    description:
      "聚合 Modrinth 与 CurseForge 资源，支持热门模组中文联想搜索、按 MC 版本自动筛选，并可一键解析补全全部必需前置依赖。",
    side: "right",
    align: "start",
  },
  {
    id: "nav-versions",
    anchor: TOUR_ANCHORS.navVersions,
    title: "游戏版本管理",
    description:
      "自动识别本机已安装版本，支持在线安装 MC 及 Fabric / NeoForge / Forge / Quilt / OptiFine，关联预设后可直接一键启动游戏。",
    side: "right",
    align: "start",
  },
  {
    id: "nav-environment",
    anchor: TOUR_ANCHORS.navEnvironment,
    title: "运行环境与目录",
    description:
      "自动扫描本机 Java 与 PCL2 / HMCL / 官方启动器目录；缺少 Java 时支持一键安装绿色版 Temurin，也可切换 BMCLAPI 国内加速镜像。",
    side: "right",
    align: "start",
  },
  {
    id: "sidebar-presets",
    anchor: TOUR_ANCHORS.sidebarPresets,
    title: "多套模组预设与拖拽导入",
    description:
      "按整合包构建多套独立预设，点击即可无损秒切游戏目录。随时将 .jar 或 .mcpreset.zip 分享包直接拖入窗口完成导入。",
    side: "right",
    align: "center",
  },
  {
    id: "nav-library",
    anchor: TOUR_ANCHORS.navLibrary,
    title: "中央去重模组库",
    description:
      "所有入库模组按 SHA-256 去重存储，多套预设共享同一模组不占双倍硬盘空间，支持一键清理未引用孤儿文件。",
    side: "right",
    align: "end",
  },
  {
    id: "titlebar-help",
    anchor: TOUR_ANCHORS.titlebarHelp,
    title: "导览完成，随时可重看",
    description:
      "之后随时点击右上角「?」按钮，都可重新打开功能导览，或启动全套配置向导。",
    side: "bottom",
    align: "end",
    showWizardCta: true,
    nextBtnText: "开始使用",
  },
];

export type WizardStepId = "environment" | "directories" | "preset" | "summary";

export interface WizardStepMeta {
  id: WizardStepId;
  shortTitle: string;
  title: string;
  subtitle: string;
}

export const WIZARD_STEPS: readonly WizardStepMeta[] = [
  {
    id: "environment",
    shortTitle: "Java 与镜像",
    title: "检查 Java 环境与下载源",
    subtitle: "确认可用的 Java 运行时与国内加速镜像，保证后续下载与启动顺畅",
  },
  {
    id: "directories",
    shortTitle: "游戏目录",
    title: "选择游戏根目录与 mods 目录",
    subtitle: "自动发现本机常见启动器目录，绑定模组预设的同步目标",
  },
  {
    id: "preset",
    shortTitle: "首个预设",
    title: "创建你的第一套模组预设",
    subtitle: "接管现有 mods 文件夹、新建空白预设，或直接导入好友分享包",
  },
  {
    id: "summary",
    shortTitle: "完成",
    title: "初始化配置完成",
    subtitle: "一切就绪，随时可以从任一入口开始管理你的 Minecraft 模组",
  },
];

export const WIZARD_QUICK_MC_VERSIONS = [
  "1.21.4",
  "1.21.1",
  "1.20.4",
  "1.20.1",
  "1.19.2",
  "1.12.2",
] as const;

export const WIZARD_LOADERS = [
  { id: "fabric", label: "Fabric" },
  { id: "neoforge", label: "NeoForge" },
  { id: "forge", label: "Forge" },
  { id: "quilt", label: "Quilt" },
  { id: "mixed", label: "混合/通用" },
] as const;
