// Drawing (spec 02-ui sections 6, 9.2): `buildDisplayList` turns tiles plus view state into a flat list of
// drawing operations (what unit tests inspect, no canvas needed); `paint` executes the list on a 2D context.
import type { Palette } from "@/backend/types";
import type { HoverKey } from "@/state/stores/hover";
import type { Selection } from "@/state/stores/view";
import { SECOND_FONT, TITLE_FONT, type TileLabels } from "./fit";
import type { Tile } from "./layout";
import { selectionKey } from "./nav";

export const TILE_RADIUS = 6;
export const RING_WIDTH = 2;
/** Selected ring color: the tile color mixed with white by this share. */
export const RING_WHITE_MIX = 0.45;
export const HOVER_ALPHA = 0.12;
export const HATCH_ALPHA = 0.1;
export const HATCH_PITCH = 8;
export const WARN_COLOR = "#e69750";
export const WARN_MARK_SIZE = 6;
/** A tile smaller than this (either side) gets no warning mark. */
export const WARN_MIN_SIDE = 12;
export const TITLE_BASELINE_Y = 13;
export const SECOND_BASELINE_Y = 29;
export const LABEL_X = 11;

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** A rounded-rectangle clip, applied to the hatch and the warning mark. */
export interface RoundRect extends Rect {
  radius: number;
}

export type DrawOp =
  | ({ kind: "fill"; color: string; alpha: number; radius: number } & Rect)
  | ({ kind: "ring"; color: string; width: number; radius: number } & Rect)
  | ({ kind: "hatch"; color: string; alpha: number; pitch: number; clip: RoundRect } & Rect)
  | { kind: "corner"; color: string; size: number; clip: RoundRect }
  | {
      kind: "text";
      text: string;
      font: string;
      color: string;
      alpha: number;
      x: number;
      y: number;
    };

export interface DisplayList {
  /** Size of the area in CSS px (what `paint` clears). */
  width: number;
  height: number;
  ops: DrawOp[];
}

export interface DrawInput {
  tiles: readonly Tile[];
  /** Fitted texts, one per tile, in the same order (`fit.computeLabels`). */
  labels: readonly TileLabels[];
  palette: Palette;
  selected: Selection;
  hoverKey: HoverKey | null;
  width: number;
  height: number;
  /** Device pixel ratio: rectangle edges are snapped to device pixels. */
  dpr: number;
}

const HEX = /^#[0-9a-fA-F]{6}$/;

/** `color` when it is `#rrggbb`, else `fallback` (colors come from the backend). */
export function safeColor(color: string, fallback: string): string {
  return HEX.test(color) ? color.toLowerCase() : fallback;
}

/** `color` (`#rrggbb`) mixed with white: `share` 0 is the color, 1 is white. */
export function mixWithWhite(color: string, share: number): string {
  const channel = (i: number): string => {
    const c = parseInt(color.slice(1 + 2 * i, 3 + 2 * i), 16);
    const v = Math.round(c + (255 - c) * share);
    return Math.min(255, Math.max(0, v)).toString(16).padStart(2, "0");
  };
  return `#${channel(0)}${channel(1)}${channel(2)}`;
}

/** `round(v * dpr) / dpr`: the nearest device pixel boundary. */
export function snap(v: number, dpr: number): number {
  return Math.round(v * dpr) / dpr;
}

/** The tile rectangle with both edges snapped to device pixels (width and height follow the edges). */
export function snapRect(tile: Rect, dpr: number): Rect {
  const x0 = snap(tile.x, dpr);
  const y0 = snap(tile.y, dpr);
  return { x: x0, y: y0, w: snap(tile.x + tile.w, dpr) - x0, h: snap(tile.y + tile.h, dpr) - y0 };
}

