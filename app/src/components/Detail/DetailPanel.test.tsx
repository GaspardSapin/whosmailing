// jsdom tests of the detail panel (spec 02-ui sections 9.4, 11 and 13.1): rendering from the stores, the
// warnings of a node, the histogram, the dimming while a detail loads, and hostile strings.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import type { NodeView, YearBucket } from "@/backend/types";
import { formatBytes } from "@/format/bytes";
import { formatInt, formatPercent } from "@/format/number";
import { formatPeriod } from "@/format/date";
import { t } from "@/locale";
import { levelStore } from "@/state/stores/level";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { PALETTE, makeDetail, makeLevel, makeNode, makeNodes } from "@/test/fixtures";
import { Tooltip } from "@/components/Feedback/Tooltip";
import { DetailHeader } from "./DetailHeader";
import { DetailPanel } from "./DetailPanel";
import { BAR_WIDTH, HISTOGRAM_WIDTH, layoutBars, peakIndex } from "./sections/histogram";

/** Text matching without whitespace normalization: the French texts hold no-break spaces. */
const RAW = { normalizer: (text: string) => text };
const NODE_COLOR = PALETTE.colors[4] ?? "#de7cb2";

beforeEach(() => {
  levelStore.setState({
    level: null,
    levelStatus: "idle",
    detail: null,
    detailStatus: "idle",
    levelError: null,
    detailError: null,
  });
  viewStore.setState({
    surface: "size",
    selected: null,
    path: [],
    axes: [...DEFAULT_PREFS.axes],
  });
});

/** Puts `node` (and its detail) in the stores as the selected node of a level. */
function show(node: NodeView, detail = makeDetail(node)): void {
  levelStore.setState({
    level: makeLevel([node, ...makeNodes(3).map((n) => ({ ...n, key: n.key + 100 }))]),
    levelStatus: "ready",
    detail,
    detailStatus: "ready",
  });
  viewStore.setState({ selected: { kind: "node", key: node.key } });
}

function statValue(label: string): string | null {
  return screen.getByText(label, { selector: "dt" }).nextElementSibling?.textContent ?? null;
}

describe("DetailPanel content", () => {
  it("shows the kind label, the colored title and every stat row", () => {
    const node = makeNode({ label: "apple.com", count: 3733, bytes: 952_000_000 });
    show(node);
    const { container } = render(<DetailPanel />);

    expect(screen.getByText(t("axis.domain"))).toBeInTheDocument();
    const title = screen.getByRole("heading", { level: 2 });
    expect(title).toHaveTextContent("apple.com");
    expect(title.querySelector("bdi")).not.toBeNull();
    const swatch = container.querySelector("header span[aria-hidden]");
    expect(swatch).toHaveStyle({ backgroundColor: NODE_COLOR });

    expect(statValue(t("detail.volume"))).toBe(formatBytes(952_000_000));
    expect(statValue(t("detail.messages"))).toBe(formatInt(3733));
    expect(statValue(t("detail.share"))).toBe(formatPercent(0.059));
    expect(statValue(t("detail.period"))).toBe(formatPeriod(2011, 2026));
    expect(statValue(t("detail.volume"))).toBe(`952\u00a0${t("unit.mo")}`);
  });

  it("shows the empty text when nothing is selected, and no trash move button", () => {
    levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "ready" });
    render(<DetailPanel />);
    expect(screen.getByText(t("detail.empty"))).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("speaks of a row, not of a rectangle, in the list view", () => {
    viewStore.setState({ view: "list", selected: null });
    render(<DetailPanel />);
    expect(screen.getByText(t("detail.empty.list"))).toBeInTheDocument();
    expect(screen.queryByText(t("detail.empty"))).toBeNull();
    viewStore.setState({ view: "treemap" });
  });

  it("shows a localized placeholder for a node with an empty label", () => {
    show(makeNode({ label: "", displayLabel: "", hostKind: "none" }));
    render(<DetailPanel />);
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(t("node.unknown.domain"));
  });

  it("has a disabled trash move button that says why (browser mode here)", () => {
    show(makeNode());
    render(<DetailPanel />);
    const button = screen.getByRole("button", { name: t("trash.send") });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("title", t("trash.disabled.browser"));
  });
});

