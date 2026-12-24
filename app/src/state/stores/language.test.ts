// The language store and the `language` preference (spec 12 D2, D4, I105).
import { afterEach, describe, expect, it, vi } from "vitest";
import { currentLanguage, setLanguage } from "@/locale";
import { createLanguageStore } from "./language";
import { loadPrefs, PREFS_KEY, savePrefs, saveLanguage, validatePrefs } from "./prefs";
import { DEFAULT_PREFS } from "./view";

function memory(): Storage {
  const data = new Map<string, string>();
  return {
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
    removeItem: (k) => void data.delete(k),
    clear: () => data.clear(),
    key: () => null,
    length: 0,
  };
}

afterEach(() => setLanguage("fr"));

describe("language preference", () => {
  it("keeps only a registered code", () => {
    expect(validatePrefs({ language: "en" }).language).toBe("en");
    for (const bad of ["zz", "EN", "", 1, null, ["en"], "__proto__", "toString"]) {
      expect(validatePrefs({ language: bad }).language).toBeUndefined();
    }
  });

  it("survives a later save of the view preferences, which hold no language", () => {
    const storage = memory();
    saveLanguage("en", storage);
    savePrefs({ ...DEFAULT_PREFS, view: "list" }, storage);
    expect(loadPrefs(storage)).toMatchObject({ language: "en", view: "list" });
    saveLanguage("fr", storage);
    expect(loadPrefs(storage)).toMatchObject({ language: "fr", view: "list" });
  });

  it("writes no language when none was chosen", () => {
    const storage = memory();
    savePrefs(DEFAULT_PREFS, storage);
    expect(storage.getItem(PREFS_KEY)).not.toContain("language");
  });

  it("never throws when storage is unavailable or refuses", () => {
    const refusing = { ...memory(), getItem: () => "{", setItem: () => void boom() };
    function boom(): never {
      throw new Error("blocked");
    }
    expect(() => saveLanguage("en", refusing)).not.toThrow();
    expect(() => saveLanguage("en", null)).not.toThrow();
    expect(() => savePrefs(DEFAULT_PREFS, refusing)).not.toThrow();
  });
});

describe("language store", () => {
  it("starts with the stored choice, else the system's, and writes nothing", () => {
    const save = vi.fn();
    const store = createLanguageStore(save);
    store.getState().start("en", ["fr-FR"]);
    expect(currentLanguage()).toBe("en");
    store.getState().start(undefined, ["fr-CA"]);
    expect(store.getState().language).toBe("fr");
    expect(save).not.toHaveBeenCalled();
    expect(store.getState().refocus).toBe(false);
  });

  it("a choice applies at once, is saved and asks for the focus only when it changes", () => {
    const save = vi.fn();
    const store = createLanguageStore(save);
    store.getState().choose("fr");
    expect(store.getState().refocus).toBe(false);
    store.getState().choose("en");
    expect(currentLanguage()).toBe("en");
    expect(document.documentElement.lang).toBe("en");
    expect(store.getState()).toMatchObject({ language: "en", refocus: true });
    expect(save.mock.calls).toEqual([["fr"], ["en"]]);
    store.getState().clearRefocus();
    expect(store.getState().refocus).toBe(false);
  });
});
