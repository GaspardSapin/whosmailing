import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { backendStore } from "@/state/stores/backend";
import { hoverStore } from "@/state/stores/hover";
import { levelStore } from "@/state/stores/level";
import { viewStore } from "@/state/stores/view";
import { PALETTE, makeInfo, makeLevel, makeNode, makeNodes } from "@/test/fixtures";
import { TreemapView, getCurrentTiles } from "./TreemapView";

let resizeCallback: ResizeObserverCallback | null = null;

beforeEach(() => {
  resizeCallback = null;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(cb: ResizeObserverCallback) {
        resizeCallback = cb;
      }
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
  // jsdom has no canvas: getContext returns null and the component must cope.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  backendStore.setState({ info: makeInfo({ palette: PALETTE }), status: "ready" });
  viewStore.setState({ selected: null, path: [] });
  hoverStore.setState({ hoverKey: null });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  levelStore.setState({ level: null, levelQuery: null });
});

function resize(w: number, h: number): void {
  act(() => {
    resizeCallback?.(
      [{ contentRect: { width: w, height: h } } as ResizeObserverEntry],
      {} as ResizeObserver,
    );
  });
}

describe("TreemapView", () => {
  it("renders without a canvas context and mirrors the tiles as options", () => {
    const nodes = makeNodes(5);
    levelStore.setState({ level: makeLevel(nodes), levelStatus: "ready" });
    render(<TreemapView />);
    resize(600, 400);
    const list = screen.getByRole("listbox");
    expect(list).toHaveAttribute("aria-label", "Carte des rectangles, 5 \u00e9l\u00e9ments");
    expect(list).toHaveAttribute("tabindex", "0");
    expect(screen.getAllByRole("option")).toHaveLength(5);
    expect(getCurrentTiles()).toHaveLength(5);
    const first = screen.getAllByRole("option")[0];
    expect(first?.getAttribute("aria-label")).toContain("d1.com");
  });

  it("renders hostile labels as text, never as markup", () => {
    const hostile = "<img src=x onerror=alert(1)>";
    levelStore.setState({
      level: makeLevel([makeNode({ key: 1, label: hostile, displayLabel: hostile })]),
    });
    const { container } = render(<TreemapView />);
    resize(300, 200);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("bdi")?.textContent).toContain(hostile);
  });

  it("selects on click, drills on double click and on Enter, moves with the arrows", () => {
    const nodes = makeNodes(4);
    nodes[1] = makeNode({ ...nodes[1], key: 2, drillable: false });
    levelStore.setState({ level: makeLevel(nodes) });
    render(<TreemapView />);
    resize(600, 400);
    const list = screen.getByRole("listbox");
    list.getBoundingClientRect = () => new DOMRect(0, 0, 600, 400);
    const [first] = getCurrentTiles();
    if (typeof first?.key !== "number") throw new Error("no tiles");
    const firstKey = first.key;
    const cx = first.x + first.w / 2;
    const cy = first.y + first.h / 2;

    fireEvent.click(list, { clientX: cx, clientY: cy });
    expect(viewStore.getState().selected).toEqual({ kind: "node", key: firstKey });
    expect(list.getAttribute("aria-activedescendant")).not.toBeNull();
    expect(
      screen.getAllByRole("option").filter((o) => o.getAttribute("aria-selected") === "true"),
    ).toHaveLength(1);

    fireEvent.doubleClick(list, { clientX: cx, clientY: cy });
    expect(viewStore.getState().path).toHaveLength(1);
    expect(viewStore.getState().selected).toBeNull(); // drill clears the selection

    act(() => viewStore.setState({ path: [], selected: { kind: "node", key: firstKey } }));
    fireEvent.keyDown(list, { key: "Enter" });
    expect(viewStore.getState().path).toHaveLength(1);

    act(() => viewStore.setState({ path: [], selected: { kind: "node", key: firstKey } }));
    fireEvent.keyDown(list, { key: "ArrowRight" });
    fireEvent.keyDown(list, { key: "ArrowDown" });
    expect(viewStore.getState().selected).not.toBeNull();

    // Escape and Backspace are not handled here
    const prevented = !fireEvent.keyDown(list, { key: "Escape" });
    expect(prevented).toBe(false);
  });

  it("does not drill a non-drillable node", () => {
    levelStore.setState({ level: makeLevel([makeNode({ key: 1, drillable: false })]) });
    render(<TreemapView />);
    resize(300, 200);
    act(() => viewStore.setState({ selected: { kind: "node", key: 1 }, path: [] }));
    fireEvent.keyDown(screen.getByRole("listbox"), { key: "Enter" });
    expect(viewStore.getState().path).toHaveLength(0);
  });

  it("sets and clears the hover from pointer events", async () => {
    levelStore.setState({ level: makeLevel(makeNodes(3)) });
    render(<TreemapView />);
    resize(600, 400);
    const list = screen.getByRole("listbox");
    list.getBoundingClientRect = () => new DOMRect(0, 0, 600, 400);
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      cb(0);
      return 1;
    });
    fireEvent.pointerMove(list, { clientX: 10, clientY: 10 });
    expect(hoverStore.getState().hoverKey).not.toBeNull();
    fireEvent.pointerLeave(list);
    expect(hoverStore.getState().hoverKey).toBeNull();
  });

  it("selects the others tile and does not drill it", () => {
    const bucket = { groups: 9, count: 5, bytes: 50_000_000, unread: 0 };
    levelStore.setState({ level: makeLevel(makeNodes(2), { others: bucket }) });
    render(<TreemapView />);
    resize(600, 400);
    const list = screen.getByRole("listbox");
    list.getBoundingClientRect = () => new DOMRect(0, 0, 600, 400);
    const tile = getCurrentTiles().find((x) => x.key === "others");
    if (!tile) throw new Error("no others tile");
    fireEvent.click(list, { clientX: tile.x + 5, clientY: tile.y + 5 });
    expect(viewStore.getState().selected).toEqual({ kind: "others" });
    fireEvent.doubleClick(list, { clientX: tile.x + 5, clientY: tile.y + 5 });
    fireEvent.keyDown(list, { key: "Enter" });
    expect(viewStore.getState().path).toHaveLength(0);
  });

  it("empties the registry on unmount", () => {
    levelStore.setState({ level: makeLevel(makeNodes(2)) });
    const { unmount } = render(<TreemapView />);
    resize(300, 200);
    expect(getCurrentTiles()).toHaveLength(2);
    unmount();
    expect(getCurrentTiles()).toHaveLength(0);
  });
});
