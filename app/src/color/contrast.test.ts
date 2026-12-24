// WCAG contrast of the tile ink on every palette color (spec 02-ui section 6): 4.5:1 for the title ink and for
// the 85 % secondary ink, on all 13 backgrounds. The palette comes from `BackendInfo.palette` (here the mock's).
import { describe, expect, it } from "vitest";
import { createMockBackend } from "@/backend/mock";
import type { Palette } from "@/backend/types";
import { PALETTE } from "@/test/fixtures";

function channel(v: number): number {
  const c = v / 255;
  return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

function rgb(hex: string): [number, number, number] {
  const n = Number.parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function luminance(c: [number, number, number]): number {
  return 0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2]);
}

export function contrast(a: [number, number, number], b: [number, number, number]): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

function blend(
  fg: [number, number, number],
  bg: [number, number, number],
  alpha: number,
): [number, number, number] {
  return [0, 1, 2].map((i) => Math.round(fg[i]! * alpha + bg[i]! * (1 - alpha))) as [
    number,
    number,
    number,
  ];
}

function check(palette: Palette): void {
  const backgrounds = [...palette.colors, palette.others, palette.unknown];
  expect(backgrounds).toHaveLength(13);
  const ink = rgb(palette.ink);
  for (const hex of backgrounds) {
    const bg = rgb(hex);
    expect(contrast(ink, bg), `ink on ${hex}`).toBeGreaterThanOrEqual(4.5);
    expect(
      contrast(blend(ink, bg, palette.inkSecondaryAlpha), bg),
      `85% ink on ${hex}`,
    ).toBeGreaterThanOrEqual(4.5);
  }
}

describe("tile ink contrast", () => {
  it("holds on the palette the mock backend sends", async () => {
    const backend = await createMockBackend({ latencyMs: 0, empty: true });
    check((await backend.init({ source: "auto", demoCount: null, demoSeed: null })).palette);
  });

  it("holds on the fixture palette (spec 6 values)", () => {
    check(PALETTE);
  });

  it("matches the contrast figures of the spec for a few entries", () => {
    expect(contrast(rgb("#101420"), rgb("#7aa5f1"))).toBeCloseTo(7.42, 1);
    expect(contrast(rgb("#101420"), rgb("#75d0c0"))).toBeCloseTo(10.1, 1);
    expect(contrast(rgb("#101420"), rgb("#9298a3"))).toBeCloseTo(6.34, 1);
  });
});
