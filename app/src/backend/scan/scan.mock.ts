// Mock scan backend for `vite --mode mock` and the component tests (spec docs/specs/04-scan.md section 11.1). A
// deterministic fake of the three scan commands: no network, no Gmail. The scan is a timeline computed from a clock
// (`now`), so a test with a fake clock sees every phase and the dev server shows them in real time. It follows the
// wire contract of section 8.1; it is NOT the reference of the contract. The shape of `scan_start` follows section
// 10: the call resolves at phase `scanning` after a short wait (the real one connects and plans inside the call).
//
// Development switches, from the URL (`?scan=`), each applies to the FIRST scan of an account only, so that the
// resume and retry buttons then lead to a normal run:
//   `slow`          the same scan, ten times slower (about 2 minutes), to watch the panel;
//   `throttled`     Gmail slows the requests at 40 %: a banner counts down 8 s, then the scan goes on and ends;
//   `throttledstop` the same, then the scan stops, reason `throttled`;
//   `budget`        stops at 45 %, reason `dailyBudget` (the progress is saved: "Reprendre");
//   `cancel`        stops at 50 %, reason `cancelled` (as if stopped from the CLI);
//   `gaps`          ends `done` with 2 failed chunks;
//   `restarted`     ends `done` after Gmail renewed the folder id, with 3 unreadable messages skipped;
//   `fail`          fails at 30 % with `imapProtocol`;
//   `refused`       `scan_start` rejects with `scanRefused` (`&reason=allMailHidden|sentHidden|demoDatabase|mailboxTooLarge`,
//                   default `allMailHidden`), every time;
//   `busy`          `scan_start` rejects with `scanBusy`, every time.
// Sync switches (spec docs/specs/05-sync.md section 11.2 point 5), each applies to the FIRST SYNC of an account, i.e.
// the first start on an account whose scan is complete (the first start of an account that was never scanned is a
// normal scan, so run it first, then press "Synchroniser"):
//   `sync`           new messages, changed messages (the default sync, also played without a switch);
//   `syncchanges`    only flags and labels changed: the message count does not move, the revision does;
//   `syncdeletions`  new, changed, removed and recovered messages;
//   `syncuptodate`   nothing changed: ends at once with "Déjà à jour";
//   `syncincomplete` ends `done` with 2 changes that could not be read (`sync.complete` false);
//   `syncreset`      Gmail reset its change log: every flag was read again (`sync.modseqReset`);
//   `syncrefused`    `scan_start` rejects a sync with `scanRefused` (`&reason=fullScanNeeded` (default) or
//                    `noCompleteScan`), every time; the first scan of an account is not refused.
// Attachments switches (spec docs/specs/06-attachments.md sections 12.2 and 17), each applies to the FIRST attachments
// run of an account, which is only possible once its scan is complete (otherwise `scan_start` rejects with
// `scanRefused`, reason `noCompleteScan`); run a scan first, then press "Analyser les pièces jointes":
//   `attachments`            the default pass: about 8 s, counters grow, ends `done` and `complete`;
//   `attachmentsuptodate`    nothing left to do: ends at once with "Déjà à jour";
//   `attachmentsgaps`        ends `done` with 2 windows given up (`attachments.complete` false);
//   `attachmentsunreadable`  ends `done` with 37 unreadable messages (2 of them oversized, 3 windows bisected).
// Without a switch the scan runs about 14 s and ends `done`. A finished scan is remembered per account, so the
// account list (mock accounts backend) shows the scan line and the resume / sync buttons.
import { BackendFailure } from "@/backend/backend";
import type {
  BackendError,
  AttachmentsStatus,
  ScanKind,
  ScanPhase,
  ScanRunRequest,
  ScanStatus,
  ScanStopReason,
  ScanSummary,
  SyncStage,
  SyncStatus,
} from "@/backend/types";
import {
  getMockTrashRun,
  mockTrashRunning,
  registerMockScanProbe,
  setMockTrashRun,
} from "@/backend/trash/mockSlot";
import type { ScanBackend } from "./index";

