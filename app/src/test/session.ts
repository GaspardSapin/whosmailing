// The scripted session of spec 02-ui section 13.3, shared by `state/flow/session.test.ts` (mock backend) and
// `state/flow/session.headless.test.ts` (real wasm engine): boot, default level, box, read, drill twice, add an axis,
// search, list sort, go up twice, with the real stores and the real data loop. After every step it asserts
// the invariants of the spec. It records timings and asserts none.
import { expect, vi } from "vitest";
import type { Backend } from "@/backend/backend";
import type { InitConfig, LevelResult } from "@/backend/types";
import { createBackendStore } from "@/state/stores/backend";
import { createLevelStore } from "@/state/stores/level";
import { startDataLoop } from "@/state/flow/loop";
import { buildQuery, limitFor } from "@/state/flow/query";
import { createViewStore } from "@/state/stores/view";

export interface SessionResult {
  steps: { name: string; level: LevelResult; ms: number }[];
  queryCount: number;
  toasts: string[];
}

export async function runScriptedSession(
  backend: Backend,
  config: InitConfig,
): Promise<SessionResult> {
  let queryCount = 0;
  const counted: Backend = {
    mode: backend.mode,
    init: (c) => backend.init(c),
    queryLevel: (q) => {
      queryCount += 1;
      return backend.queryLevel(q);
    },
    nodeDetail: (q, n) => backend.nodeDetail(q, n),
    dispose: () => backend.dispose(),
  };
  const view = createViewStore({ axes: ["domain", "sender"] }, { debounceMs: 0 });
  const level = createLevelStore();
  const backendState = createBackendStore();
  const toasts: string[] = [];
  const stop = startDataLoop({
    backend: counted,
    view,
    level,
    backendState,
    pushToast: (e) => toasts.push(e.code),
  });
  const steps: SessionResult["steps"] = [];

  /** Waits until the level on screen answers the current view state, then checks the invariants. */
  async function settle(
    name: string,
    expectedQueries: number,
    before: number,
  ): Promise<LevelResult> {
    const started = performance.now();
    await vi.waitFor(
      () => {
        const v = view.getState();
        const want = JSON.stringify(buildQuery(v, limitFor(v.view), null));
        const s = level.getState();
        expect(s.levelStatus).toBe("ready");
        expect(JSON.stringify(s.levelQuery)).toBe(want);
      },
      { timeout: 20_000, interval: 5 },
    );
    const ms = performance.now() - started;
    const s = level.getState();
    const result = s.level;
    if (result === null) throw new Error(`${name}: no level`);
    steps.push({ name, level: result, ms });

    expect(queryCount - before, `${name}: level queries`).toBe(expectedQueries);
    expect(s.levelError, name).toBeNull();
    expect(toasts, name).toEqual([]);
    expect(result.depth, `${name}: depth`).toBe(view.getState().path.length);
    expect(result.axis, `${name}: axis`).toBe(
      [...view.getState().axes, "message"][view.getState().path.length],
    );
    // nodes + others add up to the totals, except on the multi-membership label axis
    if (!result.multiMembership) {
      const sum = { count: 0, bytes: 0, unread: 0 };
      for (const n of result.nodes) {
        sum.count += n.count;
        sum.bytes += n.bytes;
        sum.unread += n.unread;
      }
      if (result.others) {
        sum.count += result.others.count;
        sum.bytes += result.others.bytes;
        sum.unread += result.others.unread;
      }
      if (view.getState().searchApplied === "") expect(sum, `${name}: sums`).toEqual(result.totals);
    }
    // selection policy: a node of the level, or null for an empty level
    const sel = view.getState().selected;
    if (result.nodes.length === 0) expect(sel, `${name}: selection`).toBeNull();
    else
      expect(
        sel?.kind === "node" && result.nodes.some((n) => n.key === sel.key),
        `${name}: selection`,
      ).toBe(true);
    // breadcrumb labels are display labels
    expect(view.getState().path.every((c) => typeof c.label === "string")).toBe(true);
    return result;
  }

  async function step(
    name: string,
    act: () => void | Promise<void>,
    expectedQueries = 1,
  ): Promise<LevelResult> {
    const before = queryCount;
    await act();
    return settle(name, expectedQueries, before);
  }

  try {
    backendState
      .getState()
      .init(counted, config)
      .catch(() => {});
    await vi.waitFor(() => expect(backendState.getState().status).toBe("ready"), {
      timeout: 60_000,
      interval: 10,
    });
    await settle("boot", 1, 0);
    const act = view.getState();

    await step("box sent", () => act.setBox("sent"));
    await step("read unread", () => act.setRead("unread"));
    await step("box all", () => act.setBox("all"));
    await step("read all", () => act.setRead("all"));

    let l = level.getState().level;
    const d1 = l?.nodes.find((n) => n.drillable);
    if (!d1) throw new Error("no drillable node at the root");
    await step("drill domain", () => act.drill(d1));
    expect(view.getState().path.map((c) => c.label)).toEqual([d1.displayLabel]);

    l = level.getState().level;
    const d2 = l?.nodes.find((n) => n.drillable);
    if (!d2) throw new Error("no drillable node at depth 1");
    await step("drill sender", () => act.drill(d2));
    expect(view.getState().path).toHaveLength(2);
    expect(level.getState().level?.axis).toBe("message");

    await step("add axis year", () => act.addAxis("year"));
    expect(view.getState().path).toHaveLength(2);

    await step("search", async () => {
      act.setSearch("a");
      await vi.waitFor(() => expect(view.getState().searchApplied).toBe("a"));
    });
    await step("list view", () => act.setView("list"));
    await step("list sort", () => act.setListSort("count"));
    await step("clear search", async () => {
      act.setSearch("");
      await vi.waitFor(() => expect(view.getState().searchApplied).toBe(""));
    });

    await step("up", () => act.goTo(1));
    await step("up again", () => act.goTo(0));
    expect(view.getState().path).toEqual([]);

    // the detail of the selected node arrives
    await vi.waitFor(() => expect(level.getState().detailStatus).toBe("ready"), {
      timeout: 20_000,
    });
    expect(level.getState().detail?.node.key).toBe(
      view.getState().selected?.kind === "node"
        ? (view.getState().selected as { key: number }).key
        : -1,
    );
  } finally {
    stop();
  }
  return { steps, queryCount, toasts };
}
