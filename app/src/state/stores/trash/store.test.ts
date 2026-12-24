// The Trash move store: plan, verify (a dry run), confirm, move, result, the failures, stop and close, the panel's
// batch list. The scan store is replaced by a fake whose snapshots the test pushes (spec 07 section 11.2).
import { setLanguage } from "@/locale";
import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { BackendFailure } from "@/backend/backend";
import type { TrashBackend } from "@/backend/trash";
import type { PathStep, TrashBatchView, Query, ScanStatus } from "@/backend/types";
import {
  CODE,
  makeBatch,
  makePlan,
  makeReport,
  makeSummary,
  trashStatus,
} from "@/test/trashFixtures";
import { untreated } from "@/components/Trash/remaining";
import { IDLE_SCAN } from "../scan";
import {
  createTrashStore,
  stagedDraft,
  typedCountMatches,
  type TrashDeps,
  type TrashState,
} from "./store";
import type { StoreApi } from "zustand/vanilla";

const QUERY: Query = {
  surface: "size",
  box: "all",
  read: "all",
  sources: [],
  groupBy: ["domain", "message"],
  path: [],
  search: null,
  limit: 200,
  sort: "surface",
  descending: true,
  generation: 3,
};
const NODE: PathStep = { axis: "domain", key: 12 };

function failure(code: string, details: Record<string, string> | null = null): BackendFailure {
  return new BackendFailure({ code, message: code, details });
}

interface Rig {
  store: StoreApi<TrashState>;
  backend: {
    plan: ReturnType<typeof vi.fn>;
    batches: ReturnType<typeof vi.fn>;
    apply: ReturnType<typeof vi.fn>;
  };
  deps: TrashDeps & {
    followScan: ReturnType<typeof vi.fn>;
    cancelScan: ReturnType<typeof vi.fn>;
    dismissScan: ReturnType<typeof vi.fn>;
    refreshAccounts: ReturnType<typeof vi.fn>;
  };
  /** Pushes a snapshot of the scan store to the watcher. */
  push(status: ScanStatus): void;
}

function rig(): Rig {
  let listener: ((status: ScanStatus) => void) | null = null;
  const backend = {
    plan: vi.fn().mockResolvedValue(makePlan()),
    batches: vi.fn().mockResolvedValue([]),
    apply: vi.fn().mockResolvedValue(trashStatus("scanning")),
  };
  const deps = {
    now: () => 1_800_000_000_000,
    followScan: vi.fn(),
    cancelScan: vi.fn().mockResolvedValue(undefined),
    dismissScan: vi.fn(),
    watchScan: (l: (status: ScanStatus) => void) => {
      listener = l;
      return () => {
        listener = null;
      };
    },
    refreshAccounts: vi.fn().mockResolvedValue(undefined),
  };
  const store = createTrashStore(deps);
  store.getState().attach(backend as unknown as TrashBackend);
  return { store, backend, deps, push: (s) => listener?.(s) };
}

/** Plans, verifies and lands on the confirmation. */
async function toConfirm(r: Rig, report = makeReport()): Promise<void> {
  await r.store.getState().open(1, QUERY, NODE);
  r.push(trashStatus("done", {}, {}, report));
}

let r: Rig;
beforeEach(() => {
  r = rig();
});

describe("typedCountMatches", () => {
  it("accepts the digits, with or without grouping spaces, and nothing else", () => {
    expect(typedCountMatches("1200", 1200)).toBe(true);
    expect(typedCountMatches("1 200", 1200)).toBe(true);
    expect(typedCountMatches("1\u202f200", 1200)).toBe(true);
    expect(typedCountMatches(" 1200 ", 1200)).toBe(true);
    for (const bad of [
      "",
      "1199",
      "1201",
      "12e2",
      "1,200",
      "0x4b0",
      "1200a",
      "-1200",
      "１２００",
    ]) {
      expect(typedCountMatches(bad, 1200), bad).toBe(false);
    }
  });
});