/** A scenario of the mock, from `?scan=`. */
export type MockScanScenario =
  | "normal"
  | "slow"
  | "throttled"
  | "throttledstop"
  | "budget"
  | "gaps"
  | "refused"
  | "fail"
  | "cancel"
  | "busy"
  | "restarted"
  | "sync"
  | "syncchanges"
  | "syncdeletions"
  | "syncuptodate"
  | "syncincomplete"
  | "syncreset"
  | "syncrefused"
  | "attachments"
  | "attachmentsuptodate"
  | "attachmentsgaps"
  | "attachmentsunreadable";

export type MockRefusalReason =
  | "allMailHidden"
  | "sentHidden"
  | "demoDatabase"
  | "mailboxTooLarge"
  | "noCompleteScan"
  | "fullScanNeeded";

export interface MockScanOptions {
  /** Latency added to every call (default 40 ms; tests pass 0). */
  latencyMs?: number;
  /** The wait inside `start`, standing for connecting and planning (default 1,500 ms; tests pass 0). */
  startMs?: number;
  /** The clock, in milliseconds (default `Date.now`; tests pass a fake). */
  now?: () => number;
  /** Which scenario to play (default `normal`). */
  scenario?: MockScanScenario;
  /** The reason of the `refused` scenario (default `allMailHidden`; `fullScanNeeded` for `syncrefused`). */
  refusalReason?: MockRefusalReason;
}

const DEFAULT_LATENCY_MS = 40;
const DEFAULT_START_MS = 1_500;
const MS_PER_SEC = 1_000;
/** Messages `EXISTS` in the pretend mailbox. */
const TOTAL_MESSAGES = 240_000;
const CHUNKS_TOTAL = 40;
/** Pretend average size of one header fetch, in bytes. */
const BYTES_PER_MESSAGE = 700;
const DAILY_LIMIT_BYTES = 2_500_000_000;
const BYTES_ALREADY_TODAY = 1_200_000_000;
const CONNECTIONS = 6;
const THROTTLED_CONNECTIONS = 2;
const SCAN_MS = 14_000;
const SLOW_FACTOR = 10;
const FINISHING_MS = 800;
const PAUSE_MS = 8_000;
const THROTTLE_AT = 0.4;
const THROTTLE_STOP_AT = 0.3;
const BUDGET_STOP_AT = 0.45;
const CANCEL_STOP_AT = 0.5;
const FAIL_AT = 0.3;
const GAP_CHUNKS = 2;
const SKIPPED = 3;
const PERCENT_MAX = 100;
const ATTACH_MS = 8_000;
const ATTACH_UP_TO_DATE_MS = 1_200;
const ATTACH_FINISHING_MS = 400;
/** What the pretend pass finds, as a share of the rows it reads, and the fixed counts of the odd scenarios. */
const ATTACH_WITH_SHARE = 0.22;
const ATTACH_PARTS_PER_ROW = 1.4;
const ATTACH_UNREADABLE = 37;
const ATTACH_OVERSIZED = 2;
const ATTACH_SPLIT = 3;
const ATTACH_FAILED_WINDOWS = 2;
/** How many times the revision moves during a pretend pass. */
const ATTACH_REVISIONS = 16;
const SYNC_MS = 6_000;
const SYNC_UP_TO_DATE_MS = 1_500;
const SYNC_FINISHING_MS = 400;
/** Where each stage of a pretend sync ends, as a fraction of the run. */
const STAGE_NEW_END = 0.35;
const STAGE_CHANGES_END = 0.75;
/** How many times the revision moves during a pretend sync that changes something. */
const SYNC_REVISIONS = 20;

