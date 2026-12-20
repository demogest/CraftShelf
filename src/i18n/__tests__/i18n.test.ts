import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
  DEFAULT_LOCALE,
  LOCALE_STORAGE_KEY,
  LOCALES,
  MESSAGES,
  enUS,
  getLocale,
  getLocalePreference,
  getLocaleSnapshot,
  initLocale,
  normalizeLocalePreference,
  resolveLocale,
  setLocalePreference,
  subscribeLocale,
  t,
  translate,
  zhCN,
  type Locale,
} from "../index.ts";

const REQUIRED_NAMESPACES = [
  "common",
  "nav",
  "titleBar",
  "presets",
  "mods",
  "library",
  "discover",
  "versions",
  "environment",
  "console",
  "crash",
  "assets",
  "accounts",
  "settings",
  "updater",
  "protocol",
  "onboarding",
  "errors",
] as const;

const PLACEHOLDER_RE = /\{\{\s*([A-Za-z0-9_.-]+)\s*\}\}/g;

function flattenDictionary(
  obj: Record<string, unknown>,
  prefix = "",
  out = new Map<string, string>(),
): Map<string, string> {
  for (const [key, value] of Object.entries(obj)) {
    const fullKey = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string") {
      out.set(fullKey, value);
    } else if (value !== null && typeof value === "object" && !Array.isArray(value)) {
      flattenDictionary(value as Record<string, unknown>, fullKey, out);
    } else {
      throw new TypeError(`Invalid leaf type at "${fullKey}": ${typeof value}`);
    }
  }
  return out;
}

function extractPlaceholders(text: string): string[] {
  const vars = new Set<string>();
  for (const match of text.matchAll(PLACEHOLDER_RE)) {
    vars.add(match[1]);
  }
  return [...vars].sort();
}

const originalLocalStorage = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
const originalDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
const originalNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");

function restoreGlobals(): void {
  if (originalLocalStorage) {
    Object.defineProperty(globalThis, "localStorage", originalLocalStorage);
  } else {
    delete (globalThis as { localStorage?: unknown }).localStorage;
  }
  if (originalDocument) {
    Object.defineProperty(globalThis, "document", originalDocument);
  } else {
    delete (globalThis as { document?: unknown }).document;
  }
  if (originalNavigator) {
    Object.defineProperty(globalThis, "navigator", originalNavigator);
  } else {
    delete (globalThis as { navigator?: unknown }).navigator;
  }
}

function installDomMock(initialStored?: string | null, navLanguage = "zh-CN") {
  const store = new Map<string, string>();
  if (initialStored !== undefined && initialStored !== null) {
    store.set(LOCALE_STORAGE_KEY, initialStored);
  }
  const documentElement = { lang: "" };

  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => {
        store.set(key, value);
      },
      removeItem: (key: string) => {
        store.delete(key);
      },
    },
  });

  Object.defineProperty(globalThis, "document", {
    configurable: true,
    value: { documentElement },
  });

  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: {
      language: navLanguage,
      languages: [navLanguage],
    },
  });

  return { store, documentElement };
}

afterEach(() => {
  restoreGlobals();
  setLocalePreference("zh-CN");
  setLocalePreference("system");
});

