// The current language and the user's choice (spec 12 sections 2 and 3). The view tree is keyed by `language`, so a
// change remounts it; everything that must survive (selection, filters, path, running work) lives in other stores.
import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { UiLanguage } from "@/backend/types";
import { currentLanguage, setLanguage, systemLanguage } from "@/locale";
import { saveLanguage } from "./prefs";

export interface LanguageState {
  language: UiLanguage;
  /** The language button must take the focus back after the remount a choice caused. */
  refocus: boolean;
  /** At start-up, before the first render: the stored choice, else the system's. Writes nothing. */
  start(stored: UiLanguage | undefined, system: readonly string[]): void;
  /** The user picked a language: applied at once and remembered. */
  choose(language: UiLanguage): void;
  clearRefocus(): void;
}

export function createLanguageStore(
  save: (language: UiLanguage) => void = saveLanguage,
): StoreApi<LanguageState> {
  return createStore<LanguageState>()((set, get) => ({
    language: currentLanguage(),
    refocus: false,
    start: (stored, system) => {
      const language = stored ?? systemLanguage(system);
      setLanguage(language);
      set({ language });
    },
    choose: (language) => {
      const changed = language !== get().language;
      setLanguage(language);
      save(language);
      // Set after `setLanguage`, so the remounted tree reads the new dictionary.
      set({ language, refocus: changed });
    },
    clearRefocus: () => set({ refocus: false }),
  }));
}

/** The application's language store. */
export const languageStore = createLanguageStore();

export function useLanguage<T>(selector: (s: LanguageState) => T): T {
  return useStore(languageStore, selector);
}
