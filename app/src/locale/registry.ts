// The registry of interface languages (spec 12 sections 3 and 6): one entry per code of the Rust enum `UiLanguage`.
// Typed by the generated type, so a missing or extra language does not type-check. Dictionaries are imported
// statically: no network, the CSP is unchanged. No list of codes is written anywhere else in TypeScript.
import type { UiLanguage } from "@/backend/types";
import { en } from "./en";
import { fr, type LocaleKey } from "./fr";

/** The texts of one language: exactly the keys of `fr`, plus the plural keys only that language needs. */
export type Dictionary = Readonly<Record<LocaleKey, string>>;

/** Keys that have a `.one` and a `.other` form: `tp("unit.messages", 3)`. */
export type PluralKey = Extract<LocaleKey, `${string}.one`> extends `${infer B}.one` ? B : never;

/**
 * The extra plural keys of a language with more than `one` and `other`: such a file is typed
 * `Record<LocaleKey | PluralExtra<"few" | "many">, string>`, so the compiler requires each of them.
 */
export type PluralExtra<C extends Intl.LDMLPluralRule> = `${PluralKey}.${C}`;

export interface LanguageEntry {
  /** The language's name in that language, never translated: `Français`, `English`. */
  readonly ownName: string;
  readonly dictionary: Dictionary;
  readonly direction: "ltr" | "rtl";
  /** Locale of numbers, dates and plural rules. */
  readonly numberLocale: string;
  readonly pluralForms: readonly Intl.LDMLPluralRule[];
  /** Categories `Intl` reports that are worded like `other`. */
  readonly foldedIntoOther: readonly Intl.LDMLPluralRule[];
}

/** Every language, in the order the menu shows them. */
export const LANGUAGES: Record<UiLanguage, LanguageEntry> = {
  fr: {
    ownName: "Français",
    dictionary: fr,
    direction: "ltr",
    numberLocale: "fr-FR",
    pluralForms: ["one", "other"],
    foldedIntoOther: ["many"],
  },
  en: {
    ownName: "English",
    dictionary: en,
    direction: "ltr",
    numberLocale: "en-GB",
    pluralForms: ["one", "other"],
    foldedIntoOther: [],
  },
};

/** The codes of the registry, in menu order. */
export const LANGUAGE_CODES = Object.keys(LANGUAGES) as readonly UiLanguage[];

/** `true` for a code of the registry; used to whitelist stored and system values. */
export function isUiLanguage(value: unknown): value is UiLanguage {
  return typeof value === "string" && Object.prototype.hasOwnProperty.call(LANGUAGES, value);
}

/** The language of the system, from `navigator.languages`: its first entry, exact code first, then the primary
 *  subtag; English when neither is in the registry (spec 12 D2). */
export function systemLanguage(languages: readonly string[]): UiLanguage {
  const first = (languages[0] ?? "").toLowerCase();
  if (isUiLanguage(first)) return first;
  const primary = first.split("-")[0];
  return isUiLanguage(primary) ? primary : "en";
}