const SCENARIOS: readonly MockScanScenario[] = [
  "normal",
  "slow",
  "throttled",
  "throttledstop",
  "budget",
  "gaps",
  "refused",
  "fail",
  "cancel",
  "busy",
  "restarted",
  "sync",
  "syncchanges",
  "syncdeletions",
  "syncuptodate",
  "syncincomplete",
  "syncreset",
  "syncrefused",
  "attachments",
  "attachmentsuptodate",
  "attachmentsgaps",
  "attachmentsunreadable",
];
const REASONS: readonly MockRefusalReason[] = [
  "allMailHidden",
  "sentHidden",
  "demoDatabase",
  "mailboxTooLarge",
  "noCompleteScan",
  "fullScanNeeded",
];

/** What a pretend sync finds, per scenario. */
interface SyncOutcome {
  readonly added: number;
  readonly updated: number;
  readonly removed: number;
  readonly recovered: number;
  readonly skipped: number;
  readonly upToDate: boolean;
  readonly modseqReset: boolean;
}

const NO_CHANGE: SyncOutcome = {
  added: 0,
  updated: 0,
  removed: 0,
  recovered: 0,
  skipped: 0,
  upToDate: false,
  modseqReset: false,
};

function syncOutcome(scenario: MockScanScenario): SyncOutcome {
  switch (scenario) {
    case "syncchanges":
      return { ...NO_CHANGE, updated: 1_508 };
    case "syncdeletions":
      return { ...NO_CHANGE, added: 12, updated: 40, removed: 57, recovered: 3 };
    case "syncuptodate":
      return { ...NO_CHANGE, upToDate: true };
    case "syncincomplete":
      return { ...NO_CHANGE, added: 12, updated: 40, skipped: 2 };
    case "syncreset":
      return { ...NO_CHANGE, updated: 5_120, modseqReset: true };
    default:
      return { ...NO_CHANGE, added: 128, updated: 342 };
  }
}

/** `true` for the scenarios that play a sync (they leave a first scan of a never-scanned account alone). */
function isSyncScenario(scenario: MockScanScenario): boolean {
  return scenario.startsWith("sync");
}

/** `true` for the scenarios that play the attachments pass. */
function isAttachmentsScenario(scenario: MockScanScenario): boolean {
  return scenario.startsWith("attachments");
}

function urlParam(name: string): string | null {
  if (typeof location === "undefined") return null;
  return new URLSearchParams(location.search).get(name);
}

/** The scenario named by `?scan=`; unknown or absent gives `normal`. */
function scenarioFromUrl(): MockScanScenario {
  const name = urlParam("scan");
  return SCENARIOS.find((s) => s === name) ?? "normal";
}

/** The reason named by `?reason=`; `undefined` when absent or unknown (each scenario has its default). */
function reasonFromUrl(): MockRefusalReason | undefined {
  const name = urlParam("reason");
  return REASONS.find((r) => r === name);
}

function fail(code: string, details: BackendError["details"] = null): BackendFailure {
  return new BackendFailure({ code, message: `mock ${code}`, details });
}

// ---- What the mock remembers about finished scans (shared with the mock accounts backend) -----------------

const summaries = new Map<number, ScanSummary>();

/** The summary of the last scan the mock ran for an account, `null` when it never ran one. */
export function mockScanSummary(accountId: number): ScanSummary | null {
  const found = summaries.get(accountId);
  return found === undefined ? null : { ...found };
}

/** Remembers a complete scan the mock never ran (the Trash move scenarios start from a scanned account). */
export function seedMockScanSummary(accountId: number, summary: ScanSummary): void {
  summaries.set(accountId, { ...summary });
}

/** Lowers (or raises) the message count of a remembered scan: a trash move removed rows locally. */
export function adjustMockScanMessages(accountId: number, delta: number): void {
  const stored = summaries.get(accountId);
  if (stored === undefined) return;
  summaries.set(accountId, { ...stored, messages: Math.max(0, stored.messages + delta) });
}

/** Forgets every remembered scan (tests). */
export function resetMockScanSummaries(): void {
  summaries.clear();
}