describe("typedCountMatches in the language of the page", () => {
  afterEach(() => setLanguage("fr"));

  it("accepts its own group separator, in groups of three, then compares exactly", () => {
    setLanguage("en");
    for (const good of ["12345", "12,345", "12 345", "12\u00a0345", "12\u202f345", " 12,345 "]) {
      expect(typedCountMatches(good, 12345), good).toBe(true);
    }
    for (const bad of ["12,346", "1,2345", "123,45", "12,,345", "12.345", ",12345", "12345,"]) {
      expect(typedCountMatches(bad, 12345), bad).toBe(false);
    }
    setLanguage("fr");
    expect(typedCountMatches("12,345", 12345)).toBe(false);
    expect(typedCountMatches("12\u202f345", 12345)).toBe(true);
  });
});

describe("stagedDraft", () => {
  it("is the newest draft that has not expired", () => {
    const now = 1_800_050_000_000;
    const batches = [
      makeBatch({ id: 1, createdAt: 1_800_000_000 }),
      makeBatch({ id: 2, createdAt: 1_800_040_000 }),
      makeBatch({ id: 3, createdAt: 1_800_045_000, state: "done" }),
      makeBatch({ id: 4, createdAt: 1_700_000_000 }),
    ];
    expect(stagedDraft(batches, now)?.id).toBe(2);
    expect(stagedDraft([], now)).toBeNull();
    expect(stagedDraft([makeBatch({ createdAt: 1_700_000_000 })], now)).toBeNull();
  });
});

describe("browser mode", () => {
  it("reports desktopOnly and never plans", async () => {
    r.store.getState().attach(null);
    await r.store.getState().open(1, QUERY, NODE);
    expect(r.store.getState().step).toBe("error");
    expect(r.store.getState().error?.code).toBe("desktopOnly");
    expect(r.backend.plan).not.toHaveBeenCalled();
  });
});

