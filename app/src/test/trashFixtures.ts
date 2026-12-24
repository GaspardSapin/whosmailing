// Builders for the Trash move wire types in tests (plain data, deliberately hostile where it matters).
import type {
  TrashBatchView,
  TrashOutcome,
  TrashPlan,
  TrashRunStatus,
  TrashSample,
  TrashSummary,
  TrashVerifyReport,
  ScanStatus,
} from "@/backend/types";
import { IDLE_SCAN } from "@/state/stores/scan";

export const CODE = "3f9a1c07d2be";

export function makeSample(over: Partial<TrashSample> = {}): TrashSample {
  return {
    size: 4_800_000,
    day: 20_000,
    party: "news@example.com",
    partyIsSuspicious: false,
    ...over,
  };
}

export function makePlan(over: Partial<TrashPlan> = {}): TrashPlan {
  return {
    batchId: 7,
    label: "example.com",
    count: 412,
    bytes: 25_000_000,
    firstDay: 16_001,
    lastDay: 20_800,
    exclusions: { starred: 12, drafts: 0, sent: 3 },
    sample: [makeSample(), makeSample({ size: 900_000, party: "offers@example.com" })],
    confirmCode: CODE,
    expiresAt: 1_800_086_400,
    staleDays: null,
    needsTypedCount: false,
    nativeConfirm: true,
    ...over,
  };
}

export function makeReport(over: Partial<TrashVerifyReport> = {}): TrashVerifyReport {
  return {
    checked: 412,
    verified: 398,
    verifiedBytes: 24_000_000,
    gone: 9,
    protected: 5,
    sample: [makeSample()],
    confirmCode: CODE,
    ...over,
  };
}

export function makeSummary(over: Partial<TrashSummary> = {}): TrashSummary {
  return {
    batchId: 7,
    state: "done",
    moved: 398,
    movedBytes: 24_000_000,
    gone: 9,
    protected: 5,
    failed: 0,
    movedAt: 1_800_000_100,
    ...over,
  };
}

export function makeRun(over: Partial<TrashRunStatus> = {}): TrashRunStatus {
  return {
    batchId: 7,
    dryRun: true,
    stage: "verifying",
    itemsTotal: 412,
    verified: 0,
    gone: 0,
    protected: 0,
    moved: 0,
    failed: 0,
    movesSent: 0,
    reconnects: 0,
    outcome: null,
    ...over,
  };
}

/** A snapshot of the scan slot holding a Trash move run. */
export function trashStatus(
  phase: ScanStatus["phase"],
  run: Partial<TrashRunStatus> = {},
  over: Partial<ScanStatus> = {},
  outcome: TrashOutcome | null = null,
): ScanStatus {
  return {
    ...IDLE_SCAN,
    phase,
    kind: "trash",
    accountId: 1,
    trash: makeRun({ ...run, outcome }),
    ...over,
  };
}

export function makeBatch(over: Partial<TrashBatchView> = {}): TrashBatchView {
  return {
    id: 7,
    state: "draft",
    label: "example.com",
    count: 412,
    bytes: 25_000_000,
    createdAt: 1_800_000_000,
    confirmedAt: null,
    moved: 0,
    gone: 0,
    protected: 0,
    failed: 0,
    nativeConfirm: true,
    ...over,
  };
}

/** Testing Library normalizes no-break spaces in the DOM text but not in the expected text: do it for the latter. */
export function nb(text: string): string {
  return text.replace(/[\u00a0\u202f]/g, " ");
}
