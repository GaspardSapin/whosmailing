// QA of step 2, wasm layer (spec docs/specs/02-ui.md section 13.2). The real wasm engine must answer 120
// generated queries (and a detail for each) on the contract data with exactly the digest that the sequential
// bridge (`crates/bridge/tests/qa_step2.rs`) and the parallel Tauri core (`app/src-tauri/tests/qa_shell.rs`)
// pin. The generator, the canonical text and the FNV-1a 64 digest are the TypeScript twins of the Rust ones:
// if one side drifts the digest differs on all three. Also: hostile payloads through the wasm boundary and a
// one-million-message timing record. Needs `make wasm-pkg`.
import { beforeAll, describe, expect, it } from "vitest";
import { BackendFailure } from "@/backend/backend";
import type { Engine } from "@/backend/engine";
import { loadNodeEngine, wasmPackageExists } from "@/backend/worker/nodeEngine";
import type { Axis, Query } from "@/backend/types";

const DIGEST = 0xfbbb73b93168a8d8n;
const COUNT = 222;

/** xorshift64* with the same constants as the Rust test. */
class Rng {
  private x: bigint;
  constructor(seed: bigint) {
    this.x = seed;
  }
  next(): bigint {
    let x = this.x;
    x ^= x >> 12n;
    x = (x ^ (x << 25n)) & 0xffffffffffffffffn;
    x ^= x >> 27n;
    this.x = x;
    return (x * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn;
  }
  below(n: number): number {
    return Number(((this.next() >> 11n) % BigInt(n)) as bigint);
  }
  pick<T>(items: readonly T[]): T {
    return items[this.below(items.length)] as T;
  }
}

function base(groupBy: Axis[]): Query {
  return {
    surface: "size",
    box: "all",
    read: "all",
    sources: [],
    groupBy,
    path: [],
    search: null,
    limit: 50,
    sort: "surface",
    descending: true,
    generation: null,
  };
}

function crossQueries(): [string, Query][] {
  const boxes = ["all", "received", "sent"] as const;
  const reads = ["all", "unread", "read"] as const;
  const sorts = ["surface", "count", "bytes", "lastDate", "label"] as const;
  const groupBys: Axis[][] = [
    ["domain", "sender", "message"],
    ["sender", "message"],
    ["subdomain", "year", "message"],
    ["year", "domain", "message"],
    ["label", "domain", "message"],
    ["domain", "label", "sender", "message"],
    ["message"],
  ];
  const r = new Rng(0x5eed5eed12345678n);
  const out: [string, Query][] = [];
  for (let i = 0; i < 120; i += 1) {
    const g = r.pick(groupBys);
    const q = base([...g]);
    q.surface = r.below(2) === 0 ? "size" : "count";
    q.box = r.pick(boxes);
    q.read = r.pick(reads);
    q.sort = r.pick(sorts);
    q.descending = r.below(2) === 0;
    q.limit = r.pick([1, 3, 25, 200, 500] as const);
    q.sources = r.below(3) === 0 ? [r.pick([0, 1] as const)] : [];
    out.push([`level-${i}`, q]);
  }
  return out;
}

function canonical(v: unknown, key: string | null = null): string {
  if (Array.isArray(v)) return `[${v.map((x) => canonical(x)).join(",")}]`;
  if (v !== null && typeof v === "object") {
    const o = v as Record<string, unknown>;
    return `{${Object.keys(o)
      .sort()
      .map((k) => `${JSON.stringify(k)}:${canonical(o[k], k)}`)
      .join(",")}}`;
  }
  if (typeof v === "number" && (key === "elapsedUs" || key === "loadMs")) return "0";
  if (typeof v === "number" && key === "shareOfLevel") return String(Math.round(v * 1e9));
  return JSON.stringify(v);
}

const MASK = 0xffffffffffffffffn;
function fnv(text: string, h: bigint): bigint {
  for (const b of new TextEncoder().encode(text)) {
    h ^= BigInt(b);
    h = (h * 0x00000100000001b3n) & MASK;
  }
  return h;
}

describe.skipIf(!wasmPackageExists())("wasm engine, generated queries", () => {
  let engine: Engine;
  beforeAll(async () => {
    engine = await loadNodeEngine();
    engine.init({ source: "contract", demoCount: null, demoSeed: null });
  });

  it("reproduces the digest of the sequential bridge and of the parallel Tauri core", () => {
    let h = 0xcbf29ce484222325n;
    let count = 0;
    for (const [name, q] of crossQueries()) {
      const text = engine.callText("queryLevel", JSON.stringify(q));
      const level = JSON.parse(text) as { axis: Axis; nodes: { key: number }[] };
      h = fnv(name, h);
      h = fnv(canonical({ ok: level }), h);
      count += 1;
      const first = level.nodes[0];
      if (first && q.path.length + 1 < q.groupBy.length) {
        const d = JSON.parse(
          engine.callText(
            "nodeDetail",
            JSON.stringify({ query: q, node: { axis: level.axis, key: first.key } }),
          ),
        ) as unknown;
        h = fnv(canonical({ ok: d }), h);
        count += 1;
      }
    }
    expect(count).toBe(COUNT);
    expect(h.toString(16)).toBe(DIGEST.toString(16));
  });

  it("hostile payloads cross the wasm boundary as envelopes, never as a trap", () => {
    const q = JSON.stringify(base(["domain", "message"]));
    const payloads = [
      "",
      "null",
      "{",
      "\u0000",
      "[".repeat(100_000),
      q.replace('"search":null', '"search":"\\ud800"'),
      q.replace('"limit":50', '"limit":4294967296'),
      q.replace('"limit":50', '"limit":-1'),
      JSON.stringify({ ...base(["domain", "message"]), search: "é".repeat(1 << 20) }),
      JSON.stringify({
        ...base(["domain", "message"]),
        path: Array.from({ length: 100_000 }, () => ({ axis: "domain", key: 1 })),
      }),
    ];
    for (const p of payloads) {
      for (const op of ["queryLevel", "nodeDetail", "nope", ""]) {
        const env = engine.callEnvelope(op, p);
        const v = JSON.parse(env) as { ok?: unknown; error?: { code: string } };
        expect(Boolean(v.ok) !== Boolean(v.error), `${op}: ${env.slice(0, 80)}`).toBe(true);
      }
    }
    // the engine still answers after the abuse
    expect(engine.queryLevel(base(["domain", "message"])).nodes.length).toBeGreaterThan(0);
  });

  it("engine errors are BackendFailure with the bridge's codes", () => {
    let caught: unknown;
    try {
      engine.queryLevel({ ...base(["domain", "domain"]) });
    } catch (e) {
      caught = e;
    }
    expect(caught).toBeInstanceOf(BackendFailure);
    expect((caught as BackendFailure).error.code).toBe("duplicateAxis");
    expect(() => engine.init({ source: "demo", demoCount: 0, demoSeed: null })).toThrow(
      BackendFailure,
    );
    // a refused reload keeps the loaded data
    expect(engine.queryLevel(base(["domain", "message"])).totals.count).toBeGreaterThan(0);
  });

  it("contract data reload is idempotent", () => {
    const a = engine.queryLevel(base(["domain", "message"]));
    engine.init({ source: "contract", demoCount: null, demoSeed: null });
    const b = engine.queryLevel(base(["domain", "message"]));
    expect({ ...a, elapsedUs: 0 }).toEqual({ ...b, elapsedUs: 0 });
  });
});

describe.skipIf(!wasmPackageExists())("wasm engine, 1,000,000 messages (spec 13.4 record)", () => {
  it("level changes stay inside the 250 ms browser budget; numbers are printed", async () => {
    const engine = await loadNodeEngine();
    const t0 = performance.now();
    const info = engine.init({ source: "demo", demoCount: 1_000_000, demoSeed: null });
    const initMs = performance.now() - t0;
    expect(info.stats.rows).toBe(1_000_000);
    const shapes: [string, Query][] = [
      ["domain,sender", { ...base(["domain", "sender", "message"]), limit: 200 }],
      ["sender", { ...base(["sender", "message"]), limit: 200 }],
      ["subdomain", { ...base(["subdomain", "message"]), limit: 200 }],
      ["year", { ...base(["year", "message"]), limit: 200 }],
      ["label", { ...base(["label", "message"]), limit: 200 }],
      [
        "domain sent unread",
        { ...base(["domain", "message"]), limit: 200, box: "sent", read: "unread" },
      ],
      [
        "domain count list 500",
        {
          ...base(["domain", "message"]),
          limit: 500,
          surface: "count",
          sort: "label",
          descending: false,
        },
      ],
      ["domain search", { ...base(["domain", "message"]), limit: 200, search: "a" }],
      ["message leaf", { ...base(["message"]), limit: 500 }],
    ];
    // Timing policy (as crates/headers/tests/linear_cases.rs): warm-up, best of N, and a reading over the budget
    // is re-measured (samples accumulate, so the best only moves toward the true cost) before the test fails.
    // The budget itself is not loosened: a shape passes when its BEST sample is under 250 ms, so one scheduler
    // hiccup or a parallel build cannot fail it, while a slow implementation is over budget in every round.
    const BUDGET_MS = 250; // spec 13.4: browser budget (model + parse, no layout/paint)
    const RUNS = 7;
    const ROUNDS = 5;
    const timeOnce = (q: Query): { ms: number; bytes: number } => {
      const s = performance.now();
      const text = engine.callText("queryLevel", JSON.stringify(q));
      const parsed = JSON.parse(text) as unknown;
      const ms = performance.now() - s;
      expect(parsed).toBeTruthy();
      return { ms, bytes: text.length };
    };
    const rows: string[] = [];
    const overBudget: string[] = [];
    for (const [name, q] of shapes) {
      for (let i = 0; i < 3; i += 1) timeOnce(q); // warm-up: caches, allocator, wasm tier-up
      const samples: number[] = [];
      let bytes = 0;
      for (let round = 0; round < ROUNDS; round += 1) {
        for (let i = 0; i < RUNS; i += 1) {
          const r = timeOnce(q);
          samples.push(r.ms);
          bytes = r.bytes;
        }
        if (Math.min(...samples) < BUDGET_MS) break;
      }
      samples.sort((a, b) => a - b);
      const best = samples[0] as number;
      const p50 = samples[Math.floor(samples.length / 2)] as number;
      if (!(best < BUDGET_MS)) overBudget.push(`${name}: best ${best.toFixed(1)} ms`);
      rows.push(
        `${name.padEnd(24)} best ${best.toFixed(1)} ms  p50 ${p50.toFixed(1)} ms  json ${(bytes / 1024).toFixed(0)} KB  (${samples.length} samples)`,
      );
    }
    console.log(`QA wasm 1M: init ${initMs.toFixed(0)} ms\n${rows.join("\n")}`);
    expect(overBudget, `over the ${BUDGET_MS} ms budget in every round`).toEqual([]);
  }, 600_000);
});
