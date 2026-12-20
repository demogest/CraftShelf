import { useCallback, useMemo, useSyncExternalStore } from "react";
import {
  DEFAULT_LOCALE,
  getLocaleSnapshot,
  setLocalePreference,
  subscribeLocale,
  translate,
  type Locale,
  type LocalePreference,
  type LocaleSnapshot,
  type TranslationKey,
  type TranslationParams,
} from "./index.ts";

export interface UseTranslationResult {
  t: (key: TranslationKey, params?: TranslationParams) => string;
  locale: Locale;
  preference: LocalePreference;
  setLocalePreference: (pref: LocalePreference) => Locale;
}

const SERVER_SNAPSHOT: LocaleSnapshot = {
  locale: DEFAULT_LOCALE,
  preference: "system",
};

const getServerSnapshot = (): LocaleSnapshot => SERVER_SNAPSHOT;

/**
 * React hook backed by a single `useSyncExternalStore` subscription over a
 * cached atomic snapshot. Zero external dependencies and no extra re-renders.
 */
export function useTranslation(): UseTranslationResult {
  const { locale, preference } = useSyncExternalStore(
    subscribeLocale,
    getLocaleSnapshot,
    getServerSnapshot,
  );

  const t = useCallback(
    (key: TranslationKey, params?: TranslationParams) => translate(locale, key, params),
    [locale],
  );

  return useMemo(
    () => ({
      t,
      locale,
      preference,
      setLocalePreference,
    }),
    [t, locale, preference],
  );
}