export function buildDisplayList(input: DrawInput): DisplayList {
  const { tiles, labels, palette, selected, hoverKey, dpr } = input;
  const ink = safeColor(palette.ink, "#101420");
  const others = safeColor(palette.others, "#a8adb7");
  const unknown = safeColor(palette.unknown, "#9298a3");
  const selKey = selectionKey(selected);
  const ops: DrawOp[] = [];

  tiles.forEach((tile, i) => {
    const r = snapRect(tile, dpr);
    if (!(r.w > 0) || !(r.h > 0)) return;
    const radius = Math.min(TILE_RADIUS, r.w / 2, r.h / 2);
    const clip: RoundRect = { ...r, radius };
    const color = tile.node === null ? others : safeColor(tile.node.color, unknown);

    ops.push({ kind: "fill", ...r, color, alpha: 1, radius });
    if (tile.node === null) {
      ops.push({ kind: "hatch", ...r, color: ink, alpha: HATCH_ALPHA, pitch: HATCH_PITCH, clip });
    }
    if (tile.node?.suspicious && r.w >= WARN_MIN_SIDE && r.h >= WARN_MIN_SIDE) {
      ops.push({ kind: "corner", color: WARN_COLOR, size: WARN_MARK_SIZE, clip });
    }
    const label = labels[i];
    if (label?.title != null) {
      ops.push({
        kind: "text",
        text: label.title,
        font: TITLE_FONT,
        color: ink,
        alpha: 1,
        x: r.x + LABEL_X,
        y: r.y + TITLE_BASELINE_Y,
      });
    }
    if (label?.second != null) {
      ops.push({
        kind: "text",
        text: label.second,
        font: SECOND_FONT,
        color: ink,
        alpha: palette.inkSecondaryAlpha,
        x: r.x + LABEL_X,
        y: r.y + SECOND_BASELINE_Y,
      });
    }
    if (hoverKey !== null && hoverKey === tile.key) {
      ops.push({ kind: "fill", ...r, color: "#ffffff", alpha: HOVER_ALPHA, radius });
    }
    if (selKey !== null && selKey === tile.key) {
      ops.push({
        kind: "ring",
        ...r,
        color: mixWithWhite(color, RING_WHITE_MIX),
        width: RING_WIDTH,
        radius,
      });
    }
  });

  return { width: input.width, height: input.height, ops };
}

function roundRectPath(ctx: CanvasRenderingContext2D, r: RoundRect): void {
  ctx.beginPath();
  const radius = Math.max(0, Math.min(r.radius, r.w / 2, r.h / 2));
  if (typeof ctx.roundRect === "function") ctx.roundRect(r.x, r.y, r.w, r.h, radius);
  else ctx.rect(r.x, r.y, r.w, r.h);
}

/** Executes a display list. Text is always `direction = "ltr"`, one `fillText` per run. */
export function paint(ctx: CanvasRenderingContext2D, list: DisplayList, dpr: number): void {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, list.width, list.height);
  ctx.direction = "ltr";
  ctx.textAlign = "left";
  ctx.textBaseline = "middle";
  for (const op of list.ops) {
    switch (op.kind) {
      case "fill":
        ctx.globalAlpha = op.alpha;
        ctx.fillStyle = op.color;
        roundRectPath(ctx, op);
        ctx.fill();
        break;
      case "ring": {
        const half = op.width / 2;
        ctx.globalAlpha = 1;
        ctx.strokeStyle = op.color;
        ctx.lineWidth = op.width;
        roundRectPath(ctx, {
          x: op.x + half,
          y: op.y + half,
          w: op.w - op.width,
          h: op.h - op.width,
          radius: op.radius - half,
        });
        ctx.stroke();
        break;
      }
      case "hatch": {
        ctx.save();
        roundRectPath(ctx, op.clip);
        ctx.clip();
        ctx.globalAlpha = op.alpha;
        ctx.strokeStyle = op.color;
        ctx.lineWidth = 1;
        ctx.beginPath();
        // Lines rising to the right: x - y is constant along a line, one line every `pitch` px.
        for (let k = -op.h; k <= op.w; k += op.pitch) {
          ctx.moveTo(op.x + k, op.y + op.h);
          ctx.lineTo(op.x + k + op.h, op.y);
        }
        ctx.stroke();
        ctx.restore();
        break;
      }
      case "corner": {
        ctx.save();
        roundRectPath(ctx, op.clip);
        ctx.clip();
        ctx.globalAlpha = 1;
        ctx.fillStyle = op.color;
        const right = op.clip.x + op.clip.w;
        const top = op.clip.y;
        ctx.beginPath();
        ctx.moveTo(right - op.size, top);
        ctx.lineTo(right, top);
        ctx.lineTo(right, top + op.size);
        ctx.closePath();
        ctx.fill();
        ctx.restore();
        break;
      }
      case "text":
        ctx.globalAlpha = op.alpha;
        ctx.fillStyle = op.color;
        ctx.font = op.font;
        ctx.fillText(op.text, op.x, op.y);
        break;
    }
  }
  ctx.globalAlpha = 1;
}
