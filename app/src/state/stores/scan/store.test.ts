// The scan store: polling cadence, the treemap refresh throttle, terminal phases, cancel and the failure paths
// (spec docs/specs/04-scan.md section 11.1). Fake timers, a fake backend and fake deps: no network, no real clock.
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import { BackendFailure } from "@/backend/backend";
import type { ScanPhase, ScanStatus } from "@/backend/types";
import {
  createScanStore,
  IDLE_SCAN,
  isRunningScan,
  isTerminalScan,
  BACKOFF_AFTER_FAILURES,
  POLL_INTERVAL_MS,
  SLOW_POLL_INTERVAL_MS,
  REFRESH_INTERVAL_MS,
  type ScanDeps,
} from "./store";

function status(phase: ScanPhase, over: Partial<ScanStatus> = {}): ScanStatus {
  return { ...IDLE_SCAN, phase, accountId: 1, messagesTotal: 1000, ...over };
}

function failure(code: string, details: Record<string, string | number> | null = null) {
  return new BackendFailure({ code, message: `test ${code}`, details });
}

type FakeBackend = { [K in keyof ScanBackend]: Mock<ScanBackend[K]> };
type FakeDeps = { [K in keyof ScanDeps]: Mock<ScanDeps[K]> };

let clock = 0;

function fakeBackend(): FakeBackend {
  return {
    start: vi.fn<ScanBackend["start"]>().mockResolvedValue(status("scanning")),
    status: vi.fn<ScanBackend["status"]>().mockResolvedValue(status("scanning")),
    cancel: vi
      .fn<ScanBackend["cancel"]>()
      .mockResolvedValue(status("stopped", { stopReason: "cancelled" })),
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

/** Moves the fake wall clock and the fake timers together, one poll interval at a time (so the clock never jumps over a poll). */
async function tick(ms: number): Promise<void> {
  let left = ms;
  while (left > 0) {
    const step = Math.min(left, POLL_INTERVAL_MS);
    clock += step;
    await vi.advanceTimersByTimeAsync(step);
    left -= step;
  }
}

async function flush(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0);
}

beforeEach(() => {
  vi.useFakeTimers();
  clock = 10_000;
});
afterEach(() => vi.useRealTimers());

describe("phase helpers", () => {
  it("tells running from terminal phases", () => {
    for (const p of ["connecting", "planning", "scanning", "finishing"] as const) {
      expect(isRunningScan(p), p).toBe(true);
      expect(isTerminalScan(p), p).toBe(false);
    }
    for (const p of ["done", "stopped", "failed"] as const) {
      expect(isRunningScan(p), p).toBe(false);
      expect(isTerminalScan(p), p).toBe(true);
    }
    expect(isRunningScan("idle") || isTerminalScan("idle")).toBe(false);
  });
});

describe("start", () => {
  it("shows `starting` while scan_start is in flight, then follows the scan", async () => {
    const backend = fakeBackend();
    let resolve: (s: ScanStatus) => void = () => {};
    backend.start.mockReturnValue(new Promise((r) => (resolve = r)));
    const { store, deps } = setup(backend);
    const started = store.getState().start(1);
    await flush();
    expect(store.getState().starting).toBe(true);
    expect(store.getState().startingAccountId).toBe(1);
    expect(backend.start).toHaveBeenCalledWith(1, "auto");
    resolve(status("scanning", { messagesDone: 5 }));
    await started;
    expect(store.getState().starting).toBe(false);
    expect(store.getState().status.phase).toBe("scanning");
    expect(deps.showAccount).toHaveBeenCalledWith(1);
  });

  it("ignores a second start while one runs", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    await store.getState().start(2);
    expect(backend.start).toHaveBeenCalledTimes(1);
  });

  it("reports desktopOnly and calls nothing when there is no backend", async () => {
    const deps = fakeDeps();
    const store = createScanStore(deps);
    await store.getState().start(1);
    expect(deps.toast).toHaveBeenCalledWith(expect.objectContaining({ code: "desktopOnly" }));
  });

  it("scanRefused opens the dialog with the reason, no toast, no panel", async () => {
    const backend = fakeBackend();
    backend.start.mockRejectedValue(failure("scanRefused", { reason: "sentHidden" }));
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    const s = store.getState();
    expect(s.refusal?.code).toBe("scanRefused");
    expect(s.refusal?.details).toEqual({ reason: "sentHidden" });
    expect(s.status).toBe(IDLE_SCAN);
    expect(s.starting).toBe(false);
    expect(deps.toast).not.toHaveBeenCalled();
    s.dismissRefusal();
    expect(store.getState().refusal).toBeNull();
  });

  it.each(["scanBusy", "busy"])("%s is a toast and leaves no panel", async (code) => {
    const backend = fakeBackend();
    backend.start.mockRejectedValue(failure(code));
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    expect(deps.toast).toHaveBeenCalledWith(expect.objectContaining({ code }));
    expect(store.getState().status).toBe(IDLE_SCAN);
  });

  it("any other failure is a failed panel with its error, ready for Retry", async () => {
    const backend = fakeBackend();
    backend.start.mockRejectedValueOnce(failure("authRevoked"));
    const { store, deps } = setup(backend);
    await store.getState().start(4);
    expect(store.getState().status).toMatchObject({
      phase: "failed",
      accountId: 4,
      error: { code: "authRevoked" },
    });
    expect(deps.toast).not.toHaveBeenCalled();
    // Retry
    await store.getState().start(4);
    expect(backend.start).toHaveBeenCalledTimes(2);
    expect(store.getState().status.phase).toBe("scanning");
  });

  it("a toast for a failing switch of the screen never stops the scan", async () => {
    const deps = fakeDeps();
    deps.showAccount.mockRejectedValue(failure("internal"));
    const { store } = setup(fakeBackend(), deps);
    await store.getState().start(1);
    expect(deps.toast).toHaveBeenCalledWith(expect.objectContaining({ code: "internal" }));
    expect(store.getState().status.phase).toBe("scanning");
  });
});

