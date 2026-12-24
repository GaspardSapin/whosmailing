// The mock backend follows the wire contract (spec 02-ui section 3.2) and serves every state the UI needs.
import { beforeAll, describe, expect, it } from "vitest";
import { BackendFailure, ERROR_CODES, type Backend } from "./backend";
import { createMockBackend } from "./mock";
import type { Axis, LevelResult, Query } from "./types";

const CONFIG = { source: "auto", demoCount: null, demoSeed: null } as const;

function query(groupBy: Axis[], extra: Partial<Query> = {}): Query {
  return {
    surface: "size",
    box: "all",
    read: "all",
    sources: [],
    groupBy,
    path: [],
    search: null,
    limit: 200,
    sort: "surface",
    descending: true,
    generation: null,
    ...extra,
  };
}

async function failure(p: Promise<unknown>): Promise<string> {
  try {
    await p;
  } catch (e) {
    if (e instanceof BackendFailure) return e.error.code;
    throw e;
  }
  return "none";
}

function sums(level: LevelResult) {
  const acc = { count: 0, bytes: 0, unread: 0 };
  for (const n of level.nodes) {
    acc.count += n.count;
    acc.bytes += n.bytes;
    acc.unread += n.unread;
  }
  if (level.others) {
    acc.count += level.others.count;
    acc.bytes += level.others.bytes;
    acc.unread += level.others.unread;
  }
  return acc;
}

