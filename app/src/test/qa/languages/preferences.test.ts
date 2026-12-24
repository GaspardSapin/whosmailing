// Spec 12 D2, D4, I105: the first language, the stored choice, hostile and unavailable storage.
import { UNREGISTERED } from "@/test/languages";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isUiLanguage, LANGUAGE_CODES, LANGUAGES, systemLanguage } from "@/locale";
import { createLanguageStore } from "@/state/stores/language";
import {
  loadPrefs,
  pickPrefs,
  PREFS_KEY,
  savePrefs,
  saveLanguage,
  validatePrefs,
} from "@/state/stores/prefs";
import { viewStore } from "@/state/stores/view";
import { resetApp, restoreStores } from "./support";

beforeEach(() => resetApp());
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  restoreStores();
});

describe("the first language (D2)", () => {
  it.each([
    [["fr"], "fr"],
    [["fr-CA"], "fr"],
    [["FR-be"], "fr"],
    [["en-US"], "en"],
    [[UNREGISTERED], "en"],
    [[], "en"],
    [[""], "en"],
    [[UNREGISTERED, "fr"], "en"], // only the first entry counts
    [["frr-DE"], "en"], // North Frisian is not French
    [["fr_FR"], "en"],
    [["french"], "en"],
    [["-fr"], "en"],
    [["__proto__"], "en"],
    [["constructor"], "en"],
    [["x".repeat(100_000)], "en"],
  ] as const)("%j gives %s", (list, expected) => {
    expect(systemLanguage(list)).toBe(expected);
  });

  it("only codes of the registry are languages", () => {
    for (const bad of ["toString", "__proto__", "FR", "fr ", "", "zz", null, 0, ["fr"], {}]) {
      expect(isUiLanguage(bad), String(bad)).toBe(false);
    }
    expect([...LANGUAGE_CODES]).toEqual(Object.keys(LANGUAGES));
    for (const code of LANGUAGE_CODES) expect(LANGUAGES[code].direction).toBe("ltr");
  });
});

describe("the stored choice (D4, I105)", () => {
  it.each(["zz", "FR", "", 7, null, ["en"], { code: "en" }, "__proto__"])(
    "a stored language %j is ignored and the system rule applies",
    (stored) => {
      localStorage.setItem(PREFS_KEY, JSON.stringify({ language: stored, surface: "count" }));
      expect(loadPrefs()).toEqual({ surface: "count" });
      const store = createLanguageStore();
      store.getState().start(loadPrefs().language, ["fr-FR"]);
      expect(store.getState().language).toBe("fr");
    },
  );

  it.each(["{", "null", "[]", '"en"', "42", ""])("a broken entry %j is ignored", (text) => {
    localStorage.setItem(PREFS_KEY, text);
    expect(loadPrefs()).toEqual({});
    // Choosing still records the choice over the broken entry.
    saveLanguage("en");
    expect(loadPrefs()).toEqual({ language: "en" });
  });

  it("a prototype key in the stored object does not pollute the preferences", () => {
    expect(validatePrefs(JSON.parse('{"__proto__": {"language": "en"}}'))).toEqual({});
  });

  it("start writes nothing; only a choice is recorded, and a restart reads it back", () => {
    const set = vi.spyOn(Storage.prototype, "setItem");
    const store = createLanguageStore();
    store.getState().start(undefined, ["en-US"]);
    expect(set).not.toHaveBeenCalled();
    expect(document.documentElement.lang).toBe("en");
    store.getState().choose("fr");
    store.getState().choose("en");
    const restarted = createLanguageStore();
    restarted.getState().start(loadPrefs().language, ["fr-FR"]);
    expect(restarted.getState().language).toBe("en");
  });

  it("saving the view preferences afterwards keeps the choice, and never invents one", () => {
    savePrefs(pickPrefs(viewStore.getState()));
    expect(loadPrefs().language).toBeUndefined();
    saveLanguage("en");
    savePrefs(pickPrefs({ ...viewStore.getState(), surface: "count" }));
    expect(loadPrefs()).toMatchObject({ language: "en", surface: "count" });
  });

  it.each(["getItem", "setItem"] as const)("a throwing %s never breaks a choice", (method) => {
    vi.spyOn(Storage.prototype, method).mockImplementation(() => {
      throw new DOMException("blocked", "SecurityError");
    });
    const store = createLanguageStore();
    store.getState().start(loadPrefs().language, ["fr"]);
    expect(() => store.getState().choose("en")).not.toThrow();
    expect(store.getState().language).toBe("en");
    expect(document.documentElement.lang).toBe("en");
  });

  it("a localStorage that throws on access never breaks a choice", () => {
    const own = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
    Object.defineProperty(globalThis, "localStorage", {
      configurable: true,
      get: () => {
        throw new DOMException("denied", "SecurityError");
      },
    });
    try {
      expect(loadPrefs()).toEqual({});
      const store = createLanguageStore();
      expect(() => store.getState().choose("en")).not.toThrow();
      expect(store.getState().language).toBe("en");
    } finally {
      if (own) Object.defineProperty(globalThis, "localStorage", own);
    }
  });
});
