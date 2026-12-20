import type { TranslationKey } from "../i18n";
import type { AccountSummary, ModLoader } from "../types";

export function formatAccountProvider(
  account: Pick<AccountSummary, "accountType" | "authServerName">,
  t: (key: TranslationKey) => string,
): string {
  if (account.accountType === "yggdrasil") {
    return account.authServerName?.trim() || t("accounts.tabs.external");
  }
  return account.accountType === "microsoft"
    ? t("accounts.types.microsoft")
    : t("accounts.types.offline");
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let idx = 0;
  let value = bytes;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx++;
  }
  return `${value >= 100 || idx === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[idx]}`;
}

export function formatCount(count: number): string {
  if (!Number.isFinite(count) || count <= 0) return "0";
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1)}M`;
  if (count >= 1_000) return `${(count / 1_000).toFixed(1)}K`;
  return String(count);
}

export function formatDateTime(iso: string): string {
  try {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleString("zh-CN", {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return iso;
  }
}

export interface LoaderStyle {
  label: string;
  bg: string;
  text: string;
  border: string;
  dot: string;
}

const LOADER_STYLES: Record<string, LoaderStyle> = {
  fabric: {
    label: "Fabric",
    bg: "bg-amber-500/12",
    text: "text-amber-600 dark:text-amber-300",
    border: "border-amber-500/25",
    dot: "#F59E0B",
  },
  neoforge: {
    label: "NeoForge",
    bg: "bg-orange-500/12",
    text: "text-orange-600 dark:text-orange-300",
    border: "border-orange-500/25",
    dot: "#F97316",
  },
  forge: {
    label: "Forge",
    bg: "bg-sky-500/12",
    text: "text-sky-600 dark:text-sky-300",
    border: "border-sky-500/25",
    dot: "#0EA5E9",
  },
  quilt: {
    label: "Quilt",
    bg: "bg-purple-500/12",
    text: "text-purple-600 dark:text-purple-300",
    border: "border-purple-500/25",
    dot: "#A855F7",
  },
  "forge-legacy": {
    label: "Forge 1.12-",
    bg: "bg-indigo-500/12",
    text: "text-indigo-600 dark:text-indigo-300",
    border: "border-indigo-500/25",
    dot: "#6366F1",
  },
  mixed: {
    label: "混合 / 通用",
    bg: "bg-emerald-500/12",
    text: "text-emerald-600 dark:text-emerald-300",
    border: "border-emerald-500/25",
    dot: "#10B981",
  },
  unknown: {
    label: "未知",
    bg: "bg-slate-500/12",
    text: "text-slate-600 dark:text-slate-300",
    border: "border-slate-500/25",
    dot: "#64748B",
  },
};

export const CONNECTOR_BRIDGE_STYLE: LoaderStyle = {
  label: "Fabric · Connector",
  bg: "bg-cyan-500/12",
  text: "text-cyan-700 dark:text-cyan-300",
  border: "border-cyan-500/25",
  dot: "#06B6D4",
};

export function getLoaderStyle(loader: ModLoader | string): LoaderStyle {
  return LOADER_STYLES[loader.toLowerCase()] ?? LOADER_STYLES.unknown;
}

export function getModIconUrl(hash: string): string {
  const isWindows = navigator.userAgent.toLowerCase().includes("windows");
  return isWindows
    ? `http://modicon.localhost/${hash}.png`
    : `modicon://localhost/${hash}.png`;
}

export function getMcSkinUrl(uuid: string, cacheKey?: number | string): string {
  const hex = uuid.replace(/-/g, "").toLowerCase();
  const isWindows = navigator.userAgent.toLowerCase().includes("windows");
  const base = isWindows
    ? `http://mcskin.localhost/${hex}.png`
    : `mcskin://localhost/${hex}.png`;
  return cacheKey !== undefined ? `${base}?v=${cacheKey}` : base;
}

const AVATAR_GRADIENTS = [
  "from-emerald-500/80 to-teal-600/80",
  "from-sky-500/80 to-indigo-600/80",
  "from-amber-500/80 to-orange-600/80",
  "from-violet-500/80 to-purple-600/80",
  "from-rose-500/80 to-pink-600/80",
  "from-cyan-500/80 to-blue-600/80",
];

export function getAvatarGradient(seed: string): string {
  let acc = 0;
  for (let i = 0; i < seed.length; i++) {
    acc = (acc * 31 + seed.charCodeAt(i)) >>> 0;
  }
  return AVATAR_GRADIENTS[acc % AVATAR_GRADIENTS.length];
}

export const PRESET_ACCENT_COLORS = [
  "#10B981", // Emerald
  "#38BDF8", // Sky
  "#F59E0B", // Amber
  "#F97316", // Orange
  "#A855F7", // Purple
  "#EC4899", // Pink
  "#6366F1", // Indigo
  "#14B8A6", // Teal
];

export function joinPath(base: string, ...segments: string[]): string {
  const sep = base.includes("/") && !base.includes("\\") ? "/" : "\\";
  let result = base.replace(/[\\/]+$/, "");
  for (const seg of segments) {
    const cleaned = seg.replace(/^[\\/]+|[\\/]+$/g, "");
    if (cleaned) {
      result = result ? `${result}${sep}${cleaned}` : cleaned;
    }
  }
  return result;
}

export function normalizePathForCompare(path: string): string {
  let normalized = path.trim();
  if (/^(?:\\\\|\/\/)\?(?:\\|\/)unc(?:\\|\/)/i.test(normalized)) {
    normalized = "//" + normalized.replace(/^(?:\\\\|\/\/)\?(?:\\|\/)unc(?:\\|\/)+/i, "");
  } else if (/^(?:\\\\|\/\/)\?(?:\\|\/)/i.test(normalized)) {
    normalized = normalized.replace(/^(?:\\\\|\/\/)\?(?:\\|\/)/i, "");
  }
  const isUnc = /^(?:\\\\|\/\/(?!\/))/.test(normalized);
  normalized = normalized.replace(/[\\/]+/g, "/").replace(/\/+$/, "").toLowerCase();
  if (isUnc && normalized.length > 0 && !normalized.startsWith("//")) {
    normalized = `/${normalized}`;
  }
  return normalized;
}
