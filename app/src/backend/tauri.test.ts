// Unit tests of the Tauri transport: command names, argument keys, error mapping (spec section 4.1).
import { describe, expect, it, vi } from "vitest";
import { BackendFailure, ERROR_CODES } from "./backend";
import { createTauriBackend, type InvokeFn } from "./tauri";
import type { InitConfig, PathStep, Query } from "./types";

const config: InitConfig = { source: "auto", demoCount: null, demoSeed: null };
const query: Query = {
  surface: "size",
  box: "all",
  read: "all",
  sources: [],
  groupBy: ["domain", "sender"],
  path: [],
  search: null,
  limit: 200,
  sort: "surface",
  descending: true,
  generation: null,
};
const node: PathStep = { axis: "domain", key: 3 };

async function failureOf(p: Promise<unknown>): Promise<BackendFailure> {
  try {
    await p;
  } catch (e) {
    expect(e).toBeInstanceOf(BackendFailure);
    return e as BackendFailure;
  }
  throw new Error("expected a rejection");
}

describe("createTauriBackend", () => {
  it("reports the tauri mode", async () => {
    const backend = await createTauriBackend(vi.fn());
    expect(backend.mode).toBe("tauri");
  });

  it("calls the three commands with the argument keys of the spec", async () => {
    const invoke = vi.fn<InvokeFn>().mockResolvedValue({ ok: true });
    const backend = await createTauriBackend(invoke);
    await backend.init(config);
    await backend.queryLevel(query);
    await backend.nodeDetail(query, node);
    expect(invoke.mock.calls).toEqual([
      ["backend_init", { config }],
      ["backend_query_level", { query }],
      ["backend_node_detail", { query, node }],
    ]);
  });

  it("returns what the command resolves with, untouched", async () => {
    const level = { nodes: [], generation: 4 };
    const backend = await createTauriBackend(vi.fn<InvokeFn>().mockResolvedValue(level));
    await expect(backend.queryLevel(query)).resolves.toBe(level);
  });

  it("maps a serialized BackendError rejection to BackendFailure, details kept", async () => {
    const wire = { code: "timeout", message: "slow disk", details: { secs: 12 } };
    const backend = await createTauriBackend(vi.fn<InvokeFn>().mockRejectedValue(wire));
    const failure = await failureOf(backend.init(config));
    expect(failure.error).toEqual(wire);
    expect(failure.error.code).not.toBe("corrupt");
  });

  it("keeps every code of the contract as it is", async () => {
    for (const code of ERROR_CODES) {
      const wire = { code, message: "m", details: null };
      const backend = await createTauriBackend(vi.fn<InvokeFn>().mockRejectedValue(wire));
      const failure = await failureOf(backend.queryLevel(query));
      expect(failure.error.code).toBe(code);
    }
  });

  it("maps a bare string rejection to internal", async () => {
    const backend = await createTauriBackend(
      vi.fn<InvokeFn>().mockRejectedValue("command backend_init not allowed"),
    );
    const failure = await failureOf(backend.init(config));
    expect(failure.error.code).toBe("internal");
    expect(failure.error.message).toContain("not allowed");
    expect(failure.error.details).toBeNull();
  });

  it("maps an Error and an unknown value to internal", async () => {
    const a = await createTauriBackend(vi.fn<InvokeFn>().mockRejectedValue(new Error("boom")));
    expect((await failureOf(a.queryLevel(query))).error.code).toBe("internal");
    const b = await createTauriBackend(vi.fn<InvokeFn>().mockRejectedValue(undefined));
    expect((await failureOf(b.queryLevel(query))).error.code).toBe("internal");
  });

  it("rejects after dispose with backendUnavailable and never calls invoke", async () => {
    const invoke = vi.fn<InvokeFn>().mockResolvedValue({});
    const backend = await createTauriBackend(invoke);
    backend.dispose();
    backend.dispose();
    const failure = await failureOf(backend.nodeDetail(query, node));
    expect(failure.error.code).toBe("backendUnavailable");
    expect(invoke).not.toHaveBeenCalled();
  });

  it("uses @tauri-apps/api/core by default", async () => {
    const invoke = vi.fn().mockResolvedValue({ loaded: true });
    vi.doMock("@tauri-apps/api/core", () => ({ invoke }));
    try {
      vi.resetModules();
      const fresh = await import("./tauri");
      const backend = await fresh.createTauriBackend();
      await expect(backend.init(config)).resolves.toEqual({ loaded: true });
      expect(invoke).toHaveBeenCalledWith("backend_init", { config });
    } finally {
      vi.doUnmock("@tauri-apps/api/core");
      vi.resetModules();
    }
  });
});
