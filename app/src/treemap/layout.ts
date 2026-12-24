// Treemap layout (spec 02-ui section 9.2): pure, no DOM. d3-hierarchy squarified treemap over the nodes of a
// level plus the `others` bucket as one more tile.
//
// Gap choice: `paddingInner(2)` of d3 already does what the mock-up needs. d3 lays the children out in a
// rectangle grown by `padding / 2` (1 px) on every side and then insets each child by 1 px, so two neighbours
// are exactly 2 px apart and the outermost tiles touch the bounds of the area (no outer margin). The tiles
// below are those rectangles untouched; the "cell" of a tile (the area it owns before the gap) is the tile
// grown by 1 px on every side, and cell areas are exactly proportional to the values.
import { hierarchy, treemap, treemapSquarify } from "d3-hierarchy";
import type { NodeView, OthersBucket, Surface } from "@/backend/types";

/** Gap between two neighbouring tiles, in CSS px. */
export const TILE_GAP = 2;

export type TileKey = number | "others";

export interface Tile {
  /** The node key, or `"others"` for the aggregate tile. */
  key: TileKey;
  /** Rectangle in CSS px, relative to the top-left corner of the area. */
  x: number;
  y: number;
  w: number;
  h: number;
  /** The figure the layout used (bytes on the `size` surface, count on the `count` surface). */
  value: number;
  /** The node, or `null` for the `others` tile. */
  node: NodeView | null;
  /** The bucket for the `others` tile, `null` for a node tile. */
  others: OthersBucket | null;
}

/** Value of a node or bucket on a surface. */
export function surfaceValue(item: { count: number; bytes: number }, surface: Surface): number {
  return surface === "size" ? item.bytes : item.count;
}

interface Datum {
  value: number;
  node: NodeView | null;
  others: OthersBucket | null;
  children?: Datum[];
}

/**
 * Lays `nodes` (and `others`, if any) out in a `width` x `height` area. Zero (or non-finite) values are
 * dropped; an empty or degenerate input gives `[]`. Deterministic: ties keep their input order.
 * The named tiles come back from largest to smallest value, then the `others` tile LAST: it keeps its
 * proportional area but is laid out after every named node, so it fills the bottom-right and the named nodes
 * take the top-left in descending order (squarify gives the last item the far corner of the area).
 */
export function layoutTreemap(
  nodes: readonly NodeView[],
  others: OthersBucket | null,
  surface: Surface,
  width: number,
  height: number,
): Tile[] {
  if (!(width > 0) || !(height > 0)) return [];

  const children: Datum[] = [];
  for (const node of nodes) {
    const value = surfaceValue(node, surface);
    if (value > 0 && Number.isFinite(value)) children.push({ value, node, others: null });
  }
  if (others !== null) {
    const value = surfaceValue(others, surface);
    if (value > 0 && Number.isFinite(value)) children.push({ value, node: null, others });
  }
  if (children.length === 0) return [];

  const root = hierarchy<Datum>({ value: 0, node: null, others: null, children })
    .sum((d) => (d.children ? 0 : d.value))
    // The aggregate goes last whatever its value; named nodes are sorted by descending value.
    .sort(
      (a, b) =>
        Number(a.data.others !== null) - Number(b.data.others !== null) ||
        (b.value ?? 0) - (a.value ?? 0),
    );

  const laidOut = treemap<Datum>()
    .size([width, height])
    .tile(treemapSquarify)
    .paddingInner(TILE_GAP)
    .round(false)(root);

  const tiles: Tile[] = [];
  for (const leaf of laidOut.leaves()) {
    const { node, others: bucket, value } = leaf.data;
    tiles.push({
      key: node !== null ? node.key : "others",
      x: leaf.x0,
      y: leaf.y0,
      w: leaf.x1 - leaf.x0,
      h: leaf.y1 - leaf.y0,
      value,
      node,
      others: bucket,
    });
  }
  return tiles;
}
