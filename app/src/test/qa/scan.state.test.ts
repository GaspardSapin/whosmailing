// QA step 4, scan store: races and failure paths the unit tests do not script (a failing poll, a poll that is
// still in flight when the user stops the scan, the exact boundary of the 2 s refresh throttle, the one-shot
// terminal reload, hostile statuses, adopt). Written from spec docs/specs/04-scan.md sections 10 and 11.1. Fake
// timers and a fake clock: no real wait, no flake.
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import { BackendFailure } from "@/backend/backend";
import type { ScanPhase, ScanStatus } from "@/backend/types";
import {
  createScanStore,
  IDLE_SCAN,
  POLL_INTERVAL_MS,
  REFRESH_INTERVAL_MS,
  type ScanDeps,
} from "@/state/stores/scan";

function status(phase: ScanPhase, over: Partial<ScanStatus> = {}): ScanStatus {
  return { ...IDLE_SCAN, phase, accountId: 1, messagesTotal: 1000, ...over };
}

function failure(code: string, details: Record<string, string | number> | null = null) {
  return new BackendFailure({ code, message: `test ${code}`, details });
}

type FakeBackend = { [K in keyof ScanBackend]: Mock<ScanBackend[K]> };
type FakeDeps = { [K in keyof ScanDeps]: Mock<ScanDeps[K]> };

let clock = 0;

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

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

/** Moves the fake wall clock and the fake timers together, one poll interval at a time. */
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

describe("polling", () => {
  it("asks every 500 ms and never faster, and never while a poll is still in flight", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    expect(backend.status).not.toHaveBeenCalled();
    await tick(5 * POLL_INTERVAL_MS);
    expect(backend.status.mock.calls.length).toBe(5);
    // A slow answer: no second request is sent before it comes back.
    const slow = deferred<ScanStatus>();
    backend.status.mockReturnValueOnce(slow.promise);
    await tick(POLL_INTERVAL_MS);
    const calls = backend.status.mock.calls.length;
    await tick(10_000);
    expect(backend.status.mock.calls.length).toBe(calls);
    slow.resolve(status("scanning"));
    await flush();
    await tick(POLL_INTERVAL_MS);
    expect(backend.status.mock.calls.length).toBe(calls + 1);
  });

  it("leaves no timer behind after a terminal phase, and asks nothing more", async () => {
    for (const terminal of [
      status("done"),
      status("stopped", { stopReason: "dailyBudget" }),
      status("failed", { error: { code: "imapProtocol", message: "x", details: null } }),
    ]) {
      const { store, backend } = setup();
      await store.getState().start(1);
      backend.status.mockResolvedValueOnce(status("scanning")).mockResolvedValue(terminal);
      await tick(3 * POLL_INTERVAL_MS);
      const calls = backend.status.mock.calls.length;
      expect(store.getState().status.phase).toBe(terminal.phase);
      await tick(30_000);
      expect(backend.status.mock.calls.length, terminal.phase).toBe(calls);
      expect(vi.getTimerCount(), terminal.phase).toBe(0);
    }
  });

  it("a status that is terminal at the very start reloads once and never polls", async () => {
    const { store, backend, deps } = setup();
    backend.start.mockResolvedValue(status("done", { messagesDone: 5, percent: 100 }));
    await store.getState().start(1);
    await tick(10_000);
    expect(backend.status).not.toHaveBeenCalled();
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
  });

  it("an unknown phase from a newer engine is treated as over: one reload, no polling, no crash", async () => {
    const { store, backend, deps } = setup();
    backend.start.mockResolvedValue({ ...status("scanning"), phase: "weird" as ScanPhase });
    await store.getState().start(1);
    await tick(5_000);
    expect(backend.status).not.toHaveBeenCalled();
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    expect(store.getState().status.phase).toBe("weird");
  });

  it("the engine forgetting the scan (idle) ends the following without a reload storm", async () => {
    const { store, backend, deps } = setup();
    await store.getState().start(1);
    backend.status.mockResolvedValue(status("idle"));
    await tick(3 * POLL_INTERVAL_MS);
    expect(store.getState().status).toEqual(IDLE_SCAN);
    const calls = backend.status.mock.calls.length;
    await tick(10_000);
    expect(backend.status.mock.calls.length).toBe(calls);
    expect(deps.refreshData.mock.calls.length).toBeLessThanOrEqual(1);
  });

  // QA4-4: spec 04 section 11.1 point 3 says the store polls "while the phase is not terminal". One failed
  // `scan_status` (a transient IPC error) is not a terminal phase of the scan, but the store marks it failed and never
  // polls again: the running scan can no longer be stopped from the UI (the Stop button needs a running phase).
  it("QA4-4: a single failed poll does not end the following of a running scan", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    backend.status.mockRejectedValueOnce(failure("internal")).mockResolvedValue(status("scanning"));
    await tick(3 * POLL_INTERVAL_MS);
    const afterFailure = backend.status.mock.calls.length;
    await tick(5_000);
    expect(
      backend.status.mock.calls.length,
      "the store stopped polling after one error",
    ).toBeGreaterThan(afterFailure);
    expect(store.getState().status.phase).not.toBe("failed");
  });

  it("persistent poll failures keep the last status, count up, slow the cadence, and recover on one answer", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    backend.status.mockRejectedValue(failure("internal"));
    await tick(10 * POLL_INTERVAL_MS);
    const s = store.getState();
    expect(s.status.phase, "the last known status is kept, so Stop stays reachable").toBe(
      "scanning",
    );
    expect(s.status.accountId).toBe(1);
    expect(s.pollFailures).toBeGreaterThanOrEqual(3);
    // From the sixth failure the cadence is 2 s: fewer calls per interval than at 500 ms.
    const before = backend.status.mock.calls.length;
    await tick(10_000);
    expect(backend.status.mock.calls.length - before).toBeLessThanOrEqual(6);
    expect(backend.status.mock.calls.length - before).toBeGreaterThanOrEqual(4);
    backend.status.mockResolvedValue(status("scanning", { messagesDone: 5 }));
    await tick(3_000);
    expect(store.getState().pollFailures).toBe(0);
    expect(store.getState().status.messagesDone).toBe(5);
  });
});