describe("i18n dictionary integrity & parity", () => {
  it("contains all required top-level namespaces in both locales", () => {
    for (const ns of REQUIRED_NAMESPACES) {
      assert.ok(ns in zhCN, `zh-CN missing namespace "${ns}"`);
      assert.ok(ns in enUS, `en-US missing namespace "${ns}"`);
    }
    assert.deepEqual([...LOCALES], ["zh-CN", "en-US"]);
    assert.equal(MESSAGES["zh-CN"], zhCN);
    assert.equal(MESSAGES["en-US"], enUS);
  });

  it("has 100% identical flattened key sets between zh-CN and en-US", () => {
    const zhMap = flattenDictionary(zhCN as unknown as Record<string, unknown>);
    const enMap = flattenDictionary(enUS as unknown as Record<string, unknown>);

    const missingInEn = [...zhMap.keys()].filter((k) => !enMap.has(k));
    const extraInEn = [...enMap.keys()].filter((k) => !zhMap.has(k));

    assert.deepEqual(missingInEn, [], `Missing keys in en-US: ${missingInEn.join(", ")}`);
    assert.deepEqual(extraInEn, [], `Extra keys in en-US: ${extraInEn.join(", ")}`);
    assert.ok(zhMap.size > 300, `Expected comprehensive dictionary, got ${zhMap.size} keys`);
  });

  it("has no empty, whitespace-only, or malformed placeholder values", () => {
    for (const locale of LOCALES) {
      const map = flattenDictionary(MESSAGES[locale] as unknown as Record<string, unknown>);
      for (const [key, value] of map.entries()) {
        assert.ok(
          value.trim().length > 0,
          `Empty translation string at ${locale}:${key}`,
        );
        const withoutValid = value.replace(PLACEHOLDER_RE, "");
        assert.ok(
          !withoutValid.includes("{{") && !withoutValid.includes("}}"),
          `Malformed interpolation braces at ${locale}:${key} -> "${value}"`,
        );
      }
    }
  });

  it("has 100% matching interpolation placeholder variables across locales", () => {
    const zhMap = flattenDictionary(zhCN as unknown as Record<string, unknown>);
    const enMap = flattenDictionary(enUS as unknown as Record<string, unknown>);
    const mismatches: string[] = [];

    for (const [key, zhValue] of zhMap.entries()) {
      const enValue = enMap.get(key) ?? "";
      const zhVars = extractPlaceholders(zhValue);
      const enVars = extractPlaceholders(enValue);
      if (JSON.stringify(zhVars) !== JSON.stringify(enVars)) {
        mismatches.push(`${key}: zh=${JSON.stringify(zhVars)} vs en=${JSON.stringify(enVars)}`);
      }
    }

    assert.deepEqual(mismatches, [], `Placeholder mismatches:\n${mismatches.join("\n")}`);
  });
});

describe("resolveLocale & normalizeLocalePreference", () => {
  it("normalizes valid and invalid preferences", () => {
    assert.equal(normalizeLocalePreference("system"), "system");
    assert.equal(normalizeLocalePreference("zh-CN"), "zh-CN");
    assert.equal(normalizeLocalePreference("en-US"), "en-US");
    assert.equal(normalizeLocalePreference("fr-FR"), "system");
    assert.equal(normalizeLocalePreference(null), "system");
    assert.equal(normalizeLocalePreference(undefined), "system");
    assert.equal(normalizeLocalePreference(42), "system");
  });

  it("respects explicit locale preferences regardless of navigator language", () => {
    assert.equal(resolveLocale("zh-CN", "en-US"), "zh-CN");
    assert.equal(resolveLocale("en-US", "zh-CN"), "en-US");
  });

  it("detects system locale from navigator language tags and arrays", () => {
    assert.equal(resolveLocale("system", "zh"), "zh-CN");
    assert.equal(resolveLocale("system", "zh-CN"), "zh-CN");
    assert.equal(resolveLocale("system", "zh-TW"), "zh-CN");
    assert.equal(resolveLocale("system", "zh-Hans-CN"), "zh-CN");
    assert.equal(resolveLocale("system", "zh_HK"), "zh-CN");

    assert.equal(resolveLocale("system", "en"), "en-US");
    assert.equal(resolveLocale("system", "en-US"), "en-US");
    assert.equal(resolveLocale("system", "en-GB"), "en-US");
    assert.equal(resolveLocale("system", "en_AU"), "en-US");

    assert.equal(resolveLocale("system", ["fr-FR", "en-GB", "zh-CN"]), "en-US");
    assert.equal(resolveLocale("system", ["ja-JP", "zh-Hans"]), "zh-CN");
    assert.equal(resolveLocale("system", ["fr-FR", "de-DE"]), DEFAULT_LOCALE);
    assert.equal(resolveLocale("system", "ko-KR"), DEFAULT_LOCALE);
    assert.equal(resolveLocale("system", ""), DEFAULT_LOCALE);
    assert.equal(resolveLocale("system", null), DEFAULT_LOCALE);
  });

  it("reads globalThis.navigator when navigatorLanguage argument is omitted", () => {
    installDomMock(null, "en-GB");
    assert.equal(resolveLocale("system"), "en-US");
  });

  it("handles POSIX locale suffixes and throwing navigator getters gracefully", () => {
    assert.equal(resolveLocale("system", "en.UTF-8"), "en-US");
    assert.equal(resolveLocale("system", "en_US.UTF-8"), "en-US");
    assert.equal(resolveLocale("system", "en@shaw"), "en-US");
    assert.equal(resolveLocale("system", "zh.UTF-8"), "zh-CN");
    assert.equal(resolveLocale("system", "zh_CN.UTF-8"), "zh-CN");
    assert.equal(resolveLocale("system", "fr-FR.UTF-8"), DEFAULT_LOCALE);
    assert.equal(resolveLocale("system", ".UTF-8"), DEFAULT_LOCALE);

    Object.defineProperty(globalThis, "navigator", {
      configurable: true,
      get() {
        throw new Error("NavigatorBlocked");
      },
    });
    assert.equal(resolveLocale("system"), DEFAULT_LOCALE);
  });
});

