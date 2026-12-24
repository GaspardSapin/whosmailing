// Mock Trash move backend for `vite --mode mock` and the component tests (spec docs/specs/07-trash.md sections 9,
// 11.1 and 11.4). A deterministic fake of the three Trash move commands: no network, no Gmail, nothing is ever moved.
// A run is a timeline computed from a clock (`now`), so a test with a fake clock sees every stage and the dev server
// shows them in real time; it lives in the scan slot (`./mockSlot`), so `scan_status` and `scan_cancel` of the mock
// scan backend answer for it. It follows the wire contract of section 9; it is NOT the reference of the contract.
//
// Development switches, from the URL (`?trash=`). Without the switch the data on screen is the demo data and the
// button is disabled ("demo"); with any of these the mock account is connected, its scan is complete and the data
// is a database. The default flow (`plan`): plan, a 2 s verification, the confirmation dialog, an 8 s move.
//   `plan`          the default flow, 412 messages;
//   `planempty`     `trash_plan` rejects with `trashRefused` (`planEmpty`);
//   `plantoolarge`  the same with `planTooLarge`;
//   `planexpired`   the plan works, the verification rejects with `planExpired`;
//   `verifying`     a 90 s verification, to watch the dialog (stop it with "Annuler");
//   `verifygone`    the verification finds 9 messages gone and 5 starred since, and the last sync is 12 days old;
//   `mismatch`      the verification fails at 50 % with `imapProtocol` (the local data does not describe the mailbox);
//   `confirm`       a small batch (37 messages), a short verification, no typed count;
//   `confirmlarge`  24,310 messages (3.9 Go): the dialog asks to type the count;
//   `awaiting`      the move stays at the stage `awaitingConfirmation` (the native window is open, never answered);
//                   "Arrêter" is disabled, and a stop plays as closing the window (declined);
//   `declined`      the native window is open for 1.5 s, then declined: the run stops (`cancelled`) with a `declined`
//                   summary, nothing moved, the batch still staged ("Reprendre" goes back to the confirmation);
//   `unprotected`   the verification rejects with `trashRefused` (`unprotectedPlan`: a batch prepared on the
//                   command line without protecting starred mail);
//   `platform`      a system where the native window is not verified (spec 08 D5): the plan says
//                   `nativeConfirm: false`, the verification works, a move is refused with `unsupportedPlatform`;
//   `applying`      a 90 s move, to watch the progress and the Stop button;
//   `done`          everything is fast: 0.3 s verification, 1.5 s move;
//   `partial`       the move ends `done` with 14 messages that could not be moved (resume);
//   `stopped`       the move stops at 50 % (as if cancelled), the batch is resumable;
//   `failed`        the move fails at 30 % with `imapProtocol`;
//   `refused`       `trash_plan` rejects with `trashRefused` (`&reason=noCompleteScan` by default, or any
//                   other reason of the contract);
//   `movesunsupported` / `trashhidden`  the verification rejects with `trashRefused` (`moveUnsupported`,
//                   `trashHidden`);
//   `busy`          `trash_plan` rejects with `scanBusy`;
//   `desktoponly`   no Trash move backend at all (the state of the browser build);
//   `demo`          the backend exists but the data is the demo data: the button is disabled.
// The batch list starts with one finished batch; a plan adds a draft, a run updates it.
import { isUiLanguage } from "@/locale/registry";
import { BackendFailure } from "@/backend/backend";
import { adjustMockScanMessages, MOCK_IDLE, seedMockScanSummary } from "@/backend/scan/scan.mock";
import type {
  BackendError,
  TrashApplyRequest,
  TrashBatchState,
  TrashBatchView,
  TrashOutcome,
  TrashPlan,
  TrashPlanRequest,
  TrashRunStatus,
  TrashSample,
  TrashStage,
  ScanPhase,
  ScanStatus,
  ScanSummary,
} from "@/backend/types";
import { mockScanRunning, setMockTrashRun, type MockSlotRun } from "./mockSlot";
import { MOCK_TRASH_ACCOUNT_ID, trashScenarioFromUrl, type MockTrashScenario } from "./mockSwitch";
import type { TrashBackend } from "./index";

export interface MockTrashOptions {
  /** Latency added to every call (default 40 ms; tests pass 0). */
  latencyMs?: number;
  /** The clock, in milliseconds (default `Date.now`; tests pass a fake). */
  now?: () => number;
  /** Which scenario to play (default `plan`). */
  scenario?: MockTrashScenario;
  /** The reason of the `refused` scenario (default `noCompleteScan`). */
  refusalReason?: string;
}

