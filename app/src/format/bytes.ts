// Byte sizes in SI base 1000 (spec 02-ui section 10, spec 12): `952 Mo`, `1,4 Go` in French, `952 MB`, `1.4 GB` in
// English; the symbols come from the locale files.
import { t } from "@/locale";
import { currentLanguage } from "@/locale/current";
import { LANGUAGES } from "@/locale/registry";
import type { LocaleKey } from "@/locale/fr";

const UNITS: readonly LocaleKey[] = ["unit.o", "unit.ko", "unit.mo", "unit.go", "unit.to"];
const NBSP = "\u00a0";

const formatters = new Map<string, Intl.NumberFormat>();

/** The formatter of the current language with `d` decimals. */
function formatterFor(d: 0 | 1): Intl.NumberFormat {
  const locale = LANGUAGES[currentLanguage()].numberLocale;
  const id = `${locale}/${d}`;
  let found = formatters.get(id);
  if (found === undefined) {
    found = new Intl.NumberFormat(locale, { minimumFractionDigits: d, maximumFractionDigits: d });
    formatters.set(id, found);
  }
  return found;
}

function decimalsFor(unit: number, value: number): 0 | 1 {
  if (unit <= 1) return 0; // never for `o` and `ko`
  if (value < 10) return 1;
  if (unit >= 3 && value < 100) return 1; // Go and To
  return 0;
}

/** `{ value, unitIndex, decimals }` after rounding, promoting a unit when rounding reaches 1000. */
export function scaleBytes(bytes: number): { value: number; unit: number; decimals: 0 | 1 } {
  let v = Number.isFinite(bytes) && bytes > 0 ? bytes : 0;
  let unit = 0;
  while (v >= 1000 && unit < UNITS.length - 1) {
    v /= 1000;
    unit += 1;
  }
  let decimals = decimalsFor(unit, v);
  // 999.6 Mo rounds to 1000 Mo: show 1,0 Go instead.
  if (unit < UNITS.length - 1 && Number(v.toFixed(decimals)) >= 1000) {
    v /= 1000;
    unit += 1;
    decimals = decimalsFor(unit, v);
  }
  return { value: v, unit, decimals };
}

/** `952 Mo`, `1,4 Go`, `16,2 Go`, `57 Mo`, `812 ko`, `0 o` in French (no-break space before the unit). */
export function formatBytes(bytes: number): string {
  const { value, unit, decimals } = scaleBytes(bytes);
  const symbol = t(UNITS[unit] ?? "unit.o");
  return `${formatterFor(decimals).format(value)}${NBSP}${symbol}`;
}