// ---- The timeline ---------------------------------------------------------------------------------------

export const MOCK_IDLE: ScanStatus = {
  phase: "idle",
  kind: "scan",
  accountId: null,
  elapsedSecs: 0,
  messagesTotal: null,
  messagesDone: 0,
  percent: 0,
  chunksTotal: 0,
  chunksDone: 0,
  chunksFailed: 0,
  bytesDownloaded: 0,
  bytesToday: 0,
  dailyLimitBytes: DAILY_LIMIT_BYTES,
  messagesPerSec: 0,
  etaSecs: null,
  connectionsActive: 0,
  connectionsTarget: CONNECTIONS,
  throttledForSecs: null,
  resumed: false,
  restarted: false,
  skippedMessages: 0,
  droppedLabels: 0,
  stopReason: null,
  error: null,
  revision: 0,
  sync: null,
  attachments: null,
  trash: null,
};

interface Run {
  readonly accountId: number;
  readonly kind: ScanKind;
  readonly startedAt: number;
  /** The scenario in force for this run (`normal` after the first run of an account). */
  readonly scenario: MockScanScenario;
  /** Messages already stored when the run started (a resume). */
  readonly from: number;
  /** Set once the run is over; later polls return it unchanged. */
  terminal: ScanStatus | null;
}

interface Plan {
  /** Duration of the scanning phase with no pause, in ms. */
  readonly scanMs: number;
  /** Fraction (0..1) where the pause starts, or `null`. */
  readonly pauseAt: number | null;
  /** Fraction where the run stops or fails, or `null` for a run that completes. */
  readonly endAt: number | null;
  readonly endReason: ScanStopReason | "failed" | null;
}

function planOf(scenario: MockScanScenario): Plan {
  const scanMs = scenario === "slow" ? SCAN_MS * SLOW_FACTOR : SCAN_MS;
  switch (scenario) {
    case "throttled":
      return { scanMs, pauseAt: THROTTLE_AT, endAt: null, endReason: null };
    case "throttledstop":
      return { scanMs, pauseAt: THROTTLE_STOP_AT, endAt: THROTTLE_STOP_AT, endReason: "throttled" };
    case "budget":
      return { scanMs, pauseAt: null, endAt: BUDGET_STOP_AT, endReason: "dailyBudget" };
    case "cancel":
      return { scanMs, pauseAt: null, endAt: CANCEL_STOP_AT, endReason: "cancelled" };
    case "fail":
      return { scanMs, pauseAt: null, endAt: FAIL_AT, endReason: "failed" };
    default:
      return { scanMs, pauseAt: null, endAt: null, endReason: null };
  }
}