const DEFAULT_LATENCY_MS = 40;
const MS_PER_SEC = 1_000;
const SECS_PER_DAY = 86_400;
const BATCH_MAX = 500;
const AVERAGE_BYTES = 61_000;
const FIRST_DAY = 16_001;
const LAST_DAY = 20_800;
const SCAN_AT_SECS = 1_797_000_000;
const CONNECT_MS = 250;
const CODE_BASE = 0x3f9a1c07d2be;
const CODE_STEP = 7_919;
const END_STOPPED_AT = 0.5;
const END_FAILED_AT = 0.3;
const END_MISMATCH_AT = 0.5;
const OBSERVING_SHARE = 0.1;
const DECLINED_AFTER_MS = 1_500;
const PERCENT_MAX = 100;
const SAMPLE_ROWS = 10;
const SEEDED_BATCH_ID = 1;
const SEEDED_MOVED = 1_820;

function fail(code: string, details: BackendError["details"] = null): BackendFailure {
  return new BackendFailure({ code, message: `mock ${code}`, details });
}

/** The confirm code of a batch: 12 lower-case hexadecimal characters, deterministic. */
export function mockConfirmCode(batchId: number): string {
  return (CODE_BASE + batchId * CODE_STEP).toString(16).padStart(12, "0");
}

/** What a scenario plays: the size of the batch, what the verification finds and how long each part takes. */
interface Params {
  readonly count: number;
  readonly gone: number;
  readonly protectedCount: number;
  readonly failedCount: number;
  readonly staleDays: number | null;
  readonly verifyMs: number;
  readonly moveMs: number;
  /** How long the native confirmation window stays open before the move starts (`Infinity`: never answered). */
  readonly awaitMs: number;
  readonly end: "done" | "stopped" | "failed" | "declined";
}

function paramsOf(scenario: MockTrashScenario): Params {
  const base: Params = {
    count: 412,
    gone: 0,
    protectedCount: 0,
    failedCount: 0,
    staleDays: null,
    verifyMs: 2_000,
    moveMs: 8_000,
    awaitMs: 0,
    end: "done",
  };
  switch (scenario) {
    case "verifying":
      return { ...base, verifyMs: 90_000 };
    case "verifygone":
      return { ...base, gone: 9, protectedCount: 5, staleDays: 12 };
    case "confirm":
      return { ...base, count: 37, verifyMs: 600, moveMs: 4_000 };
    case "confirmlarge":
      return { ...base, count: 24_310 };
    case "awaiting":
      return { ...base, awaitMs: Number.POSITIVE_INFINITY };
    case "declined":
      return { ...base, awaitMs: DECLINED_AFTER_MS, end: "declined" };
    case "applying":
      return { ...base, moveMs: 90_000 };
    case "done":
      return { ...base, verifyMs: 300, moveMs: 1_500 };
    case "partial":
      return { ...base, failedCount: 14 };
    case "stopped":
      return { ...base, end: "stopped" };
    case "failed":
      return { ...base, end: "failed" };
    default:
      return base;
  }
}

/** Ten pretend messages, largest first: one with a Hebrew local part and one look-alike host, both untrusted. */
function sampleOf(count: number): TrashSample[] {
  const parties = [
    "news@newsletter.example.com",
    "offers@newsletter.example.com",
    "דוא@newsletter.example.com",
    "promo@xn--pypal-4ve.example",
    "digest@newsletter.example.com",
  ];
  const rows = Math.min(SAMPLE_ROWS, count);
  return Array.from({ length: rows }, (_, i) => ({
    size: 4_800_000 - i * 310_000,
    day: LAST_DAY - i * 211,
    party: parties[i % parties.length] ?? "news@newsletter.example.com",
    partyIsSuspicious: i % parties.length === 3,
  }));
}

/** One batch the mock knows, and the figures of its last run. */
interface Batch {
  readonly id: number;
  readonly accountId: number;
  readonly label: string;
  readonly count: number;
  readonly bytes: number;
  readonly createdAt: number;
  readonly params: Params;
  state: TrashBatchState;
  confirmedAt: number | null;
  moved: number;
  gone: number;
  protectedCount: number;
  failed: number;
}

function viewOf(b: Batch, nativeConfirm: boolean): TrashBatchView {
  return {
    id: b.id,
    state: b.state,
    label: b.label,
    count: b.count,
    bytes: b.bytes,
    createdAt: b.createdAt,
    confirmedAt: b.confirmedAt,
    moved: b.moved,
    gone: b.gone,
    protected: b.protectedCount,
    failed: b.failed,
    nativeConfirm,
  };
}

