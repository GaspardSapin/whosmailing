// `backendState.refreshDetail()` (the attachments pass, spec docs/specs/06-attachments.md section 12.2 point 3): the
// data loop asks the detail of the selected node again, in place, and never queries the level.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "@/backend/backend";
import type { Query } from "@/backend/types";
import { makeDetail, makeInfo, makeLevel, makeNodes } from "@/test/fixtures";
import { createBackendStore } from "../../stores/backend";
import { createLevelStore } from "../../stores/level";
import { createViewStore } from "../../stores/view";
import { DETAIL_DEBOUNCE_MS, startDataLoop } from "./loop";

const flush = async (): Promise<void> => {
  for (let i = 0; i < 10; i += 1) await Promise.resolve();
};

function setup() {
  const queries: Query[] = [];
  let details = 0;
  const nodes = makeNodes(3);
  const backend: Backend = {
    mode: "mock",
    init: () => Promise.resolve(makeInfo()),
    queryLevel: (query) => {
      queries.push(query);
      return Promise.resolve(makeLevel(nodes, { generation: 1 }));
    },
    nodeDetail: () => {
      details += 1;
      const node = nodes[0];
      if (node === undefined) throw new Error("no node");
      return Promise.resolve(makeDetail(node));
    },
    dispose: () => {},
  };
  const view = createViewStore({ axes: ["domain", "sender"] });
  const level = createLevelStore();
  const backendState = createBackendStore();
  const stop = startDataLoop({ backend, view, level, backendState, now: () => 0 });
  return { backend, queries, details: () => details, view, level, backendState, stop, nodes };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("refreshDetail", () => {
  it("asks the detail of the selected node again without a level query or a loading state", async () => {
    const t = setup();
    await t.backendState
      .getState()
      .init(t.backend, { source: "auto", demoCount: null, demoSeed: null });
    await flush();
    const key = t.nodes[0]?.key ?? 0;
    t.view.getState().select({ kind: "node", key });
    await vi.advanceTimersByTimeAsync(DETAIL_DEBOUNCE_MS + 1);
    await flush();
    const before = t.details();
    expect(before).toBeGreaterThan(0);
    const levelQueries = t.queries.length;
    const statuses: string[] = [];
    t.level.subscribe((s) => statuses.push(s.detailStatus));

    t.backendState.getState().refreshDetail();
    await flush();
    expect(t.details()).toBe(before + 1);
    expect(t.queries).toHaveLength(levelQueries);
    expect(statuses).not.toContain("loading");
    expect(t.backendState.getState().revision).toBe(0);
    t.stop();
  });

  it("does nothing when no node is selected", async () => {
    const t = setup();
    await t.backendState
      .getState()
      .init(t.backend, { source: "auto", demoCount: null, demoSeed: null });
    await flush();
    t.view.getState().select(null);
    await flush();
    const before = t.details();
    t.backendState.getState().refreshDetail();
    await flush();
    expect(t.details()).toBe(before);
    t.stop();
  });
});
