// Keyboard navigation between tiles (spec 02-ui section 9.2): pure.
import type { Selection } from "@/state/stores/view";
import type { Tile, TileKey } from "./layout";

export type Direction = "left" | "right" | "up" | "down";

/** Weight of the sideways offset against the offset along the arrow: favours tiles straight ahead. */
const SIDEWAYS_WEIGHT = 2;
const EPSILON = 0.5;

/** The tile key a selection points at, or `null`. */
export function selectionKey(selection: Selection): TileKey | null {
  if (selection === null) return null;
  return selection.kind === "others" ? "others" : selection.key;
}

/** The selection for a tile key. */
export function keySelection(key: TileKey): Selection {
  return key === "others" ? { kind: "others" } : { kind: "node", key };
}

/**
 * The key of the tile whose center is nearest to the current tile's center in the arrow direction (only
 * centers strictly ahead count; the sideways offset weighs double). With no current tile (or one that is
 * not laid out) the first, largest tile is picked; when nothing lies in that direction the current key is
 * kept. Ties go to the earlier tile.
 */
export function moveSelection(
  tiles: readonly Tile[],
  currentKey: TileKey | null,
  direction: Direction,
): TileKey | null {
  const first = tiles[0];
  if (first === undefined) return null;
  const current = currentKey === null ? undefined : tiles.find((t) => t.key === currentKey);
  if (current === undefined) return first.key;

  const cx = current.x + current.w / 2;
  const cy = current.y + current.h / 2;
  let best: Tile | null = null;
  let bestScore = Infinity;
  for (const tile of tiles) {
    if (tile === current) continue;
    const dx = tile.x + tile.w / 2 - cx;
    const dy = tile.y + tile.h / 2 - cy;
    let ahead: number;
    let sideways: number;
    switch (direction) {
      case "left":
        ahead = -dx;
        sideways = Math.abs(dy);
        break;
      case "right":
        ahead = dx;
        sideways = Math.abs(dy);
        break;
      case "up":
        ahead = -dy;
        sideways = Math.abs(dx);
        break;
      case "down":
        ahead = dy;
        sideways = Math.abs(dx);
        break;
    }
    if (ahead <= EPSILON) continue;
    const score = ahead + SIDEWAYS_WEIGHT * sideways;
    if (score < bestScore) {
      bestScore = score;
      best = tile;
    }
  }
  return best === null ? current.key : best.key;
}
