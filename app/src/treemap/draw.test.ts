import { describe, expect, it } from "vitest";
import { PALETTE, makeNode } from "@/test/fixtures";
import {
  HATCH_ALPHA,
  HATCH_PITCH,
  HOVER_ALPHA,
  RING_WHITE_MIX,
  WARN_COLOR,
  buildDisplayList,
  mixWithWhite,
  paint,
  safeColor,
  snap,
  snapRect,
  type DisplayList,
  type DrawInput,
  type DrawOp,
} from "./draw";
import { SECOND_FONT, TITLE_FONT, type TileLabels } from "./fit";
import type { Tile } from "./layout";

const nodeA = makeNode({ key: 1, label: "apple.com", color: "#de7cb2" });
const nodeB = makeNode({ key: 2, label: "paypa1.com", color: "#7aa5f1", suspicious: true });
const bucket = { groups: 40, count: 10, bytes: 100, unread: 0 };

const tiles: Tile[] = [
  { key: 1, x: 0, y: 0, w: 300, h: 200, value: 10, node: nodeA, others: null },
  { key: 2, x: 302, y: 0, w: 200, h: 200, value: 5, node: nodeB, others: null },
  { key: "others", x: 0, y: 202, w: 502, h: 100, value: 1, node: null, others: bucket },
];
const labels: TileLabels[] = [
  { title: "apple.com", second: "952\u00a0Mo" },
  { title: "paypa1.com", second: null },
  { title: "Autres", second: null },
];

function input(over: Partial<DrawInput> = {}): DrawInput {
  return {
    tiles,
    labels,
    palette: PALETTE,
    selected: null,
    hoverKey: null,
    width: 502,
    height: 302,
    dpr: 1,
    ...over,
  };
}

function ops<K extends DrawOp["kind"]>(list: DisplayList, kind: K): Extract<DrawOp, { kind: K }>[] {
  return list.ops.filter((o): o is Extract<DrawOp, { kind: K }> => o.kind === kind);
}

