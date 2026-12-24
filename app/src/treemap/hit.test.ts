import { describe, expect, it } from "vitest";
import { makeNodes } from "@/test/fixtures";
import { HIT_GROW, hitTest } from "./hit";
import { layoutTreemap, type Tile } from "./layout";

/** mulberry32: a small seeded PRNG so the test is repeatable. */
function prng(seed: number): () => number {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const W = 762;
const H = 731;
const tiles = layoutTreemap(
  makeNodes(120),
  { groups: 10, count: 10, bytes: 400_000, unread: 0 },
  "size",
  W,
  H,
);

function matches(t: Tile, x: number, y: number): boolean {
  return (
    x >= t.x - HIT_GROW &&
    x < t.x + t.w + HIT_GROW &&
    y >= t.y - HIT_GROW &&
    y < t.y + t.h + HIT_GROW
  );
}

describe("hitTest", () => {
  it("returns exactly one tile for every random point inside the area (no dead zone in the gaps)", () => {
    const rnd = prng(42);
    for (let i = 0; i < 20_000; i++) {
      const x = rnd() * W;
      const y = rnd() * H;
      const hit = hitTest(tiles, x, y);
      expect(hit).not.toBeNull();
      // exactly one grown rectangle holds the point (the rectangles are half open and disjoint)
      expect(tiles.filter((t) => matches(t, x, y)).length).toBeLessThanOrEqual(1);
    }
  });

  it("finds a tile for points in the middle of the gaps", () => {
    for (const t of tiles.slice(0, 40)) {
      // the gap to the right of the tile, if any tile continues there
      const gx = t.x + t.w + 1;
      const gy = t.y + t.h / 2;
      if (gx >= W) continue;
      expect(hitTest(tiles, gx, gy)).not.toBeNull();
    }
  });

  it("returns null outside the grown area", () => {
    expect(hitTest(tiles, -2, 10)).toBeNull();
    expect(hitTest(tiles, 10, -2)).toBeNull();
    expect(hitTest(tiles, W + 2, 10)).toBeNull();
    expect(hitTest(tiles, 10, H + 2)).toBeNull();
    expect(hitTest([], 5, 5)).toBeNull();
  });

  it("returns the tile whose rectangle holds the point", () => {
    for (const t of tiles.slice(0, 30)) {
      const hit = hitTest(tiles, t.x + t.w / 2, t.y + t.h / 2);
      expect(hit?.key).toBe(t.key);
    }
  });

  it("splits a gap between its two neighbours at the middle", () => {
    const a: Tile = { key: 1, x: 0, y: 0, w: 10, h: 10, value: 1, node: null, others: null };
    const b: Tile = { key: 2, x: 12, y: 0, w: 10, h: 10, value: 1, node: null, others: null };
    expect(hitTest([a, b], 10.9, 5)?.key).toBe(1);
    expect(hitTest([a, b], 11, 5)?.key).toBe(2);
    expect(hitTest([a, b], 11.9, 5)?.key).toBe(2);
  });
});
