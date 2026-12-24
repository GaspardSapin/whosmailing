// The scan slot of the mock backends (spec docs/specs/07-trash.md decision D11): a Trash move run lives in the
// same slot as a scan, so `scan_status` and `scan_cancel` answer for it. The mock Trash move backend registers its
// current run here and the mock scan backend reads it; the scan backend registers a "is a scan running" probe so that
// a plan is refused with `scanBusy` while one runs. Mock only: the real engine has one slot by construction.
import type { ScanStatus } from "@/backend/types";

/** The part of a mock Trash move run the mock scan backend needs. */
export interface MockSlotRun {
  /** The snapshot at this moment. */
  status(): ScanStatus;
  /** Stops the run cleanly and returns the final snapshot (a finished run returns itself). */
  cancel(): ScanStatus;
  /** `true` until the run reached a terminal phase. */
  running(): boolean;
}

let current: MockSlotRun | null = null;
let scanProbe: (() => boolean) | null = null;

/** Sets (or clears, with `null`) the run that `scan_status` shows. */
export function setMockTrashRun(run: MockSlotRun | null): void {
  current = run;
}

/** The Trash move run in the slot, finished or not; `null` when none. */
export function getMockTrashRun(): MockSlotRun | null {
  return current;
}

/** `true` while a mock Trash move run works. */
export function mockTrashRunning(): boolean {
  return current !== null && current.running();
}

/** The mock scan backend tells whether one of its runs is working. */
export function registerMockScanProbe(probe: (() => boolean) | null): void {
  scanProbe = probe;
}

/** `true` while a mock scan, sync or attachments run works. */
export function mockScanRunning(): boolean {
  return scanProbe !== null && scanProbe();
}