describe("translate & fallback chain", () => {
  it("resolves nested keys in both locales", () => {
    assert.equal(translate("zh-CN", "nav.discover"), "资源市场");
    assert.equal(translate("en-US", "nav.discover"), "Discover");
    assert.equal(translate("en-US", "crash.categories.outOfMemory"), "Out of Memory (OOM)");
    assert.equal(translate("zh-CN", "presets.snapshots.title"), "预设快照与回滚");
  });

  it("interpolates named placeholders including falsy values", () => {
    assert.equal(
      translate("zh-CN", "presets.header.pendingSync", { add: 3, remove: 1 }),
      "待同步 +3 −1",
    );
    assert.equal(
      translate("en-US", "presets.header.pendingSync", { add: 0, remove: 2 }),
      "Pending +0 −2",
    );
    assert.equal(
      translate("en-US", "common.selectedCount", { count: 0 }),
      "0 selected",
    );
    assert.equal(
      translate("en-US", "errors.generic", { error: false }),
      "An unexpected error occurred: false",
    );
    assert.equal(
      translate("en-US", "errors.generic", { error: "" }),
      "An unexpected error occurred: ",
    );
  });

  it("does not expand replacement tokens, nested placeholders, and supports null-prototype params", () => {
    assert.equal(
      translate("en-US", "presets.deleteConfirm.title", { name: "$& $1 $$" }),
      'Delete preset "$& $1 $$"?',
    );
    assert.equal(
      translate("en-US", "presets.header.pendingSync", { add: "{{remove}}", remove: 99 }),
      "Pending +{{remove}} −99",
    );
    const nullProtoParams = Object.create(null) as Record<string, number>;
    nullProtoParams.count = 7;
    assert.equal(translate("en-US", "common.selectedCount", nullProtoParams), "7 selected");
  });

  it("preserves missing or nullish placeholders instead of printing undefined", () => {
    assert.equal(translate("en-US", "presets.deleteConfirm.title"), 'Delete preset "{{name}}"?');
    assert.equal(
      translate("en-US", "presets.deleteConfirm.title", { name: undefined }),
      'Delete preset "{{name}}"?',
    );
    assert.equal(
      translate("en-US", "presets.deleteConfirm.title", { name: null }),
      'Delete preset "{{name}}"?',
    );
  });

  it("falls back locale -> zh-CN -> key and handles branch/prototype keys safely", () => {
    assert.equal(translate("en-US", "nonexistent.deep.key"), "nonexistent.deep.key");
    assert.equal(translate("zh-CN", "nonexistent.deep.key"), "nonexistent.deep.key");
    assert.equal(translate("en-US", "common"), "common");
    assert.equal(translate("en-US", "toString"), "toString");
    assert.equal(translate("en-US", "constructor.prototype"), "constructor.prototype");
    assert.equal(translate("fr-FR" as Locale, "nav.library"), "模组库");

    const enRecord = enUS as unknown as { nav: { discover?: string } };
    const originalDiscover = enRecord.nav.discover;
    try {
      delete enRecord.nav.discover;
      assert.equal(translate("en-US", "nav.discover"), "资源市场");
    } finally {
      enRecord.nav.discover = originalDiscover;
    }
  });
});

