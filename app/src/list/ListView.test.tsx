// jsdom tests of the list view (spec 02-ui sections 9.3, 11 and 13.1): header sort, aria-sort, virtualized
// rows, keyboard navigation, selection, drill, hover and hostile strings.
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import type { LevelResult, NodeView } from "@/backend/types";
import { formatBytes } from "@/format/bytes";
import { formatDay } from "@/format/date";
import { formatInt, formatPercent } from "@/format/number";
import { t, tp } from "@/locale";
import { hoverStore } from "@/state/stores/hover";
import { levelStore } from "@/state/stores/level";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeLevel, makeNode, makeNodes } from "@/test/fixtures";
import { ListView } from "./ListView";

/** Text matching without whitespace normalization: the French texts hold no-break spaces. */
const RAW = { normalizer: (text: string) => text };

beforeEach(() => {
  levelStore.setState({ level: null, levelStatus: "idle" });
  viewStore.setState({
    surface: "size",
    selected: null,
    path: [],
    axes: [...DEFAULT_PREFS.axes],
    listSort: { ...DEFAULT_PREFS.listSort },
  });
  hoverStore.setState({ hoverKey: null, x: 0, y: 0 });
});

function load(level: LevelResult): void {
  levelStore.setState({ level, levelStatus: "ready" });
}

/** 500 nodes, a last `others` bucket of 1200 groups: 501 rows. */
function bigLevel(): LevelResult {
  const nodes = makeNodes(500);
  return makeLevel(nodes, {
    others: { groups: 1200, count: 4000, bytes: 9_000_000, unread: 0 },
    totals: { count: 1_000_000, bytes: 2_000_000_000, unread: 0 },
    groupCount: 1700,
  });
}

function bodyRows(): HTMLElement[] {
  return screen.getAllByRole("row").filter((r) => r.getAttribute("aria-rowindex") !== "1");
}

function activeIndexOf(grid: HTMLElement): number {
  const id = grid.getAttribute("aria-activedescendant") ?? "";
  return Number(/-r(\d+)$/.exec(id)?.[1] ?? -1);
}

describe("ListView sorting", () => {
  it("shows the five columns and highlights the surface column by default", () => {
    load(makeLevel(makeNodes(3)));
    render(<ListView />);
    const headers = screen.getAllByRole("columnheader");
    expect(headers.map((h) => h.textContent)).toEqual([
      t("list.col.name"),
      t("list.col.messages"),
      t("list.col.volume"),
      t("list.col.share"),
      t("list.col.last"),
    ]);
    expect(screen.getByRole("columnheader", { name: t("list.col.volume") })).toHaveAttribute(
      "aria-sort",
      "descending",
    );
    expect(headers.filter((h) => h.hasAttribute("aria-sort"))).toHaveLength(1);

    act(() => viewStore.setState({ surface: "count" }));
    expect(screen.getByRole("columnheader", { name: t("list.col.messages") })).toHaveAttribute(
      "aria-sort",
      "descending",
    );
    expect(screen.getByRole("columnheader", { name: t("list.col.volume") })).not.toHaveAttribute(
      "aria-sort",
    );
  });

  it("calls setListSort on a header click and reflects aria-sort", () => {
    load(makeLevel(makeNodes(3)));
    render(<ListView />);

    fireEvent.click(screen.getByRole("button", { name: t("list.col.name") }));
    expect(viewStore.getState().listSort).toEqual({ key: "label", descending: false });
    expect(screen.getByRole("columnheader", { name: t("list.col.name") })).toHaveAttribute(
      "aria-sort",
      "ascending",
    );

    fireEvent.click(screen.getByRole("button", { name: t("list.col.name") }));
    expect(viewStore.getState().listSort).toEqual({ key: "label", descending: true });
    expect(screen.getByRole("columnheader", { name: t("list.col.name") })).toHaveAttribute(
      "aria-sort",
      "descending",
    );

    fireEvent.click(screen.getByRole("button", { name: t("list.col.messages") }));
    expect(viewStore.getState().listSort).toEqual({ key: "count", descending: true });

    fireEvent.click(screen.getByRole("button", { name: t("list.col.last") }));
    expect(viewStore.getState().listSort.key).toBe("lastDate");
  });

  it("has no sort button on the share column", () => {
    load(makeLevel(makeNodes(2)));
    render(<ListView />);
    expect(screen.queryByRole("button", { name: t("list.col.share") })).toBeNull();
  });
});

