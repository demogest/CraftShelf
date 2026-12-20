import { enUS } from "./en-US.ts";
import { zhCN, type TranslationMessages } from "./zh-CN.ts";

export type Locale = "zh-CN" | "en-US";
export type LocalePreference = "system" | Locale;
export interface LocaleSnapshot {
  readonly locale: Locale;
  readonly preference: LocalePreference;
}
export type TranslationParams = Record<string, string | number | boolean | null | undefined>;

export const DEFAULT_LOCALE: Locale = "zh-CN";
export const FALLBACK_LOCALE: Locale = "zh-CN";
export const LOCALE_STORAGE_KEY = "craftshelf.locale";
export const LOCALES: readonly Locale[] = ["zh-CN", "en-US"] as const;

export const MESSAGES: Record<Locale, TranslationMessages> = {
  "zh-CN": zhCN,
  "en-US": enUS,
};

type FlattenKeys<T, Prefix extends string = ""> = {
  [K in keyof T & string]: T[K] extends string
    ? Prefix extends ""
      ? K
      : `${Prefix}.${K}`
    : FlattenKeys<T[K], Prefix extends "" ? K : `${Prefix}.${K}`>;
}[keyof T & string];

type ExactMessageShape<A, B> = [Exclude<keyof A, keyof B>] extends [never]
  ? [Exclude<keyof B, keyof A>] extends [never]
    ? {
        [K in keyof A & keyof B]: A[K] extends string
          ? B[K] extends string
            ? true
            : false
          : B[K] extends string
            ? false
            : ExactMessageShape<A[K], B[K]>;
      }[keyof A & keyof B] extends true
      ? true
      : false
    : false
  : false;

type AssertTrue<T extends true> = T;

/** Compile-time guard verifying zh-CN and en-US share the exact same nested key tree. */
export type VerifiedLocaleParity = AssertTrue<ExactMessageShape<typeof zhCN, typeof enUS>>;

export type TranslationKey = FlattenKeys<typeof zhCN>;

type Listener = () => void;

const listeners = new Set<Listener>();
const PLACEHOLDER_RE = /\{\{\s*([A-Za-z0-9_.-]+)\s*\}\}/g;

export function normalizeLocalePreference(raw: unknown): LocalePreference {
  if (raw === "zh-CN" || raw === "en-US" || raw === "system") {
    return raw;
  }
  return "system";
}

function matchSupportedLocale(tag: string | null | undefined): Locale | null {
  if (typeof tag !== "string") return null;
  const base = tag.trim().split(/[.@]/, 1)[0];
  const normalized = base.toLowerCase().replace(/_/g, "-");
  if (!normalized) return null;
  if (normalized === "zh" || normalized.startsWith("zh-")) return "zh-CN";
  if (normalized === "en" || normalized.startsWith("en-")) return "en-US";
  return null;
}

function readNavigatorLanguages(): readonly string[] {
  try {
    const nav = typeof globalThis !== "undefined" ? globalThis.navigator : undefined;
    if (!nav) return [];
    const list: string[] = [];
    if (Array.isArray(nav.languages)) {
      for (const lang of nav.languages) {
        if (typeof lang === "string" && lang.trim()) list.push(lang);
      }
    }
    if (typeof nav.language === "string" && nav.language.trim()) {
      list.push(nav.language);
    }
    return list;
  } catch {
    return [];
  }
}

/**
 * Resolves a user preference (`"system" | "zh-CN" | "en-US"`) to a concrete locale.
 * Pass `navigatorLanguage` explicitly to test system detection deterministically.
 */
export function resolveLocale(
  pref: LocalePreference | string | null | undefined,
  navigatorLanguage?: string | readonly string[] | null,
): Locale {
  if (pref === "zh-CN") return "zh-CN";
  if (pref === "en-US") return "en-US";

  const candidates: readonly (string | null | undefined)[] =
    navigatorLanguage !== undefined
      ? Array.isArray(navigatorLanguage)
        ? navigatorLanguage
        : [navigatorLanguage]
      : readNavigatorLanguages();

  for (const tag of candidates) {
    const matched = matchSupportedLocale(tag);
    if (matched) return matched;
  }
  return DEFAULT_LOCALE;
}

function lookupMessage(root: TranslationMessages, key: string): string | null {
  if (!key) return null;
  const segments = key.split(".");
  let cursor: unknown = root;
  for (const seg of segments) {
    if (!seg || cursor === null || typeof cursor !== "object") {
      return null;
    }
    if (!Object.prototype.hasOwnProperty.call(cursor, seg)) {
      return null;
    }
    cursor = (cursor as Record<string, unknown>)[seg];
  }
  return typeof cursor === "string" ? cursor : null;
}

