// Messages between `demo.ts` (main thread) and `worker.ts` (spec docs/specs/02-ui.md section 4.2).
// Requests carry JSON text, never objects: the engine produces text, the main thread parses it once.
import type { BackendError, InitConfig } from "../types";

export type ToWorker =
  | { id: number; op: "init"; module: WebAssembly.Module; config: InitConfig }
  | { id: number; op: "queryLevel" | "nodeDetail"; payload: string };

/** `ok` is the JSON text of the result; `err` the error to reject with. */
export type FromWorker = { id: number; ok: string } | { id: number; err: BackendError };