describe("ListView rows", () => {
  it("renders the cells of a node row", () => {
    const node = makeNode({
      label: "apple.com",
      sublabel: "Apple",
      count: 3733,
      bytes: 952_000_000,
      lastDay: 20_000,
    });
    const level = makeLevel([node], {
      totals: { count: 10_000, bytes: 9_520_000_000, unread: 0 },
    });
    load(level);
    render(<ListView />);
    const row = bodyRows()[0] as HTMLElement;
    const cells = within(row).getAllByRole("gridcell");
    expect(cells).toHaveLength(5);
    expect(cells[0]).toHaveTextContent("apple.com");
    expect(cells[0]).toHaveTextContent("Apple");
    expect(cells[1]?.textContent).toBe(formatInt(3733));
    expect(cells[2]?.textContent).toBe(formatBytes(952_000_000));
    expect(cells[3]?.textContent).toBe(formatPercent(0.1)); // 952 MB of 9.52 GB, from the totals
    expect(cells[4]?.textContent).toBe(formatDay(20_000));
  });

  it("computes the share on the count surface", () => {
    load(makeLevel([makeNode({ count: 250 })], { totals: { count: 1000, bytes: 1, unread: 0 } }));
    viewStore.setState({ surface: "count" });
    render(<ListView />);
    expect(within(bodyRows()[0] as HTMLElement).getAllByRole("gridcell")[3]?.textContent).toBe(
      formatPercent(0.25),
    );
  });

  it("shows a placeholder for an empty label and the badges of a risky node", () => {
    load(
      makeLevel([
        makeNode({ key: 1, label: "", displayLabel: "", hostKind: "none" }),
        makeNode({
          key: 2,
          label: "xn--pypal-4ve.com",
          displayLabel: "p\u0430ypal.com",
          suspicious: true,
        }),
        makeNode({
          key: 3,
          axis: "sender",
          label: "a@b.test",
          impersonates: true,
          sublabel: "c@d.test",
        }),
      ]),
    );
    render(<ListView />);
    const rows = bodyRows();
    expect(rows[0]).toHaveTextContent(t("node.unknown.domain"));
    expect(rows[1]).toHaveTextContent("xn--pypal-4ve.com");
    expect(rows[1]?.textContent).not.toContain("\u0430");
    expect(within(rows[1] as HTMLElement).getByText(t("badge.suspicious"))).toBeInTheDocument();
    expect(
      within(rows[2] as HTMLElement).getByRole("img", { name: t("warn.impersonation") }),
    ).toBeInTheDocument();
  });

  it("virtualizes 501 rows to a few dozen DOM rows", () => {
    load(bigLevel());
    render(<ListView />);
    const grid = screen.getByRole("grid");
    expect(grid).toHaveAttribute("aria-rowcount", "502");
    const count = bodyRows().length;
    expect(count).toBeGreaterThan(10);
    expect(count).toBeLessThanOrEqual(30);
    expect(bodyRows()[0]).toHaveAttribute("aria-rowindex", "2");
  });

  it("ends with a selectable others row that reads Autres (n groupes)", () => {
    const nodes = makeNodes(3);
    load(
      makeLevel(nodes, {
        others: { groups: 1200, count: 40, bytes: 1000, unread: 0 },
        totals: { count: 4000, bytes: 100_000, unread: 0 },
      }),
    );
    render(<ListView />);
    const rows = bodyRows();
    expect(rows).toHaveLength(4);
    const others = rows[3] as HTMLElement;
    expect(within(others).getByText(tp("level.othersGroups", 1200), RAW)).toBeInTheDocument();
    expect(within(others).getAllByRole("gridcell")[3]?.textContent).toBe(formatPercent(0.01));
    fireEvent.click(others);
    expect(viewStore.getState().selected).toEqual({ kind: "others" });
    expect(others).toHaveAttribute("aria-selected", "true");
  });

  it("shows the truncation footer only when groups were cut, and the multi-membership note", () => {
    const nodes = makeNodes(3);
    load(makeLevel(nodes, { groupCount: 3 }));
    const { unmount } = render(<ListView />);
    expect(screen.queryByText(/affichés/)).toBeNull();
    expect(screen.queryByText(t("level.multiMembership"))).toBeNull();
    unmount();

    load(makeLevel(nodes, { groupCount: 900, multiMembership: true }));
    render(<ListView />);
    expect(
      screen.getByText(t("level.truncated", { shown: 3, total: 900 }), RAW),
    ).toBeInTheDocument();
    expect(screen.getByText(t("level.multiMembership"))).toBeInTheDocument();
  });

  it("renders nothing without a level", () => {
    const { container } = render(<ListView />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("ListView interaction", () => {
  it("selects on click and drills on double click", () => {
    load(makeLevel(makeNodes(5)));
    render(<ListView />);
    const row = bodyRows()[1] as HTMLElement;
    fireEvent.click(row);
    expect(viewStore.getState().selected).toEqual({ kind: "node", key: 2 });
    expect(row).toHaveAttribute("aria-selected", "true");
    fireEvent.doubleClick(row);
    expect(viewStore.getState().path).toEqual([{ axis: "domain", key: 2, label: "d2.com" }]);
  });

  it("does not drill a node that is not drillable", () => {
    load(makeLevel([makeNode({ key: 7, drillable: false })]));
    render(<ListView />);
    fireEvent.doubleClick(bodyRows()[0] as HTMLElement);
    expect(viewStore.getState().path).toEqual([]);
  });

  it("is focusable and moves the active row with the arrow, page, Home and End keys", () => {
    load(bigLevel());
    render(<ListView />);
    const grid = screen.getByRole("grid");
    expect(grid).toHaveAttribute("tabindex", "0");
    expect(activeIndexOf(grid)).toBe(0);

    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(activeIndexOf(grid)).toBe(2);
    fireEvent.keyDown(grid, { key: "ArrowUp" });
    expect(activeIndexOf(grid)).toBe(1);
    fireEvent.keyDown(grid, { key: "ArrowUp" });
    fireEvent.keyDown(grid, { key: "ArrowUp" });
    expect(activeIndexOf(grid)).toBe(0);

    fireEvent.keyDown(grid, { key: "PageDown" });
    const page = activeIndexOf(grid);
    expect(page).toBeGreaterThan(5);
    fireEvent.keyDown(grid, { key: "PageUp" });
    expect(activeIndexOf(grid)).toBe(0);

    fireEvent.keyDown(grid, { key: "End" });
    expect(activeIndexOf(grid)).toBe(500);
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(activeIndexOf(grid)).toBe(500);
    fireEvent.keyDown(grid, { key: "Home" });
    expect(activeIndexOf(grid)).toBe(0);
  });

  it("selects the active row with Space and drills it with Enter", () => {
    load(makeLevel(makeNodes(5)));
    render(<ListView />);
    const grid = screen.getByRole("grid");
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: " " });
    expect(viewStore.getState().selected).toEqual({ kind: "node", key: 2 });
    expect(viewStore.getState().path).toEqual([]);

    fireEvent.keyDown(grid, { key: "Enter" });
    expect(viewStore.getState().path).toHaveLength(1);
    expect(viewStore.getState().path[0]).toMatchObject({ key: 2, label: "d2.com" });
  });

  it("never drills the others row", () => {
    load(
      makeLevel(makeNodes(2), {
        others: { groups: 5, count: 5, bytes: 5, unread: 0 },
        groupCount: 7,
      }),
    );
    render(<ListView />);
    const grid = screen.getByRole("grid");
    fireEvent.keyDown(grid, { key: "End" });
    expect(activeIndexOf(grid)).toBe(2);
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(viewStore.getState().path).toEqual([]);
    fireEvent.doubleClick(bodyRows()[2] as HTMLElement);
    expect(viewStore.getState().path).toEqual([]);
    fireEvent.keyDown(grid, { key: " " });
    expect(viewStore.getState().selected).toEqual({ kind: "others" });
  });

  it("ignores keys pressed on a header button", () => {
    load(makeLevel(makeNodes(3)));
    render(<ListView />);
    fireEvent.keyDown(screen.getByRole("button", { name: t("list.col.name") }), { key: "Enter" });
    expect(viewStore.getState().path).toEqual([]);
  });

  it("starts the active row on the selected row", () => {
    load(makeLevel(makeNodes(5)));
    viewStore.setState({ selected: { kind: "node", key: 4 } });
    render(<ListView />);
    expect(activeIndexOf(screen.getByRole("grid"))).toBe(3);
  });

  it("reports the hovered row with the pointer position and clears it on leave", () => {
    load(makeLevel(makeNodes(3)));
    render(<ListView />);
    const row = bodyRows()[1] as HTMLElement;
    fireEvent.mouseMove(row, { clientX: 40, clientY: 70 });
    expect(hoverStore.getState()).toMatchObject({ hoverKey: 2, x: 40, y: 70 });
    fireEvent.mouseLeave(row);
    expect(hoverStore.getState().hoverKey).toBeNull();
  });
});

describe("ListView hostile strings (spec 02-ui section 11)", () => {
  const HOSTILE = [
    "pay\u202epal.com",
    "zero\u200bwidth.com",
    "<img src=x onerror=alert(1)>",
    "<script>alert(1)</script>",
    "a".repeat(1 << 20),
  ];

  for (const label of HOSTILE) {
    const short = label.length > 30 ? `${label.length} chars` : JSON.stringify(label);
    it(`renders ${short} as literal text in isolated bdi wrappers`, () => {
      const node: NodeView = makeNode({ label, displayLabel: label, sublabel: label });
      load(makeLevel([node]));
      const { container } = render(<ListView />);

      expect(container.querySelector("img, script, iframe, object")).toBeNull();
      expect(container.querySelector("[onerror]")).toBeNull();
      const bdis = [...container.querySelectorAll("bdi")];
      expect(bdis).toHaveLength(2); // name and sublabel
      for (const b of bdis) {
        expect(b.textContent).toBe(label);
        expect(b.childElementCount).toBe(0);
      }
    });
  }
});
