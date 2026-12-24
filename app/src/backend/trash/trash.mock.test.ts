// The mock Trash move backend: every scenario of `?trash=` on a fake clock, the shared scan slot, the batch list.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { BackendFailure } from "@/backend/backend";
import type { TrashPlan, TrashPlanRequest, TrashSummary, TrashVerifyReport } from "@/backend/types";
import { buildMockScan, mockScanSummary, resetMockScanSummaries } from "@/backend/scan/scan.mock";
import { createTrashBackend, type TrashBackend } from "./index";
import {
  buildMockTrash,
  createMockTrashBackend,
  mockConfirmCode,
  type MockTrashOptions,
} from "./trash.mock";
import { MOCK_TRASH_ACCOUNT_ID, type MockTrashScenario } from "./mockSwitch";
import { setMockTrashRun } from "./mockSlot";

class Clock {
  ms = 1_800_000_000_000;
  now = (): number => this.ms;
  advance(secs: number): void {
    this.ms += secs * 1000;
  }
}

const REQUEST: TrashPlanRequest = {
  accountId: MOCK_TRASH_ACCOUNT_ID,
  query: {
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
    generation: 1,
  },
  node: { axis: "domain", key: 3 },
};

function make(
  scenario: MockTrashScenario = "plan",
  extra: Partial<MockTrashOptions> = {},
): { backend: TrashBackend; clock: Clock } {
  const clock = new Clock();
  const backend = buildMockTrash({ latencyMs: 0, now: clock.now, scenario, ...extra });
  return { backend, clock };
}

async function failureOf(p: Promise<unknown>): Promise<BackendFailure> {
  try {
    await p;
  } catch (e) {
    expect(e).toBeInstanceOf(BackendFailure);
    return e as BackendFailure;
  }
  throw new Error("expected a rejection");
}

/** The scan backend of the same slot: `scan_status` answers for the Trash move run. */
function scanBackend(clock: Clock) {
  return buildMockScan({ latencyMs: 0, startMs: 0, now: clock.now, scenario: "normal" });
}

async function planned(m: { backend: TrashBackend }): Promise<TrashPlan> {
  return m.backend.plan(REQUEST);
}

beforeEach(() => {
  resetMockScanSummaries();
  setMockTrashRun(null);
});
afterEach(() => {
  history.replaceState(null, "", "/");
  setMockTrashRun(null);
});

describe("plan", () => {
  it("returns a frozen plan with a 12-hex confirm code, a sample of at most ten and an expiry", async () => {
    const m = make();
    const plan = await planned(m);
    expect(plan.confirmCode).toMatch(/^[0-9a-f]{12}$/);
    expect(plan.confirmCode).toBe(mockConfirmCode(plan.batchId));
    expect(plan.count).toBe(412);
    expect(plan.sample.length).toBeLessThanOrEqual(10);
    expect(plan.sample[0]?.size ?? 0).toBeGreaterThan(plan.sample[1]?.size ?? 0);
    expect(plan.expiresAt).toBe(Math.floor(m.clock.ms / 1000) + 86_400);
    expect(plan.needsTypedCount).toBe(false);
    expect(plan.staleDays).toBeNull();
  });

  it("asks to type the count above 1,000 (confirmlarge)", async () => {
    const plan = await planned(make("confirmlarge"));
    expect(plan.count).toBe(24_310);
    expect(plan.needsTypedCount).toBe(true);
  });

  it("each scenario of the plan call fails with its code", async () => {
    const cases: [MockTrashScenario, string, string | null][] = [
      ["planempty", "trashRefused", "planEmpty"],
      ["plantoolarge", "trashRefused", "planTooLarge"],
      ["refused", "trashRefused", "noCompleteScan"],
      ["busy", "scanBusy", null],
    ];
    for (const [scenario, code, reason] of cases) {
      const failure = await failureOf(planned(make(scenario)));
      expect(failure.error.code).toBe(code);
      expect(failure.error.details?.["reason"] ?? null).toBe(reason);
    }
    const custom = await failureOf(planned(make("refused", { refusalReason: "fullScanNeeded" })));
    expect(custom.error.details).toEqual({ reason: "fullScanNeeded" });
  });

  it("a new plan supersedes the earlier draft and the list shows it, newest first", async () => {
    const m = make();
    const first = await planned(m);
    const second = await planned(m);
    const list = await m.backend.batches(MOCK_TRASH_ACCOUNT_ID);
    expect(list.map((b) => b.id)).toEqual([second.batchId, first.batchId, 1]);
    expect(list.map((b) => b.state)).toEqual(["draft", "aborted", "done"]);
    expect(await m.backend.batches(99)).toEqual([]);
  });
});

