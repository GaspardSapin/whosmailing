// The real wasm engine on a 100k demo (spec docs/specs/02-ui.md sections 4.2, 13.3 and 13.4):
// totals, drill-down, detail, reload, errors and the size of a level on the wire. Needs `make wasm-pkg`.
import { beforeAll, describe, expect, it } from "vitest";
import { BackendFailure } from "./backend";
import { createEngineBackend, type Engine } from "./engine";
import type { Axis, BackendInfo, LevelResult, Query } from "./types";
import { loadNodeEngine, wasmPackageExists } from "./worker/nodeEngine";

const COUNT = 100_000;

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

function sums(level: LevelResult): { count: number; bytes: number; unread: number } {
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

describe.skipIf(!wasmPackageExists())("demo data in the real wasm engine", () => {
  let engine: Engine;
  let info: BackendInfo;

  beforeAll(async () => {
    engine = await loadNodeEngine();
    info = engine.init({ source: "demo", demoCount: COUNT, demoSeed: null });
  });

  it("describes the demo source", () => {
    expect(info.source).toEqual({ kind: "demo", count: COUNT, seed: "5566811206569902414" });
    expect(info.stats.rows).toBe(COUNT);
    expect(info.stats.liveRows).toBe(COUNT);
    expect(info.accounts).toEqual([{ id: 0, email: "demo@gmail.com", sources: [0] }]);
    expect(info.palette.colors).toHaveLength(11);
    expect(info.mode).toBe("wasm");
  });

  it("sums nodes and others to the totals on every axis but label", () => {
    for (const axis of ["domain", "sender", "subdomain", "year"] as const) {
      const level = engine.queryLevel(query([axis, "message"]));
      expect(level.axis).toBe(axis);
      expect(level.depth).toBe(0);
      expect(level.totals.count).toBe(COUNT);
      expect(sums(level)).toEqual(level.totals);
      expect(level.nodes.length).toBeLessThanOrEqual(200);
      expect(level.multiMembership).toBe(false);
      expect(level.elapsedUs).toBe(0);
    }
    const label = engine.queryLevel(query(["label", "message"]));
    expect(label.multiMembership).toBe(true);
    expect(sums(label).count).toBeGreaterThanOrEqual(label.totals.count);
  });

  it("keeps a 201-node level under the 80 KB wire budget", () => {
    const text = engine.callText("queryLevel", JSON.stringify(query(["sender", "message"])));
    expect(text.length).toBeLessThan(80_000);
  });

  it("drills from a domain to its senders and to its messages", () => {
    const root = engine.queryLevel(query(["domain", "sender", "message"]));
    const top = root.nodes[0];
    expect(top?.drillable).toBe(true);
    if (!top) return;
    const senders = engine.queryLevel(
      query(["domain", "sender", "message"], { path: [{ axis: "domain", key: top.key }] }),
    );
    expect(senders.axis).toBe("sender");
    expect(senders.depth).toBe(1);
    expect(senders.totals.count).toBe(top.count);
    const sender = senders.nodes[0];
    if (!sender) throw new Error("no sender");
    const leaf = engine.queryLevel(
      query(["domain", "sender", "message"], {
        path: [
          { axis: "domain", key: top.key },
          { axis: "sender", key: sender.key },
        ],
        generation: senders.generation,
        limit: 50,
      }),
    );
    expect(leaf.axis).toBe("message");
    expect(leaf.nodes.every((n) => !n.drillable)).toBe(true);
    expect(leaf.totals.count).toBe(sender.count);
  });

  it("details a node: contiguous years, share in 0..1, at most 5 senders", () => {
    const q = query(["domain", "sender", "message"]);
    const root = engine.queryLevel(q);
    const top = root.nodes[0];
    if (!top) throw new Error("no node");
    const detail = engine.nodeDetail(q, { axis: "domain", key: top.key });
    expect(detail.node.key).toBe(top.key);
    expect(detail.shareOfLevel).toBeGreaterThan(0);
    expect(detail.shareOfLevel).toBeLessThanOrEqual(1);
    expect(detail.topSenders.length).toBeLessThanOrEqual(5);
    const years = detail.perYear.map((y) => y.year);
    expect(years[0]).toBe(detail.firstYear);
    expect(years.at(-1)).toBe(detail.lastYear);
    years.forEach((y, i) => i > 0 && expect(y).toBe((years[i - 1] ?? 0) + 1));
    expect(detail.perYear.reduce((a, y) => a + y.count, 0)).toBe(detail.node.count);
  });

  it("is deterministic: the same query gives the same level", () => {
    const q = query(["domain", "sender", "message"], { box: "sent", read: "unread" });
    expect(engine.queryLevel(q)).toEqual(engine.queryLevel(q));
  });

  it("applies the filters", () => {
    const all = engine.queryLevel(query(["domain", "message"]));
    const sent = engine.queryLevel(query(["domain", "message"], { box: "sent" }));
    const unread = engine.queryLevel(query(["domain", "message"], { read: "unread" }));
    expect(sent.totals.count).toBeLessThan(all.totals.count);
    expect(unread.totals.count).toBe(all.totals.unread);
    const none = engine.queryLevel(query(["domain", "message"], { search: "zzzz-no-match" }));
    expect(none.nodes).toEqual([]);
    expect(none.totals.count).toBe(0);
  });

  it("rejects bad requests without losing the session", () => {
    expect(() => engine.init({ source: "demo", demoCount: 0, demoSeed: null })).toThrowError(
      BackendFailure,
    );
    expect(() =>
      engine.init({ source: "demo", demoCount: 5_000_001, demoSeed: null }),
    ).toThrowError(BackendFailure);
    expect(() => engine.init({ source: "demo", demoCount: 5, demoSeed: "x" })).toThrowError(
      BackendFailure,
    );
    expect(() => engine.queryLevel(query([]))).toThrowError(BackendFailure);
    expect(engine.queryLevel(query(["domain", "message"])).totals.count).toBe(COUNT);
  });

  it("reloads with another size, then through a Backend", async () => {
    const backend = createEngineBackend(engine);
    const small = await backend.init({ source: "demo", demoCount: 1_000, demoSeed: "7" });
    expect(small.stats.rows).toBe(1_000);
    expect(small.source).toEqual({ kind: "demo", count: 1_000, seed: "7" });
    expect(small.loadMs).toBeGreaterThanOrEqual(0);
    const level = await backend.queryLevel(query(["year", "message"]));
    expect(level.totals.count).toBe(1_000);
    await expect(backend.queryLevel(query([]))).rejects.toBeInstanceOf(BackendFailure);
    backend.dispose();
    backend.dispose();
  });
});

it.skipIf(wasmPackageExists())("needs the wasm package", () => {
  throw new Error("app/wasm-pkg is missing: run `make wasm-pkg`");
});
