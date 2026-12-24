// The scan seam (spec docs/specs/04-scan.md section 11.1): what the UI can ask about the scan of a Gmail account.
// Desktop only, like the accounts seam: `Backend` (spec 02 section 4) is not extended, and a separate object that
// is `null` in browser mode makes "no scan here" a state of the UI, not an error path.
//
// Module contract (each module exports one async factory):
//   ./scan.tauri.ts  createTauriScanBackend(invokeFn?): Promise<ScanBackend>
//   ./scan.mock.ts   createMockScanBackend(options?): Promise<ScanBackend | null>
//
// Nothing here carries a token, a path, a mailbox name or a server string: the webview only sees an account id and
// numbers (spec 04 invariants I9, I12).
import type { ScanRunRequest, ScanStatus } from "@/backend/types";

/** What the UI can do with the scan. Every method rejects with a `BackendFailure`. */
export interface ScanBackend {
  /**
   * Starts a run for one account (`scan_start`): `run` is `auto` (a scan, or a sync when the scan is complete; the
   * default) or `attachments` (spec 06, the opt-in attachments pass). Resolves at phase `scanning` (the start
   * sequence is done) or rejects with `scanBusy`, `scanRefused` (`details.reason`), `busy` or an authentication or
   * network code.
   */
  start(accountId: number, run?: ScanRunRequest): Promise<ScanStatus>;
  /** A snapshot of the scan (`idle` when there is none). The UI polls it every 500 ms. */
  status(): Promise<ScanStatus>;
  /** Asks the scan to stop cleanly (progress is saved) and returns the snapshot. */
  cancel(): Promise<ScanStatus>;
}

/**
 * The scan backend of this build, or `null` when scanning is unavailable (browser mode). By the build constant
 * `__BACKEND__`: `tauri` gives the Tauri commands, `mock` the deterministic fake, `wasm` always `null`. The
 * branches are dynamic imports so that the wasm build contains no Tauri code.
 */
export async function createScanBackend(): Promise<ScanBackend | null> {
  switch (__BACKEND__) {
    case "tauri":
      return (await import("./scan.tauri")).createTauriScanBackend();
    case "mock":
      return (await import("./scan.mock")).createMockScanBackend();
    case "wasm":
      return null;
  }
}
