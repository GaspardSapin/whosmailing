// Contract test, wasm layer (spec docs/specs/02-ui.md section 13.2): the real wasm engine must
// reproduce the golden files of `crates/bridge/tests/golden`, the same files the Rust `dispatch` test
// and the Tauri core test reproduce. Needs `make wasm-pkg`.
import { readFileSync } from "node:fs";
import { beforeAll, describe, expect, it } from "vitest";
import { ERROR_CODES, toBackendError } from "./backend";
import type { Engine } from "./engine";
import { loadNodeEngine, wasmPackageExists } from "./worker/nodeEngine";

const GOLDEN = new URL("../../../crates/bridge/tests/golden/", import.meta.url);

interface GoldenCase {
  name: string;
  group: string;
  op: string;
  request?: unknown;
  raw?: string;
  uninitialized?: boolean;
}

const cases = JSON.parse(readFileSync(new URL("cases.json", GOLDEN), "utf-8")) as GoldenCase[];

/** The same normalization as `whosmailing_bridge::normalize_response` (compared structurally). */
function normalize(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(normalize);
  if (v !== null && typeof v === "object") {
    const o = v as Record<string, unknown>;
    const isInfo = "palette" in o && "mode" in o;
    const out: Record<string, unknown> = {};
    for (const [k, child] of Object.entries(o)) {
      if (k === "elapsedUs" || k === "loadMs") out[k] = 0;
      else if (isInfo && (k === "mode" || k === "version")) out[k] = "*";
      else out[k] = normalize(child);
    }
    return out;
  }
  return v;
}

/** Compact JSON with sorted keys: byte-identical to what the Rust golden test sends (`serde_json::Value`). */
function canonical(v: unknown): string {
  if (Array.isArray(v)) return `[${v.map(canonical).join(",")}]`;
  if (v !== null && typeof v === "object") {
    const o = v as Record<string, unknown>;
    return `{${Object.keys(o)
      .sort()
      .map((k) => `${JSON.stringify(k)}:${canonical(o[k])}`)
      .join(",")}}`;
  }
  return JSON.stringify(v);
}

function payloadOf(c: GoldenCase): string {
  return c.raw ?? canonical(c.request);
}

/** Path and values of the first difference between two JSON values (readable failure message). */
function firstDiff(a: unknown, b: unknown, path = "$"): string | null {
  if (a === b) return null;
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object") {
    return `${path}: ${JSON.stringify(a)} !== ${JSON.stringify(b)}`;
  }
  const ka = Object.keys(a as object).sort();
  const kb = Object.keys(b as object).sort();
  if (ka.join() !== kb.join()) return `${path}: keys [${ka}] !== [${kb}]`;
  for (const k of ka) {
    const d = firstDiff(
      (a as Record<string, unknown>)[k],
      (b as Record<string, unknown>)[k],
      `${path}.${k}`,
    );
    if (d) return d;
  }
  return null;
}

const groups = new Map<string, Record<string, unknown>>();

/** The stored response of a case: `<group>.json` maps each case name to its normalized response. */
function golden(c: GoldenCase): unknown {
  let table = groups.get(c.group);
  if (!table) {
    table = JSON.parse(readFileSync(new URL(`${c.group}.json`, GOLDEN), "utf-8")) as Record<
      string,
      unknown
    >;
    groups.set(c.group, table);
  }
  if (!(c.name in table)) throw new Error(`${c.group}.json has no response for ${c.name}`);
  return table[c.name];
}

describe.skipIf(!wasmPackageExists())("contract (real wasm engine)", () => {
  let engine: Engine;

  beforeAll(async () => {
    engine = await loadNodeEngine();
  });

  function run(c: GoldenCase): unknown {
    const text =
      c.op === "init" ? engine.initEnvelope(payloadOf(c)) : engine.callEnvelope(c.op, payloadOf(c));
    return normalize(JSON.parse(text));
  }

  // The wasm state is global: the cases that expect "not initialized" run before the first init.
  it("reproduces the golden files", () => {
    const ordered = [
      ...cases.filter((c) => c.uninitialized),
      ...cases.filter((c) => !c.uninitialized),
    ];
    const mismatches: string[] = [];
    for (const c of ordered) {
      const diff = firstDiff(run(c), golden(c));
      if (diff) mismatches.push(`${c.name} ${diff}`);
    }
    expect(mismatches).toEqual([]);
  });

  it("only produces codes of ERROR_CODES", () => {
    for (const c of cases) {
      const v = golden(c) as { error?: { code: string } };
      if (v.error) expect(ERROR_CODES, c.name).toContain(v.error.code);
    }
  });

  it("maps an engine error envelope to a BackendFailure", () => {
    expect(() => engine.queryLevel({} as never)).toThrowError();
    try {
      engine.queryLevel({} as never);
    } catch (e) {
      expect(toBackendError(e).code).toBe("badRequest");
    }
  });

  it("keeps the session after a rejected init", () => {
    engine.init({ source: "contract", demoCount: null, demoSeed: null });
    expect(() => engine.init({ source: "demo", demoCount: 0, demoSeed: null })).toThrowError();
    const level = engine.queryLevel({
      surface: "size",
      box: "all",
      read: "all",
      sources: [],
      groupBy: ["domain", "message"],
      path: [],
      search: null,
      limit: 5,
      sort: "surface",
      descending: true,
      generation: null,
    });
    expect(level.totals.count).toBe(2000);
  });

  it("reports the engine version", () => {
    const info = engine.init({ source: "contract", demoCount: null, demoSeed: null });
    expect(info.version).toBe(engine.version());
    expect(info.mode).toBe("wasm");
    expect(info.loadMs).toBe(0);
  });
});

it.skipIf(wasmPackageExists())("needs the wasm package", () => {
  throw new Error("app/wasm-pkg is missing: run `make wasm-pkg`");
});