describe("plan and verification", () => {
  it("plans with exactly the query and the node, then starts a dry run and follows the run", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    expect(r.backend.plan).toHaveBeenCalledWith({ accountId: 1, query: QUERY, node: NODE });
    expect(r.backend.apply).toHaveBeenCalledWith({
      accountId: 1,
      batchId: 7,
      confirmCode: null,
      language: "fr",
    });
    expect(r.deps.followScan).toHaveBeenCalledTimes(1);
    const s = r.store.getState();
    expect(s.step).toBe("verifying");
    expect(s.label).toBe("example.com");
    expect(s.labelDir).toBe("ltr");
  });

  it("a year or a label node keeps the automatic direction", async () => {
    await r.store.getState().open(1, QUERY, { axis: "year", key: 2020 });
    expect(r.store.getState().labelDir).toBe("auto");
  });

  it("the end of the verification gives the confirmation from the verified numbers", async () => {
    await toConfirm(r);
    const s = r.store.getState();
    expect(s.step).toBe("confirm");
    expect(s.confirm).toMatchObject({
      batchId: 7,
      label: "example.com",
      count: 398,
      bytes: 24_000_000,
      checked: 412,
      gone: 9,
      protectedCount: 5,
      confirmCode: CODE,
      exclusions: { starred: 12, drafts: 0, sent: 3 },
      period: { firstDay: 16_001, lastDay: 20_800 },
      needsTypedCount: false,
    });
    expect(r.deps.dismissScan).toHaveBeenCalled();
  });

  it("asks to type the count above 1,000 verified messages, or when the plan said so", async () => {
    await toConfirm(r, makeReport({ verified: 1_001 }));
    expect(r.store.getState().confirm?.needsTypedCount).toBe(true);
    const other = rig();
    other.backend.plan.mockResolvedValue(makePlan({ needsTypedCount: true }));
    await other.store.getState().open(1, QUERY, NODE);
    other.push(trashStatus("done", {}, {}, makeReport({ verified: 900 })));
    expect(other.store.getState().confirm?.needsTypedCount).toBe(true);
  });

  it("ignores snapshots of another batch, of a running run and the stale ones before the follow", async () => {
    r.backend.apply.mockImplementationOnce(async () => {
      // A finished run of an earlier flow is still in the scan store: it must not settle this flow.
      r.push(trashStatus("done", {}, {}, makeReport()));
      return trashStatus("scanning");
    });
    await r.store.getState().open(1, QUERY, NODE);
    expect(r.store.getState().step).toBe("verifying");
    r.push(trashStatus("scanning", { verified: 100 }));
    r.push(trashStatus("done", { batchId: 99 }, {}, makeReport()));
    expect(r.store.getState().step).toBe("verifying");
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().step).toBe("confirm");
  });

  it("a refused plan shows the refusal and never starts a verification", async () => {
    r.backend.plan.mockRejectedValue(failure("trashRefused", { reason: "planTooLarge" }));
    await r.store.getState().open(1, QUERY, NODE);
    const s = r.store.getState();
    expect(s.step).toBe("error");
    expect(s.error?.code).toBe("trashRefused");
    expect(s.error?.details).toEqual({ reason: "planTooLarge" });
    expect(r.backend.apply).not.toHaveBeenCalled();
  });

  it("a refused or failed dry run shows its error and offers no retry of the move", async () => {
    r.backend.apply.mockRejectedValue(failure("trashRefused", { reason: "planExpired" }));
    await r.store.getState().open(1, QUERY, NODE);
    expect(r.store.getState()).toMatchObject({ step: "error", confirm: null });
    expect(r.store.getState().error?.details).toEqual({ reason: "planExpired" });

    const other = rig();
    await other.store.getState().open(1, QUERY, NODE);
    other.push(
      trashStatus("failed", {}, { error: { code: "imapProtocol", message: "", details: null } }),
    );
    expect(other.store.getState().step).toBe("error");
    expect(other.store.getState().error?.code).toBe("imapProtocol");
  });

  it("stopping the verification closes the dialog and leaves the draft", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    await r.store.getState().stop();
    expect(r.deps.cancelScan).toHaveBeenCalled();
    r.push(trashStatus("stopped", {}, { stopReason: "cancelled" }));
    expect(r.store.getState().step).toBe("closed");
  });

  it("ignores a second open while a flow is open", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    await r.store.getState().open(1, QUERY, NODE);
    expect(r.backend.plan).toHaveBeenCalledTimes(1);
  });

  it("a close during the plan drops the late answer", async () => {
    let release: (v: ReturnType<typeof makePlan>) => void = () => {};
    r.backend.plan.mockReturnValue(new Promise((resolve) => (release = resolve)));
    const opening = r.store.getState().open(1, QUERY, NODE);
    await r.store.getState().close();
    release(makePlan());
    await opening;
    expect(r.store.getState().step).toBe("closed");
    expect(r.backend.apply).not.toHaveBeenCalled();
  });
});

