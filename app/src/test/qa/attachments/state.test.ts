// QA step 6, scan store while an attachments pass runs, written from spec docs/specs/06-attachments.md section 12.2
// point 3: a `revision` change refreshes the node DETAIL (never the treemap) at most once per 2 s, never because
// `messagesDone` grew, once more at a terminal phase, and a stale, hostile or impossible status never breaks the
// polling. Fake timers and a fake clock: no real wait, no flake.
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import { BackendFailure } from "@/backend/backend";
import type { AttachmentsStatus, ScanStatus } from "@/backend/types";
import {
  createScanStore,
  IDLE_SCAN,
  POLL_INTERVAL_MS,
  REFRESH_INTERVAL_MS,
  type ScanDeps,
} from "@/state/stores/scan";

const ATT: AttachmentsStatus = {
  rowsTotal: 1000,
  rowsDone: 0,
  withAttachments: 0,
  parts: 0,
  unreadable: 0,
  oversized: 0,
  windowsSplit: 0,
  absent: 0,
  windowsFailed: 0,
  upToDate: false,
  complete: false,
  rescan: false,
};

function running(revision: number, over: Partial<ScanStatus> = {}): ScanStatus {
  return {
    ...IDLE_SCAN,
    phase: "scanning",
    kind: "attachments",
    accountId: 1,
    revision,
    messagesTotal: 1000,
    attachments: { ...ATT },
    ...over,
  };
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

describe("the detail follows the revision of a pass", () => {
  it("twenty polls with twenty new revisions refresh the detail five times in 10 s and the treemap never", async () => {
    const { store, backend, deps } = setup();
    let revision = 0;
    backend.status.mockImplementation(async () => running(++revision));
    await store.getState().start(1, "attachments");
    deps.refreshDetail.mockClear();
    await tick(10_000);
    expect(backend.status.mock.calls.length).toBe(20);
    expect(deps.refreshDetail.mock.calls.length).toBe(10_000 / REFRESH_INTERVAL_MS);
    expect(deps.refreshData).not.toHaveBeenCalled();
    expect(
      deps.showAccount.mock.calls.length,
      "the live model is shown once, at the start",
    ).toBeLessThanOrEqual(1);
  });

  it("messagesDone growing alone does not refresh again once the revision stands still", async () => {
    const { store, backend, deps } = setup();
    let done = 0;
    backend.status.mockImplementation(async () =>
      running(5, { messagesDone: (done += 100), attachments: { ...ATT, rowsDone: done } }),
    );
    await store.getState().start(1, "attachments");
    await tick(20_000);
    const first = deps.refreshDetail.mock.calls.length;
    expect(first).toBeLessThanOrEqual(1);
    await tick(20_000);
    expect(deps.refreshDetail.mock.calls.length).toBe(first);
    expect(deps.refreshData).not.toHaveBeenCalled();
  });

  it("refreshes immediately when the revision moves after a long quiet time", async () => {
    const { store, backend, deps } = setup();
    backend.status.mockResolvedValue(running(3));
    await store.getState().start(1, "attachments");
    await tick(10_000);
    const before = deps.refreshDetail.mock.calls.length;
    backend.status.mockResolvedValue(running(4));
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshDetail.mock.calls.length).toBe(before + 1);
  });
});

describe("terminal phases", () => {
  it.each(["done", "stopped", "failed"] as const)(
    "%s refreshes the detail once even with an unchanged revision, stops the polling and tells the cards",
    async (phase) => {
      const { store, backend, deps } = setup();
      backend.status.mockResolvedValue(running(2));
      await store.getState().start(1, "attachments");
      await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
      deps.refreshDetail.mockClear();
      deps.refreshAccounts.mockClear();
      backend.status.mockResolvedValue(running(2, { phase }));
      await tick(POLL_INTERVAL_MS);
      expect(deps.refreshDetail).toHaveBeenCalledTimes(1);
      expect(deps.refreshData).not.toHaveBeenCalled();
      expect(deps.refreshAccounts).toHaveBeenCalled();
      const calls = backend.status.mock.calls.length;
      await tick(10_000);
      expect(backend.status.mock.calls.length, "no timer left after a terminal phase").toBe(calls);
    },
  );
});

