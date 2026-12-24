// Number, percent and share formatting (spec 02-ui section 10, spec 12): Intl with the locale of the current
// language, no formatting library.
import type { Surface, Totals } from "@/backend/types";
import { currentLanguage } from "@/locale/current";
import { LANGUAGES } from "@/locale/registry";

const formatters = new Map<string, { integer: Intl.NumberFormat; percent: Intl.NumberFormat }>();

/** The formatters of the current language, built on first use (never at module level: the language changes). */
function current(): { integer: Intl.NumberFormat; percent: Intl.NumberFormat } {
  const locale = LANGUAGES[currentLanguage()].numberLocale;
  let found = formatters.get(locale);
  if (found === undefined) {
    found = {
      integer: new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }),
      percent: new Intl.NumberFormat(locale, {
        style: "percent",
        minimumFractionDigits: 1,
        maximumFractionDigits: 1,
      }),
    };
    formatters.set(locale, found);
  }
  return found;
}

/** `3733` gives `3 733` in French (narrow no-break space as the group separator), `3,733` in English. */
export function formatInt(n: number): string {
  return current().integer.format(Number.isFinite(n) ? n : 0);
}

/** The thousands separator of the current language (`3 733` or `3,733`), as the page writes numbers. */
export function groupSeparator(): string {
  return (
    current()
      .integer.formatToParts(10_000)
      .find((p) => p.type === "group")?.value ?? ""
  );
}

/** A ratio in `0..1` as a percent with one decimal: `0.059` gives `5,9 %` in French, `5.9%` in English. */
export function formatPercent(ratio: number): string {
  return current().percent.format(Number.isFinite(ratio) ? ratio : 0);
}

/** `value / total` guarded against an empty total, clamped to `0..1`. */
export function ratio(value: number, total: number): number {
  if (!(total > 0) || !Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value / total));
}

/** Share of a node (or bucket) on the surface being displayed, from the level `totals` (never the sum of nodes). */
export function surfaceShare(
  item: { count: number; bytes: number },
  surface: Surface,
  totals: Totals,
): number {
  return surface === "size" ? ratio(item.bytes, totals.bytes) : ratio(item.count, totals.count);
}
