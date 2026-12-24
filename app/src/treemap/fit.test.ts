import { describe, expect, it, vi } from "vitest";
import { makeNode } from "@/test/fixtures";
import {
  ELLIPSIS,
  SECOND_FONT,
  TITLE_FONT,
  createMeasureCache,
  ellipsize,
  fitTile,
  splitGraphemes,
  tileSecond,
  tileTitle,
  type Measure,
} from "./fit";
import type { Tile } from "./layout";

/** 8 px per code point, in any font: simple and exact. */
const measure8: Measure = (_font, text) => [...text].length * 8;

function nodeTile(over: Partial<Tile> & { w: number; h: number }, label = "apple.com"): Tile {
  const node = makeNode({ key: 1, label, bytes: 952_000_000 });
  return { key: 1, x: 0, y: 0, value: node.bytes, node, others: null, ...over };
}

describe("fitTile thresholds", () => {
  it("draws the title from 46 x 30 and the second line from 60 x 50", () => {
    expect(fitTile(nodeTile({ w: 45, h: 30 }, "a"), "size", measure8).title).toBeNull();
    expect(fitTile(nodeTile({ w: 46, h: 29 }, "a"), "size", measure8).title).toBeNull();
    expect(fitTile(nodeTile({ w: 46, h: 30 }, "a"), "size", measure8).title).toBe("a");
    const noSecond = fitTile(nodeTile({ w: 59, h: 50 }, "a"), "size", measure8);
    expect(noSecond.second).toBeNull();
    expect(fitTile(nodeTile({ w: 60, h: 49 }, "a"), "size", measure8).second).toBeNull();
    const both = fitTile(nodeTile({ w: 200, h: 50 }, "a"), "size", measure8);
    expect(both.title).toBe("a");
    expect(both.second).toBe(tileSecond(nodeTile({ w: 200, h: 50 }), "size"));
  });

  it("uses the text box tile width minus 11 px on each side", () => {
    // 5 chars = 40 px: fits exactly in 62 - 22
    expect(fitTile(nodeTile({ w: 62, h: 40 }, "abcde"), "size", measure8).title).toBe("abcde");
    // one px less: 4 chars no longer fit, the ellipsis cuts to 3 chars + "…" (32 px)
    expect(fitTile(nodeTile({ w: 61, h: 40 }, "abcde"), "size", measure8).title).toBe(
      `abc${ELLIPSIS}`,
    );
  });

  it("measures the title and the second line in their own fonts", () => {
    const fonts: string[] = [];
    const spy: Measure = (font, text) => {
      fonts.push(font);
      return measure8(font, text);
    };
    fitTile(nodeTile({ w: 300, h: 60 }), "size", spy);
    expect(fonts).toContain(TITLE_FONT);
    expect(fonts).toContain(SECOND_FONT);
  });

  it("shows the count text on the count surface", () => {
    const tile = nodeTile({ w: 300, h: 60 });
    expect(fitTile(tile, "count", measure8).second).toMatch(/msg$/);
  });
});

describe("placeholders and others", () => {
  it("shows a placeholder for an empty label", () => {
    const node = makeNode({ key: 0, label: "", displayLabel: "", axis: "sender" });
    const tile: Tile = { key: 0, x: 0, y: 0, w: 300, h: 60, value: 1, node, others: null };
    expect(tileTitle(tile)).toBe("(exp\u00e9diteur inconnu)");
    expect(fitTile(tile, "size", measure8).title).toBe(tileTitle(tile));
  });

  it("titles the others tile with its group count (singular and plural)", () => {
    const base = { key: "others" as const, x: 0, y: 0, w: 300, h: 60, value: 5, node: null };
    const many: Tile = { ...base, others: { groups: 1234, count: 5, bytes: 5, unread: 0 } };
    const one: Tile = { ...base, others: { groups: 1, count: 5, bytes: 5, unread: 0 } };
    expect(tileTitle(many)).toBe("Autres (1\u202f234 groupes)");
    expect(tileTitle(one)).toBe("Autres (1 groupe)");
    expect(fitTile(many, "size", measure8).title).toBe(tileTitle(many));
    expect(tileSecond(many, "size")).toBe("5\u00a0o");
  });
});