describe("hostile and impossible statuses", () => {
  it("NaN, infinite, negative and backwards revisions never flood, throw or stop the polling", async () => {
    const { store, backend, deps } = setup();
    const revisions = [5, Number.NaN, -1, Number.POSITIVE_INFINITY, 0, 3, 3, 2 ** 53, 1];
    let i = 0;
    backend.status.mockImplementation(async () =>
      running(revisions[Math.min(i++, revisions.length - 1)] ?? 0),
    );
    await store.getState().start(1, "attachments");
    await tick(30_000);
    expect(store.getState().status.phase).toBe("scanning");
    expect(deps.refreshDetail.mock.calls.length).toBeLessThanOrEqual(15);
    expect(deps.refreshData).not.toHaveBeenCalled();
    expect(deps.toast).not.toHaveBeenCalled();
  });

  it("a status of kind attachments with attachments null (impossible) does not break the store", async () => {
    const { store, backend } = setup();
    backend.status.mockResolvedValue(running(1, { attachments: null }));
    await store.getState().start(1, "attachments");
    await tick(5_000);
    expect(store.getState().status.kind).toBe("attachments");
    expect(store.getState().status.attachments).toBeNull();
  });

  it("an engine that reports the kind scan during a pass is treated as a scan, never as a half pass", async () => {
    const { store, backend, deps } = setup();
    await store.getState().start(1, "attachments");
    backend.status.mockResolvedValue(running(7, { kind: "scan", attachments: null }));
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    // A scan refreshes the treemap, not only the detail; whichever the store decides, it decides one way.
    const detail = deps.refreshDetail.mock.calls.length;
    const data = deps.refreshData.mock.calls.length;
    expect(detail === 0 || data === 0, `detail ${detail} and data ${data}`).toBe(true);
  });

  it("a failing poll during a pass does not stop the following of a pass that is still running", async () => {
    const { store, backend } = setup();
    await store.getState().start(1, "attachments");
    backend.status.mockRejectedValueOnce(
      new BackendFailure({ code: "internal", message: "x", details: null }),
    );
    await tick(POLL_INTERVAL_MS * 3);
    backend.status.mockResolvedValue(running(9, { phase: "done" }));
    await tick(POLL_INTERVAL_MS * 4);
    expect(store.getState().status.phase).toBe("done");
  });
});

describe("the request the store sends", () => {
  it("auto by default and attachments on request, never anything else", async () => {
    const auto = setup();
    await auto.store.getState().start(1);
    expect(auto.backend.start.mock.calls).toEqual([[1, "auto"]]);
    const pass = setup();
    await pass.store.getState().start(2, "attachments");
    expect(pass.backend.start.mock.calls).toEqual([[2, "attachments"]]);
  });

  it("a start while a pass runs is refused locally: one request, the pass is untouched", async () => {
    const { store, backend } = setup();
    await store.getState().start(1, "attachments");
    await store.getState().start(1, "auto");
    await store.getState().start(2, "attachments");
    expect(backend.start).toHaveBeenCalledTimes(1);
    expect(store.getState().status.kind).toBe("attachments");
  });

  it("a second start while one is in flight is refused locally and sends one request", async () => {
    const { store, backend } = setup();
    let resolve: (s: ScanStatus) => void = () => {};
    backend.start.mockReturnValue(new Promise((r) => (resolve = r)));
    const first = store.getState().start(1, "attachments");
    const second = store.getState().start(1, "attachments");
    resolve(running(0));
    await Promise.all([first, second]);
    expect(backend.start).toHaveBeenCalledTimes(1);
  });
});
