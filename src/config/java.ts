import type { AppConfig, JavaRuntime } from "../types";
import { joinPath } from "../utils/format";

export type JavaImageType = "jre" | "jdk";

export interface JavaVersionCatalogEntry {
  major: number;
  title: string;
  mcHint: string;
  description: string;
  recommended: boolean;
  primary: boolean;
}

export interface JavaImageTypeOption {
  value: JavaImageType;
  label: string;
  badge: string;
  desc: string;
}

/** Centralized Java management configuration shared across views, modals, and store. */
export const JAVA_STORAGE_CONFIG = {
  defaultRuntimesSubdir: "runtimes",
  managedDirPrefix: "temurin",
  managedSourceLabel: "CraftShelf 托管",
  customSourceLabel: "手动添加",
  bundledSourceLabels: [".minecraft 内置", "官方启动器内置"] as readonly string[],
  suppressStartupPromptStorageKey: "craftshelf_suppress_no_java_prompt",
  installTaskName: "install-java",
  cancelledErrorPrefix: "已取消:",
  defaultRecommendedMajor: 21,
} as const;

export const JAVA_VERSION_CATALOG: readonly JavaVersionCatalogEntry[] = [
  {
    major: 21,
    title: "Java 21 (LTS)",
    mcHint: "适用 MC 1.20.5 – 1.21.x+",
    description: "最新主流 Minecraft 版本必需，性能与 GC 表现最佳",
    recommended: true,
    primary: true,
  },
  {
    major: 17,
    title: "Java 17 (LTS)",
    mcHint: "适用 MC 1.18 – 1.20.4",
    description: "经典整合包与 1.18–1.20.4 模组生态主力版本",
    recommended: true,
    primary: true,
  },
  {
    major: 8,
    title: "Java 8 (LTS)",
    mcHint: "适用 MC 1.16.5 及更早",
    description: "1.12.2 / 1.7.10 等怀旧 Forge 整合包必需（现代 Temurin 8u4xx）",
    recommended: true,
    primary: true,
  },
  {
    major: 11,
    title: "Java 11 (LTS)",
    mcHint: "通用 LTS 运行环境",
    description: "兼容部分特定老版本服务端或开发工具",
    recommended: false,
    primary: false,
  },
  {
    major: 25,
    title: "Java 25 (LTS)",
    mcHint: "最新 LTS · 适用新版 MC",
    description: "面向最新一代 JDK 特性的长期支持版本",
    recommended: false,
    primary: false,
  },
];

export const JAVA_IMAGE_TYPE_OPTIONS: readonly JavaImageTypeOption[] = [
  {
    value: "jre",
    label: "JRE 运行时",
    badge: "推荐 · 约 45 MB",
    desc: "轻量绿色运行环境，满足所有游戏启动与加载器安装需求",
  },
  {
    value: "jdk",
    label: "JDK 开发包",
    badge: "约 190 MB",
    desc: "包含 javac 等完整开发工具链，适合模组开发者",
  },
];

export function getJavaCatalogEntry(major: number): JavaVersionCatalogEntry | undefined {
  return JAVA_VERSION_CATALOG.find((item) => item.major === major);
}

/** Maps any required Java major version (e.g. MC 1.17's Java 16) to the nearest installable LTS version. */
export function resolveInstallableJavaMajor(major: number): number {
  if (!Number.isFinite(major) || major <= 0) {
    return JAVA_STORAGE_CONFIG.defaultRecommendedMajor;
  }
  if (major <= 8) return 8;
  if (major <= 11) return 11;
  if (major <= 17) return 17;
  if (major <= 21) return 21;
  return 25;
}

export function getJavaMcHint(major: number): string {
  const exact = getJavaCatalogEntry(major);
  if (exact) return exact.mcHint;
  if (major >= 21) return "适用 MC 1.20.5 – 1.21.x+";
  if (major >= 17) return "适用 MC 1.18 – 1.20.4";
  if (major === 16) return "适用 MC 1.17";
  if (major === 8) return "适用 MC 1.16.5 及更早";
  return "通用 Java 环境";
}

