// Helpers for the tests that run over every registered language: no test holds the list of languages, so adding one
// to the registry is enough for it to be covered.
import { isUiLanguage, LANGUAGE_CODES, LANGUAGES } from "@/locale";
import type { UiLanguage } from "@/backend/types";

/** Fixed texts of `of` (8 characters or more, no placeholder) that are not part of any text of `not`. */
export function onlyIn(of: UiLanguage, not: UiLanguage): string[] {
  const other = Object.values<string>(LANGUAGES[not].dictionary);
  return Object.values<string>(LANGUAGES[of].dictionary).filter(
    (text) => text.length >= 8 && !text.includes("{") && !other.some((o) => o.includes(text)),
  );
}

/** Texts of the other registered languages that a screen in `language` must not hold. */
export function foreignTexts(language: UiLanguage): string[] {
  return LANGUAGE_CODES.filter((code) => code !== language).flatMap((code) =>
    onlyIn(code, language),
  );
}

/** `true` when no text of `language` holds a letter outside ASCII: its screens (on ASCII data) may hold none. */
export function isAsciiLanguage(language: UiLanguage): boolean {
  return !Object.values<string>(LANGUAGES[language].dictionary).some((text) =>
    /(?![\x00-\x7f])\p{L}/u.test(text),
  );
}

/** A real system language code the registry does not have, whatever gets added to it. */
export const UNREGISTERED =
  ["de", "es", "it", "pt", "nl", "pl", "sv", "ja"].find((code) => !isUiLanguage(code)) ?? "zz";