describe("DetailPanel top senders", () => {
  it("lists the senders with their counts and sizes", () => {
    show(makeNode());
    render(<DetailPanel />);
    const table = screen.getByRole("table");
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(3); // header + 2 senders
    expect(rows[1]).toHaveTextContent("noreply@apple.com");
    expect(within(rows[1] as HTMLElement).getAllByRole("cell")[1]?.textContent).toBe(
      formatInt(896),
    );
    expect(within(rows[1] as HTMLElement).getAllByRole("cell")[2]?.textContent).toBe(
      formatBytes(228_000_000),
    );
  });

  it("shows at most five senders and hides the block when there is none", () => {
    const node = makeNode();
    const many = makeNodes(8, "sender");
    show(node, makeDetail(node, { topSenders: many }));
    const { unmount } = render(<DetailPanel />);
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(6);
    unmount();

    show(node, makeDetail(node, { topSenders: [] }));
    render(<DetailPanel />);
    expect(screen.queryByRole("table")).toBeNull();
    expect(screen.queryByText(t("detail.topSenders"))).toBeNull();
  });
});

describe("DetailPanel attachments", () => {
  it("shows PDF, Images, Archives and Autres with the size of each", () => {
    const node = makeNode();
    show(node);
    const { container } = render(<DetailPanel />);
    const section = screen.getByRole("region", { name: t("detail.attachments") });
    const labels = within(section)
      .getAllByRole("term")
      .map((e) => e.textContent);
    expect(labels).toEqual([
      t("attach.pdf"),
      t("attach.images"),
      t("attach.archives"),
      t("attach.other"),
    ]);
    expect(within(section).getByText(formatBytes(295_000_000), RAW)).toBeInTheDocument();
    const segments = container.querySelectorAll("[data-kind]");
    expect(segments).toHaveLength(4);
    expect(segments[0]).toHaveStyle({ backgroundColor: NODE_COLOR });
  });

  it("follows the surface: counts instead of sizes", () => {
    show(makeNode());
    viewStore.setState({ surface: "count" });
    render(<DetailPanel />);
    const section = screen.getByRole("region", { name: t("detail.attachments") });
    expect(within(section).getByText(formatInt(400))).toBeInTheDocument();
  });

  it("hides Autres when it holds nothing", () => {
    const node = makeNode();
    const base = makeDetail(node);
    show(
      node,
      makeDetail(node, {
        attachments: { ...base.attachments, other: { count: 0, bytes: 0 } },
      }),
    );
    render(<DetailPanel />);
    expect(screen.queryByText(t("attach.other"))).toBeNull();
    expect(screen.getByText(t("attach.archives"))).toBeInTheDocument();
  });

  it("says so when attachments were not scanned or there are none", () => {
    const node = makeNode();
    const base = makeDetail(node);
    show(
      node,
      makeDetail(node, { attachments: { ...base.attachments, scanned: 0, withAttachments: 0 } }),
    );
    const { unmount } = render(<DetailPanel />);
    expect(screen.getByText(t("detail.attachments.notScanned"))).toBeInTheDocument();
    unmount();

    show(node, makeDetail(node, { attachments: { ...base.attachments, withAttachments: 0 } }));
    render(<DetailPanel />);
    expect(screen.getByText(t("detail.attachments.none"))).toBeInTheDocument();
    expect(screen.queryByText(t("attach.pdf"))).toBeNull();
  });
});