describe("the refresh throttle (2 s) and the terminal reload", () => {
  it("refreshes at 2,000 ms and not at 1,500 ms, only when the count grew", async () => {
    const { store, backend, deps } = setup();
    let done = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(status("scanning", { messagesDone: done, revision: done })),
    );
    await store.getState().start(1);
    done = 10;
    await tick(1_500);
    expect(deps.refreshData, "not before 2 s").not.toHaveBeenCalled();
    await tick(REFRESH_INTERVAL_MS - 1_500);
    expect(deps.refreshData, "at 2 s").toHaveBeenCalledTimes(1);
    // No growth: not a single reload in the next 10 s.
    await tick(10_000);
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    // Growth again: due at once (the last reload is older than 2 s).
    done = 20;
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(2);
  });

  it("never reloads more than once per two seconds however fast the count grows", async () => {
    const { store, backend, deps } = setup();
    let done = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(status("scanning", { messagesDone: (done += 7), revision: done })),
    );
    await store.getState().start(1);
    await tick(20_000);
    expect(deps.refreshData.mock.calls.length).toBeLessThanOrEqual(10);
    expect(deps.refreshData.mock.calls.length).toBeGreaterThanOrEqual(8);
  });

  it("the terminal reload ignores the throttle: it runs even 500 ms after another reload", async () => {
    const { store, backend, deps } = setup();
    let done = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(status("scanning", { messagesDone: (done += 5), revision: done })),
    );
    await store.getState().start(1);
    await tick(2_000);
    const before = deps.refreshData.mock.calls.length;
    expect(before).toBe(1);
    backend.status.mockResolvedValue(status("done", { messagesDone: 999, percent: 100 }));
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshData.mock.calls.length).toBe(before + 1);
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
  });

  it("a reload that fails is one toast per run of failures, and the polling goes on", async () => {
    const { store, backend, deps } = setup();
    let done = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(status("scanning", { messagesDone: (done += 5), revision: done })),
    );
    deps.refreshData.mockRejectedValue(failure("internal"));
    await store.getState().start(1);
    await tick(10_000);
    expect(deps.refreshData.mock.calls.length).toBeGreaterThan(2);
    expect(deps.toast).toHaveBeenCalledTimes(1);
    expect(backend.status.mock.calls.length).toBeGreaterThan(15);
    // The reload works again, then fails again: a second toast.
    deps.refreshData.mockResolvedValueOnce(undefined).mockRejectedValue(failure("internal"));
    await tick(6_000);
    expect(deps.toast.mock.calls.length).toBeLessThanOrEqual(2);
  });

  it("a status whose count goes down (a restarted scan) does not break the reload rule", async () => {
    const { store, backend, deps } = setup();
    const counts = [500, 100, 100, 100, 100, 100, 100, 100];
    let i = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(
        status("scanning", {
          messagesDone: counts[Math.min(i++, counts.length - 1)] ?? 0,
          revision: counts[Math.min(i, counts.length - 1)] ?? 0,
        }),
      ),
    );
    await store.getState().start(1);
    await tick(10_000);
    expect(deps.refreshData.mock.calls.length).toBeLessThanOrEqual(5);
    expect(store.getState().status.phase).toBe("scanning");
  });
});

