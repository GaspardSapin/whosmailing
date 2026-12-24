// The Trash move seam (spec docs/specs/07-trash.md sections 9 and 11.1): what the UI can ask about moving mail to
// Gmail's Trash. Desktop only, like the accounts and the scan: `Backend` (spec 02 section 4) is not extended, and a
// separate object that is `null` in browser mode makes "no Trash move here" a state of the UI, not an error path.
//
// Module contract (each module exports one async factory):
//   ./trash.tauri.ts  createTauriTrashBackend(invokeFn?): Promise<TrashBackend>
//   ./trash.mock.ts   createMockTrashBackend(options?): Promise<TrashBackend | null>
//
// The webview can name an account, a `Query`, a `PathStep`, a batch id and a confirm code, nothing else: no UID, no
// mailbox, no path, no limit, no `includeStarred` (spec 07 invariant I37). Progress and stop reuse the scan seam
// (`scan_status`, `scan_cancel`): a Trash move run lives in the scan slot with `ScanKind` `trash`.
import type {
  TrashBatchView,
  TrashPlan,
  TrashPlanRequest,
  TrashApplyRequest,
  ScanStatus,
} from "@/backend/types";

/** What the UI can do with the Trash move. Every method rejects with a `BackendFailure`. */
export interface TrashBackend {
  /**
   * `trash_plan`: freezes the selected node of the current view into a draft batch. Local, no network.
   * Rejects with `scanBusy`, `trashRefused` (`details.reason`: `demoDatabase`, `noCompleteScan`, `fullScanNeeded`,
   * `planEmpty`, `planTooLarge`), `accountNotFound` or a store code.
   */
  plan(request: TrashPlanRequest): Promise<TrashPlan>;
  /** `trash_batches`: the account's batches, newest first. Local, read only. */
  batches(accountId: number): Promise<TrashBatchView[]>;
  /**
   * `trash_apply`: starts the run in the scan slot and resolves at the first status (a dry run when
   * `confirmCode` is `null`: verification only, nothing written). Progress comes from `scan_status`. Rejects with
   * `scanBusy`, `busy`, `trashRefused` (`planExpired`, `planChanged`, `confirmMismatch`, `batchNotFound`,
   * `alreadyDone`, `allMailHidden`, `trashHidden`, `moveUnsupported`, ...) or an authentication or network code.
   */
  apply(request: TrashApplyRequest): Promise<ScanStatus>;
}

/**
 * The Trash move backend of this build, or `null` when it is unavailable (browser mode). By the build constant
 * `__BACKEND__`: `tauri` gives the Tauri commands, `mock` the deterministic fake (which may also answer `null`,
 * `?trash=desktoponly`), `wasm` always `null`. The branches are dynamic imports so that the wasm build contains
 * no Tauri code.
 */
export async function createTrashBackend(): Promise<TrashBackend | null> {
  switch (__BACKEND__) {
    case "tauri":
      return (await import("./trash.tauri")).createTauriTrashBackend();
    case "mock":
      return (await import("./trash.mock")).createMockTrashBackend();
    case "wasm":
      return null;
  }
}
