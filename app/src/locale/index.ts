// Translation lookup (spec 02-ui section 10, spec 12): `t(key, params)` is typed on the keys of `fr`, so an unknown
// key does not compile. `{name}` interpolation; numbers and plurals follow the current language. There is no
// fallback to another language. Never call `t()` or `tp()` at module level: the language can change.
import { formatInt } from "@/format/number";
import type { AccountMethod, UiLanguage } from "@/backend/types";
import { currentLanguage, storeLanguage } from "./current";
import type { LocaleKey } from "./fr";
import { LANGUAGES, type Dictionary, type PluralKey } from "./registry";

export { currentLanguage } from "./current";
export type { LocaleKey } from "./fr";
export { fr } from "./fr";
export { en } from "./en";
export {
  LANGUAGES,
  LANGUAGE_CODES,
  isUiLanguage,
  systemLanguage,
  type Dictionary,
  type LanguageEntry,
  type PluralKey,
  type PluralExtra,
} from "./registry";

export type Params = Readonly<Record<string, string | number>>;

const PLACEHOLDER = /\{(\w+)\}/g;

const pluralRules = new Map<string, Intl.PluralRules>();

function dictionary(): Dictionary {
  return LANGUAGES[currentLanguage()].dictionary;
}

/** Makes `language` the one of the page: texts, formats and `<html lang dir>`. */
export function setLanguage(language: UiLanguage): void {
  storeLanguage(language);
  if (typeof document !== "undefined") {
    document.documentElement.lang = language;
    document.documentElement.dir = LANGUAGES[language].direction;
  }
}

function interpolate(template: string, params: Params | undefined): string {
  if (params === undefined) return template;
  return template.replace(PLACEHOLDER, (whole, name: string) => {
    const value = params[name];
    if (value === undefined) return whole;
    return typeof value === "number" ? formatInt(value) : value;
  });
}

/** The text for `key` in the current language, with `{name}` placeholders filled from `params`. */
export function t(key: LocaleKey, params?: Params): string {
  return interpolate(dictionary()[key], params);
}

/** The plural category of `n` in the current language; categories the language folds read as `other`. */
export function pluralCategory(n: number): Intl.LDMLPluralRule {
  const entry = LANGUAGES[currentLanguage()];
  let rules = pluralRules.get(entry.numberLocale);
  if (rules === undefined) {
    rules = new Intl.PluralRules(entry.numberLocale);
    pluralRules.set(entry.numberLocale, rules);
  }
  const category = rules.select(n);
  return entry.foldedIntoOther.includes(category) ? "other" : category;
}

/** Plural form of `base` for `n` (French: 0 and 1 are singular; English: only 1); `{n}` is filled automatically. */
export function tp(base: PluralKey, n: number, params?: Params): string {
  const key = `${base}.${pluralCategory(n)}` as LocaleKey;
  return interpolate(dictionary()[key], { n, ...params });
}

/** The key of the error text for a backend error code; unknown codes map to `error.unknown`. */
export function errorKey(code: string): LocaleKey {
  const key = `error.${code}`;
  return Object.prototype.hasOwnProperty.call(dictionary(), key)
    ? (key as LocaleKey)
    : "error.unknown";
}

/**
 * The text for a backend error (`details.secs` fills the timeout text). A code with a `details.reason` (the
 * `scanRefused` family) uses `error.<code>.<reason>` when that text exists and falls back to `error.<code>`.
 * For an account signed in with an app password (`method`), `error.<code>.appPassword` wins when it exists: a
 * Google-sign-in text (expiry after 7 days, OAuth) would be false for that account.
 */
export function errorText(
  code: string,
  details: Readonly<Record<string, string | number>> | null,
  method?: AccountMethod | null,
): string {
  if (method === "appPassword") {
    const own = `${errorKey(code)}.appPassword`;
    if (Object.prototype.hasOwnProperty.call(dictionary(), own)) return t(own as LocaleKey);
  }
  const reason = details?.["reason"];
  if (typeof reason === "string") {
    const specific = `${errorKey(code)}.${reason}`;
    if (Object.prototype.hasOwnProperty.call(dictionary(), specific))
      return t(specific as LocaleKey);
  }
  const key = errorKey(code);
  const params = details ?? undefined;
  // A template whose placeholders are not all provided (a `timeout` without `details.secs`) must never show a
  // raw `{secs}`: use the `<key>.plain` wording when there is one.
  const needed = [...dictionary()[key].matchAll(/\{(\w+)\}/g)].map((m) => m[1] ?? "");
  if (needed.some((name) => params === undefined || params[name] === undefined)) {
    const plain = `${key}.plain`;
    if (Object.prototype.hasOwnProperty.call(dictionary(), plain)) return t(plain as LocaleKey);
  }
  return t(key, params);
}