describe("the move", () => {
  it("sends the move with the code of the batch, and only from the confirmation", async () => {
    await r.store.getState().confirmMove();
    expect(r.backend.apply).not.toHaveBeenCalled();
    await toConfirm(r);
    r.backend.apply.mockClear();
    await r.store.getState().confirmMove();
    expect(r.backend.apply).toHaveBeenCalledWith({
      accountId: 1,
      batchId: 7,
      confirmCode: CODE,
      language: "fr",
    });
    expect(r.store.getState().step).toBe("moving");
    expect(r.deps.followScan).toHaveBeenCalledTimes(2);
  });

  it("the end of the move gives the result and refreshes the accounts and the batches", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(trashStatus("done", { dryRun: false, moved: 398 }, {}, makeSummary()));
    const s = r.store.getState();
    expect(s.step).toBe("result");
    expect(s.summary).toMatchObject({ moved: 398, failed: 0, state: "done" });
    expect(s.stopped).toBe(false);
    expect(r.deps.refreshAccounts).toHaveBeenCalled();
    expect(r.backend.batches).toHaveBeenCalledWith(1);
  });

  it("keeps the whole batch total of the run that ended: 800 planned, 300 moved earlier, 500 checked, 100 moved now", async () => {
    // The resume verified only the 500 still open (`checked`), but the summary counts the whole batch.
    await toConfirm(r, makeReport({ checked: 500, verified: 500 }));
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "stopped",
        { dryRun: false, itemsTotal: 800, moved: 400 },
        { stopReason: "cancelled" },
        makeSummary({ state: "aborted", moved: 400, gone: 0, protected: 0, failed: 0 }),
      ),
    );
    const s = r.store.getState();
    expect(s).toMatchObject({ step: "result", stopped: true, batchTotal: 800 });
    expect(untreated(s.batchTotal, s.summary)).toBe(400);
  });

  it("ignores the run status of another batch: no result, no total", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "done",
        { dryRun: false, batchId: 99, itemsTotal: 5_000 },
        {},
        makeSummary({ batchId: 99, moved: 1 }),
      ),
    );
    expect(r.store.getState()).toMatchObject({ step: "moving", batchTotal: null, summary: null });
  });

  it("forgets the total when a new run starts", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "stopped",
        { dryRun: false, itemsTotal: 412 },
        { stopReason: "cancelled" },
        makeSummary({ state: "aborted", moved: 10 }),
      ),
    );
    expect(r.store.getState().batchTotal).toBe(412);
    await r.store.getState().retryMove();
    expect(r.store.getState().batchTotal).toBeNull();
  });

  it("a resume derives the messages sent earlier and no longer shown: count - moved - gone - protected - checked", async () => {
    const batch = makeBatch({ count: 120, moved: 0, gone: 0, protected: 0, failed: 120 });
    await r.store.getState().resume(1, batch);
    r.push(
      trashStatus("done", {}, {}, makeReport({ checked: 0, verified: 0, gone: 0, protected: 0 })),
    );
    expect(r.store.getState().confirm).toMatchObject({ count: 0, sentEarlier: 120 });
  });

  it("a resume with everything accounted for, and a fresh plan, have no sentEarlier", async () => {
    // 800 planned, 300 moved earlier, 500 checked now: nothing is missing.
    await r.store.getState().resume(1, makeBatch({ count: 800, moved: 300 }));
    r.push(trashStatus("done", {}, {}, makeReport({ checked: 500, verified: 500 })));
    expect(r.store.getState().confirm?.sentEarlier).toBeUndefined();
    await r.store.getState().close();
    await toConfirm(r);
    expect(r.store.getState().confirm?.sentEarlier).toBeUndefined();
  });

  it("uses checked, not verified: one queued item now gone plus 120 failed items absent is 120, not 121", async () => {
    await r.store
      .getState()
      .resume(1, makeBatch({ count: 121, moved: 0, gone: 0, protected: 0, failed: 120 }));
    r.push(
      trashStatus(
        "done",
        {},
        {},
        makeReport({
          checked: 1,
          verified: 0,
          gone: 1,
          protected: 0,
          verifiedBytes: 0,
          sample: [],
        }),
      ),
    );
    expect(r.store.getState().confirm).toMatchObject({ count: 0, gone: 1, sentEarlier: 120 });
  });

  it("an update run (120 sent earlier, nothing to move) ends on the result card at once and reloads the cards and the batch list", async () => {
    await r.store.getState().resume(1, makeBatch({ count: 120, moved: 0, failed: 120 }));
    r.push(
      trashStatus("done", {}, {}, makeReport({ checked: 0, verified: 0, gone: 0, protected: 0 })),
    );
    expect(r.store.getState().confirm?.sentEarlier).toBe(120);
    await r.store.getState().confirmMove();
    expect(r.backend.apply).toHaveBeenLastCalledWith({
      accountId: 1,
      batchId: 7,
      confirmCode: CODE,
      language: "fr",
    });
    r.backend.batches.mockClear();
    // The first snapshot already holds the end: no `moving` stage was ever seen on screen.
    r.push(
      trashStatus(
        "done",
        { dryRun: false, moved: 120, itemsTotal: 120 },
        {},
        makeSummary({ moved: 120, gone: 0, protected: 0, failed: 0 }),
      ),
    );
    const s = r.store.getState();
    expect(s).toMatchObject({ step: "result", stopped: false, batchTotal: 120 });
    expect(s.summary).toMatchObject({ moved: 120, failed: 0 });
    expect(r.deps.refreshAccounts).toHaveBeenCalledTimes(1);
    expect(r.backend.batches).toHaveBeenCalledWith(1);
  });

  it.each([
    ["moved is negative", { moved: -5 }, 0],
    ["gone is negative", { gone: -100 }, 0],
    ["protected is fractional", { protected: 0.5 }, 0],
    ["count is not a safe integer", { count: Number.MAX_SAFE_INTEGER + 2 }, 0],
    ["checked is negative", {}, -1_000],
  ])("forged numbers derive nothing: %s", async (_name, over, checked) => {
    await r.store.getState().resume(1, makeBatch({ count: 120, failed: 120, ...over }));
    r.push(
      trashStatus("done", {}, {}, makeReport({ checked, verified: 0, gone: 0, protected: 0 })),
    );
    expect(r.store.getState().confirm?.sentEarlier).toBeUndefined();
  });

  it("with some left to move, the earlier ones are counted apart", async () => {
    await r.store.getState().resume(1, makeBatch({ count: 120, moved: 0, failed: 20 }));
    r.push(trashStatus("done", {}, {}, makeReport({ checked: 100, verified: 100 })));
    expect(r.store.getState().confirm).toMatchObject({ count: 100, sentEarlier: 20 });
  });

  it("a stopped move is a resumable result; a partial one shows its failed count", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "stopped",
        { dryRun: false, moved: 200 },
        { stopReason: "cancelled" },
        makeSummary({ state: "aborted", moved: 200, failed: 0 }),
      ),
    );
    expect(r.store.getState()).toMatchObject({ step: "result", stopped: true });

    await r.store.getState().retryMove();
    expect(r.store.getState().step).toBe("moving");
    r.push(
      trashStatus(
        "done",
        { dryRun: false },
        {},
        makeSummary({ state: "aborted", moved: 384, failed: 14 }),
      ),
    );
    expect(r.store.getState().summary?.failed).toBe(14);
    expect(r.backend.apply).toHaveBeenLastCalledWith({
      accountId: 1,
      batchId: 7,
      confirmCode: CODE,
      language: "fr",
    });
  });

  it("a failed move shows the error and can be run again with the same code", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "failed",
        { dryRun: false },
        { error: { code: "imapProtocol", message: "", details: null } },
      ),
    );
    expect(r.store.getState()).toMatchObject({ step: "error" });
    expect(r.store.getState().error?.code).toBe("imapProtocol");
    expect(r.store.getState().confirm?.confirmCode).toBe(CODE);
    await r.store.getState().retryMove();
    expect(r.backend.apply).toHaveBeenLastCalledWith({
      accountId: 1,
      batchId: 7,
      confirmCode: CODE,
      language: "fr",
    });
  });

  it("a refused move (busy, mismatch) is an error, not a result", async () => {
    await toConfirm(r);
    r.backend.apply.mockRejectedValue(failure("scanBusy"));
    await r.store.getState().confirmMove();
    expect(r.store.getState().step).toBe("error");
    expect(r.store.getState().error?.code).toBe("scanBusy");
  });

  it("Stop asks the scan slot to stop; closing is refused while moving", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    await r.store.getState().stop();
    expect(r.deps.cancelScan).toHaveBeenCalledTimes(1);
    await r.store.getState().close();
    expect(r.store.getState().step).toBe("moving");
  });
});

