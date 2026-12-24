// QA of step 2, geometry and formatting (spec docs/specs/02-ui.md sections 9.2 and 10): the treemap layout on
// degenerate and random inputs, hit-testing at borders, label fitting on hostile text, keyboard navigation, the
// French size/number/date formats and the locale file typography.
import { describe, expect, it } from "vitest";
import type { NodeView, OthersBucket } from "@/backend/types";
import { formatBytes, scaleBytes } from "@/format/bytes";
import { formatDay, formatPeriod } from "@/format/date";
import { formatInt, formatPercent, ratio } from "@/format/number";
import { fr, t, tp, type LocaleKey } from "@/locale";
import { makeNode, makeNodes } from "@/test/fixtures";
import { ELLIPSIS, ellipsize, fitTile, splitGraphemes, type Measure } from "@/treemap/fit";
import { hitTest } from "@/treemap/hit";
import { layoutTreemap, type Tile } from "@/treemap/layout";
import { moveSelection } from "@/treemap/nav";

function rng(seed: number): () => number {
  let x = seed >>> 0 || 1;
  return () => {
    x ^= x << 13;
    x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5;
    x >>>= 0;
    return x / 4294967296;
  };
}

const EPS = 1e-6;

function overlap(a: Tile, b: Tile): number {
  const w = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
  return w > EPS && h > EPS ? w * h : 0;
}

function valued(values: number[]): NodeView[] {
  return values.map((v, i) =>
    makeNode({ key: i + 1, label: `d${i}.com`, bytes: v, count: Math.max(1, Math.round(v / 100)) }),
  );
}