describe("persistence, document.lang sync & subscriptions", () => {
  it("persists preference to localStorage, syncs document.documentElement.lang, and notifies only on change", () => {
    const { store, documentElement } = installDomMock(null, "en-US");
    let notifications = 0;
    const unsubscribe = subscribeLocale(() => {
      notifications += 1;
    });

    try {
      assert.equal(initLocale(), "en-US");
      assert.equal(getLocalePreference(), "system");
      assert.equal(documentElement.lang, "en-US");
      const afterInit = notifications;

      assert.equal(setLocalePreference("zh-CN"), "zh-CN");
      assert.equal(store.get(LOCALE_STORAGE_KEY), "zh-CN");
      assert.equal(documentElement.lang, "zh-CN");
      assert.equal(t("nav.versions"), "游戏版本");
      assert.equal(notifications, afterInit + 1);
      const zhSnapshot = getLocaleSnapshot();
      assert.deepEqual(zhSnapshot, { locale: "zh-CN", preference: "zh-CN" });

      // Re-setting the exact same preference should preserve snapshot identity and not notify.
      setLocalePreference("zh-CN");
      assert.equal(getLocaleSnapshot(), zhSnapshot);
      assert.equal(notifications, afterInit + 1);

      assert.equal(setLocalePreference("en-US"), "en-US");
      assert.equal(store.get(LOCALE_STORAGE_KEY), "en-US");
      assert.equal(documentElement.lang, "en-US");
      assert.equal(t("nav.versions"), "Versions");
      assert.equal(notifications, afterInit + 2);

      // Back to system follows mocked navigator ("en-US") and still notifies because preference changed.
      assert.equal(setLocalePreference("system"), "en-US");
      assert.equal(store.get(LOCALE_STORAGE_KEY), "system");
      assert.equal(getLocale(), "en-US");
      assert.equal(notifications, afterInit + 3);
    } finally {
      unsubscribe();
    }

    const beforeAfterUnsub = notifications;
    setLocalePreference("zh-CN");
    assert.equal(notifications, beforeAfterUnsub);
  });

  it("handles throwing localStorage gracefully", () => {
    const documentElement = { lang: "" };
    Object.defineProperty(globalThis, "localStorage", {
      configurable: true,
      value: {
        getItem: () => {
          throw new Error("SecurityError");
        },
        setItem: () => {
          throw new Error("QuotaExceededError");
        },
      },
    });
    Object.defineProperty(globalThis, "document", {
      configurable: true,
      value: { documentElement },
    });

    assert.doesNotThrow(() => initLocale());
    assert.doesNotThrow(() => setLocalePreference("en-US"));
    assert.equal(getLocale(), "en-US");
    assert.equal(documentElement.lang, "en-US");
  });

  it("snapshots listeners during notify and notifies remaining listeners if one throws", () => {
    installDomMock(null, "zh-CN");
    initLocale();

    let lateListenerCalled = false;
    let unsubLate: (() => void) | undefined;
    let secondListenerCalled = false;

    const unsubFirst = subscribeLocale(() => {
      if (!unsubLate) {
        unsubLate = subscribeLocale(() => {
          lateListenerCalled = true;
        });
      }
      throw new Error("subscriber failure");
    });
    const unsubSecond = subscribeLocale(() => {
      secondListenerCalled = true;
    });

    try {
      assert.throws(() => setLocalePreference("en-US"), /subscriber failure/);
      assert.equal(secondListenerCalled, true);
      assert.equal(lateListenerCalled, false);
      assert.equal(getLocale(), "en-US");
    } finally {
      unsubFirst();
      unsubSecond();
      unsubLate?.();
    }
  });
});
