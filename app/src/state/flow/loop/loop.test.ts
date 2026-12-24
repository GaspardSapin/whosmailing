import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BackendFailure, type Backend } from "@/backend/backend";
import type { BackendError, LevelResult, NodeDetail, PathStep, Query } from "@/backend/types";
import { makeDetail, makeInfo, makeLevel, makeNodes } from "@/test/fixtures";
import { createBackendStore } from "../../stores/backend";
import { createLevelStore } from "../../stores/level";
import { startDataLoop } from "./loop";
import { createViewStore } from "../../stores/view";

interface Held<T> {
  resolve(v: T): void;
  reject(e: unknown): void;
}

/** A backend whose calls can be held and released, with a log of every query it received. */
function fakeBackend() {
  const levelCalls: Query[] = [];
  const detailCalls: { query: Query; node: PathStep }[] = [];
  const heldLevels: Held<LevelResult>[] = [];
  let hold = false;
  let failNext: BackendError | null = null;
  const backend: Backend = {
    mode: "mock",
    init: () => Promise.resolve(makeInfo()),
    queryLevel: (query) => {
      levelCalls.push(query);
      if (failNext) {
        const error = failNext;
        failNext = null;
        return Promise.reject(new BackendFailure(error));
      }
      const result = makeLevel(makeNodes(3), { generation: levelCalls.length });
      if (!hold) return Promise.resolve(result);
      return new Promise((resolve, reject) =>
        heldLevels.push({ resolve: () => resolve(result), reject }),
      );
    },
    nodeDetail: (query, node) => {
      detailCalls.push({ query, node });
      const detail: NodeDetail = makeDetail(makeNodes(3)[node.key - 1] ?? makeNodes(1)[0]!);
      return Promise.resolve(detail);
    },
    dispose: () => {},
  };
  return {
    backend,
    levelCalls,
    detailCalls,
    heldLevels,
    setHold: (v: boolean) => (hold = v),
    failNextWith: (e: BackendError) => (failNext = e),
  };
}

function setup() {
  const fake = fakeBackend();
  const view = createViewStore({ axes: ["domain", "sender"] });
  const level = createLevelStore();
  const backendState = createBackendStore();
  const toasts: BackendError[] = [];
  const stop = startDataLoop({
    backend: fake.backend,
    view,
    level,
    backendState,
    pushToast: (e) => toasts.push(e),
    now: () => 0,
  });
  const ready = () => backendState.setState({ status: "ready" });
  return { fake, view, level, backendState, toasts, stop, ready };
}

const flush = async (): Promise<void> => {
  for (let i = 0; i < 10; i += 1) await Promise.resolve();
};