describe("polling", () => {
  it("polls every 500 ms while running and stops at a terminal phase", async () => {
    const backend = fakeBackend();
    backend.status
      .mockResolvedValueOnce(status("scanning", { messagesDone: 10 }))
      .mockResolvedValueOnce(status("finishing", { messagesDone: 1000 }))
      .mockResolvedValue(status("done", { messagesDone: 1000, percent: 100 }));
    const { store } = setup(backend);
    await store.getState().start(1);
    expect(backend.status).not.toHaveBeenCalled();
    await tick(POLL_INTERVAL_MS - 1);
    expect(backend.status).not.toHaveBeenCalled();
    await tick(1);
    expect(backend.status).toHaveBeenCalledTimes(1);
    await tick(POLL_INTERVAL_MS);
    await tick(POLL_INTERVAL_MS);
    expect(backend.status).toHaveBeenCalledTimes(3);
    expect(store.getState().status.phase).toBe("done");
    await tick(POLL_INTERVAL_MS * 10);
    expect(backend.status).toHaveBeenCalledTimes(3);
  });

  it("never overlaps two polls", async () => {
    const backend = fakeBackend();
    let release: (s: ScanStatus) => void = () => {};
    backend.status.mockReturnValue(new Promise((r) => (release = r)));
    const { store } = setup(backend);
    await store.getState().start(1);
    await tick(POLL_INTERVAL_MS * 5);
    expect(backend.status).toHaveBeenCalledTimes(1);
    release(status("scanning"));
    await tick(POLL_INTERVAL_MS);
    expect(backend.status).toHaveBeenCalledTimes(2);
  });

  it("a failing poll keeps the last status and keeps polling; Stop stays reachable", async () => {
    const backend = fakeBackend();
    backend.status.mockRejectedValue(failure("internal"));
    const { store } = setup(backend);
    await store.getState().start(1);
    await tick(POLL_INTERVAL_MS);
    expect(store.getState().status.phase).toBe("scanning");
    expect(store.getState().pollFailures).toBe(1);
    await tick(POLL_INTERVAL_MS * 4);
    expect(store.getState().pollFailures).toBe(5);
    expect(backend.status).toHaveBeenCalledTimes(5);
    await store.getState().cancel();
    expect(backend.cancel).toHaveBeenCalledTimes(1);
  });

  it("slows down after many failures, never stops, and recovers on the first answer", async () => {
    const backend = fakeBackend();
    backend.status.mockRejectedValue(failure("internal"));
    const { store } = setup(backend);
    await store.getState().start(1);
    await tick(POLL_INTERVAL_MS * 6);
    expect(store.getState().pollFailures).toBe(BACKOFF_AFTER_FAILURES);
    const calls = backend.status.mock.calls.length;
    await tick(SLOW_POLL_INTERVAL_MS - 1);
    expect(backend.status).toHaveBeenCalledTimes(calls);
    await tick(1);
    expect(backend.status).toHaveBeenCalledTimes(calls + 1);
    backend.status.mockResolvedValue(status("scanning", { messagesDone: 7 }));
    await tick(SLOW_POLL_INTERVAL_MS);
    expect(store.getState().pollFailures).toBe(0);
    expect(store.getState().status.messagesDone).toBe(7);
  });

  it("an idle answer means the engine lost the scan: the panel goes away", async () => {
    const backend = fakeBackend();
    backend.status.mockResolvedValue(IDLE_SCAN);
    const { store } = setup(backend);
    await store.getState().start(1);
    await tick(POLL_INTERVAL_MS);
    expect(store.getState().status).toBe(IDLE_SCAN);
    await tick(POLL_INTERVAL_MS * 4);
    expect(backend.status).toHaveBeenCalledTimes(1);
  });
});