function interpolate(template: string, params?: TranslationParams): string {
  if (!params) return template;
  return template.replace(PLACEHOLDER_RE, (fullMatch, name: string) => {
    if (!Object.prototype.hasOwnProperty.call(params, name)) {
      return fullMatch;
    }
    const value = params[name];
    if (value === undefined || value === null) {
      return fullMatch;
    }
    return String(value);
  });
}

/**
 * Translates a key for the given locale with fallback chain `locale -> zh-CN -> key`
 * and `{{name}}` named placeholder interpolation.
 */
export function translate(
  locale: Locale,
  key: TranslationKey | (string & {}),
  params?: TranslationParams,
): string {
  const fallbackDict = MESSAGES[FALLBACK_LOCALE];
  const dict = Object.prototype.hasOwnProperty.call(MESSAGES, locale)
    ? MESSAGES[locale]
    : fallbackDict;

  const primary = lookupMessage(dict, key);
  if (primary !== null) {
    return interpolate(primary, params);
  }

  if (dict !== fallbackDict) {
    const fallback = lookupMessage(fallbackDict, key);
    if (fallback !== null) {
      return interpolate(fallback, params);
    }
  }

  return key;
}

function readStoredPreference(): LocalePreference {
  try {
    const storage = typeof globalThis !== "undefined" ? globalThis.localStorage : undefined;
    if (!storage || typeof storage.getItem !== "function") return "system";
    return normalizeLocalePreference(storage.getItem(LOCALE_STORAGE_KEY));
  } catch {
    return "system";
  }
}

function writeStoredPreference(pref: LocalePreference): void {
  try {
    const storage = typeof globalThis !== "undefined" ? globalThis.localStorage : undefined;
    if (!storage || typeof storage.setItem !== "function") return;
    storage.setItem(LOCALE_STORAGE_KEY, pref);
  } catch {
    // Ignore storage quota or restricted environment errors.
  }
}

function syncDocumentLang(locale: Locale): void {
  try {
    const doc = typeof globalThis !== "undefined" ? globalThis.document : undefined;
    if (doc && doc.documentElement) {
      doc.documentElement.lang = locale;
    }
  } catch {
    // Ignore non-DOM environment errors.
  }
}

let currentPreference: LocalePreference = readStoredPreference();
let currentLocale: Locale = resolveLocale(currentPreference);
let currentSnapshot: LocaleSnapshot = {
  locale: currentLocale,
  preference: currentPreference,
};
syncDocumentLang(currentLocale);

function notifyListeners(): void {
  let firstError: unknown;
  let hasError = false;
  for (const listener of [...listeners]) {
    try {
      listener();
    } catch (err) {
      if (!hasError) {
        firstError = err;
        hasError = true;
      }
    }
  }
  if (hasError) {
    throw firstError;
  }
}

function applyLocaleState(
  nextPref: LocalePreference,
  nextLocale: Locale,
  persist: boolean,
): Locale {
  const changed = nextPref !== currentPreference || nextLocale !== currentLocale;

  currentPreference = nextPref;
  currentLocale = nextLocale;
  if (changed) {
    currentSnapshot = { locale: nextLocale, preference: nextPref };
  }
  if (persist) {
    writeStoredPreference(nextPref);
  }
  syncDocumentLang(nextLocale);

  if (changed) {
    notifyListeners();
  }
  return nextLocale;
}

export function getLocalePreference(): LocalePreference {
  return currentPreference;
}

export function getLocale(): Locale {
  return currentLocale;
}

export function getLocaleSnapshot(): LocaleSnapshot {
  return currentSnapshot;
}

export function setLocalePreference(pref: LocalePreference): Locale {
  const nextPref = normalizeLocalePreference(pref);
  const nextLocale = resolveLocale(nextPref);
  return applyLocaleState(nextPref, nextLocale, true);
}

/**
 * Re-reads persisted preference from localStorage, resolves against the current
 * navigator language, and synchronizes `document.documentElement.lang`.
 */
export function initLocale(): Locale {
  const nextPref = readStoredPreference();
  const nextLocale = resolveLocale(nextPref);
  return applyLocaleState(nextPref, nextLocale, false);
}

export function subscribeLocale(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Translates using the currently active locale. Safe to call outside React components. */
export function t(key: TranslationKey, params?: TranslationParams): string {
  return translate(currentLocale, key, params);
}

export { zhCN, enUS };
export type { TranslationMessages };