describe("data loop", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("does nothing until the backend is ready, then queries once", async () => {
    const t = setup();
    t.view.getState().setSurface("count");
    expect(t.fake.levelCalls).toHaveLength(0);
    t.ready();
    await flush();
    expect(t.fake.levelCalls).toHaveLength(1);
    expect(t.fake.levelCalls[0]?.groupBy).toEqual(["domain", "sender", "message"]);
    expect(t.level.getState().levelStatus).toBe("ready");
    expect(t.level.getState().level?.nodes).toHaveLength(3);
    t.stop();
  });

  it("a filter change submits exactly one query; hover-like state changes submit none", async () => {
    const t = setup();
    t.ready();
    await flush();
    t.view.getState().setBox("sent");
    await flush();
    expect(t.fake.levelCalls).toHaveLength(2);
    t.view.getState().select({ kind: "node", key: 2 });
    t.view.getState().setSidebarOpen(false);
    t.view.getState().setDetailOpen(false);
    await flush();
    expect(t.fake.levelCalls).toHaveLength(2);
    t.stop();
  });

  it("10 rapid changes give at most 2 backend calls and the last one wins", async () => {
    const t = setup();
    t.ready();
    await flush();
    t.fake.levelCalls.length = 0;
    t.fake.setHold(true);
    const kinds = [
      "sent",
      "received",
      "all",
      "sent",
      "received",
      "all",
      "sent",
      "received",
      "all",
      "sent",
    ] as const;
    for (const box of kinds) t.view.getState().setBox(box);
    expect(t.fake.levelCalls.length).toBeLessThanOrEqual(1); // one in flight, the rest coalesced
    t.fake.heldLevels.shift()?.resolve({} as LevelResult);
    await flush();
    t.fake.heldLevels.shift()?.resolve({} as LevelResult);
    await flush();
    expect(t.fake.levelCalls.length).toBeLessThanOrEqual(2);
    expect(t.fake.levelCalls.at(-1)?.box).toBe("sent");
    expect(t.level.getState().levelQuery?.box).toBe("sent");
    t.stop();
  });

  it("applies the selection policy when a level arrives", async () => {
    const t = setup();
    t.ready();
    await flush();
    expect(t.view.getState().selected).toEqual({ kind: "node", key: 1 });
    t.view.getState().select({ kind: "node", key: 3 });
    t.view.getState().setRead("unread");
    await flush();
    expect(t.view.getState().selected).toEqual({ kind: "node", key: 3 }); // kept: still in the level
    t.view.getState().select({ kind: "node", key: 42 });
    t.view.getState().setRead("read");
    await flush();
    expect(t.view.getState().selected).toEqual({ kind: "node", key: 1 }); // fallback
    t.stop();
  });

  it("asks for the detail of a selected node after the debounce, with the level generation", async () => {
    const t = setup();
    t.ready();
    await flush();
    expect(t.fake.detailCalls).toHaveLength(0); // debounced
    expect(t.level.getState().detailStatus).toBe("loading");
    await vi.advanceTimersByTimeAsync(60);
    await flush();
    expect(t.fake.detailCalls).toHaveLength(1);
    expect(t.fake.detailCalls[0]?.node).toEqual({ axis: "domain", key: 1 });
    expect(t.fake.detailCalls[0]?.query.generation).toBe(1);
    expect(t.level.getState().detailStatus).toBe("ready");
    expect(t.level.getState().detail).not.toBeNull();
    t.stop();
  });

  it("walking the selection quickly queries the detail once", async () => {
    const t = setup();
    t.ready();
    await flush();
    await vi.advanceTimersByTimeAsync(60);
    t.fake.detailCalls.length = 0;
    t.view.getState().select({ kind: "node", key: 2 });
    t.view.getState().select({ kind: "node", key: 3 });
    await vi.advanceTimersByTimeAsync(80);
    await flush();
    expect(t.fake.detailCalls).toHaveLength(1);
    expect(t.fake.detailCalls[0]?.node.key).toBe(3);
    t.stop();
  });

  it("no detail query for `others` or for an empty selection, and the detail is cleared", async () => {
    const t = setup();
    t.ready();
    await flush();
    await vi.advanceTimersByTimeAsync(60);
    await flush();
    t.fake.detailCalls.length = 0;
    t.view.getState().select({ kind: "others" });
    await vi.advanceTimersByTimeAsync(200);
    await flush();
    expect(t.fake.detailCalls).toHaveLength(0);
    expect(t.level.getState().detail).toBeNull();
    expect(t.level.getState().detailStatus).toBe("idle");
    t.stop();
  });

  it("drops a detail whose level changed in the meantime", async () => {
    const t = setup();
    t.ready();
    await flush();
    await vi.advanceTimersByTimeAsync(60);
    await flush();
    const first = t.level.getState().detail;
    t.view.getState().select({ kind: "node", key: 2 });
    await vi.advanceTimersByTimeAsync(60);
    t.view.getState().setBox("sent"); // a new level arrives before the detail of key 2 is applied
    await flush();
    await vi.advanceTimersByTimeAsync(200);
    await flush();
    // The detail on screen belongs to the selection of the newest level.
    const detail = t.level.getState().detail;
    expect(detail).not.toBeNull();
    expect(detail).not.toBe(first);
    t.stop();
  });

  it("retries once, silently, on staleGeneration", async () => {
    const t = setup();
    t.fake.failNextWith({ code: "staleGeneration", message: "", details: null });
    t.ready();
    await flush();
    expect(t.fake.levelCalls).toHaveLength(2);
    expect(t.level.getState().levelStatus).toBe("ready");
    expect(t.toasts).toHaveLength(0);
    t.stop();
  });

  it("unknownKey toasts and resets the path to the root", async () => {
    const t = setup();
    t.ready();
    await flush();
    t.fake.failNextWith({ code: "unknownKey", message: "", details: null });
    t.view.getState().drill({ axis: "domain", key: 1, displayLabel: "d1.com", drillable: true });
    await flush();
    expect(t.toasts.map((e) => e.code)).toEqual(["unknownKey"]);
    expect(t.view.getState().path).toEqual([]);
    await flush();
    expect(t.level.getState().levelStatus).toBe("ready");
    t.stop();
  });

  it("a boot-class error shows the boot error screen and keeps the previous level", async () => {
    const t = setup();
    t.ready();
    await flush();
    t.fake.failNextWith({ code: "timeout", message: "", details: { secs: 10 } });
    t.view.getState().setBox("sent");
    await flush();
    expect(t.backendState.getState().status).toBe("error");
    expect(t.backendState.getState().error?.code).toBe("timeout");
    expect(t.level.getState().level).not.toBeNull();
    expect(t.toasts).toHaveLength(0);
    t.stop();
  });

  it("any other error toasts, keeps the previous level and can be retried", async () => {
    const t = setup();
    t.ready();
    await flush();
    t.fake.failNextWith({ code: "internal", message: "", details: null });
    t.view.getState().setBox("sent");
    await flush();
    expect(t.toasts.map((e) => e.code)).toEqual(["internal"]);
    expect(t.level.getState().levelStatus).toBe("error");
    expect(t.level.getState().level).not.toBeNull();
    t.view.getState().setBox("sent"); // same value: no state change, no query
    t.view.getState().setRead("unread");
    await flush();
    expect(t.level.getState().levelStatus).toBe("ready");
    t.stop();
  });

  it("re-queries after the backend reloads with an identical query", async () => {
    const t = setup();
    t.ready();
    await flush();
    expect(t.fake.levelCalls).toHaveLength(1);
    t.backendState.setState({ status: "loading" });
    t.backendState.setState({ status: "ready" });
    await flush();
    expect(t.fake.levelCalls).toHaveLength(2);
    t.stop();
  });

  it("stop() ends every subscription", async () => {
    const t = setup();
    t.ready();
    await flush();
    t.stop();
    t.view.getState().setBox("sent");
    await flush();
    expect(t.fake.levelCalls).toHaveLength(1);
  });

  it("records a timing per applied level", async () => {
    const t = setup();
    t.ready();
    await flush();
    expect(t.level.getState().lastTimings.filter((x) => x.kind === "level")).toHaveLength(1);
    t.level.getState().recordRender(1.5, 2.5);
    const timing = t.level.getState().lastTimings.find((x) => x.kind === "level");
    expect(timing).toMatchObject({ layoutMs: 1.5, paintMs: 2.5 });
    t.stop();
  });
});