describe("treemap layout", () => {
  it("random inputs: finite, inside the area, no overlap, sorted by value, deterministic", () => {
    for (let seed = 1; seed <= 60; seed += 1) {
      const rand = rng(seed * 31337);
      const n = [1, 2, 3, 7, 50, 201][seed % 6] as number;
      const spread = 10 ** Math.floor(rand() * 9); // value ratios up to 1e8
      const values = Array.from({ length: n }, () => Math.max(1, Math.floor(rand() * spread) + 1));
      const w = 150 + Math.floor(rand() * 1400);
      const h = 120 + Math.floor(rand() * 900);
      const nodes = valued(values);
      const others: OthersBucket | null =
        rand() < 0.5
          ? { groups: 9, count: 5, bytes: Math.floor(rand() * spread) + 1, unread: 0 }
          : null;
      const a = layoutTreemap(nodes, others, "size", w, h);
      const b = layoutTreemap(nodes, others, "size", w, h);
      expect(b, `seed ${seed}: deterministic`).toEqual(a);
      expect(a.length).toBe(n + (others ? 1 : 0));
      for (const tile of a) {
        expect([tile.x, tile.y, tile.w, tile.h].every(Number.isFinite), `seed ${seed}`).toBe(true);
        expect(tile.w).toBeGreaterThanOrEqual(0);
        expect(tile.h).toBeGreaterThanOrEqual(0);
        // A tile collapsed by the 2 px gap (zero width or height) is never painted; d3 may leave it up to 2 px
        // outside the area. Every tile with a body is strictly inside.
        const slack = tile.w > 0 && tile.h > 0 ? EPS : 2;
        expect(tile.x).toBeGreaterThanOrEqual(-slack);
        expect(tile.y).toBeGreaterThanOrEqual(-slack);
        expect(tile.x + tile.w).toBeLessThanOrEqual(w + slack);
        expect(tile.y + tile.h).toBeLessThanOrEqual(h + slack);
      }
      for (let i = 0; i < a.length; i += 1) {
        for (let j = i + 1; j < a.length; j += 1) {
          expect(
            overlap(a[i] as Tile, a[j] as Tile),
            `seed ${seed}: tiles ${i} and ${j} overlap`,
          ).toBe(0);
        }
      }
      const vs = a.map((x) => x.value);
      // named nodes in descending value order; Others, when present, is the last tile (user decision)
      const named = a.filter((x) => x.key !== "others").map((x) => x.value);
      expect([...named].sort((p, q) => q - p)).toEqual(named);
      expect(a.filter((x) => x.key === "others")).toHaveLength(others ? 1 : 0);
      if (others) expect(a.at(-1)?.key).toBe("others");
      // cells (tile grown by the 1 px half gap) are proportional to the values: ±1 % of the total area
      const sum = vs.reduce((p, q) => p + q, 0);
      const total = (w + 2) * (h + 2);
      for (const tile of a) {
        const cell = (tile.w + 2) * (tile.h + 2);
        if (tile.w < 2 || tile.h < 2) continue; // collapsed by the gap: below one pixel of body
        expect(Math.abs(cell / total - tile.value / sum), `seed ${seed}`).toBeLessThan(0.01);
      }
    }
  }, 30_000);

  it("zero, negative, NaN, Infinity values are dropped; nothing is left gives []", () => {
    const nodes = valued([5, 0, 3]);
    nodes.push(
      makeNode({ key: 9, bytes: Number.NaN }),
      makeNode({ key: 10, bytes: Infinity }),
      makeNode({ key: 11, bytes: -4 }),
    );
    const tiles = layoutTreemap(
      nodes,
      { groups: 3, count: 0, bytes: 0, unread: 0 },
      "size",
      400,
      300,
    );
    expect(tiles.map((x) => x.key)).toEqual([1, 3]);
    expect(layoutTreemap([], null, "size", 400, 300)).toEqual([]);
    expect(layoutTreemap(valued([0, 0]), null, "size", 400, 300)).toEqual([]);
  });

  it("a container of 0, negative, NaN or Infinity size gives []; 1 px and fractional sizes do not throw or give NaN", () => {
    const nodes = makeNodes(201);
    for (const [w, h] of [
      [0, 100],
      [100, 0],
      [-5, 100],
      [NaN, 100],
      [100, NaN],
      [0, 0],
    ] as const) {
      expect(layoutTreemap(nodes, null, "size", w, h), `${w}x${h}`).toEqual([]);
    }
    for (const [w, h] of [
      [1, 1],
      [0.5, 0.5],
      [1, 5000],
      [5000, 1],
      [0.0001, 700],
      [Infinity, 100],
    ] as const) {
      const tiles = layoutTreemap(nodes, null, "size", w, h);
      if (!Number.isFinite(w)) continue; // not a size a browser can report
      for (const tile of tiles) {
        expect([tile.w, tile.h].every(Number.isFinite), `${w}x${h}`).toBe(true);
        expect(tile.w).toBeGreaterThanOrEqual(0);
        expect(tile.h).toBeGreaterThanOrEqual(0);
      }
    }
  });

  it("one value of 1e15 next to a value of 1: both tiles exist, the tiny one is collapsed but not NaN", () => {
    const tiles = layoutTreemap(valued([1e15, 1]), null, "size", 762, 731);
    expect(tiles).toHaveLength(2);
    expect(tiles[0]?.w).toBeGreaterThan(760);
    expect(Number.isFinite(tiles[1]?.w)).toBe(true);
  });

  it("the count surface lays out by count", () => {
    const nodes = [
      makeNode({ key: 1, bytes: 1, count: 1000 }),
      makeNode({ key: 2, bytes: 1000, count: 1 }),
    ];
    expect(layoutTreemap(nodes, null, "count", 300, 300).map((x) => x.key)).toEqual([1, 2]);
    expect(layoutTreemap(nodes, null, "size", 300, 300).map((x) => x.key)).toEqual([2, 1]);
  });

  it("equal values keep their input order (stable)", () => {
    const nodes = valued([10, 10, 10, 10, 10]);
    expect(layoutTreemap(nodes, null, "size", 500, 400).map((x) => x.key)).toEqual([1, 2, 3, 4, 5]);
  });

  it("500 nodes plus others lay out in a few ms", () => {
    const nodes = makeNodes(500);
    const t0 = performance.now();
    const tiles = layoutTreemap(
      nodes,
      { groups: 10, count: 3, bytes: 12345, unread: 0 },
      "size",
      1316,
      804,
    );
    const ms = performance.now() - t0;
    expect(tiles).toHaveLength(501);
    // spec target 2 ms at 201 tiles; asserted loosely (20x) because CI noise: ratio of a second run, not an absolute
    const t1 = performance.now();
    layoutTreemap(nodes, null, "size", 1316, 804);
    expect(performance.now() - t1).toBeLessThan(Math.max(ms * 20, 200));
  });
});