describe("treemap refresh", () => {
  it("reloads at most every 2 s, only when the revision moved", async () => {
    const backend = fakeBackend();
    let done = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(status("scanning", { messagesDone: (done += 10), revision: done })),
    );
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    expect(deps.refreshData).not.toHaveBeenCalled(); // `showAccount` did the first load
    await tick(POLL_INTERVAL_MS * 3); // 1.5 s
    expect(deps.refreshData).not.toHaveBeenCalled();
    await tick(POLL_INTERVAL_MS); // 2 s
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    await tick(POLL_INTERVAL_MS * 3);
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(2);
    expect(REFRESH_INTERVAL_MS).toBe(2000);
  });

  it("reloads on a revision change even when messagesDone does not move (a flag-only sync)", async () => {
    const backend = fakeBackend();
    let revision = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(
        status("scanning", { kind: "sync", messagesDone: 500, revision: (revision += 1) }),
      ),
    );
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    await tick(REFRESH_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    await tick(REFRESH_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(2);
  });

  it("does not reload when only messagesDone grows and the revision stays", async () => {
    const backend = fakeBackend();
    let done = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(status("scanning", { messagesDone: (done += 10), revision: 3 })),
    );
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    await tick(REFRESH_INTERVAL_MS * 2);
    const first = deps.refreshData.mock.calls.length;
    expect(first).toBeLessThanOrEqual(1);
    await tick(REFRESH_INTERVAL_MS * 4);
    expect(deps.refreshData.mock.calls.length).toBe(first);
  });

  it("does not reload while nothing was added", async () => {
    const backend = fakeBackend();
    backend.status.mockResolvedValue(status("scanning", { messagesDone: 0 }));
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    // `lastRefreshedRevision` is -1 after a start, so the first growth from 0 counts once; a frozen count never does.
    await tick(POLL_INTERVAL_MS * 4);
    const first = deps.refreshData.mock.calls.length;
    await tick(POLL_INTERVAL_MS * 12);
    expect(deps.refreshData.mock.calls.length).toBe(first);
  });

  it("one final reload and the account list at a terminal phase, whatever the throttle", async () => {
    const backend = fakeBackend();
    backend.status.mockResolvedValue(status("done", { messagesDone: 5, percent: 100 }));
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
  });

  it("a failing reload is one toast, not one per poll, and the scan goes on", async () => {
    const backend = fakeBackend();
    let done = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(status("scanning", { messagesDone: (done += 10), revision: done })),
    );
    const deps = fakeDeps();
    deps.refreshData.mockRejectedValue(failure("internal"));
    const { store } = setup(backend, deps);
    await store.getState().start(1);
    await tick(POLL_INTERVAL_MS * 20);
    expect(deps.refreshData.mock.calls.length).toBeGreaterThan(2);
    expect(deps.toast).toHaveBeenCalledTimes(1);
    expect(store.getState().status.phase).toBe("scanning");
  });
});

