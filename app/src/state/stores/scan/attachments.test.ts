// The scan store and the attachments pass (spec docs/specs/06-attachments.md section 12.2 points 2 and 3): the run
// kind goes to the backend, and while a pass runs a `revision` change refreshes the node detail only, never the
// treemap.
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
} from "./store";

function status(phase: ScanPhase, over: Partial<ScanStatus> = {}): ScanStatus {
  return { ...IDLE_SCAN, phase, kind: "attachments", accountId: 1, messagesTotal: 1000, ...over };
}

type FakeBackend = { [K in keyof ScanBackend]: Mock<ScanBackend[K]> };
type FakeDeps = { [K in keyof ScanDeps]: Mock<ScanDeps[K]> };

let clock = 0;

function setup(first: ScanStatus = status("scanning")) {
  const backend: FakeBackend = {
    start: vi.fn<ScanBackend["start"]>().mockResolvedValue(first),
    status: vi.fn<ScanBackend["status"]>().mockResolvedValue(first),
    cancel: vi.fn<ScanBackend["cancel"]>().mockResolvedValue(status("stopped")),
  };
  const deps: FakeDeps = {
    now: vi.fn<ScanDeps["now"]>(() => clock),
    refreshData: vi.fn<ScanDeps["refreshData"]>().mockResolvedValue(undefined),
    refreshDetail: vi.fn<ScanDeps["refreshDetail"]>(),
    showAccount: vi.fn<ScanDeps["showAccount"]>().mockResolvedValue(undefined),
    refreshAccounts: vi.fn<ScanDeps["refreshAccounts"]>().mockResolvedValue(undefined),
    toast: vi.fn<ScanDeps["toast"]>(),
  };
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

describe("start with a run kind", () => {
  it("passes `attachments` to the backend and remembers it while starting", async () => {
    const { store, backend } = setup();
    let resolve: (s: ScanStatus) => void = () => {};
    backend.start.mockReturnValue(new Promise((r) => (resolve = r)));
    const started = store.getState().start(1, "attachments");
    expect(backend.start).toHaveBeenCalledWith(1, "attachments");
    expect(store.getState().startingRun).toBe("attachments");
    resolve(status("scanning"));
    await started;
    expect(store.getState().starting).toBe(false);
  });

  it("defaults to `auto`", async () => {
    const { store, backend } = setup();
    await store.getState().start(1);
    expect(backend.start).toHaveBeenCalledWith(1, "auto");
  });

  it("a refused pass opens the refusal dialog and keeps the panel idle", async () => {
    const { store, backend } = setup();
    backend.start.mockRejectedValue(
      new BackendFailure({
        code: "scanRefused",
        message: "x",
        details: { reason: "noCompleteScan" },
      }),
    );
    await store.getState().start(1, "attachments");
    expect(store.getState().refusal?.details).toEqual({ reason: "noCompleteScan" });
    expect(store.getState().status.phase).toBe("idle");
  });

  it("a pass that fails to start is shown as an attachments failure (the retry stays a pass)", async () => {
    const { store, backend } = setup();
    backend.start.mockRejectedValue(
      new BackendFailure({ code: "imapAuthFailed", message: "x", details: null }),
    );
    await store.getState().start(1, "attachments");
    expect(store.getState().status.kind).toBe("attachments");
    expect(store.getState().status.phase).toBe("failed");
  });
});

describe("following a pass", () => {
  it("a revision change refreshes the detail, never the treemap data", async () => {
    const { store, backend, deps } = setup();
    await store.getState().start(1, "attachments");
    deps.showAccount.mockClear();
    backend.status.mockResolvedValue(status("scanning", { revision: 3 }));
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    expect(deps.refreshDetail).toHaveBeenCalled();
    expect(deps.refreshData).not.toHaveBeenCalled();
  });

  it("refreshes at most once per interval and not at all while the revision stands still", async () => {
    const { store, backend, deps } = setup();
    await store.getState().start(1, "attachments");
    backend.status.mockResolvedValue(status("scanning", { revision: 1 }));
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    const calls = deps.refreshDetail.mock.calls.length;
    expect(calls).toBe(1);
    await tick(REFRESH_INTERVAL_MS * 2);
    expect(deps.refreshDetail.mock.calls.length).toBe(calls);
  });

  it("the terminal phase refreshes the detail once more and tells the cards", async () => {
    const { store, backend, deps } = setup();
    await store.getState().start(1, "attachments");
    backend.status.mockResolvedValue(status("done", { revision: 9 }));
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshDetail).toHaveBeenCalledTimes(1);
    expect(deps.refreshData).not.toHaveBeenCalled();
    expect(deps.refreshAccounts).toHaveBeenCalled();
  });

  it("a scan still refreshes the treemap data, as before", async () => {
    const { store, backend, deps } = setup(status("scanning", { kind: "scan" }));
    await store.getState().start(1);
    backend.status.mockResolvedValue(status("scanning", { kind: "scan", revision: 2 }));
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalled();
    expect(deps.refreshDetail).not.toHaveBeenCalled();
  });
});