describe("DetailPanel histogram", () => {
  it("draws one bar per year; the peak year is selected by default", () => {
    const node = makeNode();
    show(node);
    const { container } = render(<DetailPanel />);
    expect(container.querySelectorAll("g[data-year]")).toHaveLength(16);
    const active = container.querySelectorAll("rect[data-active]");
    expect(active).toHaveLength(1);
    expect(active[0]).toHaveAttribute("fill", NODE_COLOR);
    expect(active[0]).toHaveAttribute("width", String(BAR_WIDTH));
    // The fixture grows with the year: the peak is 2026 with 85 messages.
    expect(
      screen.getByText(`2026 \u00b7 85 ${t("unit.messages.other").replace("{n} ", "")}`),
    ).toBeInTheDocument();
    // First and last year captions.
    expect(screen.getByText("2011")).toBeInTheDocument();
  });

  it("moves the selected bar and the caption to the hovered bar", () => {
    show(makeNode());
    const { container } = render(<DetailPanel />);
    const groups = container.querySelectorAll("g[data-year]");
    const hit = groups[2]?.querySelectorAll("rect")[1];
    expect(hit).toBeDefined();
    fireEvent.pointerEnter(hit as Element);
    expect(container.querySelector("rect[data-active]")?.parentElement).toHaveAttribute(
      "data-year",
      "2013",
    );
    expect(screen.getByText(/^2013 \u00b7 20 /)).toBeInTheDocument();
    fireEvent.pointerLeave(container.querySelector("svg") as Element);
    expect(screen.getByText(/^2026 \u00b7 85 /)).toBeInTheDocument();
  });

  it("uses the bytes for the peak on the size surface and the counts on the count surface", () => {
    const perYear: YearBucket[] = [
      { year: 2020, count: 5, bytes: 900 },
      { year: 2021, count: 50, bytes: 10 },
      { year: 2022, count: 7, bytes: 20 },
    ];
    expect(peakIndex(perYear, "size")).toBe(0);
    expect(peakIndex(perYear, "count")).toBe(1);

    const node = makeNode();
    show(node, makeDetail(node, { perYear, firstYear: 2020, lastYear: 2022 }));
    const { container } = render(<DetailPanel />);
    expect(container.querySelector("rect[data-active]")?.parentElement).toHaveAttribute(
      "data-year",
      "2020",
    );
    act(() => viewStore.setState({ surface: "count" }));
    expect(container.querySelector("rect[data-active]")?.parentElement).toHaveAttribute(
      "data-year",
      "2021",
    );
  });

  it("scales the bars to fit the width for few and for many buckets", () => {
    expect(layoutBars(16).pitch).toBeCloseTo(15.6, 5);
    expect(layoutBars(16).barWidth).toBe(BAR_WIDTH);
    for (const n of [1, 2, 5, 16, 17, 18, 30, 60, 200]) {
      const { barWidth, pitch } = layoutBars(n);
      const right = (n - 1) * pitch + barWidth;
      expect(right).toBeLessThanOrEqual(HISTOGRAM_WIDTH + 1e-9);
      expect(barWidth).toBeGreaterThan(0);
      expect(barWidth).toBeLessThanOrEqual(BAR_WIDTH);
    }
    // Many buckets shrink the bars below 14 px.
    expect(layoutBars(40).barWidth).toBeLessThan(BAR_WIDTH);
  });
});

describe("DetailPanel others bucket", () => {
  it("shows Groupes, Messages, Volume and the share from the level totals", () => {
    const nodes = makeNodes(3);
    const level = makeLevel(nodes, {
      others: { groups: 42, count: 500, bytes: 1000, unread: 0 },
      totals: { count: 5000, bytes: 10_000, unread: 0 },
      groupCount: 45,
    });
    levelStore.setState({ level, levelStatus: "ready" });
    viewStore.setState({ selected: { kind: "others" } });
    const { container } = render(<DetailPanel />);

    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(t("level.others"));
    expect(statValue(t("detail.groups"))).toBe("42");
    expect(statValue(t("detail.messages"))).toBe(formatInt(500));
    expect(statValue(t("detail.volume"))).toBe(formatBytes(1000));
    expect(statValue(t("detail.share"))).toBe(formatPercent(0.1)); // 1000 / 10000 bytes, never the nodes' sum
    expect(container.querySelector("svg[role='img']")).toBeNull();
    expect(screen.queryByRole("table")).toBeNull();

    act(() => viewStore.setState({ surface: "count" }));
    expect(statValue(t("detail.share"))).toBe(formatPercent(0.1)); // 500 / 5000
  });
});

