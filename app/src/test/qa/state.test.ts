// QA of step 2, state layer (spec docs/specs/02-ui.md section 8): the latest-wins scheduler under a random
// schedule, the view store under random action sequences, and the data loop against a backend that validates
// queries like the real one (path axes against `groupBy`), with out-of-order answers, disposal in flight, errors
// in the middle of a drill and a retry after a timeout.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BackendFailure, type Backend } from "@/backend/backend";
import type {
  BackendError,
  LevelResult,
  NodeDetail,
  NodeView,
  PathStep,
  Query,
} from "@/backend/types";
import { makeDetail, makeInfo, makeLevel, makeNode } from "@/test/fixtures";
import { createLatestWins, SUPERSEDED } from "@/state/flow/scheduler";
import { startDataLoop } from "@/state/flow/loop";
import { buildQuery } from "@/state/flow/query";
import { createBackendStore } from "@/state/stores/backend";
import { createLevelStore } from "@/state/stores/level";
import { createViewStore, type UserAxis } from "@/state/stores/view";
import { errorText } from "@/locale";

/** xorshift32 (deterministic, no Math.random). */
function rng(seed: number): () => number {
  let x = seed >>> 0 || 1;
  return () => {
    x ^= x << 13;
    x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5;
    x >>>= 0;
    return x / 4294967296;
  };
}

const flush = async (): Promise<void> => {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
};

// ---------------------------------------------------------------------------------------------------------
// scheduler: a random schedule of submissions and completions
// ---------------------------------------------------------------------------------------------------------

describe("scheduler under a random schedule", () => {
  it("never runs two jobs at once, backlog <= 2, newest delivered, older ones SUPERSEDED, errors of stale jobs dropped", async () => {
    for (let seed = 1; seed <= 200; seed += 1) {
      const rand = rng(seed * 7919);
      const q = createLatestWins<number>();
      let running = 0;
      let maxRunning = 0;
      const started: number[] = [];
      const open: { id: number; done: (ok: boolean) => void }[] = [];
      const outcomes = new Map<number, "value" | "error" | "superseded">();
      const promises: Promise<void>[] = [];
      let submitted = 0;
      for (let step = 0; step < 40; step += 1) {
        if (rand() < 0.55 || open.length === 0) {
          const id = submitted++;
          const p = q
            .submit(
              () =>
                new Promise<number>((resolve, reject) => {
                  running += 1;
                  maxRunning = Math.max(maxRunning, running);
                  started.push(id);
                  open.push({
                    id,
                    done: (ok) => {
                      running -= 1;
                      if (ok) resolve(id);
                      else reject(new Error(`job ${id}`));
                    },
                  });
                }),
            )
            .then(
              (v) => void outcomes.set(id, v === SUPERSEDED ? "superseded" : "value"),
              () => void outcomes.set(id, "error"),
            );
          promises.push(p);
        } else {
          const [job] = open.splice(Math.floor(rand() * open.length), 1);
          job?.done(rand() < 0.7);
        }
        await flush();
        expect(maxRunning, `seed ${seed}`).toBe(1);
      }
      // drain
      while (open.length > 0) {
        open.shift()?.done(rand() < 0.7);
        await flush();
      }
      await Promise.all(promises);
      expect(q.busy(), `seed ${seed}`).toBe(false);
      expect(outcomes.size, `seed ${seed}: every promise settles`).toBe(submitted);
      // the newest submission is always delivered (value or its own error), never SUPERSEDED
      expect(outcomes.get(submitted - 1), `seed ${seed}`).not.toBe("superseded");
      expect(new Set(started).size, `seed ${seed}: a job runs at most once`).toBe(started.length);
      // a job that never started was replaced while pending: it must be SUPERSEDED
      for (let id = 0; id < submitted; id += 1) {
        if (!started.includes(id))
          expect(outcomes.get(id), `seed ${seed} job ${id}`).toBe("superseded");
      }
      // started jobs are in submission order
      expect([...started].sort((a, b) => a - b)).toEqual(started);
    }
  });

  it("a synchronous throw in a job is a rejection, not a stuck queue", async () => {
    const q = createLatestWins<number>();
    await expect(
      q.submit(() => {
        throw new TypeError("boom");
      }),
    ).rejects.toThrow("boom");
    expect(q.busy()).toBe(false);
    await expect(q.submit(() => Promise.resolve(5))).resolves.toBe(5);
    await expect(
      q.submit(() => {
        throw "not an Error";
      }),
    ).rejects.toThrow("not an Error");
  });
});

