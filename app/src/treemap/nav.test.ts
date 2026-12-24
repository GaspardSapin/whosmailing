import { describe, expect, it } from "vitest";
import type { Tile } from "./layout";
import { keySelection, moveSelection, selectionKey } from "./nav";

function tile(key: number | "others", x: number, y: number, w: number, h: number): Tile {
  return { key, x, y, w, h, value: w * h, node: null, others: null };
}

// +-----+-----+-----+
// |  1  |  2  |  3  |
// +-----+-----+-----+
// |     4     |  5  |
// +-----------+-----+
const grid: Tile[] = [
  tile(1, 0, 0, 100, 100),
  tile(2, 102, 0, 100, 100),
  tile(3, 204, 0, 100, 100),
  tile(4, 0, 102, 202, 100),
  tile("others", 204, 102, 100, 100),
];

describe("moveSelection", () => {
  it("moves to the nearest center in each direction", () => {
    expect(moveSelection(grid, 1, "right")).toBe(2);
    expect(moveSelection(grid, 2, "right")).toBe(3);
    expect(moveSelection(grid, 2, "left")).toBe(1);
    expect(moveSelection(grid, 1, "down")).toBe(4);
    expect(moveSelection(grid, 3, "down")).toBe("others");
    expect(moveSelection(grid, "others", "up")).toBe(3);
    expect(moveSelection(grid, "others", "left")).toBe(4);
  });

  it("prefers the tile straight ahead over one that is only nearer on the main axis", () => {
    const tiles = [tile(1, 0, 0, 100, 100), tile(2, 110, 300, 100, 100), tile(3, 160, 0, 100, 100)];
    expect(moveSelection(tiles, 1, "right")).toBe(3);
  });

  it("keeps the current key when nothing lies in that direction", () => {
    expect(moveSelection(grid, 1, "left")).toBe(1);
    expect(moveSelection(grid, 1, "up")).toBe(1);
    expect(moveSelection(grid, "others", "right")).toBe("others");
  });

  it("picks the first tile when nothing (or an unknown key) is selected", () => {
    expect(moveSelection(grid, null, "down")).toBe(1);
    expect(moveSelection(grid, 77, "left")).toBe(1);
  });

  it("returns null without tiles", () => {
    expect(moveSelection([], null, "up")).toBeNull();
  });

  it("is deterministic on ties (earlier tile wins)", () => {
    const tiles = [
      tile(1, 0, 100, 100, 100),
      tile(2, 200, 0, 100, 100),
      tile(3, 200, 200, 100, 100),
    ];
    expect(moveSelection(tiles, 1, "right")).toBe(2);
  });
});

describe("selection mapping", () => {
  it("maps selections to keys and back", () => {
    expect(selectionKey(null)).toBeNull();
    expect(selectionKey({ kind: "others" })).toBe("others");
    expect(selectionKey({ kind: "node", key: 7 })).toBe(7);
    expect(keySelection("others")).toEqual({ kind: "others" });
    expect(keySelection(7)).toEqual({ kind: "node", key: 7 });
  });
});