describe("the native confirmation window (amendment of 2026-12-20)", () => {
  it("the stage awaitingConfirmation keeps the flow in the moving step and writes nothing", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(trashStatus("scanning", { dryRun: false, stage: "awaitingConfirmation" }));
    const s = r.store.getState();
    expect(s.step).toBe("moving");
    expect(s.summary).toBeNull();
    expect(r.deps.refreshAccounts).not.toHaveBeenCalled();
  });

  it("a declined window is neither a result nor an error: nothing moved, the confirmation is kept", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "stopped",
        { dryRun: false, stage: "awaitingConfirmation" },
        { stopReason: "cancelled" },
        makeSummary({
          state: "declined",
          moved: 0,
          movedBytes: 0,
          gone: 0,
          protected: 0,
          movedAt: null,
        }),
      ),
    );
    const s = r.store.getState();
    expect(s.step).toBe("declined");
    expect(s.summary).toMatchObject({ state: "declined", moved: 0 });
    expect(s.error).toBeNull();
    expect(s.stopped).toBe(false);
    expect(s.confirm).not.toBeNull();
    // The accounts are untouched (nothing moved); the batch list is read again (the draft is still there).
    expect(r.deps.refreshAccounts).not.toHaveBeenCalled();
    expect(r.backend.batches).toHaveBeenCalledWith(1);
  });

  it("backToConfirm returns to the confirmation without any request, and only from declined", async () => {
    await toConfirm(r);
    r.store.getState().backToConfirm();
    expect(r.store.getState().step).toBe("confirm");
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "stopped",
        { dryRun: false },
        { stopReason: "cancelled" },
        makeSummary({ state: "declined", moved: 0, movedBytes: 0, movedAt: null }),
      ),
    );
    r.backend.apply.mockClear();
    r.store.getState().backToConfirm();
    const s = r.store.getState();
    expect(s.step).toBe("confirm");
    expect(s.summary).toBeNull();
    expect(r.backend.apply).not.toHaveBeenCalled();
    // From the confirmation the move is sent again with the same code (which verifies and asks the window again).
    await r.store.getState().confirmMove();
    expect(r.backend.apply).toHaveBeenCalledWith({
      accountId: 1,
      batchId: 7,
      confirmCode: CODE,
      language: "fr",
    });
  });

  it("a stopped move without a declined summary is still the resumable result", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    r.push(
      trashStatus(
        "stopped",
        { dryRun: false },
        { stopReason: "cancelled" },
        makeSummary({ state: "aborted", moved: 100 }),
      ),
    );
    expect(r.store.getState().step).toBe("result");
    expect(r.store.getState().stopped).toBe(true);
  });

  it("the refusal unprotectedPlan on the verification is an error with no retry of the move", async () => {
    r.backend.apply.mockRejectedValueOnce(failure("trashRefused", { reason: "unprotectedPlan" }));
    await r.store.getState().open(1, QUERY, NODE);
    const s = r.store.getState();
    expect(s.step).toBe("error");
    expect(s.error?.details).toEqual({ reason: "unprotectedPlan" });
    expect(s.confirm).toBeNull();
  });
});

