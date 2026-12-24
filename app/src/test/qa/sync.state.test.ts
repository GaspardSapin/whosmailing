// QA step 5, scan store: the refresh of the treemap while a SYNC runs, written from spec docs/specs/05-sync.md
// sections 9 (`revision`) and 11.2 point 3: the data is reloaded when `status.revision` changed AND 2 s passed,
// never because `messagesDone` grew (a flag-only sync does not move it), once more at a terminal phase, and a stale
// or hostile revision never breaks the polling. Fake timers and a fake clock: no real wait, no flake.
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import { BackendFailure } from "@/backend/backend";
import type { InitConfig, ScanStatus, SyncStatus } from "@/backend/types";
import { createBackendStore } from "@/state/stores/backend";
import {
  createScanStore,
  IDLE_SCAN,
  POLL_INTERVAL_MS,
  REFRESH_INTERVAL_MS,
  type ScanDeps,
} from "@/state/stores/scan";

const SYNC: SyncStatus = {
  stage: "changes",
  newMessages: 0,
  updated: 0,
  removed: 0,
  recovered: 0,
  changesSkipped: 0,
  upToDate: false,
  modseqReset: false,
  complete: false,
};

function running(revision: number, over: Partial<ScanStatus> = {}): ScanStatus {
  return {
    ...IDLE_SCAN,
    phase: "scanning",
    kind: "sync",
    accountId: 1,
    revision,
    sync: { ...SYNC },
    ...over,
  };
}

function done(revision: number, over: Partial<ScanStatus> = {}): ScanStatus {
  return running(revision, {
    phase: "done",
    percent: 100,
    sync: { ...SYNC, complete: true },
    ...over,
  });
}

type FakeBackend = { [K in keyof ScanBackend]: Mock<ScanBackend[K]> };
type FakeDeps = { [K in keyof ScanDeps]: Mock<ScanDeps[K]> };

let clock = 0;

function fakeBackend(first: ScanStatus = running(0)): FakeBackend {
  return {
    start: vi.fn<ScanBackend["start"]>().mockResolvedValue(first),
    status: vi.fn<ScanBackend["status"]>().mockResolvedValue(first),
    cancel: vi
      .fn<ScanBackend["cancel"]>()
      .mockResolvedValue({ ...running(0), phase: "stopped", stopReason: "cancelled" }),
  };
}

function fakeDeps(): FakeDeps {
  return {
    now: vi.fn<ScanDeps["now"]>(() => clock),
    refreshData: vi.fn<ScanDeps["refreshData"]>().mockResolvedValue(undefined),
    refreshDetail: vi.fn<ScanDeps["refreshDetail"]>(),
    showAccount: vi.fn<ScanDeps["showAccount"]>().mockResolvedValue(undefined),
    refreshAccounts: vi.fn<ScanDeps["refreshAccounts"]>().mockResolvedValue(undefined),
    toast: vi.fn<ScanDeps["toast"]>(),
  };
}

function setup(backend: FakeBackend = fakeBackend(), deps: FakeDeps = fakeDeps()) {
  const store = createScanStore(deps);
  store.getState().attach(backend);
  return { store, backend, deps };
}

async function tick(ms: number): Promise<void> {
  let left = ms;
  while (left > 0) {
    const step = Math.min(left, POLL_INTERVAL_MS);
    clock += step;
    await vi.advanceTimersByTimeAsync(step);
    left -= step;
  }
}

beforeEach(() => {
  vi.useFakeTimers();
  clock = 10_000;
});
afterEach(() => vi.useRealTimers());