/** One snapshot of a run, `elapsedMs` after its start. A terminal snapshot has `terminal: true`. */
function snapshot(run: Run, elapsedMs: number): { status: ScanStatus; terminal: boolean } {
  const plan = planOf(run.scenario);
  const pauseStart = plan.pauseAt === null ? Infinity : plan.pauseAt * plan.scanMs;
  const pauseEnd = pauseStart + PAUSE_MS;
  const paused = elapsedMs >= pauseStart && elapsedMs < pauseEnd;
  const active = elapsedMs < pauseStart ? elapsedMs : paused ? pauseStart : elapsedMs - PAUSE_MS;
  const fraction = Math.min(1, active / plan.scanMs);
  const stopsNow = plan.endAt !== null && fraction >= plan.endAt && !paused;
  const shown = plan.endAt !== null ? Math.min(fraction, plan.endAt) : fraction;
  const startShare = run.from / TOTAL_MESSAGES;
  const overall = startShare + (1 - startShare) * shown;
  const messagesDone = Math.min(TOTAL_MESSAGES, Math.floor(overall * TOTAL_MESSAGES));
  const gaps = run.scenario === "gaps" ? GAP_CHUNKS : 0;
  const finished = fraction >= 1 && plan.endAt === null;
  const chunksDone = finished
    ? CHUNKS_TOTAL - gaps
    : Math.min(CHUNKS_TOTAL - gaps, Math.floor(overall * CHUNKS_TOTAL));
  const downloaded = Math.max(0, messagesDone - run.from) * BYTES_PER_MESSAGE;
  const remaining = TOTAL_MESSAGES - messagesDone;
  const rate = Math.round(((1 - startShare) * TOTAL_MESSAGES) / (plan.scanMs / MS_PER_SEC));
  const base: ScanStatus = {
    ...MOCK_IDLE,
    accountId: run.accountId,
    revision: chunksDone,
    elapsedSecs: Math.floor(elapsedMs / MS_PER_SEC),
    messagesTotal: TOTAL_MESSAGES,
    messagesDone,
    percent: Math.min(PERCENT_MAX, Math.floor(overall * PERCENT_MAX)),
    chunksTotal: CHUNKS_TOTAL,
    chunksDone,
    bytesDownloaded: downloaded,
    bytesToday: BYTES_ALREADY_TODAY + downloaded,
    resumed: run.from > 0,
    restarted: run.scenario === "restarted",
    skippedMessages: run.scenario === "restarted" ? SKIPPED : 0,
  };
  const ended = (
    phase: ScanPhase,
    over: Partial<ScanStatus>,
  ): { status: ScanStatus; terminal: boolean } => ({
    status: { ...base, phase, ...over },
    terminal: true,
  });
  const endReason = plan.endReason;
  if (stopsNow && endReason !== null) {
    if (endReason === "failed") {
      return ended("failed", {
        error: { code: "imapProtocol", message: "mock imapProtocol", details: null },
      });
    }
    return ended("stopped", {
      stopReason: endReason,
      bytesToday:
        endReason === "dailyBudget" ? Math.floor(DAILY_LIMIT_BYTES * 0.9) : base.bytesToday,
    });
  }
  if (finished) {
    const sinceFinish = elapsedMs - pauseTotal(plan) - plan.scanMs;
    if (sinceFinish >= FINISHING_MS) {
      return ended("done", {
        messagesDone: TOTAL_MESSAGES,
        percent: PERCENT_MAX,
        chunksDone: CHUNKS_TOTAL - gaps,
        chunksFailed: gaps,
        revision: CHUNKS_TOTAL - gaps,
      });
    }
    return {
      status: { ...base, phase: "finishing", connectionsActive: 1, chunksFailed: gaps },
      terminal: false,
    };
  }
  return {
    status: {
      ...base,
      phase: "scanning",
      messagesPerSec: paused ? 0 : rate,
      etaSecs: paused ? null : Math.ceil(remaining / Math.max(1, rate)),
      connectionsActive: paused ? THROTTLED_CONNECTIONS : CONNECTIONS,
      throttledForSecs: paused ? Math.ceil((pauseEnd - elapsedMs) / MS_PER_SEC) : null,
    },
    terminal: false,
  };
}

function pauseTotal(plan: Plan): number {
  return plan.pauseAt === null ? 0 : PAUSE_MS;
}

/** The share (0..1) of a stage that has run, given the run's fraction and where the stage starts and ends. */
function share(fraction: number, from: number, to: number): number {
  return Math.min(1, Math.max(0, (fraction - from) / (to - from)));
}