describe("hit-testing", () => {
  const nodes = makeNodes(60);
  const tiles = layoutTreemap(
    nodes,
    { groups: 4, count: 4, bytes: 99999, unread: 0 },
    "size",
    762,
    731,
  );

  it("zero or one tile per point; every body center hits its own tile; every gap point hits exactly one", () => {
    for (const tile of tiles) {
      if (tile.w < 1 || tile.h < 1) continue;
      expect(hitTest(tiles, tile.x + tile.w / 2, tile.y + tile.h / 2)?.key).toBe(tile.key);
    }
    const rand = rng(99);
    for (let i = 0; i < 5000; i += 1) {
      const x = rand() * 762;
      const y = rand() * 731;
      const hit = hitTest(tiles, x, y);
      expect(hit, `(${x},${y}) is inside the area: someone owns it`).not.toBeNull();
    }
  });

  it("borders are half open: a point on the grown right edge belongs to the neighbour, outside the grown area is null", () => {
    const a = {
      key: 1,
      x: 0,
      y: 0,
      w: 10,
      h: 10,
      value: 1,
      node: null,
      others: null,
    } satisfies Tile;
    const b = {
      key: 2,
      x: 12,
      y: 0,
      w: 10,
      h: 10,
      value: 1,
      node: null,
      others: null,
    } satisfies Tile;
    expect(hitTest([a, b], 10.999, 5)?.key).toBe(1);
    expect(hitTest([a, b], 11, 5)?.key).toBe(2);
    expect(hitTest([a, b], 5, -1)?.key).toBe(1);
    expect(hitTest([a, b], 5, -1.001)).toBeNull();
    expect(hitTest([a, b], 23, 5)).toBeNull();
    expect(hitTest([a, b], NaN, 5)).toBeNull();
    expect(hitTest([], 1, 1)).toBeNull();
  });
});