// ---------------------------------------------------------------------------------------------------------
// view store: invariants under random actions
// ---------------------------------------------------------------------------------------------------------

const USER: UserAxis[] = ["domain", "sender", "year", "label", "subdomain"];

/** The nodes of the level the user would see for the current view state. */
function currentNodes(axes: readonly UserAxis[], depth: number): NodeView[] {
  const axis = [...axes, "message" as const][depth] ?? "message";
  return [1, 2, 3].map((k) =>
    makeNode({
      key: k,
      axis,
      label: `n${k}`,
      displayLabel: `n${k}`,
      drillable: depth < axes.length,
    }),
  );
}

describe("view store under random actions", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("axes stay 1..5, unique, never `message`; the path always matches the axes", () => {
    for (let seed = 1; seed <= 150; seed += 1) {
      const rand = rng(seed * 104729);
      const store = createViewStore({ axes: ["domain", "sender"] });
      for (let i = 0; i < 80; i += 1) {
        const s = store.getState();
        const r = rand();
        if (r < 0.2) s.addAxis(USER[Math.floor(rand() * USER.length)] as UserAxis);
        else if (r < 0.3) s.removeAxis(Math.floor(rand() * 7) - 1);
        else if (r < 0.45) s.moveAxis(Math.floor(rand() * 6) - 1, Math.floor(rand() * 6) - 1);
        else if (r < 0.7) {
          const nodes = currentNodes(s.axes, s.path.length);
          s.drill(nodes[Math.floor(rand() * nodes.length)] as NodeView);
        } else if (r < 0.8) s.goTo(Math.floor(rand() * 9) - 3);
        else if (r < 0.85) s.setSearch(rand() < 0.5 ? "x" : "");
        else if (r < 0.9)
          s.setListSort(
            ["label", "count", "bytes", "lastDate", "surface"][Math.floor(rand() * 5)] as "label",
          );
        else if (r < 0.95) s.setSources(rand() < 0.5 ? null : [0]);
        else s.select(rand() < 0.5 ? { kind: "others" } : { kind: "node", key: 2 });
        if (rand() < 0.2) vi.advanceTimersByTime(200);
        const v = store.getState();
        expect(v.axes.length, `seed ${seed} step ${i}`).toBeGreaterThanOrEqual(1);
        expect(v.axes.length).toBeLessThanOrEqual(5);
        expect(new Set(v.axes).size).toBe(v.axes.length);
        expect((v.axes as string[]).includes("message")).toBe(false);
        expect(v.path.length).toBeLessThanOrEqual(v.axes.length);
        v.path.forEach((c, k) => expect(c.axis, `path[${k}] vs axes`).toBe(v.axes[k]));
        // the query it would send is valid for the model
        const q = buildQuery(v, 200, null);
        expect(q.path.length).toBeLessThan(q.groupBy.length);
        expect(q.groupBy.at(-1)).toBe("message");
        expect(new Set(q.groupBy).size).toBe(q.groupBy.length);
      }
    }
  });

  it("goTo and removeAxis survive hostile indices", () => {
    const s = createViewStore({ axes: ["domain", "sender", "year"] });
    s.getState().drill(currentNodes(["domain", "sender", "year"], 0)[0] as NodeView);
    for (const d of [NaN, -1, 1e9, Infinity, -Infinity, 0.5]) s.getState().goTo(d);
    expect(s.getState().path.length).toBeLessThanOrEqual(1);
    for (const i of [NaN, -1, 99, 1.5]) s.getState().removeAxis(i);
    for (const [a, b] of [
      [NaN, 0],
      [0, NaN],
      [-1, 1],
      [0, 99],
    ] as const)
      s.getState().moveAxis(a, b);
    expect(s.getState().axes.length).toBeGreaterThanOrEqual(1);
    expect(new Set(s.getState().axes).size).toBe(s.getState().axes.length);
  });

  it("the search applies after exactly one trailing debounce and a blank or spaces-only search is `null`", () => {
    const s = createViewStore({}, { debounceMs: 150 });
    s.getState().setSearch("a");
    s.getState().setSearch("ab");
    vi.advanceTimersByTime(149);
    expect(s.getState().searchApplied).toBe("");
    vi.advanceTimersByTime(1);
    expect(s.getState().searchApplied).toBe("ab");
    expect(buildQuery(s.getState(), 200, null).search).toBe("ab");
    s.getState().setSearch("   \t");
    vi.advanceTimersByTime(150);
    expect(buildQuery(s.getState(), 200, null).search).toBeNull();
    // drilling cancels a pending debounce: the stale text must not come back
    s.getState().setSearch("late");
    s.getState().drill(currentNodes(["domain", "sender"], 0)[0] as NodeView);
    vi.advanceTimersByTime(500);
    expect(s.getState().searchApplied).toBe("");
    expect(s.getState().search).toBe("");
  });

  it("search text is trimmed and clipped to 256 code points, never splitting a surrogate pair, and stays JSON-safe", () => {
    const s = createViewStore({}, { debounceMs: 0 });
    const search = (text: string): string | null => {
      s.getState().setSearch(text);
      vi.advanceTimersByTime(1);
      return buildQuery(s.getState(), 200, null).search;
    };
    // 1 MiB: clipped to exactly the first 256 code points
    expect(search("é".repeat(1 << 20))).toBe("é".repeat(256));
    // boundaries: 255 and 256 untouched, 257 clipped
    expect(search("a".repeat(255))).toBe("a".repeat(255));
    expect(search("a".repeat(256))).toBe("a".repeat(256));
    expect(search("a".repeat(257))).toBe("a".repeat(256));
    // astral characters count as one code point (the bridge counts scalar values) and are never cut in half
    const emoji = search("\u{1F600}".repeat(300)) ?? "";
    expect(Array.from(emoji)).toHaveLength(256);
    expect(emoji).toBe("\u{1F600}".repeat(256));
    const mixed = search("x".repeat(255) + "\u{1F600}\u{1F600}") ?? "";
    expect(Array.from(mixed)).toHaveLength(256);
    expect(mixed.endsWith("\u{1F600}")).toBe(true);
    // combining marks are scalar values too
    expect(Array.from(search("e" + "\u0301".repeat(300)) ?? "")).toHaveLength(256);
    // trimmed first, so padding never eats the budget
    expect(search("  " + "b".repeat(256) + "  ")).toBe("b".repeat(256));
    expect(search("   \t\n")).toBeNull();
    // a lone surrogate: JSON.stringify writes an escape, which the Rust side answers with badRequest
    expect(JSON.stringify(search("\ud800"))).toBe('"\\ud800"');
    // whatever the input, a query never carries more than 256 code points
    for (const text of ["\ud83d".repeat(400), "\ude00".repeat(400), "a\ud800".repeat(200)]) {
      expect(Array.from(search(text) ?? "").length).toBeLessThanOrEqual(256);
    }
  });

  // S2-Q2: a node of a stale level can be drilled into a path that no longer matches the axes.
  // Reproduced: drill(A) (level of depth 1 still loading, depth-0 tiles still on screen), then Enter or a
  // double-click on a depth-0 node B: path = [domain A, domain B] while axes = [domain, sender].
  it("drill ignores a node that does not belong to the level being extended", () => {
    const store = createViewStore({ axes: ["domain", "sender"] });
    const level0 = currentNodes(["domain", "sender"], 0);
    store.getState().drill(level0[0] as NodeView); // level 1 (sender) requested, level 0 still displayed
    store.getState().drill(level0[1] as NodeView); // second Enter / double-click on the old tiles
    const v = store.getState();
    v.path.forEach((c, k) => expect(c.axis, `path[${k}]`).toBe(v.axes[k]));
  });
});