/** One snapshot of a sync run: three stages, counters that grow stage by stage, `done` after a short finish. */
function syncSnapshot(run: Run, elapsedMs: number): { status: ScanStatus; terminal: boolean } {
  const outcome = syncOutcome(run.scenario);
  const runMs = outcome.upToDate ? SYNC_UP_TO_DATE_MS : SYNC_MS;
  const fraction = Math.min(1, elapsedMs / runMs);
  const finished = fraction >= 1;
  const over = finished && elapsedMs - runMs >= SYNC_FINISHING_MS;
  const stage: SyncStage =
    fraction < STAGE_NEW_END
      ? "newMessages"
      : fraction < STAGE_CHANGES_END
        ? "changes"
        : "deletions";
  const added = Math.floor(outcome.added * share(fraction, 0, STAGE_NEW_END));
  const removedShare = share(fraction, STAGE_CHANGES_END, 1);
  const removed = Math.floor(outcome.removed * removedShare);
  const recovered = Math.floor(outcome.recovered * removedShare);
  const sync: SyncStatus = {
    stage,
    newMessages: added,
    updated: Math.floor(outcome.updated * share(fraction, STAGE_NEW_END, STAGE_CHANGES_END)),
    removed,
    recovered,
    changesSkipped: over ? outcome.skipped : 0,
    upToDate: over && outcome.upToDate,
    modseqReset: outcome.modseqReset && fraction >= STAGE_NEW_END,
    complete: over && outcome.skipped === 0,
  };
  const base: ScanStatus = {
    ...MOCK_IDLE,
    kind: "sync",
    accountId: run.accountId,
    elapsedSecs: Math.floor(elapsedMs / MS_PER_SEC),
    // Spec 05 section 9: a sync has no total and no ETA; `messagesDone` is the rows appended by the tail.
    messagesTotal: null,
    messagesDone: added,
    percent: over ? PERCENT_MAX : Math.min(PERCENT_MAX - 1, Math.floor(fraction * PERCENT_MAX)),
    bytesDownloaded: (added + sync.updated) * BYTES_PER_MESSAGE,
    bytesToday: BYTES_ALREADY_TODAY + (added + sync.updated) * BYTES_PER_MESSAGE,
    revision: outcome.upToDate ? 0 : Math.floor(fraction * SYNC_REVISIONS),
    sync,
  };
  if (over) return { status: { ...base, phase: "done" }, terminal: true };
  if (finished) {
    return { status: { ...base, phase: "finishing", connectionsActive: 1 }, terminal: false };
  }
  return {
    status: { ...base, phase: "scanning", connectionsActive: CONNECTIONS },
    terminal: false,
  };
}

/** One snapshot of an attachments pass: counters that grow with the rows read, `done` after a short finish. */
function attachmentsSnapshot(
  run: Run,
  elapsedMs: number,
): { status: ScanStatus; terminal: boolean } {
  const upToDate = run.scenario === "attachmentsuptodate";
  const rowsTotal = upToDate ? 0 : run.from;
  const runMs = upToDate ? ATTACH_UP_TO_DATE_MS : ATTACH_MS;
  const fraction = Math.min(1, elapsedMs / runMs);
  const finished = fraction >= 1;
  const over = finished && elapsedMs - runMs >= ATTACH_FINISHING_MS;
  const rowsDone = Math.floor(rowsTotal * fraction);
  const failed = run.scenario === "attachmentsgaps" ? ATTACH_FAILED_WINDOWS : 0;
  const unreadable = run.scenario === "attachmentsunreadable" ? ATTACH_UNREADABLE : 0;
  const withAttachments = Math.floor(rowsDone * ATTACH_WITH_SHARE);
  const attachments: AttachmentsStatus = {
    rowsTotal,
    rowsDone,
    withAttachments,
    parts: Math.floor(withAttachments * ATTACH_PARTS_PER_ROW),
    unreadable: Math.floor(unreadable * fraction),
    oversized: unreadable > 0 && fraction >= 0.5 ? ATTACH_OVERSIZED : 0,
    windowsSplit: unreadable > 0 && fraction >= 0.5 ? ATTACH_SPLIT : 0,
    absent: 0,
    windowsFailed: over ? failed : 0,
    upToDate: over && upToDate,
    complete: over && failed === 0,
    rescan: false,
  };
  const downloaded = rowsDone * BYTES_PER_MESSAGE;
  const base: ScanStatus = {
    ...MOCK_IDLE,
    kind: "attachments",
    accountId: run.accountId,
    elapsedSecs: Math.floor(elapsedMs / MS_PER_SEC),
    messagesTotal: rowsTotal,
    messagesDone: rowsDone,
    percent:
      over || upToDate ? PERCENT_MAX : Math.min(PERCENT_MAX, Math.floor(fraction * PERCENT_MAX)),
    chunksTotal: CHUNKS_TOTAL,
    chunksDone: Math.floor(fraction * CHUNKS_TOTAL),
    bytesDownloaded: downloaded,
    bytesToday: BYTES_ALREADY_TODAY + downloaded,
    revision: upToDate ? 0 : Math.floor(fraction * ATTACH_REVISIONS),
    attachments,
  };
  if (over) return { status: { ...base, phase: "done" }, terminal: true };
  if (finished) {
    return { status: { ...base, phase: "finishing", connectionsActive: 1 }, terminal: false };
  }
  const rate = Math.round(rowsTotal / (runMs / MS_PER_SEC));
  return {
    status: {
      ...base,
      phase: "scanning",
      messagesPerSec: rate,
      etaSecs: rate > 0 ? Math.ceil((rowsTotal - rowsDone) / rate) : null,
      connectionsActive: CONNECTIONS,
    },
    terminal: false,
  };
}