describe("label fitting", () => {
  const width: Measure = (_font, text) => Array.from(text).length * 7;
  const texts = [
    "apple.com",
    "café",
    "café", // NFD
    "\u{1F468}‍\u{1F469}‍\u{1F467}‍\u{1F466} family",
    "\u{1F1EB}\u{1F1F7}\u{1F1E9}\u{1F1EA} flags",
    "שָׁלוֹם עולם", // Hebrew with niqqud
    "مرحبا بالعالم",
    "á̂̃̄̅̆̇̈ stack",
    "한글", // Hangul jamo
    "x".repeat(300),
    "���",
    "tab\there",
  ];

  it("fits, or ends with one ellipsis after whole grapheme clusters, maximal, never splits a cluster or surrogate pair", () => {
    for (const text of texts) {
      for (const max of [0, 1, 6, 7, 8, 14, 15, 30, 63, 100, 5000]) {
        const out = ellipsize(width, "f", text, max);
        if (out === null) {
          const first = splitGraphemes(text)[0] ?? "";
          // either nothing fits or the text is empty/limit is not positive
          expect(
            text === "" || !(max > 0) || width("f", first + ELLIPSIS) > max,
            `${text} @ ${max}`,
          ).toBe(true);
          continue;
        }
        expect(width("f", out), `${text} @ ${max}`).toBeLessThanOrEqual(max);
        if (out === text) continue;
        expect(out.endsWith(ELLIPSIS)).toBe(true);
        const body = out.slice(0, -1);
        const clusters = splitGraphemes(text);
        const kept = splitGraphemes(body);
        expect(clusters.slice(0, kept.length).join(""), `${text} @ ${max}`).toBe(body);
        expect(kept.length).toBeGreaterThanOrEqual(1);
        // no lone surrogate
        expect(
          /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(out),
        ).toBe(false);
        // maximal: one more cluster would not fit
        const next = clusters.slice(0, kept.length + 1).join("") + ELLIPSIS;
        expect(width("f", next), `${text} @ ${max}: maximal`).toBeGreaterThan(max);
      }
    }
  });

  it("a 1 MiB text is ellipsized without blowing up", () => {
    const text = "é".repeat(1 << 20);
    const t0 = performance.now();
    const out = ellipsize((_f, s) => s.length * 7, "f", text, 120);
    expect(out?.endsWith(ELLIPSIS)).toBe(true);
    expect(performance.now() - t0).toBeLessThan(10_000);
  });

  it("title and second line thresholds are exactly 46x30 and 60x50", () => {
    const node = makeNode({ label: "a", displayLabel: "a" });
    const tile = (w: number, h: number): Tile => ({
      key: 1,
      x: 0,
      y: 0,
      w,
      h,
      value: 1,
      node,
      others: null,
    });
    const m: Measure = () => 1;
    const f = (w: number, h: number) => fitTile(tile(w, h), "size", m);
    expect(f(45.99, 30).title).toBeNull();
    expect(f(46, 29.99).title).toBeNull();
    expect(f(46, 30).title).not.toBeNull();
    expect(f(59.99, 50).second).toBeNull();
    expect(f(60, 49.99).second).toBeNull();
    expect(f(60, 50).second).not.toBeNull();
    expect(f(46, 30).second).toBeNull();
  });

  it("an empty label shows its placeholder, never a blank; the others tile shows its group count", () => {
    const empty = makeNode({ label: "", displayLabel: "", axis: "sender" });
    const tile: Tile = { key: 0, x: 0, y: 0, w: 300, h: 100, value: 1, node: empty, others: null };
    expect(fitTile(tile, "size", () => 1).title).toBe(fr["node.unknown.sender"]);
    const others: Tile = {
      key: "others",
      x: 0,
      y: 0,
      w: 300,
      h: 100,
      value: 1,
      node: null,
      others: { groups: 1, count: 1, bytes: 1, unread: 0 },
    };
    expect(fitTile(others, "size", () => 1).title).toBe("Autres (1 groupe)");
    expect(
      fitTile({ ...others, others: { groups: 0, count: 1, bytes: 1, unread: 0 } }, "size", () => 1)
        .title,
    ).toBe("Autres (0 groupe)");
    expect(
      fitTile({ ...others, others: { groups: 12, count: 1, bytes: 1, unread: 0 } }, "size", () => 1)
        .title,
    ).toBe("Autres (12 groupes)");
  });
});

describe("keyboard navigation", () => {
  it("every arrow from every tile gives a tile that exists, strictly ahead, or stays", () => {
    const tiles = layoutTreemap(makeNodes(40), null, "size", 762, 731);
    for (const tile of tiles) {
      for (const dir of ["left", "right", "up", "down"] as const) {
        const k = moveSelection(tiles, tile.key, dir);
        const target = tiles.find((x) => x.key === k);
        expect(target, `${tile.key} ${dir}`).toBeDefined();
        if (target && target.key !== tile.key) {
          const dx = target.x + target.w / 2 - (tile.x + tile.w / 2);
          const dy = target.y + target.h / 2 - (tile.y + tile.h / 2);
          const ahead = { left: -dx, right: dx, up: -dy, down: dy }[dir];
          expect(ahead).toBeGreaterThan(0);
        }
      }
    }
    expect(moveSelection(tiles, 99999, "left")).toBe(tiles[0]?.key);
    expect(moveSelection([], 1, "left")).toBeNull();
    expect(moveSelection(tiles, null, "down")).toBe(tiles[0]?.key);
  });

  it("from the left column right/left cycles consistently (a right move can be undone by a left move in a 2x2 grid)", () => {
    const mk = (key: number, x: number, y: number): Tile => ({
      key,
      x,
      y,
      w: 10,
      h: 10,
      value: 1,
      node: null,
      others: null,
    });
    const grid = [mk(1, 0, 0), mk(2, 20, 0), mk(3, 0, 20), mk(4, 20, 20)];
    expect(moveSelection(grid, 1, "right")).toBe(2);
    expect(moveSelection(grid, 2, "left")).toBe(1);
    expect(moveSelection(grid, 1, "down")).toBe(3);
    expect(moveSelection(grid, 4, "up")).toBe(2);
    expect(moveSelection(grid, 4, "right")).toBe(4);
  });
});