describe("start, cancel and stale answers", () => {
  it("two simultaneous starts reach the backend once", async () => {
    const { store, backend } = setup();
    const d = deferred<ScanStatus>();
    backend.start.mockReturnValue(d.promise);
    const a = store.getState().start(1);
    const b = store.getState().start(2);
    await flush();
    expect(backend.start).toHaveBeenCalledTimes(1);
    expect(store.getState().starting).toBe(true);
    d.resolve(status("scanning"));
    await Promise.all([a, b]);
    expect(store.getState().starting).toBe(false);
  });

  it("a start while a scan runs is ignored, and allowed again after a terminal phase", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    await store.getState().start(2);
    expect(backend.start).toHaveBeenCalledTimes(1);
    backend.status.mockResolvedValue(status("done"));
    await tick(2 * POLL_INTERVAL_MS);
    await store.getState().start(2);
    expect(backend.start).toHaveBeenCalledTimes(2);
  });

  it("a poll answer that arrives after the user stopped the scan is dropped", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    const slow = deferred<ScanStatus>();
    backend.status.mockReturnValueOnce(slow.promise);
    await tick(POLL_INTERVAL_MS); // the poll is now in flight
    const stopping = store.getState().cancel();
    await flush();
    await stopping;
    expect(store.getState().status.phase).toBe("stopped");
    slow.resolve(status("scanning", { messagesDone: 123 }));
    await flush();
    await tick(5_000);
    expect(store.getState().status.phase, "the stale answer must not bring the scan back").toBe(
      "stopped",
    );
    expect(store.getState().status.messagesDone).not.toBe(123);
  });

  it("a poll answer that arrives after a dismissal or a new start is dropped", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    const slow = deferred<ScanStatus>();
    backend.status.mockReturnValueOnce(slow.promise);
    await tick(POLL_INTERVAL_MS);
    backend.status.mockResolvedValue(status("done"));
    slow.resolve(status("scanning"));
    await tick(3 * POLL_INTERVAL_MS);
    expect(store.getState().status.phase).toBe("done");
    store.getState().dismiss();
    expect(store.getState().status).toEqual(IDLE_SCAN);
    await tick(10_000);
    expect(store.getState().status).toEqual(IDLE_SCAN);
  });

  it("a cancel that fails is a toast and the polling resumes", async () => {
    const { store, backend, deps } = setup();
    await store.getState().start(1);
    backend.cancel.mockRejectedValue(failure("internal"));
    await store.getState().cancel();
    expect(deps.toast).toHaveBeenCalledTimes(1);
    const calls = backend.status.mock.calls.length;
    await tick(3 * POLL_INTERVAL_MS);
    expect(backend.status.mock.calls.length).toBeGreaterThan(calls);
  });

  it("cancel and dismiss with nothing to cancel or dismiss do nothing", async () => {
    const { store, backend } = setup();
    await store.getState().cancel();
    store.getState().dismiss();
    expect(backend.cancel).not.toHaveBeenCalled();
    await store.getState().start(1);
    store.getState().dismiss();
    expect(store.getState().status.phase, "a running scan cannot be dismissed").toBe("scanning");
  });

  it("every refusal path leaves the store ready for a new start", async () => {
    for (const [code, expectRefusal, expectToast, expectFailed] of [
      ["scanRefused", true, false, false],
      ["scanBusy", false, true, false],
      ["busy", false, true, false],
      ["authRevoked", false, false, true],
      ["networkUnavailable", false, false, true],
      ["internal", false, false, true],
    ] as const) {
      const { store, backend, deps } = setup();
      backend.start.mockRejectedValueOnce(
        failure(code, code === "scanRefused" ? { reason: "allMailHidden" } : null),
      );
      await store.getState().start(7);
      const s = store.getState();
      expect(s.starting, code).toBe(false);
      expect(s.refusal !== null, code).toBe(expectRefusal);
      expect(deps.toast.mock.calls.length > 0, code).toBe(expectToast);
      expect(s.status.phase === "failed", code).toBe(expectFailed);
      if (expectFailed) expect(s.status.accountId, code).toBe(7);
      await tick(5_000);
      expect(
        backend.status,
        `${code}: nothing is polled after a failed start`,
      ).not.toHaveBeenCalled();
      // And a second try works.
      await store.getState().start(7);
      expect(backend.start, code).toHaveBeenCalledTimes(2);
      store.getState().dismissRefusal();
      expect(store.getState().refusal).toBeNull();
    }
  });

  it("without a scan backend (browser mode) every action is a desktopOnly toast and nothing throws", async () => {
    const deps = fakeDeps();
    const store = createScanStore(deps);
    store.getState().attach(null);
    await store.getState().start(1);
    await store.getState().cancel();
    await store.getState().adopt();
    expect(deps.toast.mock.calls[0]?.[0].code).toBe("desktopOnly");
    expect(store.getState().status).toEqual(IDLE_SCAN);
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("adopt (the page was reloaded while a scan runs)", () => {
  it("follows a running scan and shows its account; ignores a finished one", async () => {
    const { store, backend, deps } = setup();
    backend.status.mockResolvedValue(status("done"));
    await store.getState().adopt();
    expect(store.getState().status).toEqual(IDLE_SCAN);
    expect(deps.showAccount).not.toHaveBeenCalled();
    backend.status.mockResolvedValue(status("scanning", { accountId: 4 }));
    await store.getState().adopt();
    expect(store.getState().status.phase).toBe("scanning");
    expect(deps.showAccount).toHaveBeenCalledWith(4);
    await tick(2 * POLL_INTERVAL_MS);
    expect(backend.status.mock.calls.length).toBeGreaterThan(2);
  });

  it("a failing status call at adopt is one toast and no timer", async () => {
    const { store, backend, deps } = setup();
    backend.status.mockRejectedValue(failure("internal"));
    await store.getState().adopt();
    expect(deps.toast).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("a showAccount that fails is a toast and the scan is still followed", async () => {
    const { store, backend, deps } = setup();
    deps.showAccount.mockRejectedValue(failure("notFound"));
    await store.getState().start(1);
    expect(deps.toast).toHaveBeenCalledTimes(1);
    await tick(2 * POLL_INTERVAL_MS);
    expect(backend.status).toHaveBeenCalled();
  });
});

describe("hostile statuses from the backend", () => {
  it("odd numbers are stored as they come and never crash the store", async () => {
    const { store, backend } = setup();
    const hostile = [
      status("scanning", { percent: 1e9, messagesDone: Number.MAX_SAFE_INTEGER, bytesToday: -1 }),
      status("scanning", { percent: Number.NaN, etaSecs: Number.POSITIVE_INFINITY }),
      status("scanning", { messagesTotal: 0, messagesDone: 5, percent: -3 }),
      status("scanning", { accountId: null }),
    ];
    let i = 0;
    backend.status.mockImplementation(() =>
      Promise.resolve(hostile[i++ % hostile.length] ?? status("scanning")),
    );
    await store.getState().start(1);
    await tick(10_000);
    expect(store.getState().status.phase).toBe("scanning");
    expect(vi.getTimerCount()).toBe(1);
  });
});