describe("DetailPanel warnings", () => {
  it("shows the badge and the notice of a suspicious host with its ASCII label", () => {
    const node = makeNode({
      label: "xn--pypal-4ve.com",
      displayLabel: "p\u0430ypal.com", // Cyrillic a: must never be what is shown
      suspicious: true,
    });
    show(node);
    render(<DetailPanel />);
    const title = screen.getByRole("heading", { level: 2 });
    expect(title).toHaveTextContent("xn--pypal-4ve.com");
    expect(title.textContent).not.toContain("\u0430");
    expect(screen.getByText(t("badge.suspicious"))).toBeInTheDocument();
    expect(screen.getByText(t("warn.suspiciousHost"), RAW)).toBeInTheDocument();
    expect(screen.queryByText(/Forme Punycode/)).toBeNull();
  });

  it("shows the impersonation notice with the display name as a separate text node", () => {
    const node = makeNode({
      axis: "sender",
      label: "noreply@evil.test",
      sublabel: "boss@corp.example",
      impersonates: true,
    });
    show(node);
    const { container } = render(<DetailPanel />);
    expect(screen.getByText(t("warn.impersonation"), { exact: false })).toBeInTheDocument();
    const names = [...container.querySelectorAll("bdi")].filter(
      (b) => b.textContent === "boss@corp.example",
    );
    expect(names).toHaveLength(1);
    expect(names[0]?.parentElement?.textContent).toContain(
      t("warn.impersonation.name", { name: "boss@corp.example" }),
    );
  });

  it("shows a Unicode host with its Punycode form on a second line", () => {
    const node = makeNode({ label: "xn--bcher-kva.de", displayLabel: "b\u00fccher.de" });
    show(node);
    const { container } = render(<DetailPanel />);
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent("b\u00fccher.de");
    const punycode = [...container.querySelectorAll("bdi")].find(
      (b) => b.textContent === "xn--bcher-kva.de",
    );
    expect(punycode).toBeDefined();
    expect(punycode?.parentElement?.textContent).toBe(
      t("detail.idn", { ascii: "xn--bcher-kva.de" }),
    );
    expect(screen.queryByText(t("badge.suspicious"))).toBeNull();
  });

  it("titles an IPv6 literal host with host.ipv6 and its hint", () => {
    show(makeNode({ label: "[ipv6]", displayLabel: "[ipv6]", hostKind: "ipv6" }));
    render(<DetailPanel />);
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(t("host.ipv6"));
    expect(screen.getByText(t("host.ipv6.hint"), RAW)).toBeInTheDocument();
  });

  it("shows an IPv4 literal in brackets with the host.ipv4 note", () => {
    show(makeNode({ label: "[192.168.0.1]", displayLabel: "[192.168.0.1]", hostKind: "ipv4" }));
    render(<DetailPanel />);
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent("[192.168.0.1]");
    expect(screen.getByText(t("host.ipv4"))).toBeInTheDocument();
  });
});