describe("French formats", () => {
  const NBSP = " ";
  it("the size table of spec section 10", () => {
    const table: [number, string][] = [
      [0, `0${NBSP}o`],
      [1, `1${NBSP}o`],
      [999, `999${NBSP}o`],
      [1000, `1${NBSP}ko`],
      [812_000, `812${NBSP}ko`],
      [999_499, `999${NBSP}ko`],
      [999_500, `1,0${NBSP}Mo`],
      [57_000_000, `57${NBSP}Mo`],
      [952_000_000, `952${NBSP}Mo`],
      [9_940_000, `9,9${NBSP}Mo`],
      [1_400_000_000, `1,4${NBSP}Go`],
      [16_200_000_000, `16,2${NBSP}Go`],
      [99_000_000_000, `99,0${NBSP}Go`],
      [100_000_000_000, `100${NBSP}Go`],
      [999_000_000_000, `999${NBSP}Go`],
      [1_000_000_000_000, `1,0${NBSP}To`],
    ];
    for (const [n, expected] of table) expect(formatBytes(n), String(n)).toBe(expected);
  });

  it("hostile numbers do not produce NaN, a negative or an unbounded string", () => {
    for (const n of [NaN, -1, -Infinity, Infinity, Number.MAX_VALUE, 2 ** 53, 1e300]) {
      const s = formatBytes(n);
      expect(s).not.toMatch(/NaN|Infinity|undefined|-/);
      expect(s.length).toBeLessThan(400);
    }
    expect(formatInt(NaN)).toBe("0");
    expect(formatPercent(NaN)).toBe("0,0 %".replace(" ", formatPercent(0).charAt(3)));
    expect(ratio(1, 0)).toBe(0);
    expect(ratio(5, 2)).toBe(1);
    expect(ratio(-1, 2)).toBe(0);
  });

  it("random sizes: shape, never 1000 before the last unit, rounded value is monotone", () => {
    const rand = rng(2024);
    const shape = /^\d{1,3}(?: \d{3})*(?:,\d)? (?:o|ko|Mo|Go|To)$/;
    let prev = -1;
    const samples = Array.from({ length: 4000 }, () => Math.floor(10 ** (rand() * 13))).sort(
      (a, b) => a - b,
    );
    for (const n of samples) {
      const s = formatBytes(n);
      expect(s, String(n)).toMatch(shape);
      const sc = scaleBytes(n);
      if (sc.unit < 4) expect(Number(sc.value.toFixed(sc.decimals)), String(n)).toBeLessThan(1000);
      const approx =
        Number(s.split(NBSP)[0]?.replace(/ /g, "").replace(",", ".")) * 1000 ** sc.unit;
      expect(approx, `${n}: ${s} after ${prev}`).toBeGreaterThanOrEqual(prev - 1);
      prev = approx;
    }
  });

  it("percent and integers use the French separators", () => {
    expect(formatPercent(0.059)).toMatch(/^5,9\s%$/);
    expect(formatPercent(1)).toMatch(/^100,0\s%$/);
    expect(formatInt(3733)).toBe("3 733");
    expect(formatInt(1_234_567)).toBe("1 234 567");
    expect(formatInt(-1500)).toMatch(/^[-−]1 500$/);
  });

  it("dates: the example of the spec, month names, both ends of the day range and the sentinels", () => {
    const day = (y: number, m: number, d: number) => Math.round(Date.UTC(y, m - 1, d) / 86_400_000);
    expect(formatDay(day(2026, 11, 16))).toBe("16 nov. 2026");
    const months = [
      "janv.",
      "févr.",
      "mars",
      "avr.",
      "mai",
      "juin",
      "juil.",
      "août",
      "sept.",
      "oct.",
      "nov.",
      "déc.",
    ];
    months.forEach((name, i) => expect(formatDay(day(2020, i + 1, 1))).toBe(`1 ${name} 2020`));
    expect(formatDay(1)).toBe("2 janv. 1970");
    expect(formatDay(65_535)).toBe("6 juin 2149");
    expect(formatDay(0)).toBe("–");
    expect(formatDay(4_294_967_295)).toBe("–");
    expect(formatDay(NaN)).toBe("–");
    expect(formatDay(-3)).toBe("–");
    // a leap day and the year boundaries (UTC: no local time zone shift)
    expect(formatDay(day(2024, 2, 29))).toBe("29 févr. 2024");
    expect(formatDay(day(2020, 12, 31))).toBe("31 déc. 2020");
    expect(formatDay(day(2021, 1, 1))).toBe("1 janv. 2021");
    for (let d = 1; d <= 65_535; d += 997) expect(formatDay(d)).toMatch(/^\d{1,2} \S+ \d{4}$/);
    expect(formatPeriod(2011, 2026)).toBe("2011 → 2026");
    expect(formatPeriod(0, 2026)).toBe("–");
  });
});

