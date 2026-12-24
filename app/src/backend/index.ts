// `createBackend`: picks the transport by the build constant `__BACKEND__` (spec section 4), set by
// the Vite mode (`web` = wasm, `tauri`, `mock`). The branches are dynamic imports so that the Tauri
// build contains no wasm and the web build no `@tauri-apps/api`.
//
// Module contract (each module exports one async factory):
//   ./demo.ts   createDemoBackend(): Promise<Backend>   (wasm in a Worker)
//   ./tauri.ts  createTauriBackend(): Promise<Backend>  (Tauri invoke)
//   ./mock.ts   createMockBackend(): Promise<Backend>   (TypeScript mock)
import type { Backend } from "./backend";

export type { Backend } from "./backend";
export { BackendFailure, ERROR_CODES, toBackendError } from "./backend";

export async function createBackend(): Promise<Backend> {
  switch (__BACKEND__) {
    case "tauri":
      return (await import("./tauri")).createTauriBackend();
    case "mock":
      return (await import("./mock")).createMockBackend();
    case "wasm":
      return (await import("./demo")).createDemoBackend();
  }
}