describe("the native confirmation on this platform (spec 08 D5)", () => {
  it("the confirmation carries nativeConfirm from the plan", async () => {
    r.backend.plan.mockResolvedValue(makePlan({ nativeConfirm: false }));
    await toConfirm(r);
    expect(r.store.getState().confirm?.nativeConfirm).toBe(false);
    expect(r.store.getState().platformUnsupported).toBe(true);
  });

  it("a batch resumed from the list takes nativeConfirm from its row, and only an explicit true enables it", async () => {
    await r.store.getState().resume(1, makeBatch({ nativeConfirm: true }));
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().confirm?.nativeConfirm).toBe(true);
    await r.store.getState().close();
    await r.store.getState().resume(1, makeBatch({ nativeConfirm: false }));
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().confirm?.nativeConfirm).toBe(false);
    await r.store.getState().close();
    // A row without the field (an old or hostile answer) is unknown: disabled.
    const unknown = { ...makeBatch(), nativeConfirm: undefined } as unknown as TrashBatchView;
    r.store.setState({ platformUnsupported: false });
    await r.store.getState().resume(1, unknown);
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().confirm?.nativeConfirm).toBe(false);
  });

  it("a listing with a row that is not an explicit true marks the system as unsupported for the session", async () => {
    r.backend.batches.mockResolvedValue([makeBatch({ nativeConfirm: false })]);
    await r.store.getState().refreshBatches(1);
    expect(r.store.getState().platformUnsupported).toBe(true);
  });

  it("the store sends no code when the confirmation says the window is unavailable", async () => {
    await toConfirm(r);
    r.store.setState({ confirm: { ...r.store.getState().confirm!, nativeConfirm: false } });
    r.backend.apply.mockClear();
    await r.store.getState().confirmMove();
    expect(r.backend.apply).not.toHaveBeenCalled();
    expect(r.store.getState().step).toBe("confirm");
  });
});

