// Spec 12 section 7: the registry, the dictionaries, plurals, formats and the system-language rule (I102, I105,
// I108 for the UI, I112), plus the static rules of I103 (no visible text outside the locale files, nothing translated
// or formatted at module level).
import { UNREGISTERED } from "@/test/languages";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { afterEach, describe, expect, it } from "vitest";
import type { UiLanguage } from "@/backend/types";
import { formatBytes } from "@/format/bytes";
import { formatDay } from "@/format/date";
import { formatDuration } from "@/format/duration";
import { formatInt, formatPercent } from "@/format/number";
import {
  errorText,
  LANGUAGE_CODES,
  LANGUAGES,
  pluralCategory,
  setLanguage,
  systemLanguage,
  t,
  tp,
} from "./index";
import vectors from "./plural-vectors.json";

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..");

afterEach(() => setLanguage("fr"));

const placeholders = (text: string): string[] =>
  [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1] ?? "").sort();

describe("the registry and its dictionaries", () => {
  const french = LANGUAGES.fr.dictionary;

  it.each(LANGUAGE_CODES)(
    "%s has exactly the keys of fr, its placeholders and no empty text",
    (c) => {
      const dictionary: Readonly<Record<string, string>> = LANGUAGES[c].dictionary;
      expect(Object.keys(dictionary).sort()).toEqual(Object.keys(french).sort());
      for (const [key, text] of Object.entries(french)) {
        expect(dictionary[key]?.trim(), key).not.toBe("");
        expect(placeholders(dictionary[key] ?? ""), key).toEqual(placeholders(text));
      }
    },
  );

  it.each(LANGUAGE_CODES)("%s declares exactly the plural categories Intl reports", (c) => {
    const entry = LANGUAGES[c];
    const reported = new Intl.PluralRules(entry.numberLocale).resolvedOptions().pluralCategories;
    expect([...entry.pluralForms, ...entry.foldedIntoOther].sort()).toEqual([...reported].sort());
  });

  it("only left-to-right languages are built", () => {
    for (const c of LANGUAGE_CODES) expect(LANGUAGES[c].direction).toBe("ltr");
  });

  it("English has English typography: no space before punctuation or %, curly quotes", () => {
    for (const [key, text] of Object.entries(LANGUAGES.en.dictionary)) {
      expect(text, key).not.toMatch(/[\s\u00a0\u202f][:;?!%]/);
      expect(text, key).not.toMatch(/['"«»]/);
    }
  });

  it("setLanguage sets <html lang dir>", () => {
    setLanguage("en");
    expect(document.documentElement.lang).toBe("en");
    expect(document.documentElement.dir).toBe("ltr");
  });

  // Places of a fixed width (spec 12 section 7): a longer text needs a look at the layout first.
  it("keeps the texts of fixed-width places short in every language", () => {
    const caps: readonly (readonly [string, number])[] = [
      ["trash.title", 10],
      ["trash.send", 24],
      ["sidebar.surface.size", 9],
      ["sidebar.surface.count", 9],
      ["sidebar.box.all", 9],
      ["sidebar.box.received", 9],
      ["sidebar.box.sent", 9],
      ["sidebar.read.all", 9],
      ["sidebar.read.unread", 9],
      ["sidebar.read.read", 9],
      ["sidebar.addAccount", 22],
      ["list.col.name", 16],
      ["list.col.messages", 16],
      ["list.col.volume", 16],
      ["list.col.share", 16],
      ["list.col.last", 18],
    ];
    for (const c of LANGUAGE_CODES) {
      const dictionary: Readonly<Record<string, string>> = LANGUAGES[c].dictionary;
      for (const [key, max] of caps) {
        expect(dictionary[key]?.length, `${c} ${key}`).toBeLessThanOrEqual(max);
      }
    }
  });
});

describe("systemLanguage", () => {
  it.each([
    [["fr"], "fr"],
    [["fr-CA"], "fr"],
    [["FR-be"], "fr"],
    [["en-US"], "en"],
    [[UNREGISTERED], "en"],
    [[`${UNREGISTERED}-ZZ`, "fr-FR"], "en"],
    [[], "en"],
    [["__proto__"], "en"],
    [["constructor"], "en"],
  ] as const)("%j gives %s", (languages, expected) => {
    expect(systemLanguage(languages)).toBe(expected);
  });
});

describe("plurals", () => {
  it("picks the category of the shared vectors, the one the native window picks", () => {
    for (const row of vectors) {
      setLanguage(row.language as UiLanguage);
      expect(pluralCategory(row.n), `${row.language} ${row.n}`).toBe(row.category);
    }
    for (const c of LANGUAGE_CODES) expect(vectors.some((r) => r.language === c)).toBe(true);
  });

  it("0 is singular in French and plural in English", () => {
    expect([0, 1, 2].map((n) => tp("unit.messages", n))).toEqual([
      "0 message",
      "1 message",
      "2 messages",
    ]);
    setLanguage("en");
    expect([0, 1, 2, 1_000_000].map((n) => tp("unit.messages", n))).toEqual([
      "0 messages",
      "1 message",
      "2 messages",
      "1,000,000 messages",
    ]);
  });
});

describe("formats follow the language at once", () => {
  const day = Date.UTC(2026, 10, 16) / 86_400_000;
  const sample = (): string[] => [
    formatInt(1_000_000),
    formatPercent(0.125),
    formatBytes(12_400_000_000),
    formatBytes(0),
    formatDay(day),
    formatDuration(7_500),
    t("scan.percent", { percent: 40 }),
  ];

  it("French, then English, then French again", () => {
    const french = [
      "1\u202f000\u202f000",
      "12,5\u00a0%",
      "12,4\u00a0Go",
      "0\u00a0o",
      "16 nov. 2026",
      "2\u00a0h 05\u00a0min",
      "40\u00a0% analys\u00e9 (estimation)",
    ];
    expect(sample()).toEqual(french);
    setLanguage("en");
    expect(sample()).toEqual([
      "1,000,000",
      "12.5%",
      "12.4\u00a0GB",
      "0\u00a0B",
      "16 Nov 2026",
      "2\u00a0h 05\u00a0min",
      "40% scanned (estimate)",
    ]);
    setLanguage("fr");
    expect(sample()).toEqual(french);
  });

  it("errorText reads the current language, with its fallbacks inside that language only", () => {
    setLanguage("en");
    expect(errorText("timeout", { secs: 12 })).toContain("more than 12 s");
    expect(errorText("timeout", null)).toBe(LANGUAGES.en.dictionary["error.timeout.plain"]);
    expect(errorText("nope", null)).toBe(LANGUAGES.en.dictionary["error.unknown"]);
    expect(errorText("authRevoked", null, "appPassword")).toBe(
      LANGUAGES.en.dictionary["error.authRevoked.appPassword"],
    );
  });
});

describe("static rules (I103)", () => {
  function walk(dir: string, out: string[] = []): string[] {
    for (const name of readdirSync(dir)) {
      const full = join(dir, name);
      if (name === "generated" || name === "test" || name === "locale") continue;
      if (statSync(full).isDirectory()) walk(full, out);
      else if (/\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name)) out.push(full);
    }
    return out;
  }
  const files = walk(SRC);
  const parse = (file: string): ts.SourceFile =>
    ts.createSourceFile(file, readFileSync(file, "utf-8"), ts.ScriptTarget.Latest, true);

  it("calls no translation or formatter at module level", () => {
    const names = /^(t|tp|errorText|format[A-Z]\w*)$/;
    const found: string[] = [];
    for (const file of files) {
      const visit = (node: ts.Node): void => {
        if (ts.isFunctionLike(node)) return;
        if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
          if (names.test(node.expression.text)) {
            found.push(`${relative(SRC, file)}: ${node.expression.text}()`);
          }
        }
        ts.forEachChild(node, visit);
      };
      visit(parse(file));
    }
    expect(found).toEqual([]);
  });

  it("has no literal text in JSX or in a text attribute", () => {
    const textAttributes = new Set(["aria-label", "title", "placeholder", "alt", "label"]);
    const letters = /\p{L}{2,}/u;
    const found: string[] = [];
    for (const file of files.filter((f) => f.endsWith(".tsx"))) {
      const visit = (node: ts.Node): void => {
        if (ts.isJsxText(node) && letters.test(node.text)) {
          found.push(`${relative(SRC, file)}: ${node.text.trim()}`);
        }
        if (
          ts.isJsxAttribute(node) &&
          textAttributes.has(node.name.getText()) &&
          node.initializer !== undefined &&
          ts.isStringLiteral(node.initializer) &&
          letters.test(node.initializer.text)
        ) {
          found.push(`${relative(SRC, file)}: ${node.name.getText()}="${node.initializer.text}"`);
        }
        ts.forEachChild(node, visit);
      };
      visit(parse(file));
    }
    expect(found).toEqual([]);
  });
});