// ---------------------------------------------------------------------------------------------------------
// data loop against a validating backend
// ---------------------------------------------------------------------------------------------------------

interface Held {
  query: Query;
  resolve(): void;
  reject(e: BackendError): void;
}

function validatingBackend() {
  const calls: Query[] = [];
  const details: { query: Query; node: PathStep }[] = [];
  const held: Held[] = [];
  let hold = false;
  let fail: BackendError | null = null;
  const initCalls: number[] = [];
  let generation = 1;
  const check = (q: Query): BackendError | null => {
    for (let i = 0; i < q.path.length; i += 1) {
      if (q.path[i]?.axis !== q.groupBy[i]) {
        return { code: "pathAxisMismatch", message: `path step ${i}`, details: null };
      }
    }
    if (q.path.length >= q.groupBy.length) {
      return { code: "pathTooDeep", message: "deep", details: null };
    }
    return null;
  };
  const backend: Backend = {
    mode: "mock",
    init: () => {
      initCalls.push(initCalls.length);
      if (fail?.code === "timeout") {
        const e = fail;
        fail = null;
        return Promise.reject(new BackendFailure(e));
      }
      return Promise.resolve(makeInfo());
    },
    queryLevel: (query) => {
      calls.push(query);
      const bad = check(query);
      const axis = query.groupBy[query.path.length] ?? "message";
      const nodes = [1, 2, 3].map((k) =>
        makeNode({ key: k + query.path.length * 10, axis, label: `${axis}${k}` }),
      );
      const result = makeLevel(nodes, {
        axis,
        depth: query.path.length,
        generation: generation++,
      });
      if (fail && fail.code !== "timeout") {
        const e = fail;
        fail = null;
        return Promise.reject(new BackendFailure(e));
      }
      if (bad) return Promise.reject(new BackendFailure(bad));
      if (!hold) return Promise.resolve(result);
      return new Promise<LevelResult>((resolve, reject) =>
        held.push({
          query,
          resolve: () => resolve(result),
          reject: (e) => reject(new BackendFailure(e)),
        }),
      );
    },
    nodeDetail: (query, node) => {
      details.push({ query, node });
      const d: NodeDetail = makeDetail(makeNode({ key: node.key, axis: node.axis }));
      return Promise.resolve(d);
    },
    dispose: () => {},
  };
  return {
    backend,
    calls,
    details,
    held,
    initCalls,
    setHold: (v: boolean) => (hold = v),
    failNext: (e: BackendError) => (fail = e),
  };
}

