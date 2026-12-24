// Desktop backend: the three Tauri commands of `app/src-tauri` (spec docs/specs/02-ui.md section 4.1).
//
//   backend_init { config }  backend_query_level { query }  backend_node_detail { query, node }
//
// A failing command rejects with the serialized `BackendError` object (`{ code, message, details }`);
// a bare string rejection (Tauri refused the arguments or the command is not allowed) becomes
// `internal`. Every rejection is rethrown as a `BackendFailure`. The database path never travels
// through here: the shell chooses it (`--db`, `WHOSMAILING_DB`), so `InitConfig` has no path field.
import { BackendFailure, toBackendError, type Backend } from "./backend";
import type { BackendInfo, InitConfig, LevelResult, NodeDetail, PathStep, Query } from "./types";

/** The shape of `invoke` from `@tauri-apps/api/core` that this module needs (injectable for tests). */
export type InvokeFn = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

function unavailable(message: string): BackendFailure {
  return new BackendFailure({ code: "backendUnavailable", message, details: null });
}

class TauriBackend implements Backend {
  readonly mode = "tauri" as const;
  private disposed = false;

  constructor(private readonly invokeFn: InvokeFn) {}

  init(config: InitConfig): Promise<BackendInfo> {
    return this.call<BackendInfo>("backend_init", { config });
  }

  queryLevel(query: Query): Promise<LevelResult> {
    return this.call<LevelResult>("backend_query_level", { query });
  }

  nodeDetail(query: Query, node: PathStep): Promise<NodeDetail> {
    return this.call<NodeDetail>("backend_node_detail", { query, node });
  }

  dispose(): void {
    this.disposed = true;
  }

  private async call<T>(command: string, args: Record<string, unknown>): Promise<T> {
    if (this.disposed) throw unavailable("the backend was disposed");
    try {
      return (await this.invokeFn(command, args)) as T;
    } catch (e) {
      throw new BackendFailure(toBackendError(e));
    }
  }
}

/**
 * Creates the Tauri backend. `invokeFn` is for tests; by default `@tauri-apps/api/core` is imported
 * here (dynamically, so that only the `tauri` build pulls it in). A failed import is
 * `backendUnavailable`.
 */
export async function createTauriBackend(invokeFn?: InvokeFn): Promise<Backend> {
  if (invokeFn) return new TauriBackend(invokeFn);
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return new TauriBackend((command, args) => invoke(command, args));
  } catch (e) {
    throw unavailable(e instanceof Error ? e.message : "the Tauri API is not available");
  }
}
