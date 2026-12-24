import { describe, expect, it } from "vitest";
import { makeNode, makeNodes } from "@/test/fixtures";
import { TILE_GAP, layoutTreemap, type Tile } from "./layout";

const W = 762;
const H = 731;

/** The area a tile owns before the gap: the tile grown by half a gap on every side. */
function cellArea(t: Tile): number {
  return (t.w + TILE_GAP) * (t.h + TILE_GAP);
}

describe("layoutTreemap", () => {
  const nodes = makeNodes(60);

  it("gives every tile an area proportional to its value (cell area, within 1 %)", () => {
    const tiles = layoutTreemap(nodes, null, "size", W, H);
    expect(tiles).toHaveLength(60);
    const total = tiles.reduce((a, t) => a + t.value, 0);
    const whole = (W + TILE_GAP) * (H + TILE_GAP);
    for (const t of tiles) {
      const expected = (t.value / total) * whole;
      expect(Math.abs(cellArea(t) - expected) / expected).toBeLessThan(0.01);
    }
  });

  it("uses bytes on the size surface and count on the count surface", () => {
    const node = makeNode({ key: 5, bytes: 7000, count: 3 });
    expect(layoutTreemap([node], null, "size", 100, 100)[0]?.value).toBe(7000);
    expect(layoutTreemap([node], null, "count", 100, 100)[0]?.value).toBe(3);
  });

  it("keeps every tile inside the area and touching its edges, with 2 px gaps", () => {
    const tiles = layoutTreemap(nodes, null, "size", W, H);
    for (const t of tiles) {
      expect(t.x).toBeGreaterThanOrEqual(-1e-9);
      expect(t.y).toBeGreaterThanOrEqual(-1e-9);
      expect(t.x + t.w).toBeLessThanOrEqual(W + 1e-9);
      expect(t.y + t.h).toBeLessThanOrEqual(H + 1e-9);
    }
    expect(Math.min(...tiles.map((t) => t.x))).toBeCloseTo(0, 6);
    expect(Math.min(...tiles.map((t) => t.y))).toBeCloseTo(0, 6);
    expect(Math.max(...tiles.map((t) => t.x + t.w))).toBeCloseTo(W, 6);
    expect(Math.max(...tiles.map((t) => t.y + t.h))).toBeCloseTo(H, 6);
  });

  it("never overlaps, and neighbours are at least a gap apart", () => {
    const tiles = layoutTreemap(nodes, null, "size", W, H);
    for (let i = 0; i < tiles.length; i++) {
      for (let j = i + 1; j < tiles.length; j++) {
        const a = tiles[i] as Tile;
        const b = tiles[j] as Tile;
        const sepX = Math.max(a.x - (b.x + b.w), b.x - (a.x + a.w));
        const sepY = Math.max(a.y - (b.y + b.h), b.y - (a.y + a.h));
        expect(Math.max(sepX, sepY)).toBeGreaterThanOrEqual(TILE_GAP - 1e-6);
      }
    }
  });

  it("is deterministic", () => {
    const a = layoutTreemap(nodes, { groups: 3, count: 10, bytes: 9000, unread: 1 }, "size", W, H);
    const b = layoutTreemap(nodes, { groups: 3, count: 10, bytes: 9000, unread: 1 }, "size", W, H);
    expect(b).toEqual(a);
  });

  it("returns the named tiles from the largest value to the smallest", () => {
    const tiles = layoutTreemap(nodes, null, "size", W, H);
    const values = tiles.map((t) => t.value);
    expect(values).toEqual([...values].sort((a, b) => b - a));
  });

  it("lays the others bucket out last, with key 'others' and no node, even when it is the largest value", () => {
    const bucket = { groups: 40, count: 5, bytes: 20_000_000, unread: 0 };
    const tiles = layoutTreemap(makeNodes(4), bucket, "size", W, H);
    expect(tiles).toHaveLength(5);
    // bytes of makeNodes: 10_000_000, 9_960_000 ... so the 20 M bucket is the largest value, yet it comes last
    const last = tiles.at(-1);
    expect(last?.key).toBe("others");
    expect(last?.node).toBeNull();
    expect(last?.others).toBe(bucket);
    expect(tiles.slice(0, -1).map((t) => t.key)).toEqual([1, 2, 3, 4]);
    const small = { ...bucket, bytes: 1500 };
    expect(layoutTreemap(makeNodes(4), small, "size", W, H).at(-1)?.key).toBe("others");
  });

  describe("others on a realistic level (about 35 % of the area)", () => {
    // 200 named nodes with a Zipf-like decay and an others bucket worth 35 % of the total.
    const named = Array.from({ length: 200 }, (_, i) =>
      makeNode({
        key: i + 1,
        label: `d${i + 1}.com`,
        bytes: Math.round(1_000_000 / (i + 1) ** 0.8),
      }),
    );
    const namedTotal = named.reduce((a, n) => a + n.bytes, 0);
    const bucket = {
      groups: 4000,
      count: 9000,
      bytes: Math.round((namedTotal * 35) / 65),
      unread: 0,
    };
    const tiles = layoutTreemap(named, bucket, "size", W, H);
    const others = tiles.at(-1) as Tile;

    it("is placed after every named node", () => {
      expect(others.key).toBe("others");
      expect(tiles.filter((t) => t.key === "others")).toHaveLength(1);
      expect(tiles).toHaveLength(201);
    });

    it("sits at the bottom-right corner of the area", () => {
      expect(others.x + others.w).toBeCloseTo(W, 6);
      expect(others.y + others.h).toBeCloseTo(H, 6);
      // and no named tile lies entirely below or to the right of it
      for (const t of tiles.slice(0, -1)) {
        expect(t.x < others.x + others.w && t.y < others.y + others.h).toBe(true);
        expect(
          t.x + t.w <= others.x + others.w + 1e-6 && t.y + t.h <= others.y + others.h + 1e-6,
        ).toBe(true);
      }
    });

    it("keeps its area proportional to its value, and the named tiles theirs", () => {
      const total = tiles.reduce((a, t) => a + t.value, 0);
      const whole = (W + TILE_GAP) * (H + TILE_GAP);
      expect(others.value / total).toBeCloseTo(0.35, 2);
      for (const t of tiles) {
        const expected = (t.value / total) * whole;
        expect(Math.abs(cellArea(t) - expected) / expected).toBeLessThan(0.01);
      }
    });

    it("puts the largest named nodes at the top-left, in descending order", () => {
      const named3 = tiles.slice(0, 3);
      expect(named3.map((t) => t.key)).toEqual([1, 2, 3]);
      expect(named3[0]?.x).toBeCloseTo(0, 6);
      expect(named3[0]?.y).toBeCloseTo(0, 6);
      for (let i = 1; i < tiles.length - 1; i += 1) {
        expect((tiles[i] as Tile).value).toBeLessThanOrEqual((tiles[i - 1] as Tile).value);
      }
    });

    it("stays a usable shape (not a sliver)", () => {
      const aspect = Math.max(others.w / others.h, others.h / others.w);
      expect(aspect).toBeLessThan(8);
    });
  });

  it("drops zero values (nodes and others)", () => {
    const zero = makeNode({ key: 99, bytes: 0, count: 0 });
    const tiles = layoutTreemap(
      [makeNode({ key: 1 }), zero],
      { groups: 1, count: 0, bytes: 0, unread: 0 },
      "size",
      W,
      H,
    );
    expect(tiles.map((t) => t.key)).toEqual([1]);
    expect(layoutTreemap([zero], null, "size", W, H)).toEqual([]);
  });

  it("handles empty input and degenerate sizes", () => {
    expect(layoutTreemap([], null, "size", W, H)).toEqual([]);
    expect(layoutTreemap(nodes, null, "size", 0, H)).toEqual([]);
    expect(layoutTreemap(nodes, null, "size", W, -5)).toEqual([]);
    expect(layoutTreemap(nodes, null, "size", Number.NaN, H)).toEqual([]);
  });

  it("lets a single tile fill the whole area", () => {
    const [tile] = layoutTreemap([makeNode()], null, "size", 300, 200);
    expect(tile).toMatchObject({ x: 0, y: 0, w: 300, h: 200 });
  });

  it("lays out 201 tiles (200 nodes + others) quickly", () => {
    const bucket = { groups: 500, count: 1000, bytes: 5_000_000, unread: 0 };
    const big = makeNodes(200);
    layoutTreemap(big, bucket, "size", W, H); // warm up
    const t0 = performance.now();
    const tiles = layoutTreemap(big, bucket, "size", W, H);
    const ms = performance.now() - t0;
    expect(tiles).toHaveLength(201);
    // Target is 2 ms; the bound is loose on purpose (shared CI machines).
    expect(ms).toBeLessThan(250);
  });
});