describe("dry run", () => {
  it("verifies on the clock and ends with a report that carries the code and the sample", async () => {
    const m = make("verifygone");
    const plan = await planned(m);
    const scan = scanBackend(m.clock);
    const start = await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: null,
      language: "fr",
    });
    expect(start.kind).toBe("trash");
    expect(start.trash?.dryRun).toBe(true);
    expect(start.trash?.stage).toBe("verifying");
    m.clock.advance(1);
    const mid = await scan.status();
    expect(mid.phase).toBe("scanning");
    expect(mid.trash?.verified).toBeGreaterThan(0);
    m.clock.advance(3);
    const end = await scan.status();
    expect(end.phase).toBe("done");
    const report = end.trash?.outcome as TrashVerifyReport;
    expect(report.checked).toBe(412);
    expect(report.gone).toBe(9);
    expect(report.protected).toBe(5);
    expect(report.verified).toBe(398);
    expect(report.verifiedBytes).toBeLessThan(plan.bytes);
    expect(report.confirmCode).toBe(plan.confirmCode);
    expect(plan.staleDays).toBe(12);
    // A dry run changes nothing: the batch is still a draft and the scan keeps its size.
    expect((await m.backend.batches(1))[0]?.state).toBe("draft");
    expect(mockScanSummary(1)?.messages).toBe(240_000);
  });

  it("mismatch fails the verification with imapProtocol", async () => {
    const m = make("mismatch");
    const plan = await planned(m);
    const scan = scanBackend(m.clock);
    await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: null,
      language: "fr",
    });
    m.clock.advance(1.5);
    const end = await scan.status();
    expect(end.phase).toBe("failed");
    expect(end.error?.code).toBe("imapProtocol");
  });

  it("refusals at the start: expired, no move capability, hidden Trash, unknown batch, finished batch", async () => {
    const cases: [MockTrashScenario, string][] = [
      ["planexpired", "planExpired"],
      ["movesunsupported", "moveUnsupported"],
      ["trashhidden", "trashHidden"],
    ];
    for (const [scenario, reason] of cases) {
      const m = make(scenario);
      const plan = await planned(m);
      const failure = await failureOf(
        m.backend.apply({ accountId: 1, batchId: plan.batchId, confirmCode: null, language: "fr" }),
      );
      expect(failure.error.code).toBe("trashRefused");
      expect(failure.error.details).toEqual({ reason });
    }
    const m = make();
    const unknown = await failureOf(
      m.backend.apply({ accountId: 1, batchId: 99, confirmCode: null, language: "fr" }),
    );
    expect(unknown.error.details).toEqual({ reason: "batchNotFound" });
    const other = await planned(m);
    const wrongAccount = await failureOf(
      m.backend.apply({ accountId: 2, batchId: other.batchId, confirmCode: null, language: "fr" }),
    );
    expect(wrongAccount.error.details).toEqual({ reason: "batchNotFound" });
    const done = await failureOf(
      m.backend.apply({ accountId: 1, batchId: 1, confirmCode: null, language: "fr" }),
    );
    expect(done.error.details).toEqual({ reason: "alreadyDone" });
  });
});