describe("a flag-only sync (messagesDone never moves, revision does)", () => {
  it("refreshes on the revision, at most once per 2 s, and only the first poll after the delay", async () => {
    const { store, backend, deps } = setup();
    let revision = 0;
    backend.status.mockImplementation(async () => running(++revision, { messagesDone: 0 }));
    await store.getState().start(1);
    deps.refreshData.mockClear();
    await tick(10_000);
    // Twenty polls, each with a new revision: 2 s gates give 5 refreshes (at 2, 4, 6, 8 and 10 s), never 20.
    expect(backend.status.mock.calls.length).toBe(20);
    expect(deps.refreshData.mock.calls.length).toBe(10_000 / REFRESH_INTERVAL_MS);
  });

  it("does not refresh when only messagesDone grows and the revision stands still", async () => {
    const { store, backend, deps } = setup();
    let done_ = 0;
    backend.status.mockImplementation(async () => running(5, { messagesDone: (done_ += 1_000) }));
    await store.getState().start(1);
    deps.refreshData.mockClear();
    // The first poll's revision differs from "never refreshed" once; after that the revision is the same.
    await tick(20_000);
    expect(deps.refreshData.mock.calls.length).toBeLessThanOrEqual(1);
    const callsAfterFirst = deps.refreshData.mock.calls.length;
    await tick(20_000);
    expect(deps.refreshData.mock.calls.length, "messagesDone alone never triggers a reload").toBe(
      callsAfterFirst,
    );
  });

  it("refreshes again as soon as the revision moves after a long quiet time", async () => {
    const { store, backend, deps } = setup();
    backend.status.mockResolvedValue(running(3));
    await store.getState().start(1);
    await tick(10_000);
    const before = deps.refreshData.mock.calls.length;
    backend.status.mockResolvedValue(running(4));
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshData.mock.calls.length, "the 2 s gate is long past: immediately").toBe(
      before + 1,
    );
  });

  it("the terminal phase reloads once and refreshes the cards, even with the same revision and no delay", async () => {
    const { store, backend, deps } = setup();
    backend.status.mockResolvedValueOnce(running(7)).mockResolvedValue(done(7));
    await store.getState().start(1);
    await tick(POLL_INTERVAL_MS);
    await tick(POLL_INTERVAL_MS);
    const loads = deps.refreshData.mock.calls.length;
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
    await tick(30_000);
    expect(deps.refreshData.mock.calls.length, "no timer left after done").toBe(loads);
    expect(backend.status.mock.calls.length).toBeLessThanOrEqual(3);
  });

  it("an up-to-date sync that ends at the first poll still reloads once at the end", async () => {
    const upToDate = done(0, { sync: { ...SYNC, upToDate: true, complete: true } });
    const { store, deps } = setup(fakeBackend(upToDate));
    await store.getState().start(1);
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
  });
});

describe("hostile revisions", () => {
  it("a revision that goes backwards, NaN, negative or huge never throws and never floods the reload", async () => {
    const { store, backend, deps } = setup();
    const seq = [9, 3, Number.NaN, -1, Number.MAX_SAFE_INTEGER, 0, 0.5, Number.POSITIVE_INFINITY];
    let i = 0;
    backend.status.mockImplementation(async () => running(seq[i++ % seq.length] ?? 0));
    await store.getState().start(1);
    deps.refreshData.mockClear();
    await tick(20_000);
    expect(deps.refreshData.mock.calls.length).toBeLessThanOrEqual(20_000 / REFRESH_INTERVAL_MS);
    expect(deps.toast).not.toHaveBeenCalled();
    store.getState().dismiss();
  });

  it("a failing reload is one toast for the whole run of failures, and polling goes on", async () => {
    const { store, backend, deps } = setup();
    let revision = 0;
    backend.status.mockImplementation(async () => running(++revision));
    deps.refreshData.mockRejectedValue(
      new BackendFailure({ code: "staleGeneration", message: "x", details: null }),
    );
    await store.getState().start(1);
    await tick(20_000);
    expect(deps.refreshData.mock.calls.length).toBeGreaterThan(3);
    expect(deps.toast).toHaveBeenCalledTimes(1);
    expect(backend.status.mock.calls.length).toBeGreaterThan(30);
  });
});

describe("start of a sync when an old run's revision is on screen", () => {
  it("a new run starts again from 'never refreshed': its first running poll can refresh, even at the old revision", async () => {
    const { store, backend, deps } = setup();
    backend.status.mockResolvedValueOnce(running(4)).mockResolvedValue(done(4));
    await store.getState().start(1);
    await tick(2 * POLL_INTERVAL_MS);
    store.getState().dismiss();
    deps.refreshData.mockClear();
    // The second run reaches revision 4 as well: the data on screen is the old one, so it must reload.
    backend.start.mockResolvedValue(running(4));
    backend.status.mockResolvedValue(running(4));
    await store.getState().start(1);
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    expect(deps.refreshData.mock.calls.length).toBeGreaterThanOrEqual(1);
  });

  it("a second start while a sync runs does nothing", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    await store.getState().start(1);
    expect(backend.start).toHaveBeenCalledTimes(1);
  });
});

describe("the reload itself (backendStore.reload) under overlapping sync refreshes", () => {
  it("a slow reload that is superseded by a newer one never overwrites it (latest wins)", async () => {
    vi.useRealTimers();
    const store = createBackendStore();
    const answers: Array<(v: unknown) => void> = [];
    const infos = ["old", "new"].map((tag) => ({ tag }));
    const backend = {
      init: vi.fn(() => new Promise((res) => answers.push(res))),
    };
    // A minimal backend object: `reload` only calls `init`.
    store.setState({ backend: backend as never });
    const cfg: InitConfig = { source: "account", demoCount: null, demoSeed: null };
    const first = store.getState().reload(cfg);
    const second = store.getState().reload(cfg);
    // The reload is serial: the second `init` starts when the first answers, and the first one is then dropped.
    answers[0]?.(infos[0]);
    await vi.waitFor(() => expect(answers.length).toBe(2));
    answers[1]?.(infos[1]);
    expect(await second).toBe(true);
    expect(await first).toBe(false);
    expect((store.getState().info as unknown as { tag: string }).tag).toBe("new");
  });
});
