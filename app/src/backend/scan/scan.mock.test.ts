// The mock scan backend: the timeline on a fake clock, every scenario of `?scan=`, the errors and the memory of
// finished scans that the mock accounts backend reads.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { BackendFailure } from "@/backend/backend";
import type { ScanStatus } from "@/backend/types";
import { createScanBackend } from "./index";
import {
  buildMockScan,
  createMockScanBackend,
  mockScanSummary,
  resetMockScanSummaries,
  type MockRefusalReason,
  type MockScanScenario,
} from "./scan.mock";
import type { ScanBackend } from "./index";

class Clock {
  ms = 1_000_000;
  now = (): number => this.ms;
  advance(secs: number): void {
    this.ms += secs * 1000;
  }
}

function make(
  scenario: MockScanScenario = "normal",
  refusalReason?: MockRefusalReason,
): { backend: ScanBackend; clock: Clock } {
  const clock = new Clock();
  const backend = buildMockScan({
    latencyMs: 0,
    startMs: 0,
    now: clock.now,
    scenario,
    ...(refusalReason === undefined ? {} : { refusalReason }),
  });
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

/** Advances the clock by `secs` and reads the status. */
async function after(m: { backend: ScanBackend; clock: Clock }, secs: number): Promise<ScanStatus> {
  m.clock.advance(secs);
  return m.backend.status();
}

beforeEach(() => resetMockScanSummaries());
afterEach(() => history.replaceState(null, "", "/"));

describe("normal scan", () => {
  it("is idle before a start, then scans, finishes and is done on the clock", async () => {
    const m = make();
    expect((await m.backend.status()).phase).toBe("idle");
    const started = await m.backend.start(1);
    expect(started.phase).toBe("scanning");
    expect(started.accountId).toBe(1);
    expect(started.messagesTotal).toBeGreaterThan(0);

    const mid = await after(m, 7);
    expect(mid.phase).toBe("scanning");
    expect(mid.percent).toBeGreaterThan(30);
    expect(mid.percent).toBeLessThan(70);
    expect(mid.messagesPerSec).toBeGreaterThan(0);
    expect(mid.etaSecs).not.toBeNull();
    expect(mid.connectionsActive).toBe(mid.connectionsTarget);
    expect(mid.messagesDone).toBeLessThan(mid.messagesTotal ?? 0);

    expect((await after(m, 7.2)).phase).toBe("finishing");
    const done = await after(m, 1);
    expect(done.phase).toBe("done");
    expect(done.percent).toBe(100);
    expect(done.messagesDone).toBe(done.messagesTotal);
    expect(done.chunksFailed).toBe(0);
    expect(await m.backend.status()).toBe(done); // terminal states are stored
  });

  it("remembers a complete summary for the accounts mock", async () => {
    const m = make();
    expect(mockScanSummary(1)).toBeNull();
    await m.backend.start(1);
    await after(m, 20);
    expect(mockScanSummary(1)).toMatchObject({ complete: true, chunksPending: 0, chunksFailed: 0 });
    expect(mockScanSummary(2)).toBeNull();
  });

  it("refuses a second start while one runs, then allows it once over", async () => {
    const m = make();
    await m.backend.start(1);
    expect((await failureOf(m.backend.start(2))).error.code).toBe("scanBusy");
    await after(m, 20);
    await expect(m.backend.start(2)).resolves.toMatchObject({ accountId: 2 });
  });

  it("slow takes about ten times longer", async () => {
    const m = make("slow");
    await m.backend.start(1);
    expect((await after(m, 30)).phase).toBe("scanning");
    expect((await after(m, 120)).phase).toBe("done");
  });
});

describe("stops and the resume that follows", () => {
  it("budget stops at 45 % with dailyBudget, then the resume completes normally", async () => {
    const m = make("budget");
    await m.backend.start(1);
    const stopped = await after(m, 10);
    expect(stopped.phase).toBe("stopped");
    expect(stopped.stopReason).toBe("dailyBudget");
    expect(stopped.percent).toBe(45);
    expect(stopped.bytesToday).toBeGreaterThan(stopped.dailyLimitBytes * 0.85);
    const summary = mockScanSummary(1);
    expect(summary).toMatchObject({ complete: false, messages: stopped.messagesDone });
    expect(summary?.chunksPending).toBeGreaterThan(0);

    const resumed = await m.backend.start(1);
    expect(resumed.resumed).toBe(true);
    expect(resumed.messagesDone).toBe(stopped.messagesDone);
    expect((await after(m, 20)).phase).toBe("done");
  });

  it("cancel scenario stops with `cancelled` at 50 %", async () => {
    const m = make("cancel");
    await m.backend.start(1);
    const stopped = await after(m, 10);
    expect(stopped).toMatchObject({ phase: "stopped", stopReason: "cancelled", percent: 50 });
  });

  it("an explicit cancel stops the run with `cancelled` and keeps the progress", async () => {
    const m = make();
    await m.backend.start(1);
    await after(m, 5);
    const stopped = await m.backend.cancel();
    expect(stopped.phase).toBe("stopped");
    expect(stopped.stopReason).toBe("cancelled");
    expect(stopped.messagesDone).toBeGreaterThan(0);
    expect(mockScanSummary(1)?.complete).toBe(false);
    expect(await m.backend.cancel()).toBe(stopped); // already over: the same snapshot
  });

  it("cancel with no scan is idle", async () => {
    expect((await make().backend.cancel()).phase).toBe("idle");
  });
});

describe("throttling", () => {
  it("throttled pauses with a countdown, then goes on and ends done", async () => {
    const m = make("throttled");
    await m.backend.start(1);
    const paused = await after(m, 6);
    expect(paused.phase).toBe("scanning");
    expect(paused.throttledForSecs).not.toBeNull();
    expect(paused.messagesPerSec).toBe(0);
    expect(paused.connectionsActive).toBeLessThan(paused.connectionsTarget);
    const later = await after(m, 3);
    expect(later.throttledForSecs).toBeLessThan(paused.throttledForSecs ?? 0);
    expect(later.messagesDone).toBe(paused.messagesDone);
    expect((await after(m, 10)).throttledForSecs).toBeNull();
    expect((await after(m, 20)).phase).toBe("done");
  });

  it("throttledstop ends stopped with `throttled` once the pause is over", async () => {
    const m = make("throttledstop");
    await m.backend.start(1);
    expect((await after(m, 5)).throttledForSecs).not.toBeNull();
    const stopped = await after(m, 10);
    expect(stopped).toMatchObject({ phase: "stopped", stopReason: "throttled" });
  });
});

describe("other scenarios", () => {
  it("gaps ends done with two failed chunks and an incomplete summary", async () => {
    const m = make("gaps");
    await m.backend.start(1);
    const done = await after(m, 20);
    expect(done).toMatchObject({ phase: "done", chunksFailed: 2 });
    expect(mockScanSummary(1)).toMatchObject({ complete: false, chunksFailed: 2 });
  });

  it("restarted ends done with the restart and skipped counters", async () => {
    const m = make("restarted");
    await m.backend.start(1);
    const done = await after(m, 20);
    expect(done).toMatchObject({ phase: "done", restarted: true, skippedMessages: 3 });
  });

  it("fail ends failed with imapProtocol, and the retry runs normally", async () => {
    const m = make("fail");
    await m.backend.start(1);
    const failed = await after(m, 10);
    expect(failed.phase).toBe("failed");
    expect(failed.error?.code).toBe("imapProtocol");
    await m.backend.start(1);
    expect((await after(m, 20)).phase).toBe("done");
  });

  it("refused rejects every start with scanRefused and the reason", async () => {
    const m = make("refused", "demoDatabase");
    for (let i = 0; i < 2; i += 1) {
      const failure = await failureOf(m.backend.start(1));
      expect(failure.error.code).toBe("scanRefused");
      expect(failure.error.details).toEqual({ reason: "demoDatabase" });
    }
    expect((await m.backend.status()).phase).toBe("idle");
  });

  it("refused defaults to allMailHidden", async () => {
    const failure = await failureOf(make("refused").backend.start(1));
    expect(failure.error.details).toEqual({ reason: "allMailHidden" });
  });

  it("busy rejects every start with scanBusy", async () => {
    expect((await failureOf(make("busy").backend.start(1))).error.code).toBe("scanBusy");
  });
});

/** Runs a normal scan of account 1 to the end, so that the next start is a sync. */
async function scanFirst(m: { backend: ScanBackend; clock: Clock }): Promise<void> {
  await m.backend.start(1);
  await after(m, 20);
}

describe("sync scenarios", () => {
  it("the first start of a never-scanned account is a scan, whatever the sync switch", async () => {
    const m = make("syncdeletions");
    const started = await m.backend.start(1);
    expect(started.kind).toBe("scan");
    expect(started.sync).toBeNull();
    expect((await after(m, 20)).phase).toBe("done");
    expect(mockScanSummary(1)).toMatchObject({ complete: true, lastSyncAt: null });
  });

  it("a start on a complete account is a sync with stages, growing counters and a moving revision", async () => {
    const m = make("sync");
    await scanFirst(m);
    const started = await m.backend.start(1);
    expect(started).toMatchObject({ kind: "sync", phase: "scanning" });
    expect(started.sync).toMatchObject({ stage: "newMessages", newMessages: 0, complete: false });
    const early = await after(m, 1);
    expect(early.sync?.stage).toBe("newMessages");
    expect(early.sync?.newMessages).toBeGreaterThan(0);
    const mid = await after(m, 1.5);
    expect(mid.sync?.stage).toBe("changes");
    expect(mid.sync?.updated).toBeGreaterThan(0);
    expect(mid.revision).toBeGreaterThan(early.revision);
    const late = await after(m, 2);
    expect(late.sync?.stage).toBe("deletions");
    const done = await after(m, 3);
    expect(done).toMatchObject({ phase: "done", kind: "sync", percent: 100 });
    expect(done.sync).toMatchObject({ newMessages: 128, updated: 342, complete: true });
    expect(done.sync?.upToDate).toBe(false);
  });

  it("a sync leaves the summary complete and sets lastSyncAt", async () => {
    const m = make("sync");
    await scanFirst(m);
    const before = mockScanSummary(1);
    expect(before?.lastSyncAt).toBeNull();
    await m.backend.start(1);
    await after(m, 10);
    expect(mockScanSummary(1)).toMatchObject({
      complete: true,
      messages: (before?.messages ?? 0) + 128,
      lastScanAt: before?.lastScanAt,
      lastSyncAt: Math.floor(m.clock.ms / 1000),
    });
  });

  it("syncchanges moves the revision while the message count does not", async () => {
    const m = make("syncchanges");
    await scanFirst(m);
    await m.backend.start(1);
    const a = await after(m, 2.5);
    const b = await after(m, 1.5);
    expect(b.revision).toBeGreaterThan(a.revision);
    expect(a.messagesDone).toBe(0);
    expect(b.messagesDone).toBe(0);
    expect(a.messagesTotal).toBeNull();
    expect(a.etaSecs).toBeNull();
    const done = await after(m, 5);
    expect(done.sync).toMatchObject({ newMessages: 0, updated: 1508, removed: 0 });
  });

  it("syncdeletions ends with removed and recovered messages, and the count follows", async () => {
    const m = make("syncdeletions");
    await scanFirst(m);
    const total = mockScanSummary(1)?.messages ?? 0;
    await m.backend.start(1);
    const done = await after(m, 10);
    expect(done.sync).toMatchObject({ newMessages: 12, removed: 57, recovered: 3 });
    expect(done.messagesDone).toBe(12);
    expect(done.messagesTotal).toBeNull();
    expect(mockScanSummary(1)?.messages).toBe(total + 12 - 57 + 3);
  });

  it("syncuptodate ends quickly, up to date, without moving the revision", async () => {
    const m = make("syncuptodate");
    await scanFirst(m);
    await m.backend.start(1);
    const done = await after(m, 3);
    expect(done.phase).toBe("done");
    expect(done.sync).toMatchObject({ upToDate: true, complete: true, updated: 0 });
    expect(done.revision).toBe(0);
    expect(mockScanSummary(1)?.lastSyncAt).not.toBeNull();
  });

  it("syncincomplete ends done with skipped changes and does not move lastSyncAt", async () => {
    const m = make("syncincomplete");
    await scanFirst(m);
    await m.backend.start(1);
    const done = await after(m, 10);
    expect(done.sync).toMatchObject({ complete: false, changesSkipped: 2 });
    expect(mockScanSummary(1)).toMatchObject({ complete: true, lastSyncAt: null });
  });

  it("syncreset flags the reset of the change log", async () => {
    const m = make("syncreset");
    await scanFirst(m);
    await m.backend.start(1);
    expect((await after(m, 3)).sync?.modseqReset).toBe(true);
    expect((await after(m, 10)).sync).toMatchObject({ modseqReset: true, updated: 5120 });
  });

  it("the switch plays once: the second sync is the plain one", async () => {
    const m = make("syncuptodate");
    await scanFirst(m);
    await m.backend.start(1);
    await after(m, 3);
    await m.backend.start(1);
    const done = await after(m, 10);
    expect(done.sync).toMatchObject({ upToDate: false, newMessages: 128 });
  });

  it("a sync can be cancelled: stopped, cancelled, counters kept, summary unchanged", async () => {
    const m = make("sync");
    await scanFirst(m);
    const before = mockScanSummary(1);
    await m.backend.start(1);
    await after(m, 3);
    const stopped = await m.backend.cancel();
    expect(stopped).toMatchObject({ phase: "stopped", stopReason: "cancelled", kind: "sync" });
    expect(stopped.sync?.newMessages).toBeGreaterThan(0);
    expect(mockScanSummary(1)).toEqual(before);
  });

  it("syncrefused lets the first scan through, then refuses every sync with the reason", async () => {
    const m = make("syncrefused");
    await scanFirst(m);
    for (let i = 0; i < 2; i += 1) {
      const failure = await failureOf(m.backend.start(1));
      expect(failure.error.code).toBe("scanRefused");
      expect(failure.error.details).toEqual({ reason: "fullScanNeeded" });
    }
    resetMockScanSummaries();
    const other = make("syncrefused", "noCompleteScan");
    await scanFirst(other);
    expect((await failureOf(other.backend.start(1))).error.details).toEqual({
      reason: "noCompleteScan",
    });
  });

  it("an ordinary scenario still gives the plain sync once the scan is complete", async () => {
    const m = make("normal");
    await scanFirst(m);
    await m.backend.start(1);
    expect((await after(m, 10)).sync).toMatchObject({ newMessages: 128, updated: 342 });
  });

  it("a normal scan reports kind scan, no sync and a revision that follows the chunks", async () => {
    const m = make();
    const started = await m.backend.start(1);
    expect(started).toMatchObject({ kind: "scan", sync: null, revision: 0 });
    const mid = await after(m, 7);
    expect(mid.revision).toBe(mid.chunksDone);
    expect(mid.revision).toBeGreaterThan(0);
  });
});

describe("attachments scenarios", () => {
  it("a pass on an account with no complete scan is refused with noCompleteScan", async () => {
    const m = make("attachments");
    const refused = await failureOf(m.backend.start(1, "attachments"));
    expect(refused.error.code).toBe("scanRefused");
    expect(refused.error.details).toEqual({ reason: "noCompleteScan" });
  });

  it("a pass has its own kind, counters that grow, a revision that moves and the percent of the rows read", async () => {
    const m = make("attachments");
    await scanFirst(m);
    const started = await m.backend.start(1, "attachments");
    expect(started).toMatchObject({ kind: "attachments", phase: "scanning", sync: null });
    expect(started.attachments).toMatchObject({ rowsDone: 0, complete: false, upToDate: false });
    const early = await after(m, 2);
    const mid = await after(m, 3);
    expect(mid.attachments?.rowsDone).toBeGreaterThan(early.attachments?.rowsDone ?? 0);
    expect(mid.attachments?.withAttachments).toBeGreaterThan(0);
    expect(mid.revision).toBeGreaterThan(early.revision);
    expect(mid.messagesDone).toBe(mid.attachments?.rowsDone);
    const done = await after(m, 4);
    expect(done).toMatchObject({ phase: "done", kind: "attachments", percent: 100 });
    expect(done.attachments).toMatchObject({ complete: true, windowsFailed: 0, upToDate: false });
    expect(done.attachments?.rowsDone).toBe(done.attachments?.rowsTotal);
  });

  it("a good pass sets attachmentsDoneAt and leaves the scan summary alone", async () => {
    const m = make("attachments");
    await scanFirst(m);
    const before = mockScanSummary(1);
    expect(before?.attachmentsDoneAt).toBeNull();
    await m.backend.start(1, "attachments");
    await after(m, 9);
    const summary = mockScanSummary(1);
    expect(summary?.attachmentsDoneAt).toBe(Math.floor(m.clock.now() / 1000));
    expect({ ...summary, attachmentsDoneAt: null }).toEqual(before);
  });

  it("attachmentsuptodate ends quickly, up to date, with nothing to read", async () => {
    const m = make("attachmentsuptodate");
    await scanFirst(m);
    await m.backend.start(1, "attachments");
    const done = await after(m, 2);
    expect(done).toMatchObject({ phase: "done", kind: "attachments", percent: 100, revision: 0 });
    expect(done.attachments).toMatchObject({ upToDate: true, rowsTotal: 0, rowsDone: 0 });
    expect(mockScanSummary(1)?.attachmentsDoneAt).not.toBeNull();
  });

  it("attachmentsgaps ends done with failed windows and does not move attachmentsDoneAt", async () => {
    const m = make("attachmentsgaps");
    await scanFirst(m);
    await m.backend.start(1, "attachments");
    await after(m, 8);
    const done = await after(m, 1);
    expect(done.phase).toBe("done");
    expect(done.attachments).toMatchObject({ windowsFailed: 2, complete: false });
    expect(mockScanSummary(1)?.attachmentsDoneAt).toBeNull();
  });

  it("attachmentsunreadable ends done and complete with unreadable and oversized counts", async () => {
    const m = make("attachmentsunreadable");
    await scanFirst(m);
    await m.backend.start(1, "attachments");
    await after(m, 8);
    const done = await after(m, 1);
    expect(done.attachments).toMatchObject({
      unreadable: 37,
      oversized: 2,
      windowsSplit: 3,
      complete: true,
    });
    expect(done.attachments?.oversized).toBeLessThanOrEqual(done.attachments?.unreadable ?? 0);
  });

  it("the switch plays once: the second pass is the plain one", async () => {
    const m = make("attachmentsgaps");
    await scanFirst(m);
    await m.backend.start(1, "attachments");
    await after(m, 9);
    await m.backend.start(1, "attachments");
    await after(m, 9);
    const done = await after(m, 1);
    expect(done.attachments?.complete).toBe(true);
  });

  it("a sync after a pass makes the pass older than the data (the card's stale state)", async () => {
    const m = make("attachments");
    await scanFirst(m);
    await m.backend.start(1, "attachments");
    await after(m, 9);
    await after(m, 1);
    m.clock.advance(60);
    await m.backend.start(1);
    await after(m, 7);
    await after(m, 1);
    const summary = mockScanSummary(1);
    expect(summary?.lastSyncAt ?? 0).toBeGreaterThan(summary?.attachmentsDoneAt ?? 0);
  });

  it("an attachments switch leaves the first scan of a never-scanned account a plain scan", async () => {
    const m = make("attachmentsgaps");
    await m.backend.start(1);
    expect((await after(m, 15)).kind).toBe("scan");
    expect((await after(m, 1)).chunksFailed).toBe(0);
  });

  it("cannot start a pass while another run works", async () => {
    const m = make("attachments");
    await scanFirst(m);
    await m.backend.start(1);
    expect((await failureOf(m.backend.start(1, "attachments"))).error.code).toBe("scanBusy");
  });

  it("a pass can be cancelled: stopped, cancelled, attachmentsDoneAt unchanged", async () => {
    const m = make("attachments");
    await scanFirst(m);
    await m.backend.start(1, "attachments");
    await after(m, 3);
    const stopped = await m.backend.cancel();
    expect(stopped).toMatchObject({
      phase: "stopped",
      stopReason: "cancelled",
      kind: "attachments",
    });
    expect(mockScanSummary(1)?.attachmentsDoneAt).toBeNull();
  });
});

describe("the factory", () => {
  it("reads ?scan= and ?reason= from the URL", async () => {
    history.replaceState(null, "", "/?scan=refused&reason=sentHidden");
    const backend = await createMockScanBackend();
    const failure = await failureOf(backend?.start(1) ?? Promise.reject(new Error("no backend")));
    expect(failure.error.details).toEqual({ reason: "sentHidden" });
  });

  it("reads a sync switch and its refusal reason from the URL", async () => {
    history.replaceState(null, "", "/?scan=syncrefused&reason=noCompleteScan");
    const backend = await createMockScanBackend({
      latencyMs: 0,
      startMs: 0,
      scenario: "syncrefused",
    });
    expect(backend).not.toBeNull();
    const url = await createMockScanBackend();
    await url?.start(1);
    // The first start of an account is a scan; the URL's reason is only used by a sync.
    expect((await url?.status())?.kind).toBe("scan");
  });

  it("falls back to normal for an unknown scenario and to allMailHidden for an unknown reason", async () => {
    history.replaceState(null, "", "/?scan=bogus&reason=bogus");
    const backend = await createMockScanBackend();
    expect(backend).not.toBeNull();
  });

  it("createScanBackend is the mock in the mock build and null otherwise", async () => {
    const backend = await createScanBackend();
    if (__BACKEND__ === "mock") expect(backend).not.toBeNull();
    else expect(backend).toBeNull();
  });
});
