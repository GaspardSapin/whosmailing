// The data loop and the in-place reload of the backend store (spec docs/specs/04-scan.md section 11.1 point 3): a
// scan appends rows without changing the query, so a new `revision` must make the loop query the level again.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "@/backend/backend";
import type { InitConfig, Query } from "@/backend/types";
import { makeInfo, makeLevel, makeNodes } from "@/test/fixtures";
import { createBackendStore } from "../../stores/backend";
import { createLevelStore } from "../../stores/level";
import { createViewStore } from "../../stores/view";
import { startDataLoop } from "./loop";

const ACCOUNT: InitConfig = { source: "account", demoCount: null, demoSeed: null };

const flush = async (): Promise<void> => {
  for (let i = 0; i < 10; i += 1) await Promise.resolve();
};

function setup() {
  const queries: Query[] = [];
  const inits: InitConfig[] = [];
  const backend: Backend = {
    mode: "mock",
    init: (config) => {
      inits.push(config);
      return Promise.resolve(makeInfo());
    },
    queryLevel: (query) => {
      queries.push(query);
      return Promise.resolve(makeLevel(makeNodes(3), { generation: 1 }));
    },
    nodeDetail: () => Promise.reject(new Error("no detail expected")),
    dispose: () => {},
  };
  const view = createViewStore({ axes: ["domain", "sender"] });
  const level = createLevelStore();
  const backendState = createBackendStore();
  const stop = startDataLoop({ backend, view, level, backendState, now: () => 0 });
  return { backend, queries, inits, view, level, backendState, stop };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("reload", () => {
  it("queries the same level again after a reload, without the loading screen", async () => {
    const t = setup();
    await t.backendState
      .getState()
      .init(t.backend, { source: "auto", demoCount: null, demoSeed: null });
    await flush();
    expect(t.queries).toHaveLength(1);
    const statuses: string[] = [];
    t.backendState.subscribe((s) => statuses.push(s.status));

    await expect(t.backendState.getState().reload(ACCOUNT)).resolves.toBe(true);
    await flush();
    expect(t.queries).toHaveLength(2);
    expect(t.queries[1]).toEqual(t.queries[0]); // same query, asked again
    expect(t.backendState.getState().revision).toBe(1);
    expect(statuses.every((s) => s === "ready")).toBe(true);
    expect(t.inits.at(-1)).toEqual(ACCOUNT);
    t.stop();
  });

  it("does not query again when the state changes but the revision does not", async () => {
    const t = setup();
    await t.backendState
      .getState()
      .init(t.backend, { source: "auto", demoCount: null, demoSeed: null });
    await flush();
    t.backendState.setState({ error: null });
    await flush();
    expect(t.queries).toHaveLength(1);
    t.stop();
  });

  it("latest wins: a reload superseded by a newer one changes nothing", async () => {
    const t = setup();
    await t.backendState
      .getState()
      .init(t.backend, { source: "auto", demoCount: null, demoSeed: null });
    const held: ((version: string) => void)[] = [];
    t.backendState.setState({
      backend: {
        ...t.backend,
        init: () =>
          new Promise((resolve) => {
            held.push((version) => resolve(makeInfo({ version })));
          }),
      },
    });
    const first = t.backendState.getState().reload(ACCOUNT);
    const second = t.backendState.getState().reload(ACCOUNT);
    const third = t.backendState.getState().reload(ACCOUNT);
    await flush();
    expect(held).toHaveLength(1); // one in flight; the newer ones wait, the middle one is replaced
    held[0]?.("first");
    await flush();
    await expect(first).resolves.toBe(false);
    await expect(second).resolves.toBe(false);
    expect(t.backendState.getState().revision).toBe(0);
    expect(held).toHaveLength(2);
    held[1]?.("third");
    await expect(third).resolves.toBe(true);
    expect(t.backendState.getState().info?.version).toBe("third");
    expect(t.backendState.getState().revision).toBe(1);
    t.stop();
  });

  it("rejects with the backend error and keeps the previous data", async () => {
    const t = setup();
    await t.backendState
      .getState()
      .init(t.backend, { source: "auto", demoCount: null, demoSeed: null });
    const before = t.backendState.getState().info;
    t.backendState.setState({
      backend: { ...t.backend, init: () => Promise.reject(new Error("boom")) },
    });
    await expect(t.backendState.getState().reload(ACCOUNT)).rejects.toThrow("boom");
    expect(t.backendState.getState().info).toBe(before);
    expect(t.backendState.getState().status).toBe("ready");
    expect(t.backendState.getState().revision).toBe(0);
    t.stop();
  });

  it("does nothing before the backend is set", async () => {
    const store = createBackendStore();
    await expect(store.getState().reload(ACCOUNT)).resolves.toBe(false);
  });

  it("makes a later retry reload the source on screen", async () => {
    const t = setup();
    await t.backendState
      .getState()
      .init(t.backend, { source: "auto", demoCount: null, demoSeed: null });
    await t.backendState.getState().reload(ACCOUNT);
    await t.backendState.getState().retry();
    expect(t.inits.at(-1)).toEqual(ACCOUNT);
    t.stop();
  });
});
