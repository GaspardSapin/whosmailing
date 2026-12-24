// Test fixtures: plain builders for the wire types (deliberately includes non-ASCII test data).
import type {
  Axis,
  BackendInfo,
  LevelResult,
  NodeDetail,
  NodeView,
  Palette,
  Totals,
} from "@/backend/types";

/** The palette of spec 02-ui section 6 (the real backend sends the same values in `BackendInfo.palette`). */
export const PALETTE: Palette = {
  colors: [
    "#7aa5f1",
    "#75d0c0",
    "#888ff0",
    "#76cf9e",
    "#de7cb2",
    "#e07b75",
    "#b3e25a",
    "#e69750",
    "#a491f3",
    "#75d0e9",
    "#ecc04c",
  ],
  others: "#a8adb7",
  unknown: "#9298a3",
  ink: "#101420",
  inkSecondaryAlpha: 0.85,
};

export function makeNode(over: Partial<NodeView> = {}): NodeView {
  const label = over.label ?? "apple.com";
  return {
    key: 1,
    axis: "domain",
    label,
    displayLabel: label,
    sublabel: null,
    hostKind: "dns",
    suspicious: false,
    impersonates: false,
    count: 100,
    bytes: 1_000_000,
    unread: 10,
    firstDay: 15_000,
    lastDay: 20_000,
    color: PALETTE.colors[4] ?? "#de7cb2",
    drillable: true,
    ...over,
  };
}

/** `n` nodes `d1.com`, `d2.com`... with decreasing sizes (the order the backend returns for a size sort). */
export function makeNodes(n: number, axis: Axis = "domain"): NodeView[] {
  return Array.from({ length: n }, (_, i) =>
    makeNode({
      key: i + 1,
      axis,
      label: `d${i + 1}.com`,
      count: Math.max(1, 1000 - i * 3),
      bytes: Math.max(1000, 10_000_000 - i * 40_000),
      color: PALETTE.colors[i % 11] ?? "#7aa5f1",
    }),
  );
}

export function makeLevel(nodes: NodeView[], over: Partial<LevelResult> = {}): LevelResult {
  const totals: Totals = over.totals ?? {
    count: nodes.reduce((a, n) => a + n.count, 0),
    bytes: nodes.reduce((a, n) => a + n.bytes, 0),
    unread: nodes.reduce((a, n) => a + n.unread, 0),
  };
  return {
    generation: 1,
    axis: nodes[0]?.axis ?? "domain",
    depth: 0,
    nodes,
    others: null,
    totals,
    groupCount: nodes.length,
    multiMembership: false,
    elapsedUs: 0,
    ...over,
  };
}

export function makeDetail(node: NodeView, over: Partial<NodeDetail> = {}): NodeDetail {
  return {
    node,
    shareOfLevel: 0.059,
    firstYear: 2011,
    lastYear: 2026,
    perYear: Array.from({ length: 16 }, (_, i) => ({
      year: 2011 + i,
      count: 10 + i * 5,
      bytes: 1000 * (10 + i * 5),
    })),
    topSenders: [
      makeNode({
        key: 11,
        axis: "sender",
        label: "noreply@apple.com",
        count: 896,
        bytes: 228_000_000,
      }),
      makeNode({
        key: 12,
        axis: "sender",
        label: "news@apple.com",
        count: 523,
        bytes: 133_000_000,
      }),
    ],
    attachments: {
      scanned: 3733,
      withAttachments: 900,
      pdf: { count: 400, bytes: 295_000_000 },
      images: { count: 300, bytes: 171_000_000 },
      archives: { count: 100, bytes: 57_000_000 },
      other: { count: 100, bytes: 10_000_000 },
    },
    ...over,
  };
}

export function makeInfo(over: Partial<BackendInfo> = {}): BackendInfo {
  return {
    mode: "wasm",
    version: "0.0.0-test",
    source: { kind: "demo", count: 1000, seed: "1" },
    stats: {
      rows: 1000,
      liveRows: 1000,
      bytes: 1,
      unread: 1,
      addresses: 1,
      domains: 1,
      hosts: 1,
      labels: 1,
      labelSets: 1,
      sources: 1,
      generation: 1,
    },
    accounts: [{ id: 0, email: "demo@gmail.com", sources: [0] }],
    palette: PALETTE,
    loadMs: 0,
    ...over,
  };
}