describe("locale file", () => {
  const entries = Object.entries(fr) as [LocaleKey, string][];

  it("French typography: no straight apostrophe, no plain space before : ; ? ! or inside the guillemets", () => {
    for (const [key, value] of entries) {
      expect(value, key).not.toContain("'");
      expect(value, `${key}: plain space before punctuation`).not.toMatch(/ [:;?!]/);
      expect(value, `${key}: guillemets`).not.toMatch(/« | »/);
      expect(value, key).not.toMatch(/\s{2,}/);
      expect(value, key).not.toMatch(/^\s|\s$/);
    }
  });

  it("every `.one` has its `.other` with the same placeholders, and singular vs plural really differ for 1 and 2", () => {
    for (const [key, value] of entries) {
      if (!key.endsWith(".one")) continue;
      const other = fr[`${key.slice(0, -4)}.other` as LocaleKey];
      expect(other, key).toBeDefined();
      const names = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
      expect(names(other)).toEqual(names(value));
    }
    expect(tp("unit.messages", 0)).toBe("0 message");
    expect(tp("unit.messages", 1)).toBe("1 message");
    expect(tp("unit.messages", 2)).toBe("2 messages");
    expect(tp("unit.messages", 1234)).toBe("1 234 messages");
  });

  it("t() leaves an unknown placeholder visible rather than crashing and never evaluates parameters as code", () => {
    expect(t("common.comingSoonStep", { step: 7 })).toBe("Disponible à l’étape 7");
    expect(t("common.comingSoonStep", { step: "$&{step}" })).toContain("$&{step}");
    expect(t("level.emptySearch", { query: "{query} $1 $&" })).toContain("{query} $1 $&");
    expect(t("error.timeout", { secs: 0 })).toContain(" 0 s");
  });

  it("only error.corrupt says the database is damaged (error.timeout names damage only to deny it, as spec 5.2 words it)", () => {
    for (const [key, value] of entries) {
      if (key === "error.corrupt") continue;
      // Spec 06 section 12.3 words the structure of one message as "illisible"; it says nothing of the database.
      if (key.startsWith("scan.attachments.unreadable.")) continue;
      if (key === "error.timeout") {
        expect(value).toMatch(/Ce n’est pas le signe d’une base endommagée/);
        continue;
      }
      expect(value, key).not.toMatch(/endommag|corrompu|illisible/);
    }
  });
});