interface Run {
  readonly batch: Batch;
  readonly dryRun: boolean;
  readonly startedAt: number;
  /** Set once the run is over; later polls return it unchanged. */
  terminal: ScanStatus | null;
}

/** The scanned account the Trash move scenarios start from: a complete scan of 240,000 messages. */
function seededSummary(): ScanSummary {
  return {
    messages: 240_000,
    complete: true,
    lastScanAt: SCAN_AT_SECS,
    lastSyncAt: SCAN_AT_SECS,
    attachmentsDoneAt: null,
    chunksPending: 0,
    chunksFailed: 0,
    trash: null,
  };
}

/** The mock Trash move backend. `options` are for tests; the dev server reads `?trash=` from the URL. */
export function buildMockTrash(options: MockTrashOptions): TrashBackend {
  const latency = options.latencyMs ?? DEFAULT_LATENCY_MS;
  const now = options.now ?? Date.now;
  const scenario = options.scenario ?? "plan";
  const params = paramsOf(scenario);
  const batches = new Map<number, Batch>();
  let nextId = SEEDED_BATCH_ID + 1;
  let run: Run | null = null;

  seedMockScanSummary(MOCK_TRASH_ACCOUNT_ID, seededSummary());
  batches.set(SEEDED_BATCH_ID, {
    id: SEEDED_BATCH_ID,
    accountId: MOCK_TRASH_ACCOUNT_ID,
    label: "old-offers.example",
    count: SEEDED_MOVED,
    bytes: SEEDED_MOVED * AVERAGE_BYTES,
    createdAt: SCAN_AT_SECS - 9 * SECS_PER_DAY,
    params,
    state: "done",
    confirmedAt: SCAN_AT_SECS - 9 * SECS_PER_DAY + 60,
    moved: SEEDED_MOVED,
    gone: 4,
    protectedCount: 0,
    failed: 0,
  });

  const wait = (): Promise<void> =>
    latency > 0 ? new Promise((resolve) => setTimeout(resolve, latency)) : Promise.resolve();
  const nowSecs = (): number => Math.floor(now() / MS_PER_SEC);

  const verifiedOf = (p: Params): number => p.count - p.gone - p.protectedCount;
  const verifiedBytes = (b: Batch, p: Params): number =>
    Math.round((b.bytes * verifiedOf(p)) / Math.max(1, b.count));

  const outcome = (
    b: Batch,
    dry: boolean,
    movedCount: number,
    aborted: boolean,
    declined = false,
  ): TrashOutcome =>
    dry
      ? {
          checked: b.count,
          verified: verifiedOf(b.params),
          verifiedBytes: verifiedBytes(b, b.params),
          gone: b.params.gone,
          protected: b.params.protectedCount,
          sample: sampleOf(verifiedOf(b.params)),
          confirmCode: mockConfirmCode(b.id),
        }
      : {
          batchId: b.id,
          state: declined ? "declined" : aborted ? "aborted" : "done",
          moved: movedCount,
          movedBytes: Math.round((b.bytes * movedCount) / Math.max(1, b.count)),
          gone: b.params.gone,
          protected: b.params.protectedCount,
          failed:
            aborted && !declined
              ? b.count - b.params.gone - b.params.protectedCount - movedCount
              : 0,
          movedAt: movedCount > 0 ? nowSecs() : null,
        };

  /** The counters of a run at `elapsed` ms, and whether the run is over. */
  const snapshot = (r: Run, elapsed: number): { status: ScanStatus; over: boolean } => {
    const b = r.batch;
    const p = b.params;
    const verified = verifiedOf(p);
    const moveStart = p.verifyMs + p.awaitMs; // `Infinity` when the window is never answered
    const verifyFrac = Math.min(1, elapsed / p.verifyMs);
    let stage: TrashStage = "verifying";
    let moved = 0;
    let phase: ScanPhase = elapsed < CONNECT_MS ? "connecting" : "scanning";
    let over = false;
    let stopReason: ScanStatus["stopReason"] = null;
    let error: BackendError | null = null;
    let out: TrashOutcome | null = null;

    if (scenario === "mismatch" && r.dryRun && verifyFrac >= END_MISMATCH_AT) {
      phase = "failed";
      over = true;
      error = { code: "imapProtocol", message: "mock imapProtocol", details: null };
    } else if (elapsed < p.verifyMs) {
      stage = "verifying";
    } else if (r.dryRun) {
      phase = "done";
      over = true;
      out = outcome(b, true, 0, false);
    } else if (elapsed < moveStart) {
      // The native confirmation window is open: nothing is written until it is answered.
      stage = "awaitingConfirmation";
    } else if (p.end === "declined") {
      stage = "awaitingConfirmation";
      phase = "stopped";
      stopReason = "cancelled";
      over = true;
      out = outcome(b, false, 0, true, true);
    } else {
      const frac = Math.min(1, (elapsed - moveStart) / p.moveMs);
      const reachable = verified - p.failedCount;
      stage = frac >= 1 - OBSERVING_SHARE ? "observing" : "moving";
      moved = Math.floor(reachable * frac);
      if (p.end === "failed" && frac >= END_FAILED_AT) {
        moved = Math.floor(reachable * END_FAILED_AT);
        phase = "failed";
        over = true;
        error = { code: "imapProtocol", message: "mock imapProtocol", details: null };
      } else if (p.end === "stopped" && frac >= END_STOPPED_AT) {
        moved = Math.floor(reachable * END_STOPPED_AT);
        phase = "stopped";
        stopReason = "cancelled";
        over = true;
        out = outcome(b, false, moved, true);
      } else if (frac >= 1) {
        moved = reachable;
        phase = "done";
        over = true;
        out = outcome(b, false, moved, p.failedCount > 0);
      }
    }

    const checked = elapsed >= p.verifyMs ? 1 : verifyFrac;
    const trash: TrashRunStatus = {
      batchId: b.id,
      dryRun: r.dryRun,
      stage,
      itemsTotal: b.count,
      verified: Math.floor(verified * checked),
      gone: Math.floor(p.gone * checked),
      protected: Math.floor(p.protectedCount * checked),
      moved,
      failed: over && phase === "done" && !r.dryRun ? p.failedCount : 0,
      movesSent: Math.ceil(moved / BATCH_MAX),
      reconnects: 0,
      outcome: out,
    };
    const total = r.dryRun ? b.count : verified;
    const done = r.dryRun ? Math.floor(b.count * checked) : moved;
    const status: ScanStatus = {
      ...MOCK_IDLE,
      phase,
      kind: "trash",
      accountId: b.accountId,
      elapsedSecs: Math.floor(elapsed / MS_PER_SEC),
      messagesTotal: total,
      messagesDone: done,
      percent: total === 0 ? PERCENT_MAX : Math.min(PERCENT_MAX, Math.floor((done * 100) / total)),
      stopReason,
      error,
      revision: r.dryRun ? 0 : Math.ceil(moved / BATCH_MAX),
      trash,
    };
    return { status, over };
  };

  const settle = (r: Run, status: ScanStatus): ScanStatus => {
    r.terminal = status;
    const b = r.batch;
    const summary = status.trash?.outcome ?? null;
    if (r.dryRun) return status;
    b.moved = status.trash?.moved ?? 0;
    b.gone = b.params.gone;
    b.protectedCount = b.params.protectedCount;
    b.failed = status.trash?.failed ?? 0;
    if (summary !== null && "state" in summary && summary.state === "declined") {
      // Nothing was written: the batch goes back to being a staged draft.
      b.state = "draft";
      b.confirmedAt = null;
      return status;
    }
    b.state = status.phase === "done" && b.failed === 0 ? "done" : "aborted";
    if (summary !== null) adjustMockScanMessages(b.accountId, -b.moved);
    return status;
  };

  const advance = (r: Run): ScanStatus => {
    if (r.terminal !== null) return r.terminal;
    const { status, over } = snapshot(r, now() - r.startedAt);
    return over ? settle(r, status) : status;
  };

  const slot = (r: Run): MockSlotRun => ({
    status: () => advance(r),
    cancel: () => {
      const current = advance(r);
      if (r.terminal !== null) return current;
      const elapsed = now() - r.startedAt;
      const moved = current.trash?.moved ?? 0;
      const stopped: ScanStatus = {
        ...current,
        phase: "stopped",
        stopReason: "cancelled",
        trash:
          current.trash === null
            ? null
            : {
                ...current.trash,
                outcome: r.dryRun
                  ? null
                  : outcome(
                      r.batch,
                      false,
                      moved,
                      true,
                      // Stopping while the native window is open closes it: that is a decline.
                      current.trash.stage === "awaitingConfirmation",
                    ),
              },
        elapsedSecs: Math.floor(elapsed / MS_PER_SEC),
      };
      return settle(r, stopped);
    },
    running: () => {
      advance(r); // a run that is over at this moment settles here
      return r.terminal === null;
    },
  });

  const knownBatch = (request: TrashApplyRequest): Batch => {
    const b = batches.get(request.batchId);
    if (b === undefined || b.accountId !== request.accountId) {
      throw fail("trashRefused", { reason: "batchNotFound" });
    }
    return b;
  };

  return {
    async plan(request: TrashPlanRequest): Promise<TrashPlan> {
      await wait();
      if (scenario === "busy" || mockScanRunning() || (run !== null && run.terminal === null)) {
        throw fail("scanBusy");
      }
      if (scenario === "refused") {
        throw fail("trashRefused", { reason: options.refusalReason ?? "noCompleteScan" });
      }
      if (scenario === "planempty") throw fail("trashRefused", { reason: "planEmpty" });
      if (scenario === "plantoolarge") throw fail("trashRefused", { reason: "planTooLarge" });
      // A new plan supersedes the earlier drafts (spec 07 D15).
      for (const b of batches.values()) if (b.state === "draft") b.state = "aborted";
      const id = nextId++;
      const bytes = params.count * AVERAGE_BYTES;
      const batch: Batch = {
        id,
        accountId: request.accountId,
        label: "newsletter.example.com",
        count: params.count,
        bytes,
        createdAt: nowSecs(),
        params,
        state: "draft",
        confirmedAt: null,
        moved: 0,
        gone: 0,
        protectedCount: 0,
        failed: 0,
      };
      batches.set(id, batch);
      return {
        batchId: id,
        label: batch.label,
        count: batch.count,
        bytes,
        firstDay: FIRST_DAY,
        lastDay: LAST_DAY,
        exclusions: { starred: 12, drafts: 0, sent: 3 },
        sample: sampleOf(batch.count),
        confirmCode: mockConfirmCode(id),
        expiresAt: nowSecs() + SECS_PER_DAY,
        staleDays: params.staleDays,
        needsTypedCount: batch.count > 1_000,
        nativeConfirm: scenario !== "platform",
      };
    },

    async batches(accountId: number): Promise<TrashBatchView[]> {
      await wait();
      return [...batches.values()]
        .filter((b) => b.accountId === accountId)
        .sort((a, b) => b.id - a.id)
        .map((b) => viewOf(b, scenario !== "platform"));
    },

    async apply(request: TrashApplyRequest): Promise<ScanStatus> {
      await wait();
      // The shell refuses a code that is not in the closed list when it decodes the request (spec 12 D7).
      if (!isUiLanguage(request.language)) throw fail("badRequest");
      const batch = knownBatch(request);
      // The shell refuses a move on such a system before it reaches the engine (spec 08 D5).
      if (request.confirmCode !== null && scenario === "platform") {
        throw fail("trashRefused", { reason: "unsupportedPlatform" });
      }
      if (scenario === "busy" || mockScanRunning() || (run !== null && run.terminal === null)) {
        throw fail("scanBusy");
      }
      if (batch.state === "done") throw fail("trashRefused", { reason: "alreadyDone" });
      if (scenario === "planexpired") throw fail("trashRefused", { reason: "planExpired" });
      if (scenario === "unprotected") {
        throw fail("trashRefused", { reason: "unprotectedPlan" });
      }
      if (scenario === "movesunsupported") {
        throw fail("trashRefused", { reason: "moveUnsupported" });
      }
      if (scenario === "trashhidden") throw fail("trashRefused", { reason: "trashHidden" });
      const dryRun = request.confirmCode === null;
      if (!dryRun && request.confirmCode !== mockConfirmCode(batch.id)) {
        throw fail("trashRefused", { reason: "confirmMismatch" });
      }
      if (!dryRun) {
        batch.state = "running";
        batch.confirmedAt = nowSecs();
      }
      const started: Run = { batch, dryRun, startedAt: now(), terminal: null };
      run = started;
      setMockTrashRun(slot(started));
      return advance(started);
    },
  };
}

/**
 * The mock Trash move backend, or `null` for `?trash=desktoponly` (the browser-build state). `options` are for
 * tests (they skip the URL); the dev server reads `?trash=` and `?reason=` from the URL.
 */
export async function createMockTrashBackend(
  options?: MockTrashOptions,
): Promise<TrashBackend | null> {
  if (options !== undefined) return buildMockTrash(options);
  if (typeof location !== "undefined") {
    if (new URLSearchParams(location.search).get("trash") === "desktoponly") return null;
  }
  const reason =
    typeof location === "undefined" ? null : new URLSearchParams(location.search).get("reason");
  return buildMockTrash({
    scenario: trashScenarioFromUrl() ?? "demo",
    ...(reason === null ? {} : { refusalReason: reason }),
  });
}
