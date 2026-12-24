// The backend store (spec 02-ui section 8.1): boot status, `BackendInfo`, and a memoized `init()`
// (StrictMode runs effects twice; the worker and the load must happen once).
import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import { toBackendError, type Backend } from "@/backend/backend";
import type { BackendError, BackendInfo, InitConfig } from "@/backend/types";
import { createLatestWins, SUPERSEDED } from "../flow/scheduler";

export type BackendStatus = "idle" | "loading" | "ready" | "error";

export interface BackendState {
  status: BackendStatus;
  info: BackendInfo | null;
  error: BackendError | null;
  backend: Backend | null;
  /**
   * Counts the data refreshes (`reload`). The data loop queries the level again when it changes, even when the
   * query is identical: the rows grew, the keys and the generation did not change.
   */
  revision: number;
  /**
   * Counts the requests to read the detail of the selected node again (`refreshDetail`): the data loop re-asks the
   * detail only, never the level, so the treemap does not move (the attachments pass, spec 06 section 12.2).
   */
  detailRevision: number;
  /** Loads the data once; further calls return the same promise until `retry`. */
  init(backend: Backend, config: InitConfig): Promise<void>;
  /** Reloads after a failure (boot error screen). */
  retry(): Promise<void>;
  /**
   * Loads the data again while the screen stays up (no `loading` status, no flash): used by the scan to follow a
   * model that grows (`{ source: "account" }`). Latest wins: a reload superseded by a newer one resolves `false`
   * and changes nothing. Resolves `true` when `info` and `revision` were updated; rejects with the backend's error
   * (the caller decides whether it is a toast), leaving the previous data in place.
   */
  reload(config: InitConfig): Promise<boolean>;
  /** Asks the data loop for the detail of the selected node again, keeping the level as it is. */
  refreshDetail(): void;
  /** Turns a runtime failure of a query into the boot error screen. */
  fail(error: BackendError): void;
}

export function createBackendStore(): StoreApi<BackendState> {
  let pending: Promise<void> | null = null;
  let config: InitConfig | null = null;
  const reloads = createLatestWins<BackendInfo>();

  return createStore<BackendState>()((set, get) => {
    const load = (backend: Backend, cfg: InitConfig): Promise<void> => {
      set({ status: "loading", error: null, backend });
      return backend.init(cfg).then(
        (info) => set({ status: "ready", info, error: null }),
        (e: unknown) => set({ status: "error", error: toBackendError(e) }),
      );
    };
    return {
      status: "idle",
      info: null,
      error: null,
      backend: null,
      revision: 0,
      detailRevision: 0,
      refreshDetail: () => set({ detailRevision: get().detailRevision + 1 }),
      init: (backend, cfg) => {
        config = cfg;
        pending ??= load(backend, cfg);
        return pending;
      },
      retry: () => {
        const { backend } = get();
        if (backend === null || config === null) return Promise.resolve();
        pending = load(backend, config);
        return pending;
      },
      reload: async (next) => {
        const { backend } = get();
        if (backend === null) return false;
        const info = await reloads.submit(() => backend.init(next));
        if (info === SUPERSEDED) return false;
        config = next; // a later `retry` reloads what is on screen, not the first source
        set({ info, revision: get().revision + 1 });
        return true;
      },
      fail: (error) => set({ status: "error", error }),
    };
  });
}

export const backendStore = createBackendStore();

export function useBackend<T>(selector: (s: BackendState) => T): T {
  return useStore(backendStore, selector);
}

/** Codes that show the boot error screen with a Retry button (spec 5.1). */
export const BOOT_ERROR_CODES: readonly string[] = [
  "sqlite",
  "io",
  "outOfMemory",
  "timeout",
  "schemaTooNew",
  "corrupt",
  "invalidInput",
  "notFound",
  "store",
  "busy",
  "backendUnavailable",
];

export function isBootError(code: string): boolean {
  return BOOT_ERROR_CODES.includes(code);
}