describe("mock backend", () => {
  let backend: Backend;
  beforeAll(async () => {
    backend = await createMockBackend({ latencyMs: 0 });
    await backend.init(CONFIG);
  });

  it("describes itself with the spec palette", async () => {
    const info = await backend.init(CONFIG);
    expect(info.palette.colors).toHaveLength(11);
    expect(info.palette.colors[4]).toBe("#de7cb2");
    expect(info.palette.others).toBe("#a8adb7");
    expect(info.palette.unknown).toBe("#9298a3");
    expect(info.accounts).toEqual([{ id: 0, email: "demo@gmail.com", sources: [0] }]);
    expect(info.stats.rows).toBeGreaterThan(10_000);
    expect(backend.mode).toBe("mock");
  });

  it("is deterministic", async () => {
    const other = await createMockBackend({ latencyMs: 0 });
    await other.init(CONFIG);
    const a = await backend.queryLevel(query(["domain", "message"]));
    const b = await other.queryLevel(query(["domain", "message"]));
    expect(b).toEqual(a);
  });

  it("uses the palette mapping of the model for domain colors (test vectors of spec 6)", async () => {
    const level = await backend.queryLevel(query(["domain", "message"], { limit: 500 }));
    const color = (label: string) => level.nodes.find((n) => n.label === label)?.color;
    expect(color("apple.com")).toBe("#de7cb2");
    expect(color("github.com")).toBe("#7aa5f1");
    expect(color("amazon.com")).toBe("#75d0e9");
    expect(color("google.com")).toBe("#e69750");
    expect(color("linkedin.com")).toBe("#75d0c0");
    expect(color("microsoft.com")).toBe("#76cf9e");
    expect(color("xn--bcher-kva.de")).toBe("#b3e25a");
  });

  it("returns nodes, others and totals that add up (every axis but label)", async () => {
    for (const axis of ["domain", "sender", "subdomain", "year"] as const) {
      const level = await backend.queryLevel(query([axis, "message"], { limit: 20 }));
      expect(level.axis).toBe(axis);
      expect(level.depth).toBe(0);
      expect(level.nodes.length).toBeLessThanOrEqual(20);
      expect(sums(level)).toEqual(level.totals);
      expect(level.groupCount).toBe(level.nodes.length + (level.others?.groups ?? 0));
      expect(level.multiMembership).toBe(false);
    }
  });

  it("flags the label axis as multi-membership", async () => {
    const level = await backend.queryLevel(query(["label", "message"]));
    expect(level.multiMembership).toBe(true);
    expect(sums(level).count).toBeGreaterThan(level.totals.count);
  });

  it("limits, sorts and reports others", async () => {
    const level = await backend.queryLevel(query(["domain", "message"], { limit: 5 }));
    expect(level.nodes).toHaveLength(5);
    expect(level.others?.groups).toBe(level.groupCount - 5);
    const bytes = level.nodes.map((n) => n.bytes);
    expect([...bytes].sort((x, y) => y - x)).toEqual(bytes);
    const asc = await backend.queryLevel(
      query(["domain", "message"], { limit: 5, sort: "count", descending: false }),
    );
    const counts = asc.nodes.map((n) => n.count);
    expect([...counts].sort((x, y) => x - y)).toEqual(counts);
    const all = await backend.queryLevel(query(["domain", "message"], { limit: 500 }));
    expect(all.others === null || all.others.groups > 0).toBe(true);
    const byLabel = await backend.queryLevel(
      query(["domain", "message"], { limit: 500, sort: "label", descending: false }),
    );
    expect((byLabel.nodes[0]?.label ?? "") <= (byLabel.nodes[1]?.label ?? "")).toBe(true);
    const byDate = await backend.queryLevel(
      query(["domain", "message"], { limit: 500, sort: "lastDate" }),
    );
    expect(byDate.nodes[0]?.lastDay ?? 0).toBeGreaterThanOrEqual(byDate.nodes.at(-1)?.lastDay ?? 0);
  });

  it("drills with a path and keeps the totals consistent", async () => {
    const root = await backend.queryLevel(query(["domain", "sender", "message"]));
    const apple = root.nodes.find((n) => n.label === "apple.com");
    expect(apple?.drillable).toBe(true);
    const level1 = await backend.queryLevel(
      query(["domain", "sender", "message"], { path: [{ axis: "domain", key: apple?.key ?? 0 }] }),
    );
    expect(level1.axis).toBe("sender");
    expect(level1.depth).toBe(1);
    expect(level1.totals.count).toBe(apple?.count);
    expect(level1.nodes.every((n) => n.label.endsWith("apple.com"))).toBe(true);
    const sender = level1.nodes[0];
    const level2 = await backend.queryLevel(
      query(["domain", "sender", "message"], {
        path: [
          { axis: "domain", key: apple?.key ?? 0 },
          { axis: "sender", key: sender?.key ?? 0 },
        ],
      }),
    );
    expect(level2.axis).toBe("message");
    expect(
      level2.nodes.every((n) => !n.drillable && n.sublabel?.match(/^\d{4}-\d{2}-\d{2}$/)),
    ).toBe(true);
    expect(level2.totals.count).toBe(sender?.count);
  });

  it("applies box, read and sources filters", async () => {
    const all = await backend.queryLevel(query(["domain", "message"]));
    const sent = await backend.queryLevel(query(["domain", "message"], { box: "sent" }));
    const received = await backend.queryLevel(query(["domain", "message"], { box: "received" }));
    expect(sent.totals.count + received.totals.count).toBe(all.totals.count);
    const unread = await backend.queryLevel(query(["domain", "message"], { read: "unread" }));
    expect(unread.totals.count).toBe(all.totals.unread);
    const none = await backend.queryLevel(query(["domain", "message"], { sources: [5] }));
    expect(none.totals.count).toBe(0);
    expect(none.nodes).toEqual([]);
  });

  it("searches the labels of the current level, case-insensitively", async () => {
    const level = await backend.queryLevel(query(["domain", "message"], { search: "APPLE" }));
    expect(level.nodes.length).toBeGreaterThan(0);
    expect(
      level.nodes.every(
        (n) =>
          n.label.toLowerCase().includes("apple") || n.displayLabel.toLowerCase().includes("apple"),
      ),
    ).toBe(true);
    const none = await backend.queryLevel(query(["domain", "message"], { search: "zzzz-no-such" }));
    expect(none.nodes).toEqual([]);
    expect(none.groupCount).toBe(0);
  });

  it("serves the hostile and special hosts (enrichment of spec 3.2)", async () => {
    const level = await backend.queryLevel(query(["domain", "message"], { limit: 500 }));
    const by = (label: string) => level.nodes.find((n) => n.label === label);
    const suspicious = by("xn--pple-43d.com");
    expect(suspicious).toMatchObject({ suspicious: true, hostKind: "dns" });
    expect(suspicious?.displayLabel).toBe(suspicious?.label); // never the Unicode form
    const idn = by("xn--bcher-kva.de");
    expect(idn).toMatchObject({ suspicious: false, displayLabel: "b\u00fccher.de" });
    expect(by("xn--sbank-m4a.com.tr")?.displayLabel).toBe("\u0131sbank.com.tr");
    expect(by("[ipv6]")).toMatchObject({ hostKind: "ipv6", suspicious: false });
    expect(by("[192.168.0.1]")).toMatchObject({ hostKind: "ipv4" });
    const unknown = level.nodes.find((n) => n.key === 0);
    expect(unknown).toMatchObject({
      label: "",
      displayLabel: "",
      hostKind: "none",
      color: "#9298a3",
    });
  });

  it("serves an impersonating sender with its display name", async () => {
    const level = await backend.queryLevel(
      query(["sender", "message"], { limit: 500, search: "paypal" }),
    );
    const bad = level.nodes.find((n) => n.impersonates);
    expect(bad?.sublabel).toContain("support@paypal.com");
    expect(level.nodes.filter((n) => n.impersonates)).toHaveLength(1);
  });

  it("sanitizes labels like the bridge: controls become U+FFFD, the 400-char label is clipped", async () => {
    const level = await backend.queryLevel(query(["label", "message"]));
    const hostile = level.nodes.find((n) => n.label.includes("\ufffd"));
    expect(hostile?.label).toBe("Re\ufffdceipts\ufffd2024");
    expect(/[\u202e\u200b]/.test(hostile?.label ?? "")).toBe(false);
    const long = level.nodes.find((n) => n.label.startsWith("Long-"));
    expect([...(long?.label ?? "")]).toHaveLength(256);
    expect(long?.label.endsWith("\u2026")).toBe(true);
    expect(level.nodes.find((n) => n.key === 0)?.label).toBe("");
  });

  it("returns the detail of a node", async () => {
    const level = await backend.queryLevel(query(["domain", "sender", "message"]));
    const node = level.nodes[0];
    if (!node) throw new Error("no node");
    const q = query(["domain", "sender", "message"]);
    const d = await backend.nodeDetail(q, { axis: "domain", key: node.key });
    expect(d.node.key).toBe(node.key);
    expect(d.shareOfLevel).toBeCloseTo(node.bytes / level.totals.bytes, 6);
    expect(d.firstYear).toBeLessThanOrEqual(d.lastYear);
    expect(d.perYear.length).toBe(d.lastYear - d.firstYear + 1);
    expect(d.perYear.reduce((a, y) => a + y.count, 0)).toBe(node.count);
    expect(d.topSenders.length).toBeGreaterThan(0);
    expect(d.topSenders.length).toBeLessThanOrEqual(5);
    expect(d.attachments.scanned).toBe(node.count);
    const att = d.attachments;
    expect(att.pdf.count + att.images.count + att.archives.count + att.other.count).toBe(
      att.withAttachments,
    );
  });

  it("returns no top senders for a sender node and needs a generation for a message", async () => {
    const q = query(["domain", "sender", "message"]);
    const l1 = await backend.queryLevel({ ...q, path: [{ axis: "domain", key: 1 }] });
    const sender = l1.nodes[0];
    const dSender = await backend.nodeDetail(
      { ...q, path: [{ axis: "domain", key: 1 }] },
      { axis: "sender", key: sender?.key ?? 0 },
    );
    expect(dSender.topSenders).toEqual([]);
    const path = [
      { axis: "domain" as const, key: 1 },
      { axis: "sender" as const, key: sender?.key ?? 0 },
    ];
    const l2 = await backend.queryLevel({ ...q, path });
    const msg = l2.nodes[0];
    expect(
      await failure(backend.nodeDetail({ ...q, path }, { axis: "message", key: msg?.key ?? 0 })),
    ).toBe("missingGeneration");
    const d = await backend.nodeDetail(
      { ...q, path, generation: l2.generation },
      { axis: "message", key: msg?.key ?? 0 },
    );
    expect(d.node.count).toBe(1);
  });

  it("reports not scanned attachments for the ipv6 group", async () => {
    const level = await backend.queryLevel(query(["domain", "message"], { limit: 500 }));
    const v6 = level.nodes.find((n) => n.hostKind === "ipv6");
    const d = await backend.nodeDetail(query(["domain", "message"]), {
      axis: "domain",
      key: v6?.key ?? 0,
    });
    expect(d.attachments.scanned).toBe(0);
  });

  it("rejects bad queries with the codes of spec 5.1, all known", async () => {
    expect(await failure(backend.queryLevel(query([])))).toBe("emptyGroupBy");
    expect(await failure(backend.queryLevel(query(["domain", "domain"])))).toBe("duplicateAxis");
    expect(await failure(backend.queryLevel(query(["message", "domain"])))).toBe("messageNotLast");
    expect(
      await failure(backend.queryLevel(query(["domain"], { path: [{ axis: "domain", key: 1 }] }))),
    ).toBe("pathTooDeep");
    expect(
      await failure(
        backend.queryLevel(query(["domain", "sender"], { path: [{ axis: "sender", key: 1 }] })),
      ),
    ).toBe("pathAxisMismatch");
    expect(
      await failure(
        backend.queryLevel(
          query(["domain", "sender"], { path: [{ axis: "domain", key: 999_999 }] }),
        ),
      ),
    ).toBe("unknownKey");
    expect(await failure(backend.queryLevel(query(["domain", "sender"], { generation: 7 })))).toBe(
      "staleGeneration",
    );
    for (const code of [
      "emptyGroupBy",
      "duplicateAxis",
      "messageNotLast",
      "pathTooDeep",
      "pathAxisMismatch",
      "unknownKey",
      "staleGeneration",
    ]) {
      expect(ERROR_CODES).toContain(code);
    }
  });

  it("must be initialized, and can fail init once for the error screens", async () => {
    const fresh = await createMockBackend({ latencyMs: 0 });
    expect(await failure(fresh.queryLevel(query(["domain"])))).toBe("notInitialized");
    const failing = await createMockBackend({
      latencyMs: 0,
      failInit: { code: "timeout", message: "x", details: { secs: 10 } },
    });
    expect(await failure(failing.init(CONFIG))).toBe("timeout");
    await expect(failing.init(CONFIG)).resolves.toBeDefined(); // the retry succeeds
  });

  it("can serve an empty dataset", async () => {
    const empty = await createMockBackend({ latencyMs: 0, empty: true });
    await empty.init(CONFIG);
    const level = await empty.queryLevel(query(["domain", "message"]));
    expect(level.nodes).toEqual([]);
    expect(level.totals).toEqual({ count: 0, bytes: 0, unread: 0 });
  });
});