describe("ellipsize", () => {
  const E = ELLIPSIS;

  it("returns the text unchanged when it fits", () => {
    expect(ellipsize(measure8, "f", "abc", 24)).toBe("abc");
  });

  it("cuts to the longest prefix that fits with the ellipsis", () => {
    expect(ellipsize(measure8, "f", "abcdefghij", 40)).toBe(`abcd${E}`);
    expect(ellipsize(measure8, "f", "abcdefghij", 79)).toBe(`abcdefgh${E}`);
  });

  it("draws nothing when one grapheme plus the ellipsis does not fit", () => {
    expect(ellipsize(measure8, "f", "abcdef", 15)).toBeNull();
    expect(ellipsize(measure8, "f", "abcdef", 16)).toBe(`a${E}`);
    expect(ellipsize(measure8, "f", "abcdef", 0)).toBeNull();
    expect(ellipsize(measure8, "f", "", 100)).toBeNull();
  });

  it("never splits an emoji, a ZWJ sequence or a combining mark", () => {
    const family = "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}\u200D\u{1F466}"; // one grapheme, 7 code points
    const e = "e\u0301"; // e + combining acute: one grapheme
    const text = `${family}${e}${family}abcdef`;
    expect(splitGraphemes(text)).toHaveLength(9);
    // a measure that counts graphemes (8 px each)
    const byGrapheme: Measure = (_f, s) => splitGraphemes(s).length * 8;
    expect(ellipsize(byGrapheme, "f", text, 8 * 3)).toBe(`${family}${e}${E}`);
    expect(ellipsize(byGrapheme, "f", text, 8 * 2)).toBe(`${family}${E}`);
    expect(ellipsize(byGrapheme, "f", text, 8 * 1)).toBeNull();
    // with the code point measure the family alone is too wide for 5 cells: nothing, never half a family
    const wide = ellipsize(measure8, "f", text, 8 * 5);
    expect(wide).toBeNull();
    const out = ellipsize(measure8, "f", `${e}${e}${e}${e}`, 8 * 5) ?? "";
    expect(out).toBe(`${e}${e}${E}`);
    expect(out.normalize("NFD").startsWith("e\u0301")).toBe(true);
  });

  it("splits plain emoji into one cluster each", () => {
    expect(splitGraphemes("\u{1F600}\u{1F600}x")).toEqual(["\u{1F600}", "\u{1F600}", "x"]);
  });

  it("works on 256-character labels with few measure calls (binary search)", () => {
    const calls = vi.fn(measure8);
    const text = "x".repeat(256);
    const out = ellipsize(calls, "f", text, 100);
    expect(out).toBe(`${"x".repeat(11)}${E}`);
    expect(calls.mock.calls.length).toBeLessThan(15);
  });
});

describe("createMeasureCache", () => {
  it("measures a font + text pair once", () => {
    const raw = vi.fn(measure8);
    const cache = createMeasureCache(raw);
    expect(cache.measure("a", "hello")).toBe(40);
    expect(cache.measure("a", "hello")).toBe(40);
    expect(raw).toHaveBeenCalledTimes(1);
    cache.measure("b", "hello"); // another font: another entry
    cache.measure("a", "hello!");
    expect(raw).toHaveBeenCalledTimes(3);
    expect(cache.size()).toBe(3);
  });

  it("forgets everything on clear", () => {
    const raw = vi.fn(measure8);
    const cache = createMeasureCache(raw);
    cache.measure("a", "x");
    cache.clear();
    expect(cache.size()).toBe(0);
    cache.measure("a", "x");
    expect(raw).toHaveBeenCalledTimes(2);
  });
});
