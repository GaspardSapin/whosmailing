// Dates from "days since 1970" (spec 02-ui section 10).
import { currentLanguage } from "@/locale/current";
import { LANGUAGES } from "@/locale/registry";

const EMPTY_FIRST_DAY = 4294967295;
const MS_PER_DAY = 86_400_000;
const NDASH = "\u2013";

const formatters = new Map<string, Intl.DateTimeFormat>();

function dateFormat(): Intl.DateTimeFormat {
  const locale = LANGUAGES[currentLanguage()].numberLocale;
  let found = formatters.get(locale);
  if (found === undefined) {
    found = new Intl.DateTimeFormat(locale, {
      day: "numeric",
      month: "short",
      year: "numeric",
      timeZone: "UTC",
    });
    formatters.set(locale, found);
  }
  return found;
}

/** `true` for the sentinels of an empty group: `firstDay` 4294967295 and `lastDay` 0. */
export function isEmptyDay(day: number): boolean {
  return !Number.isFinite(day) || day <= 0 || day >= EMPTY_FIRST_DAY;
}

/** `16 nov. 2026` in French, `16 Nov 2026` in English, or an en dash for a sentinel day. Never formats a sentinel as a date. */
export function formatDay(day: number): string {
  if (isEmptyDay(day)) return NDASH;
  return dateFormat().format(new Date(day * MS_PER_DAY));
}

/** Calendar year (UTC) of a day count; 0 for a sentinel. */
export function dayToYear(day: number): number {
  if (isEmptyDay(day)) return 0;
  return new Date(day * MS_PER_DAY).getUTCFullYear();
}

/** `2011 → 2026`, or an en dash when the period is unknown (a year of 0). */
export function formatPeriod(firstYear: number, lastYear: number): string {
  if (firstYear <= 0 || lastYear <= 0) return NDASH;
  return `${firstYear}\u00a0\u2192\u00a0${lastYear}`;
}