function loopSetup() {
  const fake = validatingBackend();
  const view = createViewStore({ axes: ["domain", "sender"] }, { debounceMs: 0 });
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
  return { fake, view, level, backendState, toasts, stop };
}

describe("data loop", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("answers released late: an older query's level is never applied once a newer one was submitted", async () => {
    const t = loopSetup();
    await t.backendState
      .getState()
      .init(t.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    t.fake.setHold(true);
    t.fake.calls.length = 0;
    const applied: Query[] = [];
    t.level.subscribe((s, prev) => {
      if (s.levelQuery !== null && s.levelQuery !== prev.levelQuery) applied.push(s.levelQuery);
    });
    t.view.getState().setBox("sent"); // in flight
    await flush();
    t.view.getState().setRead("unread"); // pending
    t.view.getState().setSurface("count"); // replaces the pending one
    await flush();
    while (t.fake.held.length > 0) {
      t.fake.held.shift()?.resolve();
      await flush();
    }
    const q = t.level.getState().levelQuery;
    expect([q?.box, q?.read, q?.surface]).toEqual(["sent", "unread", "count"]);
    expect(applied.map((a) => [a.box, a.read, a.surface])).toEqual([["sent", "unread", "count"]]);
    expect(t.toasts).toEqual([]);
    expect(t.fake.calls).toHaveLength(2); // one in flight + one pending, never more
    t.stop();
  });

  it("stop() during an in-flight query: the late answer and the late error write nothing", async () => {
    const t = loopSetup();
    await t.backendState
      .getState()
      .init(t.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    const before = t.level.getState();
    t.fake.setHold(true);
    t.view.getState().setBox("sent");
    await flush();
    expect(t.fake.held).toHaveLength(1);
    t.stop();
    t.fake.held[0]?.resolve();
    await flush();
    expect(t.level.getState().level).toBe(before.level);
    expect(t.level.getState().levelQuery).toBe(before.levelQuery);
    // and an error after stop is silent too
    const t2 = loopSetup();
    await t2.backendState
      .getState()
      .init(t2.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    t2.fake.setHold(true);
    t2.view.getState().setBox("sent");
    await flush();
    t2.stop();
    t2.fake.held[0]?.reject({ code: "internal", message: "late", details: null });
    await flush();
    expect(t2.toasts).toEqual([]);
    expect(t2.level.getState().levelStatus).not.toBe("error");
    // later view changes do not query any more
    const n = t2.fake.calls.length;
    t2.view.getState().setRead("read");
    await flush();
    expect(t2.fake.calls.length).toBe(n);
  });

  it("an `internal` error while drilling keeps the previous level and the next change retries the same query", async () => {
    const t = loopSetup();
    await t.backendState
      .getState()
      .init(t.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    const root = t.level.getState().level;
    t.fake.failNext({ code: "internal", message: "x", details: null });
    const node = root?.nodes[0] as NodeView;
    t.view.getState().drill(node);
    await flush();
    expect(t.toasts.map((e) => e.code)).toEqual(["internal"]);
    expect(t.level.getState().level).toBe(root); // spec 8.3: failure keeps the previous level
    expect(t.level.getState().levelStatus).toBe("error");
    // the same state again (e.g. toggling a filter back and forth) asks again
    t.view.getState().setBox("sent");
    t.view.getState().setBox("all");
    await flush();
    expect(t.level.getState().levelStatus).toBe("ready");
    expect(t.level.getState().level?.depth).toBe(1);
    t.stop();
  });

  it("a double drill never sends a path the model refuses and never toasts pathAxisMismatch (S2-Q2 fixed)", async () => {
    const t = loopSetup();
    await t.backendState
      .getState()
      .init(t.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    const root = t.level.getState().level;
    t.fake.setHold(true);
    t.view.getState().drill(root?.nodes[0] as NodeView);
    await flush();
    t.view.getState().drill(root?.nodes[1] as NodeView); // second Enter on the level that is still displayed
    t.view.getState().drill(root?.nodes[0] as NodeView); // and a third, with the same node
    await flush();
    t.fake.setHold(false);
    for (const h of t.fake.held) h.resolve();
    await flush();
    await flush();
    const v = t.view.getState();
    expect(v.path).toHaveLength(1);
    expect(v.path[0]?.key).toBe(root?.nodes[0]?.key);
    v.path.forEach((c, i) => expect(c.axis).toBe(v.axes[i]));
    expect(t.toasts.map((e) => e.code)).toEqual([]);
    for (const q of t.fake.calls) {
      q.path.forEach((step, i) => expect(step.axis, JSON.stringify(q.path)).toBe(q.groupBy[i]));
    }
    expect(t.level.getState().level?.depth).toBe(1);
    expect(t.level.getState().levelStatus).toBe("ready");
    t.stop();
  });

  it("a timeout at boot is the retry screen, never `corrupt`, and Retry reloads and re-queries the identical query", async () => {
    const t = loopSetup();
    t.fake.failNext({ code: "timeout", message: "slow", details: { secs: 10 } });
    await t.backendState
      .getState()
      .init(t.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    expect(t.backendState.getState().status).toBe("error");
    expect(t.backendState.getState().error?.code).toBe("timeout");
    const text = errorText("timeout", t.backendState.getState().error?.details ?? null);
    expect(text).toContain("10");
    expect(text).not.toContain("{");
    expect(text).not.toMatch(/corrompu|illisible/);
    expect(t.fake.calls).toHaveLength(0);
    await t.backendState.getState().retry();
    await flush();
    expect(t.backendState.getState().status).toBe("ready");
    expect(t.fake.initCalls).toHaveLength(2);
    expect(t.fake.calls).toHaveLength(1);
    // a runtime `timeout` on a level query becomes the same screen, and retry re-queries although nothing changed
    t.fake.failNext({ code: "outOfMemory", message: "oom", details: null });
    t.view.getState().setBox("sent");
    await flush();
    expect(t.backendState.getState().status).toBe("error");
    const calls = t.fake.calls.length;
    await t.backendState.getState().retry();
    await flush();
    expect(t.backendState.getState().status).toBe("ready");
    expect(t.fake.calls.length).toBe(calls + 1);
    expect(t.level.getState().levelStatus).toBe("ready");
    t.stop();
  });

  // S2-Q3: a `timeout` without `details` shows the raw template "{secs}".
  it("errorText never shows a raw placeholder", () => {
    expect(errorText("timeout", null)).not.toMatch(/\{\w+\}/);
  });

  it("walking the selection across 30 nodes in 50 ms asks for one detail", async () => {
    const t = loopSetup();
    await t.backendState
      .getState()
      .init(t.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    await vi.advanceTimersByTimeAsync(100);
    t.fake.details.length = 0;
    for (let k = 0; k < 30; k += 1) {
      t.view.getState().select({ kind: "node", key: 1 + (k % 3) });
      await vi.advanceTimersByTimeAsync(1);
    }
    await vi.advanceTimersByTimeAsync(200);
    await flush();
    expect(t.fake.details.length).toBe(1);
    t.stop();
  });

  it("an empty level clears the selection and the detail", async () => {
    const t = loopSetup();
    await t.backendState
      .getState()
      .init(t.fake.backend, { source: "demo", demoCount: 1, demoSeed: null });
    await flush();
    await vi.advanceTimersByTimeAsync(100);
    expect(t.view.getState().selected).not.toBeNull();
    const fake = t.fake.backend;
    const original = fake.queryLevel;
    fake.queryLevel = (q) =>
      Promise.resolve(makeLevel([], { axis: "domain", depth: q.path.length, generation: 99 }));
    t.view.getState().setRead("unread");
    await flush();
    await vi.advanceTimersByTimeAsync(100);
    expect(t.view.getState().selected).toBeNull();
    expect(t.level.getState().detail).toBeNull();
    fake.queryLevel = original;
    t.stop();
  });
});

describe("buildQuery", () => {
  it("never shares state with the view and never sends `message` in the path", () => {
    const s = createViewStore({
      axes: ["year", "label"],
      view: "list",
      listSort: { key: "lastDate", descending: false },
    });
    s.getState().drill(makeNode({ key: 2016, axis: "year", label: "2016", displayLabel: "2016" }));
    const q = buildQuery(s.getState(), 500, 7);
    expect(q).toMatchObject({
      groupBy: ["year", "label", "message"],
      path: [{ axis: "year", key: 2016 }],
      sort: "lastDate",
      descending: false,
      limit: 500,
      generation: 7,
    });
    expect(Object.keys(q.path[0] ?? {}).sort()).toEqual(["axis", "key"]);
    q.groupBy.push("domain");
    expect(s.getState().axes).toEqual(["year", "label"]);
  });
});