/** The mock scan backend. `options` are for tests; the dev server reads `?scan=` from the URL. */
export function buildMockScan(options: MockScanOptions): ScanBackend {
  const latency = options.latencyMs ?? DEFAULT_LATENCY_MS;
  const startMs = options.startMs ?? DEFAULT_START_MS;
  const now = options.now ?? Date.now;
  const scenario = options.scenario ?? "normal";
  const runsOf = new Map<number, number>();
  const syncsOf = new Map<number, number>();
  const attachmentRunsOf = new Map<number, number>();
  let run: Run | null = null;

  const wait = (ms: number): Promise<void> =>
    ms > 0 ? new Promise((resolve) => setTimeout(resolve, ms)) : Promise.resolve();

  const remember = (status: ScanStatus, current: Run): void => {
    if (status.phase === "idle") return;
    const done = status.phase === "done";
    if (current.kind === "attachments") {
      // A pass never touches the scan: only a pass that left no gap moves the date.
      const stored = summaries.get(current.accountId);
      if (stored === undefined || !done || status.attachments === null) return;
      const good = status.attachments.complete || status.attachments.upToDate;
      summaries.set(current.accountId, {
        ...stored,
        attachmentsDoneAt: good ? Math.floor(now() / MS_PER_SEC) : stored.attachmentsDoneAt,
      });
      return;
    }
    if (current.kind === "sync") {
      // A sync never makes a complete scan incomplete: only a good end moves the numbers and the date.
      const stored = summaries.get(current.accountId);
      if (stored === undefined || !done || status.sync === null) return;
      const good = status.sync.complete || status.sync.upToDate;
      summaries.set(current.accountId, {
        ...stored,
        messages:
          stored.messages + status.sync.newMessages - status.sync.removed + status.sync.recovered,
        lastSyncAt: good ? Math.floor(now() / MS_PER_SEC) : stored.lastSyncAt,
      });
      return;
    }
    const failedChunks = status.chunksFailed;
    summaries.set(current.accountId, {
      messages: status.messagesDone,
      complete: done && failedChunks === 0,
      lastScanAt: Math.floor(now() / MS_PER_SEC),
      lastSyncAt: null,
      attachmentsDoneAt: null,
      chunksPending: done ? 0 : status.chunksTotal - status.chunksDone,
      chunksFailed: failedChunks,
      trash: null,
    });
  };

  const end = (status: ScanStatus, current: Run): ScanStatus => {
    current.terminal = status;
    remember(status, current);
    return status;
  };

  const advance = (): ScanStatus => {
    if (run === null) return MOCK_IDLE;
    if (run.terminal !== null) return run.terminal;
    const elapsed = now() - run.startedAt;
    const { status, terminal } =
      run.kind === "attachments"
        ? attachmentsSnapshot(run, elapsed)
        : run.kind === "sync"
          ? syncSnapshot(run, elapsed)
          : snapshot(run, elapsed);
    return terminal ? end(status, run) : status;
  };

  const running = (): boolean => run !== null && run.terminal === null;
  registerMockScanProbe(running);

  return {
    async start(accountId: number, runKind: ScanRunRequest = "auto"): Promise<ScanStatus> {
      await wait(latency);
      if (scenario === "busy" || running() || mockTrashRunning()) throw fail("scanBusy");
      // A finished Trash move run no longer owns the slot once something else starts.
      setMockTrashRun(null);
      const stored = summaries.get(accountId);
      if (runKind === "attachments") {
        // The pass needs a complete scan: it never scans or syncs by itself.
        if (stored === undefined || !stored.complete) {
          throw fail("scanRefused", { reason: "noCompleteScan" });
        }
        await wait(startMs);
        const played = attachmentRunsOf.get(accountId) ?? 0;
        attachmentRunsOf.set(accountId, played + 1);
        run = {
          accountId,
          kind: "attachments",
          startedAt: now(),
          scenario: played === 0 && isAttachmentsScenario(scenario) ? scenario : "attachments",
          from: stored.messages,
          terminal: null,
        };
        return attachmentsSnapshot(run, 0).status;
      }
      const syncing = stored !== undefined && stored.complete;
      if (scenario === "refused") {
        throw fail("scanRefused", { reason: options.refusalReason ?? "allMailHidden" });
      }
      if (scenario === "syncrefused" && syncing) {
        throw fail("scanRefused", { reason: options.refusalReason ?? "fullScanNeeded" });
      }
      await wait(startMs);
      if (syncing) {
        // The engine decides: a complete scan is synchronized. The sync switch plays once, then a plain sync.
        const played = syncsOf.get(accountId) ?? 0;
        syncsOf.set(accountId, played + 1);
        run = {
          accountId,
          kind: "sync",
          startedAt: now(),
          scenario: played === 0 && isSyncScenario(scenario) ? scenario : "sync",
          from: stored.messages,
          terminal: null,
        };
        return syncSnapshot(run, 0).status;
      }
      const previous = runsOf.get(accountId) ?? 0;
      runsOf.set(accountId, previous + 1);
      run = {
        accountId,
        kind: "scan",
        startedAt: now(),
        scenario:
          previous === 0 && !isSyncScenario(scenario) && !isAttachmentsScenario(scenario)
            ? scenario
            : "normal",
        from: stored !== undefined ? stored.messages : 0,
        terminal: null,
      };
      return snapshot(run, 0).status;
    },
    async status(): Promise<ScanStatus> {
      await wait(latency);
      const trashRun = getMockTrashRun();
      if (trashRun !== null) return trashRun.status();
      return advance();
    },
    async cancel(): Promise<ScanStatus> {
      await wait(latency);
      const trashRun = getMockTrashRun();
      if (trashRun !== null) return trashRun.cancel();
      const current = advance();
      if (run === null || run.terminal !== null) return current;
      return end(
        {
          ...current,
          phase: "stopped",
          stopReason: "cancelled",
          throttledForSecs: null,
          etaSecs: null,
          messagesPerSec: 0,
          connectionsActive: 0,
        },
        run,
      );
    },
  };
}

/**
 * The mock scan backend. `options` are for tests (they skip the URL); the dev server reads `?scan=` and `?reason=`
 * from the URL.
 */
export async function createMockScanBackend(
  options?: MockScanOptions,
): Promise<ScanBackend | null> {
  const reason = reasonFromUrl();
  return buildMockScan(
    options ?? {
      scenario: scenarioFromUrl(),
      ...(reason === undefined ? {} : { refusalReason: reason }),
    },
  );
}
