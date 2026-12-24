// Desktop scan backend: the three Tauri commands of `app/src-tauri` (spec docs/specs/04-scan.md section 10).
//
//   scan_start { request }  scan_status  scan_cancel
//
// The argument key is the camelCase name Tauri derives from the Rust parameter (`request`). A failing command
// rejects with the serialized `BackendError` (`{ code, message, details }`); a bare string rejection (Tauri refused
// the arguments, or the command is not allowed by the capability) becomes `internal`. Every rejection is rethrown as
// a `BackendFailure`. The webview never sends a path, a mailbox name or an option: only the account id and a closed run kind (`auto` or `attachments`).
import { BackendFailure, toBackendError } from "@/backend/backend";
import type { ScanRequest, ScanRunRequest, ScanStatus } from "@/backend/types";
import type { ScanBackend } from "./index";

/** The shape of `invoke` from `@tauri-apps/api/core` that this module needs (injectable for tests). */
export type InvokeFn = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

/** The command names, in one place so a test can compare them with the Rust manifest. */
export const SCAN_COMMANDS = {
  start: "scan_start",
  status: "scan_status",
  cancel: "scan_cancel",
} as const;

class TauriScanBackend implements ScanBackend {
  constructor(private readonly invokeFn: InvokeFn) {}

  start(accountId: number, run: ScanRunRequest = "auto"): Promise<ScanStatus> {
    const request: ScanRequest = { accountId, run };
    return this.call(SCAN_COMMANDS.start, { request });
  }

  status(): Promise<ScanStatus> {
    return this.call(SCAN_COMMANDS.status);
  }

  cancel(): Promise<ScanStatus> {
    return this.call(SCAN_COMMANDS.cancel);
  }

  private async call(command: string, args?: Record<string, unknown>): Promise<ScanStatus> {
    try {
      return (await this.invokeFn(command, args)) as ScanStatus;
    } catch (e) {
      throw new BackendFailure(toBackendError(e));
    }
  }
}

/**
 * Creates the Tauri scan backend. `invokeFn` is for tests; by default `@tauri-apps/api/core` is imported here
 * (dynamically, so that only the `tauri` build pulls it in). A failed import is `backendUnavailable`.
 */
export async function createTauriScanBackend(invokeFn?: InvokeFn): Promise<ScanBackend> {
  if (invokeFn) return new TauriScanBackend(invokeFn);
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return new TauriScanBackend((command, args) => invoke(command, args));
  } catch (e) {
    throw new BackendFailure({
      code: "backendUnavailable",
      message: e instanceof Error ? e.message : "the Tauri API is not available",
      details: null,
    });
  }
}