describe("buildDisplayList", () => {
  it("fills each tile with its node color and the others tile with the palette color", () => {
    const fills = ops(buildDisplayList(input()), "fill");
    expect(fills.map((f) => f.color)).toEqual(["#de7cb2", "#7aa5f1", PALETTE.others]);
    expect(fills.every((f) => f.alpha === 1 && f.radius === 6)).toBe(true);
  });

  it("hatches only the others tile (ink at 10 %, 8 px pitch)", () => {
    const hatches = ops(buildDisplayList(input()), "hatch");
    expect(hatches).toHaveLength(1);
    expect(hatches[0]).toMatchObject({
      x: 0,
      y: 202,
      w: 502,
      h: 100,
      color: PALETTE.ink,
      alpha: HATCH_ALPHA,
      pitch: HATCH_PITCH,
    });
    expect(HATCH_ALPHA).toBe(0.1);
    expect(HATCH_PITCH).toBe(8);
  });

  it("marks suspicious nodes with a 6 px warning corner", () => {
    const corners = ops(buildDisplayList(input()), "corner");
    expect(corners).toHaveLength(1);
    expect(corners[0]).toMatchObject({ color: WARN_COLOR, size: 6 });
    expect(corners[0]?.clip).toMatchObject({ x: 302, y: 0, w: 200, h: 200 });
    expect(WARN_COLOR).toBe("#e69750");
  });

  it("draws a 2 px ring of the tile color mixed 45 % with white on the selected tile only", () => {
    const list = buildDisplayList(input({ selected: { kind: "node", key: 1 } }));
    const rings = ops(list, "ring");
    expect(rings).toHaveLength(1);
    expect(rings[0]).toMatchObject({ x: 0, y: 0, w: 300, h: 200, width: 2 });
    expect(rings[0]?.color).toBe(mixWithWhite("#de7cb2", RING_WHITE_MIX));
    expect(RING_WHITE_MIX).toBe(0.45);
    // the ring is the last op of its tile: it sits on top of the fill and the text
    const idx = list.ops.indexOf(rings[0] as DrawOp);
    expect(list.ops[idx - 1]?.kind).toBe("text");
  });

  it("rings the others tile when the selection is others, and nothing when it is null", () => {
    const r = ops(buildDisplayList(input({ selected: { kind: "others" } })), "ring");
    expect(r).toHaveLength(1);
    expect(r[0]).toMatchObject({ y: 202 });
    expect(r[0]?.color).toBe(mixWithWhite(PALETTE.others, 0.45));
    expect(ops(buildDisplayList(input()), "ring")).toHaveLength(0);
    expect(
      ops(buildDisplayList(input({ selected: { kind: "node", key: 99 } })), "ring"),
    ).toHaveLength(0);
  });

  it("overlays white at 12 % on the hovered tile", () => {
    const list = buildDisplayList(input({ hoverKey: 2 }));
    const overlays = ops(list, "fill").filter((f) => f.color === "#ffffff");
    expect(overlays).toHaveLength(1);
    expect(overlays[0]).toMatchObject({ x: 302, w: 200, alpha: HOVER_ALPHA });
    expect(HOVER_ALPHA).toBe(0.12);
    const others = buildDisplayList(input({ hoverKey: "others" }));
    expect(ops(others, "fill").filter((f) => f.color === "#ffffff")[0]).toMatchObject({ y: 202 });
  });

  it("takes the ink and the secondary alpha from the palette", () => {
    const palette = { ...PALETTE, ink: "#001122", inkSecondaryAlpha: 0.6 };
    const texts = ops(buildDisplayList(input({ palette })), "text");
    const title = texts.find((x) => x.font === TITLE_FONT);
    const second = texts.find((x) => x.font === SECOND_FONT);
    expect(title).toMatchObject({ text: "apple.com", color: "#001122", alpha: 1, x: 11, y: 13 });
    expect(second).toMatchObject({
      text: "952\u00a0Mo",
      color: "#001122",
      alpha: 0.6,
      x: 11,
      y: 29,
    });
    expect(texts).toHaveLength(4);
  });

  it("skips texts that were not fitted", () => {
    const none = buildDisplayList(
      input({
        labels: [
          { title: null, second: null },
          { title: null, second: null },
          { title: null, second: null },
        ],
      }),
    );
    expect(ops(none, "text")).toHaveLength(0);
  });

  it("snaps edges to device pixels (fractional dpr)", () => {
    const dpr = 1.25;
    const fractional: Tile[] = [
      { key: 1, x: 10.3, y: 20.7, w: 100.4, h: 50.2, value: 1, node: nodeA, others: null },
    ];
    const [fill] = ops(buildDisplayList(input({ tiles: fractional, labels: [], dpr })), "fill");
    for (const v of [
      fill?.x,
      fill?.y,
      (fill?.x ?? 0) + (fill?.w ?? 0),
      (fill?.y ?? 0) + (fill?.h ?? 0),
    ]) {
      expect(Math.abs((v ?? 0) * dpr - Math.round((v ?? 0) * dpr))).toBeLessThan(1e-9);
    }
    expect(snap(10.3, 1.25)).toBeCloseTo(10.4, 9);
    expect(snapRect({ x: 0.4, y: 0.4, w: 0.05, h: 10 }, 1).w).toBe(0);
  });

  it("drops tiles that snap to nothing and falls back on invalid colors", () => {
    const tiny: Tile[] = [
      { key: 1, x: 0.4, y: 0, w: 0.05, h: 10, value: 1, node: nodeA, others: null },
      {
        key: 2,
        x: 20,
        y: 0,
        w: 40,
        h: 40,
        value: 1,
        node: makeNode({ key: 2, color: "red" }),
        others: null,
      },
    ];
    const fills = ops(buildDisplayList(input({ tiles: tiny, labels: [] })), "fill");
    expect(fills).toHaveLength(1);
    expect(fills[0]?.color).toBe(PALETTE.unknown);
    expect(safeColor("#ABCDEF", "#000000")).toBe("#abcdef");
    expect(safeColor("url(x)", "#000000")).toBe("#000000");
  });

  it("mixes with white", () => {
    expect(mixWithWhite("#000000", 0.45)).toBe("#737373");
    expect(mixWithWhite("#ffffff", 0.45)).toBe("#ffffff");
    expect(mixWithWhite("#102030", 0)).toBe("#102030");
  });
});

describe("paint", () => {
  it("executes the list on a context: ltr text, one fillText per run, transform set", () => {
    const calls: string[] = [];
    const log =
      (name: string) =>
      (...args: unknown[]) => {
        calls.push(`${name}(${args.map(String).join(",")})`);
      };
    const ctx = {
      setTransform: log("setTransform"),
      clearRect: log("clearRect"),
      beginPath: log("beginPath"),
      roundRect: log("roundRect"),
      fill: log("fill"),
      stroke: log("stroke"),
      save: log("save"),
      restore: log("restore"),
      clip: log("clip"),
      moveTo: log("moveTo"),
      lineTo: log("lineTo"),
      closePath: log("closePath"),
      fillText: log("fillText"),
    } as unknown as CanvasRenderingContext2D;
    const list = buildDisplayList(input({ selected: { kind: "node", key: 1 }, dpr: 2 }));
    paint(ctx, list, 2);
    expect(ctx.direction).toBe("ltr");
    expect(calls[0]).toBe("setTransform(2,0,0,2,0,0)");
    expect(calls.filter((c) => c.startsWith("fillText"))).toHaveLength(ops(list, "text").length);
    expect(calls).toContain("fillText(apple.com,11,13)");
    expect(calls.filter((c) => c.startsWith("save"))).toHaveLength(
      calls.filter((c) => c.startsWith("restore")).length,
    );
    expect(ctx.globalAlpha).toBe(1);
  });
});
