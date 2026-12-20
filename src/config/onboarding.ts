export const TOUR_ANCHORS = {
  titlebarSettings: "titlebar-settings",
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
  showImportCta?: boolean;
  nextBtnText?: string;
}

export const FEATURE_TOUR_STEPS: readonly FeatureTourStepDef[] = [
  {
    id: "welcome",
    title: "欢迎使用 CraftShelf",
    description:
      "花 30 秒快速认识界面核心功能区，或进入配置向导初始化 Java 与游戏目录；手头已有 .mrpack / CurseForge / HMCL / PCL2 / Prism 整合包，也可以直接导入并部署游玩。",
    showWizardCta: true,
    showImportCta: true,
    nextBtnText: "功能导览 →",
  },
  {
    id: "sidebar-presets",
    anchor: TOUR_ANCHORS.sidebarPresets,
    title: "多套模组预设",
    description:
      "点击预设可预览和编辑模组清单，并支持导出为 .mrpack / MCBBS / MultiMC / CurseForge / .mcpreset.zip；随时可将 .jar、.mrpack 或 .zip 整合包拖入窗口导入。",
    side: "right",
    align: "center",
  },
  {
    id: "nav-versions",
    anchor: TOUR_ANCHORS.navVersions,
    title: "游戏版本与多格式整合包",
    description:
      "支持直接导入 Modrinth (.mrpack)、CurseForge、MCBBS (HMCL/PCL2)、MultiMC/Prism 及通用 .zip 整合包，优先采用包内内置 JAR 一键部署游戏版本、加载器与配置文件并直接启动游玩；也可将已安装版本导出为多种启动器格式分享。",
    side: "right",
    align: "start",
  },
  {
    id: "nav-discover",
    anchor: TOUR_ANCHORS.navDiscover,
    title: "资源市场",
    description:
      "聚合 Modrinth 与 CurseForge 资源，支持中文联想搜索、按 MC 版本筛选，并可一键补全必需前置依赖。",
    side: "right",
    align: "start",
  },
  {
    id: "nav-library",
    anchor: TOUR_ANCHORS.navLibrary,
    title: "模组库",
    description:
      "所有模组按 SHA-256 去重存储，多套预设共享文件不占双倍空间；清理未引用文件前会先预览清单与释放空间。",
    side: "right",
    align: "start",
  },
  {
    id: "titlebar-settings",
    anchor: TOUR_ANCHORS.titlebarSettings,
    title: "设置与帮助入口",
    description:
      "点击右上角「⚙」可配置外观主题、目标游戏 mods 目录与下载镜像；随时可点旁边的「?」重看导览或运行配置向导。",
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
    subtitle: "接管现有 mods 文件夹、新建空白预设，或直接导入多格式整合包与分享包",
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