describe("close", () => {
  it("closing the confirmation keeps the draft and clears the flow", async () => {
    await toConfirm(r);
    await r.store.getState().close();
    const s = r.store.getState();
    expect(s).toMatchObject({ step: "closed", confirm: null, batchId: null, error: null });
    expect(r.deps.cancelScan).not.toHaveBeenCalled();
  });

  it("closing a verification stops it first", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    await r.store.getState().close();
    expect(r.deps.cancelScan).toHaveBeenCalled();
    expect(r.store.getState().step).toBe("closed");
  });
});

describe("the batch list and resume", () => {
  it("reads the batches, newest first as the backend gives them, and reports a failure", async () => {
    r.backend.batches.mockResolvedValue([makeBatch({ id: 9 }), makeBatch({ id: 7 })]);
    await r.store.getState().openPanel(1);
    expect(r.store.getState().panelOpen).toBe(true);
    expect(r.store.getState().batches).toMatchObject({ status: "ready" });
    expect(r.store.getState().batches.list.map((b) => b.id)).toEqual([9, 7]);
    r.backend.batches.mockRejectedValue(failure("store"));
    await r.store.getState().refreshBatches(1);
    expect(r.store.getState().batches).toMatchObject({ status: "error", list: [] });
    expect(r.store.getState().batches.error?.code).toBe("store");
    r.store.getState().closePanel();
    expect(r.store.getState().panelOpen).toBe(false);
  });

  it("resume verifies the batch again before the confirmation, without a plan", async () => {
    const batch = makeBatch({ id: 5, label: "old.example", state: "aborted", confirmedAt: 1 });
    await r.store.getState().resume(1, batch);
    expect(r.backend.plan).not.toHaveBeenCalled();
    expect(r.backend.apply).toHaveBeenCalledWith({
      accountId: 1,
      batchId: 5,
      confirmCode: null,
      language: "fr",
    });
    r.push(trashStatus("done", { batchId: 5 }, {}, makeReport()));
    const s = r.store.getState();
    expect(s.step).toBe("confirm");
    expect(s.confirm).toMatchObject({ label: "old.example", period: null, exclusions: null });
  });

  it("never carries a mailbox, a UID, a path or includeStarred to the backend", async () => {
    await toConfirm(r);
    await r.store.getState().confirmMove();
    const sent = JSON.stringify([...r.backend.plan.mock.calls, ...r.backend.apply.mock.calls]);
    for (const forbidden of ["includeStarred", "uids", "mailbox"]) {
      expect(sent).not.toContain(forbidden);
    }
    expect(IDLE_SCAN.trash).toBeNull();
  });
});