describe("cancel", () => {
  it("asks the engine, shows the stopped snapshot and stops polling", async () => {
    const { store, backend, deps } = setup();
    await store.getState().start(1);
    await store.getState().cancel();
    expect(backend.cancel).toHaveBeenCalledTimes(1);
    expect(store.getState().status).toMatchObject({ phase: "stopped", stopReason: "cancelled" });
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
    await tick(POLL_INTERVAL_MS * 4);
    expect(backend.status).not.toHaveBeenCalled();
  });

  it("keeps polling when the engine answers a snapshot that is still running", async () => {
    const backend = fakeBackend();
    backend.cancel.mockResolvedValue(status("finishing"));
    backend.status.mockResolvedValue(status("stopped", { stopReason: "cancelled" }));
    const { store } = setup(backend);
    await store.getState().start(1);
    await store.getState().cancel();
    expect(store.getState().status.phase).toBe("finishing");
    await tick(POLL_INTERVAL_MS);
    expect(store.getState().status.phase).toBe("stopped");
  });

  it("a failing cancel is a toast and the polls resume", async () => {
    const backend = fakeBackend();
    backend.cancel.mockRejectedValue(failure("internal"));
    const { store, deps } = setup(backend);
    await store.getState().start(1);
    await store.getState().cancel();
    expect(deps.toast).toHaveBeenCalledWith(expect.objectContaining({ code: "internal" }));
    await tick(POLL_INTERVAL_MS);
    expect(backend.status).toHaveBeenCalled();
  });

  it("does nothing with no running scan", async () => {
    const { store, backend } = setup();
    await store.getState().cancel();
    expect(backend.cancel).not.toHaveBeenCalled();
  });
});

describe("resume, dismiss, view results", () => {
  it("a stopped scan can be started again for the same account", async () => {
    const backend = fakeBackend();
    backend.cancel.mockResolvedValue(status("stopped", { stopReason: "dailyBudget" }));
    const { store } = setup(backend);
    await store.getState().start(1);
    await store.getState().cancel();
    await store.getState().start(1);
    expect(backend.start).toHaveBeenCalledTimes(2);
    expect(store.getState().status.phase).toBe("scanning");
  });

  it("dismiss hides a finished panel but never a running one", async () => {
    const { store } = setup();
    await store.getState().start(1);
    store.getState().dismiss();
    expect(store.getState().status.phase).toBe("scanning");
    await store.getState().cancel();
    store.getState().dismiss();
    expect(store.getState().status).toBe(IDLE_SCAN);
  });

  it("viewResults switches the screen to the account", async () => {
    const { store, deps } = setup();
    await store.getState().viewResults(3);
    expect(deps.showAccount).toHaveBeenCalledWith(3);
  });
});

describe("adopt", () => {
  it("follows a scan that already runs", async () => {
    const backend = fakeBackend();
    backend.status.mockResolvedValue(status("scanning", { accountId: 2, messagesDone: 5 }));
    const { store, deps } = setup(backend);
    await store.getState().adopt();
    expect(store.getState().status.accountId).toBe(2);
    expect(deps.showAccount).toHaveBeenCalledWith(2);
    await tick(POLL_INTERVAL_MS);
    expect(backend.status).toHaveBeenCalledTimes(2);
  });

  it("ignores idle and finished snapshots of an earlier moment", async () => {
    for (const s of [IDLE_SCAN, status("done"), status("stopped")]) {
      const backend = fakeBackend();
      backend.status.mockResolvedValue(s);
      const { store, deps } = setup(backend);
      await store.getState().adopt();
      expect(store.getState().status).toBe(IDLE_SCAN);
      expect(deps.showAccount).not.toHaveBeenCalled();
    }
  });
});
