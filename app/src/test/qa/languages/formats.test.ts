// Spec 12 section 2b: numbers, percent, sizes, dates and plurals, expected values written from the spec table.
import { afterEach, describe, expect, it } from "vitest";
import { formatBytes } from "@/format/bytes";
import { formatDay } from "@/format/date";
import { formatInt, formatPercent } from "@/format/number";
import { LANGUAGE_CODES, LANGUAGES, setLanguage, t, tp, type PluralKey } from "@/locale";

/** Group and unit separators vary between ICU versions: compare with one kind of space. */
const plain = (s: string): string => s.replace(/[\u00a0\u202f]/g, " ");
const NOV_16 = Date.UTC(2026, 10, 16) / 86_400_000;

afterEach(() => setLanguage("fr"));

describe("French and English formats", () => {
  it.each([
    ["fr", ["0", "1", "2", "1 000 000"], "12,5 %", "16 nov. 2026"],
    ["en", ["0", "1", "2", "1,000,000"], "12.5%", "16 Nov 2026"],
  ] as const)("%s numbers, percent and date", (language, numbers, percent, date) => {
    setLanguage(language);
    expect([0, 1, 2, 1_000_000].map((n) => plain(formatInt(n)))).toEqual(numbers);
    expect(plain(formatPercent(0.125))).toBe(percent);
    expect(plain(formatDay(NOV_16))).toBe(date);
  });

  it.each([
    ["fr", ["0 o", "1 o", "2 o", "1,0 Mo", "1,4 Go", "1,0 To"]],
    ["en", ["0 B", "1 B", "2 B", "1.0 MB", "1.4 GB", "1.0 TB"]],
  ] as const)("%s sizes, SI base 1000", (language, expected) => {
    setLanguage(language);
    const sizes = [0, 1, 2, 1_000_000, 1_400_000_000, 1_000_000_000_000];
    expect(sizes.map((n) => plain(formatBytes(n)))).toEqual(expected);
  });

  it.each([
    ["fr", ["0 message", "1 message", "2 messages", "1 000 000 messages"]],
    ["en", ["0 messages", "1 message", "2 messages", "1,000,000 messages"]],
  ] as const)("%s plurals at 0, 1, 2 and 1,000,000", (language, expected) => {
    setLanguage(language);
    expect([0, 1, 2, 1_000_000].map((n) => plain(tp("unit.messages", n)))).toEqual(expected);
  });

  it("formatters follow a change and a change back (nothing cached per process)", () => {
    for (const [language, text] of [
      ["fr", "1,5 Mo"],
      ["en", "1.5 MB"],
      ["fr", "1,5 Mo"],
    ] as const) {
      setLanguage(language);
      expect(plain(formatBytes(1_500_000))).toBe(text);
    }
  });

  it("every plural text of every language resolves at 0, 1, 2 and 1,000,000", () => {
    for (const language of LANGUAGE_CODES) {
      setLanguage(language);
      const bases = Object.keys(LANGUAGES[language].dictionary)
        .filter((k) => k.endsWith(".one"))
        .map((k) => k.slice(0, -4) as PluralKey);
      expect(bases.length).toBeGreaterThan(10);
      for (const base of bases) {
        for (const n of [0, 1, 2, 1_000_000]) {
          const text = tp(base, n, { moved: "m", failed: "f", size: "s", year: "y" });
          expect(text, `${language} ${base} ${n}`).toBeTypeOf("string");
          expect(text, `${language} ${base} ${n}`).not.toMatch(/\{\w+\}|undefined/);
        }
      }
    }
  });

  it("I108: English has no French spacing or quotes, French keeps its own", () => {
    for (const [key, text] of Object.entries(LANGUAGES.en.dictionary)) {
      expect(text, key).not.toMatch(/\s[:;?!%](\s|$)|\u00a0:|«|»|\.\.\.|"|\w'\w/);
    }
    for (const [key, text] of Object.entries(LANGUAGES.fr.dictionary)) {
      expect(text, key).not.toMatch(/\.\.\.|"|\w'\w|« |\w [;?!]/);
    }
    setLanguage("en");
    expect(t("app.name")).toBe("WhosMailing");
  });
});