/** Mirror of Rust `env_detector::required_java_for_mc` for instant frontend pre-checks. */
export function getRequiredJavaForMc(mcVersion: string): { required: number; recommended: number } {
  const v = mcVersion.trim().toLowerCase();
  const snapMatch = /^(\d{2})w\d{2}[a-z]/.exec(v);
  if (snapMatch) {
    const year = Number(snapMatch[1]);
    if (year >= 24) return { required: 21, recommended: 21 };
    if (year >= 21) return { required: 17, recommended: 17 };
    return { required: 8, recommended: 8 };
  }

  const nums = v
    .split(/[^0-9]+/)
    .filter(Boolean)
    .map((n) => Number(n));

  if (nums.length >= 2 && nums[0] === 1) {
    const minor = nums[1];
    const patch = nums[2] ?? 0;
    if (minor >= 21 || (minor === 20 && patch >= 5)) {
      return { required: 21, recommended: 21 };
    }
    if (minor >= 18) return { required: 17, recommended: 17 };
    if (minor === 17) return { required: 16, recommended: 17 };
    return { required: 8, recommended: 8 };
  }
  if (nums.length >= 1 && nums[0] >= 26) {
    return { required: 21, recommended: 21 };
  }
  return { required: 17, recommended: 21 };
}

export function isUsableJavaRuntime(rt: JavaRuntime): boolean {
  if (!rt.valid) return false;
  if (JAVA_STORAGE_CONFIG.bundledSourceLabels.includes(rt.source)) return false;
  const normalized = rt.path.replace(/\\/g, "/").toLowerCase();
  if (normalized.includes("/.minecraft/runtime/") || normalized.startsWith(".minecraft/runtime/")) {
    return false;
  }
  return true;
}

export function isManagedJavaRuntime(rt: JavaRuntime): boolean {
  return Boolean(rt.managedId) || rt.source === JAVA_STORAGE_CONFIG.managedSourceLabel;
}

export function hasCompatibleJavaForMc(runtimes: JavaRuntime[], mcVersion: string): boolean {
  const { required, recommended } = getRequiredJavaForMc(mcVersion);
  return runtimes.some((rt) => {
    if (!isUsableJavaRuntime(rt)) return false;
    if (recommended === 8) return rt.majorVersion === 8;
    return rt.majorVersion >= required;
  });
}

export function resolveDefaultJavaInstallRoot(config: AppConfig | null): string {
  if (!config) return "";
  return joinPath(config.dataDir, JAVA_STORAGE_CONFIG.defaultRuntimesSubdir);
}

export function resolveEffectiveJavaInstallRoot(config: AppConfig | null): string {
  if (!config) return "";
  return config.javaInstallDir?.trim() || resolveDefaultJavaInstallRoot(config);
}

export function formatManagedJavaSubdir(
  major: number,
  imageType: JavaImageType | string,
  arch: string,
): string {
  return `${JAVA_STORAGE_CONFIG.managedDirPrefix}-${major}-${imageType}-${arch}`;
}

export function isJavaInstallCancelledError(err: unknown): boolean {
  const msg = String(err ?? "");
  return msg.includes(JAVA_STORAGE_CONFIG.cancelledErrorPrefix) || msg.includes("用户已取消");
}

export function extractMissingJavaMajorFromError(err: unknown): number | null {
  const msg = String(err ?? "");
  if (!msg.includes("缺少兼容环境") && !msg.includes("建议使用 Java")) {
    return null;
  }
  const match = /Java\s+(\d+)/i.exec(msg);
  if (match) {
    const major = Number(match[1]);
    if (Number.isFinite(major) && major > 0) return major;
  }
  return JAVA_STORAGE_CONFIG.defaultRecommendedMajor;
}
