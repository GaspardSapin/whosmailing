// Desktop Trash move backend: the three Tauri commands of `app/src-tauri` (spec docs/specs/07-trash.md section 11.1).
//
//   trash_plan { request }  trash_batches { accountId }  trash_apply { request }
//
// The argument keys are the camelCase names Tauri derives from the Rust parameters (`request`, `accountId`). A failing
// command rejects with the serialized `BackendError`; a bare string rejection (Tauri refused the arguments, or the
// command is not allowed by the capability) becomes `internal`. Every rejection is rethrown as a `BackendFailure`.
// The webview never sends a path, a mailbox name, a UID, a limit or an `includeStarred`: the request types have no
// field for them, and the shell rejects unknown fields.
import { BackendFailure, toBackendError } from "@/backend/backend";
import type {
  TrashApplyRequest,
  TrashBatchView,
  TrashPlan,
  TrashPlanRequest,
  ScanStatus,
} from "@/backend/types";
import type { TrashBackend } from "./index";

/** The shape of `invoke` from `@tauri-apps/api/core` that this module needs (injectable for tests). */
export type InvokeFn = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

/** The command names, in one place so a test can compare them with the Rust manifest. */
export const TRASH_MOVE_COMMANDS = {
  plan: "trash_plan",
  batches: "trash_batches",
  apply: "trash_apply",
} as const;

class TauriTrashBackend implements TrashBackend {
  constructor(private readonly invokeFn: InvokeFn) {}

  plan(request: TrashPlanRequest): Promise<TrashPlan> {
    return this.call<TrashPlan>(TRASH_MOVE_COMMANDS.plan, { request });
  }

  batches(accountId: number): Promise<TrashBatchView[]> {
    return this.call<TrashBatchView[]>(TRASH_MOVE_COMMANDS.batches, { accountId });
  }

  apply(request: TrashApplyRequest): Promise<ScanStatus> {
    return this.call<ScanStatus>(TRASH_MOVE_COMMANDS.apply, { request });
  }

  private async call<T>(command: string, args: Record<string, unknown>): Promise<T> {
    try {
      return (await this.invokeFn(command, args)) as T;
    } catch (e) {
      throw new BackendFailure(toBackendError(e));
    }
  }
}

/**
 * Creates the Tauri Trash move backend. `invokeFn` is for tests; by default `@tauri-apps/api/core` is imported here
 * (dynamically, so that only the `tauri` build pulls it in). A failed import is `backendUnavailable`.
 */
export async function createTauriTrashBackend(invokeFn?: InvokeFn): Promise<TrashBackend> {
  if (invokeFn) return new TauriTrashBackend(invokeFn);
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return new TauriTrashBackend((command, args) => invoke(command, args));
  } catch (e) {
    throw new BackendFailure({
      code: "backendUnavailable",
      message: e instanceof Error ? e.message : "the Tauri API is not available",
      details: null,
    });
  }
}