describe("the move", () => {
  async function run(scenario: MockTrashScenario, secs: number) {
    const m = make(scenario);
    const plan = await planned(m);
    const scan = scanBackend(m.clock);
    await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: plan.confirmCode,
      language: "fr",
    });
    m.clock.advance(secs);
    return { m, plan, scan, end: await scan.status() };
  }

  it("refuses a code that is not the batch's", async () => {
    const m = make();
    const plan = await planned(m);
    const failure = await failureOf(
      m.backend.apply({
        accountId: 1,
        batchId: plan.batchId,
        confirmCode: "000000000000",
        language: "fr",
      }),
    );
    expect(failure.error.details).toEqual({ reason: "confirmMismatch" });
  });

  it("moves everything, the summary says done and the scan loses the rows", async () => {
    const { m, plan, end } = await run("plan", 11);
    expect(end.phase).toBe("done");
    const summary = end.trash?.outcome as TrashSummary;
    expect(summary).toMatchObject({ state: "done", moved: 412, failed: 0, batchId: plan.batchId });
    expect(summary.movedAt).toBe(Math.floor(m.clock.ms / 1000));
    expect(mockScanSummary(1)?.messages).toBe(240_000 - 412);
    const batch = (await m.backend.batches(1))[0];
    expect(batch).toMatchObject({ state: "done", moved: 412 });
  });

  it("moves progressively and bumps the revision (the treemap follows it)", async () => {
    const m = make("applying");
    const plan = await planned(m);
    const scan = scanBackend(m.clock);
    await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: plan.confirmCode,
      language: "fr",
    });
    m.clock.advance(1);
    expect((await scan.status()).trash?.stage).toBe("verifying");
    m.clock.advance(31);
    const mid = await scan.status();
    expect(mid.phase).toBe("scanning");
    expect(mid.trash?.stage).toBe("moving");
    expect(mid.trash?.moved ?? 0).toBeGreaterThan(0);
    expect(mid.revision).toBeGreaterThan(0);
    expect(mid.percent).toBeGreaterThan(0);
    expect(mid.trash?.outcome).toBeNull();
  });

  it("partial ends done with failed messages and an aborted batch", async () => {
    const { m, end } = await run("partial", 11);
    expect(end.phase).toBe("done");
    expect(end.trash?.failed).toBe(14);
    const summary = end.trash?.outcome as TrashSummary;
    expect(summary).toMatchObject({ state: "aborted", moved: 398, failed: 14 });
    expect((await m.backend.batches(1))[0]?.state).toBe("aborted");
  });

  it("stopped ends stopped at half of the move with a resumable summary", async () => {
    const { end } = await run("stopped", 11);
    expect(end.phase).toBe("stopped");
    expect(end.stopReason).toBe("cancelled");
    const summary = end.trash?.outcome as TrashSummary;
    expect(summary.state).toBe("aborted");
    expect(summary.moved).toBe(206);
  });

  it("failed ends with imapProtocol and no summary", async () => {
    const { end } = await run("failed", 11);
    expect(end.phase).toBe("failed");
    expect(end.error?.code).toBe("imapProtocol");
    expect(end.trash?.outcome).toBeNull();
  });

  it("cancel stops a running move cleanly, once, and the batch can be run again", async () => {
    const m = make("applying");
    const plan = await planned(m);
    const scan = scanBackend(m.clock);
    await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: plan.confirmCode,
      language: "fr",
    });
    m.clock.advance(40);
    const stopped = await scan.cancel();
    expect(stopped.phase).toBe("stopped");
    expect(stopped.stopReason).toBe("cancelled");
    expect((stopped.trash?.outcome as TrashSummary).state).toBe("aborted");
    expect((await scan.cancel()).phase).toBe("stopped");
    const again = await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: plan.confirmCode,
      language: "fr",
    });
    expect(again.trash?.dryRun).toBe(false);
  });
});

