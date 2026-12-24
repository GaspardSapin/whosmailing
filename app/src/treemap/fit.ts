// Label fitting (spec 02-ui section 9.2): which text goes on a tile and how it is shortened. Pure: the text
// width comes from an injected `Measure`, so tests need no canvas.
import type { Surface } from "@/backend/types";
import { nodeTitle, surfaceText } from "@/format/text";
import { tp } from "@/locale";
import type { Tile } from "./layout";

/** Canvas fonts of the tile texts (bundled faces, spec section 7). */
export const TITLE_FONT = '500 13px "Inter Variable"';
export const SECOND_FONT = '11px "JetBrains Mono"';

/** Distance between the tile edge and the text, on the left and on the right. */
export const LABEL_PAD_X = 11;
/** The title is drawn when the tile is at least this big. */
export const TITLE_MIN_W = 46;
export const TITLE_MIN_H = 30;
/** The second line (the surface figure) is drawn when the tile is at least this big. */
export const SECOND_MIN_W = 60;
export const SECOND_MIN_H = 50;

export const ELLIPSIS = String.fromCharCode(0x2026);

/** Width in CSS px of `text` set in `font`. */
export type Measure = (font: string, text: string) => number;

/** A `Measure` that remembers its answers (cache key = font + text). */
export interface MeasureCache {
  measure: Measure;
  /** Forgets every answer: call when fonts finish loading, the earlier widths were for a fallback face. */
  clear(): void;
  size(): number;
}

/** Entries kept at most; the cache is emptied when it is reached (bounds memory on hostile data). */
export const MEASURE_CACHE_LIMIT = 20_000;

export function createMeasureCache(raw: Measure): MeasureCache {
  const cache = new Map<string, number>();
  return {
    measure: (font, text) => {
      const key = `${font}\u0000${text}`;
      const hit = cache.get(key);
      if (hit !== undefined) return hit;
      const width = raw(font, text);
      if (cache.size >= MEASURE_CACHE_LIMIT) cache.clear();
      cache.set(key, width);
      return width;
    },
    clear: () => cache.clear(),
    size: () => cache.size,
  };
}

let segmenter: Intl.Segmenter | null | undefined;

/** Splits into extended grapheme clusters (`Intl.Segmenter`); code points when the API is missing. */
export function splitGraphemes(text: string): string[] {
  if (segmenter === undefined) {
    segmenter =
      typeof Intl !== "undefined" && typeof Intl.Segmenter === "function"
        ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
        : null;
  }
  if (segmenter === null) return Array.from(text);
  const out: string[] = [];
  for (const part of segmenter.segment(text)) out.push(part.segment);
  return out;
}

/**
 * `text` if it fits in `maxWidth`; otherwise the longest run of whole grapheme clusters followed by an ellipsis
 * that fits (binary search); `null` when not even one cluster plus the ellipsis fits.
 */
export function ellipsize(
  measure: Measure,
  font: string,
  text: string,
  maxWidth: number,
): string | null {
  if (text === "" || !(maxWidth > 0)) return null;
  if (measure(font, text) <= maxWidth) return text;
  const clusters = splitGraphemes(text);
  const prefix = (n: number): string => clusters.slice(0, n).join("") + ELLIPSIS;
  // Largest n in [0, len - 1] with prefix(n) fitting; the full text did not fit, so n = len cannot.
  let lo = 0;
  let hi = clusters.length - 1;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (measure(font, prefix(mid)) <= maxWidth) lo = mid;
    else hi = mid - 1;
  }
  return lo >= 1 ? prefix(lo) : null;
}

/** The texts of one tile, already shortened; `null` = not drawn. */
export interface TileLabels {
  title: string | null;
  second: string | null;
}

export const NO_LABELS: TileLabels = { title: null, second: null };

/** The full (unshortened) title of a tile: the node's title or placeholder, or the `others` group count. */
export function tileTitle(tile: Tile): string {
  if (tile.node !== null) return nodeTitle(tile.node);
  return tp("level.othersGroups", tile.others?.groups ?? 0);
}

/** The full second line of a tile: the surface figure. */
export function tileSecond(tile: Tile, surface: Surface): string {
  const item = tile.node ?? tile.others;
  return item === null ? "" : surfaceText(item, surface);
}

export function fitTile(tile: Tile, surface: Surface, measure: Measure): TileLabels {
  const box = tile.w - 2 * LABEL_PAD_X;
  const showTitle = tile.w >= TITLE_MIN_W && tile.h >= TITLE_MIN_H;
  const showSecond = tile.w >= SECOND_MIN_W && tile.h >= SECOND_MIN_H;
  return {
    title: showTitle ? ellipsize(measure, TITLE_FONT, tileTitle(tile), box) : null,
    second: showSecond ? ellipsize(measure, SECOND_FONT, tileSecond(tile, surface), box) : null,
  };
}

/** `fitTile` for every tile, in the same order. */
export function computeLabels(
  tiles: readonly Tile[],
  surface: Surface,
  measure: Measure,
): TileLabels[] {
  return tiles.map((tile) => fitTile(tile, surface, measure));
}
