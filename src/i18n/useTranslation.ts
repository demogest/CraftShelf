import { useCallback, useSyncExternalStore } from "react";
import {
  DEFAULT_LOCALE,
  getLocale,
  getLocalePreference,
  setLocalePreference,
  subscribeLocale,
  translate,
  type Locale,
  type LocalePreference,
  type TranslationKey,
  type TranslationParams,
} from "./index.ts";

export interface UseTranslationResult {
  t: (key: TranslationKey, params?: TranslationParams) => string;
  locale: Locale;
  preference: LocalePreference;
  setLocalePreference: (pref: LocalePreference) => Locale;
}

const getServerLocale = (): Locale => DEFAULT_LOCALE;
const getServerPreference = (): LocalePreference => "system";

/**
 * React hook backed by `useSyncExternalStore`.
 * Zero external dependencies and only re-renders when the active locale or preference changes.
 */
export function useTranslation(): UseTranslationResult {
  const locale = useSyncExternalStore(subscribeLocale, getLocale, getServerLocale);
  const preference = useSyncExternalStore(
    subscribeLocale,
    getLocalePreference,
    getServerPreference,
  );

  const t = useCallback(
    (key: TranslationKey, params?: TranslationParams) => translate(locale, key, params),
    [locale],
  );

  return {
    t,
    locale,
    preference,
    setLocalePreference,
  };
}