describe("DetailPanel while a detail loads", () => {
  it("keeps the previous content, dimmed, without an empty flash", () => {
    const first = makeNode({ key: 1, label: "apple.com" });
    show(first);
    const { container } = render(<DetailPanel />);
    const panel = container.firstElementChild as HTMLElement;
    expect(panel).toHaveAttribute("aria-busy", "false");

    // The selection moves to another node: its detail has not arrived.
    act(() => {
      viewStore.setState({ selected: { kind: "node", key: 102 } });
      levelStore.setState({ detailStatus: "loading" });
    });
    expect(panel).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent("apple.com");
    expect(screen.queryByText(t("detail.empty"))).toBeNull();

    // Same node but a detail query in flight: also dimmed.
    act(() => {
      viewStore.setState({ selected: { kind: "node", key: 1 } });
      levelStore.setState({ detailStatus: "loading" });
    });
    expect(panel).toHaveAttribute("aria-busy", "true");

    // The new detail arrives: swapped, no longer dimmed.
    const second = makeNode({ key: 102, label: "github.com" });
    act(() => {
      viewStore.setState({ selected: { kind: "node", key: 102 } });
      levelStore.setState({ detail: makeDetail(second), detailStatus: "ready" });
    });
    expect(panel).toHaveAttribute("aria-busy", "false");
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent("github.com");
  });

  it("shows a loading text when there is no previous detail", () => {
    levelStore.setState({ level: makeLevel(makeNodes(2)), detail: null, detailStatus: "loading" });
    viewStore.setState({ selected: { kind: "node", key: 1 } });
    render(<DetailPanel />);
    expect(screen.getByText(t("detail.loading"))).toBeInTheDocument();
  });
});

describe("DetailPanel hostile strings (spec 02-ui section 11)", () => {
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
      const node = makeNode({ label, displayLabel: label, sublabel: label, impersonates: true });
      const sender = makeNode({ key: 11, axis: "sender", label, displayLabel: label });
      show(node, makeDetail(node, { topSenders: [sender] }));
      const { container } = render(<DetailPanel />);

      expect(container.querySelector("img, script, iframe, object")).toBeNull();
      expect(container.querySelector("[onerror]")).toBeNull();

      const title = screen.getByRole("heading", { level: 2 });
      const titleBdi = title.querySelector("bdi");
      expect(titleBdi).not.toBeNull();
      expect(titleBdi?.textContent).toBe(label);

      const senderCell = within(screen.getByRole("table")).getAllByRole("cell")[0] as HTMLElement;
      expect(senderCell.querySelector("bdi")?.textContent).toBe(label);

      // The display name of the impersonation notice is its own bdi.
      const bdis = [...container.querySelectorAll("bdi")];
      expect(bdis.length).toBeGreaterThanOrEqual(3);
      expect(bdis.every((b) => b.childElementCount === 0)).toBe(true);
    });
  }
});

describe("detail title on one line", () => {
  const LONG = `oscar.robin@${"outlook-".repeat(8)}example.com`;

  it("is a single-line ellipsis title and shows the full address in the app tooltip (ltr) on hover and focus", () => {
    const css = readFileSync(
      join(dirname(fileURLToPath(import.meta.url)), "DetailHeader.module.css"),
      "utf-8",
    );
    const title = /\.title \{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(title).toMatch(/white-space:\s*nowrap/);
    expect(title).toMatch(/text-overflow:\s*ellipsis/);
    expect(title).toMatch(/overflow:\s*hidden/);
    expect(title).not.toMatch(/line-clamp|overflow-wrap/);

    const node = makeNode({ key: 5, axis: "sender", label: LONG, displayLabel: LONG });
    const { container } = render(
      <>
        <DetailHeader node={node} />
        <Tooltip />
      </>,
    );
    const h2 = container.querySelector("h2") as HTMLElement;
    expect(h2).toHaveAttribute("tabindex", "0");
    expect(h2).not.toHaveAttribute("title");
    fireEvent.mouseEnter(h2, { clientX: 10, clientY: 10 });
    const tip = screen.getByRole("tooltip");
    expect(tip).toHaveTextContent(LONG);
    expect(tip.querySelector("bdi")).toHaveAttribute("dir", "ltr");
    fireEvent.mouseLeave(h2);
    fireEvent.focus(h2);
    expect(screen.getByRole("tooltip")).toHaveTextContent(LONG);
    fireEvent.blur(h2);
    expect(screen.queryByRole("tooltip")).toBeNull();
  });
});
