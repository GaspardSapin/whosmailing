// Hit-testing (spec 02-ui section 9.2): a linear scan over the tiles (at most 201).
import type { Tile } from "./layout";

/** Each tile rectangle is grown by this many px on every side, so the 2 px gaps have no dead zone. */
export const HIT_GROW = 1;

/**
 * The tile under (`x`, `y`) in the coordinates of the layout, or `null`. The grown rectangles are half open
 * (`[x - 1, x + w + 1)`), so two neighbours share no point; the scan stops at the first match, so at most one
 * tile is ever returned.
 */
export function hitTest(tiles: readonly Tile[], x: number, y: number): Tile | null {
  for (const tile of tiles) {
    if (
      x >= tile.x - HIT_GROW &&
      x < tile.x + tile.w + HIT_GROW &&
      y >= tile.y - HIT_GROW &&
      y < tile.y + tile.h + HIT_GROW
    ) {
      return tile;
    }
  }
  return null;
}
