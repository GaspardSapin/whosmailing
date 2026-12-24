// The scan store and a Trash move run (spec docs/specs/07-trash.md D11 and section 11.2 point 4): the run lives in
// the scan slot, so the store follows it from the snapshot another module hands over, refreshes the treemap when
// `revision` moves during a move (rows disappear as chunks complete), and never reloads for a dry run.
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import type { ScanStatus } from "@/backend/types";
import { makeSummary, trashStatus } from "@/test/trashFixtures";
import {
  createScanStore,
  IDLE_SCAN,
  POLL_INTERVAL_MS,
  REFRESH_INTERVAL_MS,
  type ScanDeps,
} from "../scan";

type FakeDeps = { [K in keyof ScanDeps]: Mock<ScanDeps[K]> };

let clock = 0;

function setup(first: ScanStatus) {
  const backend = {
    start: vi.fn<ScanBackend["start"]>(),
    status: vi.fn<ScanBackend["status"]>().mockResolvedValue(first),
    cancel: vi.fn<ScanBackend["cancel"]>().mockResolvedValue(trashStatus("stopped")),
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

describe("follow", () => {
  it("polls the run without switching the screen to an account", async () => {
    const running = trashStatus("scanning", { dryRun: false, stage: "moving" });
    const { store, backend, deps } = setup(running);
    store.getState().follow(running);
    expect(store.getState().status.kind).toBe("trash");
    await tick(POLL_INTERVAL_MS);
    expect(backend.status).toHaveBeenCalled();
    expect(deps.showAccount).not.toHaveBeenCalled();
  });

  it("does nothing in browser mode", () => {
    const { store } = setup(trashStatus("scanning"));
    store.getState().attach(null);
    store.getState().follow(trashStatus("scanning"));
    expect(store.getState().status).toEqual(IDLE_SCAN);
  });
});

describe("a move refreshes the treemap on `revision`, a verification never does", () => {
  it("reloads the data when the revision moves during a move, at most every two seconds", async () => {
    const first = trashStatus("scanning", { dryRun: false, stage: "moving" }, { revision: 0 });
    const { store, backend, deps } = setup(first);
    store.getState().follow(first);
    backend.status.mockResolvedValue(
      trashStatus("scanning", { dryRun: false, stage: "moving", moved: 500 }, { revision: 1 }),
    );
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    backend.status.mockResolvedValue(
      trashStatus("scanning", { dryRun: false, stage: "moving", moved: 1000 }, { revision: 2 }),
    );
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(2);
  });

  it("the end of a move makes one last reload and refreshes the accounts", async () => {
    const first = trashStatus("scanning", { dryRun: false });
    const { store, backend, deps } = setup(first);
    store.getState().follow(first);
    backend.status.mockResolvedValue(
      trashStatus("done", { dryRun: false, moved: 398 }, { revision: 3 }, makeSummary()),
    );
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
    expect(store.getState().status.phase).toBe("done");
  });

  it("an update run that is already over at the first snapshot (moved 120, no running status seen) still reloads the treemap and the cards", async () => {
    const over = trashStatus(
      "done",
      { dryRun: false, moved: 120, itemsTotal: 120 },
      { revision: 4 },
      makeSummary({ moved: 120, gone: 0, protected: 0, failed: 0 }),
    );
    const { store, deps } = setup(over);
    store.getState().follow(over);
    await tick(POLL_INTERVAL_MS);
    expect(store.getState().status.phase).toBe("done");
    expect(deps.refreshData).toHaveBeenCalledTimes(1);
    expect(deps.refreshAccounts).toHaveBeenCalledTimes(1);
  });

  it("a dry run reloads nothing, not even at its end", async () => {
    const first = trashStatus("scanning", { dryRun: true });
    const { store, backend, deps } = setup(first);
    store.getState().follow(first);
    await tick(REFRESH_INTERVAL_MS + POLL_INTERVAL_MS);
    backend.status.mockResolvedValue(trashStatus("done", { dryRun: true }, { revision: 0 }));
    await tick(POLL_INTERVAL_MS);
    expect(deps.refreshData).not.toHaveBeenCalled();
    expect(deps.refreshAccounts).not.toHaveBeenCalled();
    expect(store.getState().status.phase).toBe("done");
  });

  it("cancel stops a running move through the same call as a scan", async () => {
    const first = trashStatus("scanning", { dryRun: false });
    const { store, backend } = setup(first);
    store.getState().follow(first);
    await store.getState().cancel();
    expect(backend.cancel).toHaveBeenCalledTimes(1);
    expect(store.getState().status.phase).toBe("stopped");
  });
});