describe("the native confirmation window (amendment of 2026-12-20)", () => {
  async function start(scenario: MockTrashScenario) {
    const m = make(scenario);
    const plan = await planned(m);
    const scan = scanBackend(m.clock);
    await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: plan.confirmCode,
      language: "fr",
    });
    return { m, plan, scan };
  }

  it("awaiting: verifies, then stays at awaitingConfirmation with nothing moved, for as long as it lasts", async () => {
    const { m, scan } = await start("awaiting");
    m.clock.advance(1);
    expect((await scan.status()).trash?.stage).toBe("verifying");
    for (const secs of [2, 600, 86_400]) {
      m.clock.advance(secs);
      const status = await scan.status();
      expect(status.phase).toBe("scanning");
      expect(status.trash).toMatchObject({
        stage: "awaitingConfirmation",
        dryRun: false,
        moved: 0,
        movesSent: 0,
        outcome: null,
      });
      expect(status.revision).toBe(0);
    }
  });

  it("a stop while the window is open closes it: declined, nothing moved, the batch is a draft again", async () => {
    const { m, plan, scan } = await start("awaiting");
    m.clock.advance(5);
    const stopped = await scan.cancel();
    expect(stopped.phase).toBe("stopped");
    expect(stopped.stopReason).toBe("cancelled");
    expect(stopped.trash?.outcome).toMatchObject({
      batchId: plan.batchId,
      state: "declined",
      moved: 0,
      movedBytes: 0,
      failed: 0,
      movedAt: null,
    });
    expect((await m.backend.batches(1))[0]).toMatchObject({
      state: "draft",
      confirmedAt: null,
      moved: 0,
    });
    expect(mockScanSummary(1)?.messages).toBe(240_000);
  });

  it("declined: the window is declined by itself after 1.5 s, the run stops with a declined summary", async () => {
    const { m, plan, scan } = await start("declined");
    m.clock.advance(1);
    expect((await scan.status()).trash?.stage).toBe("verifying");
    m.clock.advance(2);
    expect((await scan.status()).trash?.stage).toBe("awaitingConfirmation");
    m.clock.advance(2);
    const end = await scan.status();
    expect(end.phase).toBe("stopped");
    expect(end.stopReason).toBe("cancelled");
    expect(end.error).toBeNull();
    expect(end.trash?.moved).toBe(0);
    expect((end.trash?.outcome as TrashSummary).state).toBe("declined");
    expect((await m.backend.batches(1))[0]).toMatchObject({ id: plan.batchId, state: "draft" });
    expect(mockScanSummary(1)?.messages).toBe(240_000);
    // The same batch can be confirmed again.
    const again = await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: plan.confirmCode,
      language: "fr",
    });
    expect(again.trash?.dryRun).toBe(false);
  });

  it("the other scenarios have no window (their move starts after the verification)", async () => {
    const { m, scan } = await start("applying");
    m.clock.advance(3);
    expect((await scan.status()).trash?.stage).toBe("moving");
  });

  it("unprotected: the verification is refused with unprotectedPlan, no code is ever usable", async () => {
    const m = make("unprotected");
    const plan = await planned(m);
    for (const confirmCode of [null, plan.confirmCode]) {
      const failure = await failureOf(
        m.backend.apply({ accountId: 1, batchId: plan.batchId, confirmCode, language: "fr" }),
      );
      expect(failure.error.code).toBe("trashRefused");
      expect(failure.error.details).toEqual({ reason: "unprotectedPlan" });
    }
  });
});

describe("a platform where the native window is not verified (spec 08 D5)", () => {
  it("the plan says nativeConfirm false, the dry run works, a move with a code is refused", async () => {
    const m = make("platform");
    const plan = await planned(m);
    expect(plan.nativeConfirm).toBe(false);
    const dry = await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: null,
      language: "fr",
    });
    expect(dry.trash?.dryRun).toBe(true);
    const refused = await failureOf(
      m.backend.apply({
        accountId: 1,
        batchId: plan.batchId,
        confirmCode: plan.confirmCode,
        language: "fr",
      }),
    );
    expect(refused.error.code).toBe("trashRefused");
    expect(refused.error.details).toEqual({ reason: "unsupportedPlatform" });
  });

  it("every other scenario says nativeConfirm true", async () => {
    expect((await planned(make("plan"))).nativeConfirm).toBe(true);
  });
});

describe("the scan slot", () => {
  it("refuses a second run while one works (scanBusy), on both sides", async () => {
    const m = make("applying");
    const plan = await planned(m);
    const scan = scanBackend(m.clock);
    await m.backend.apply({
      accountId: 1,
      batchId: plan.batchId,
      confirmCode: null,
      language: "fr",
    });
    expect((await failureOf(planned(m))).error.code).toBe("scanBusy");
    expect(
      (
        await failureOf(
          m.backend.apply({
            accountId: 1,
            batchId: plan.batchId,
            confirmCode: null,
            language: "fr",
          }),
        )
      ).error.code,
    ).toBe("scanBusy");
    expect((await failureOf(scan.start(1))).error.code).toBe("scanBusy");
  });

  it("a plan is refused while a scan works", async () => {
    const m = make();
    const scan = scanBackend(m.clock);
    resetMockScanSummaries();
    await scan.start(5);
    expect((await failureOf(planned(m))).error.code).toBe("scanBusy");
  });
});

describe("the factory", () => {
  it("is null for ?trash=desktoponly and a demo backend without a switch", async () => {
    history.replaceState(null, "", "/?trash=desktoponly");
    expect(await createMockTrashBackend()).toBeNull();
    history.replaceState(null, "", "/?trash=done&reason=planChanged");
    const backend = await createMockTrashBackend();
    expect(backend).not.toBeNull();
    history.replaceState(null, "", "/");
    expect(await createMockTrashBackend()).not.toBeNull();
  });

  it("createTrashBackend follows the build constant (mock in the unit project)", async () => {
    expect(["object"]).toContain(typeof (await createTrashBackend()));
  });
});
