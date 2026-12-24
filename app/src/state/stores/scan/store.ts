// The scan store (spec docs/specs/04-scan.md section 11): the one scan of the process, polled while it runs, and
// the live refresh of the treemap. `backend` is `null` in browser mode (the scan is desktop only): every action then
// does nothing but report `desktopOnly`, and the UI never offers one.
//
// Polling, not events (spec 04 D8): `scan_status` is asked every `POLL_INTERVAL_MS` until a terminal phase. Polls
// never overlap (each one schedules the next when it answers) and a stale answer (after a cancel, a dismissal or a
// new start) is dropped by an epoch counter. While the scan runs the data is reloaded through
// `backend_init({source: "account"})` when `revision` has changed (it moves at every commit of the engine, flag-only
// syncs included; `messagesDone` does not, spec 05 D16) and at least `REFRESH_INTERVAL_MS` passed since the last
// reload; the reload itself is latest-wins (`backendStore.reload`), so it never runs twice at once. A
// terminal phase makes one last reload. A run of kind `attachments` (spec 06 section 12.2 point 3) never reloads
// the treemap, whose geometry cannot change: its `revision` changes (at most every `REFRESH_INTERVAL_MS`) refresh
// the node detail only. Failures of calls become a `BackendError`; the UI shows the `error.<code>`
// text, never the English `message`.
import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { ScanBackend } from "@/backend/scan";
import { toBackendError } from "@/backend/backend";
import type {
  BackendError,
  InitConfig,
  ScanPhase,
  ScanRunRequest,
  ScanStatus,
} from "@/backend/types";
import { accountsStore } from "../accounts";
import { backendStore } from "../backend";
import { toastStore } from "../toasts";
import { viewStore } from "../view";

/** Milliseconds between two `scan_status` calls (spec 04 section 10). */
export const POLL_INTERVAL_MS = 500;
/** Consecutive failed polls after which the UI says the engine cannot be reached (a single one is transient). */
export const LOST_AFTER_FAILURES = 3;
/** Consecutive failed polls after which the cadence slows down to `SLOW_POLL_INTERVAL_MS`. */
export const BACKOFF_AFTER_FAILURES = 6;
export const SLOW_POLL_INTERVAL_MS = 2_000;
/** The treemap is refreshed at most this often during a scan (spec 04 section 11.1 point 3). */
export const REFRESH_INTERVAL_MS = 2_000;

/** The wire source that serves the scanned data (spec 04 D14). */
const ACCOUNT_SOURCE: InitConfig = { source: "account", demoCount: null, demoSeed: null };

/** The state of no scan. */
export const IDLE_SCAN: ScanStatus = {
  phase: "idle",
  kind: "scan",
  accountId: null,
  elapsedSecs: 0,
  messagesTotal: null,
  messagesDone: 0,
  percent: 0,
  chunksTotal: 0,
  chunksDone: 0,
  chunksFailed: 0,
  bytesDownloaded: 0,
  bytesToday: 0,
  dailyLimitBytes: 0,
  messagesPerSec: 0,
  etaSecs: null,
  connectionsActive: 0,
  connectionsTarget: 0,
  throttledForSecs: null,
  resumed: false,
  restarted: false,
  skippedMessages: 0,
  droppedLabels: 0,
  stopReason: null,
  error: null,
  revision: 0,
  sync: null,
  attachments: null,
  trash: null,
};

const RUNNING: readonly ScanPhase[] = ["connecting", "planning", "scanning", "finishing"];
const TERMINAL: readonly ScanPhase[] = ["done", "stopped", "failed"];

/** `true` while the scan still works (it can be stopped). */
export function isRunningScan(phase: ScanPhase): boolean {
  return RUNNING.includes(phase);
}

/** `true` once the scan is over: `done`, `stopped` or `failed`. */
export function isTerminalScan(phase: ScanPhase): boolean {
  return TERMINAL.includes(phase);
}

/** `true` for the verification of the Trash move (spec 07 section 8.3): it reads Gmail and writes nothing. */
function isDryRun(status: ScanStatus): boolean {
  return status.kind === "trash" && status.trash?.dryRun === true;
}

/** What the store needs from the rest of the application; tests pass fakes. */
export interface ScanDeps {
  /** A monotonic clock in milliseconds. */
  now(): number;
  /** Reloads the scanned data in place (the treemap follows). Rejects with the backend's error. */
  refreshData(): Promise<void>;
  /** Asks the data loop for the detail of the selected node again; the treemap stays as it is. */
  refreshDetail(): void;
  /** Switches the screen to the data of one account (`init({source:"account"})`, then its `sources`). */
  showAccount(accountId: number): Promise<void>;
  /** Re-reads the connected accounts, whose `scan` summary changed. */
  refreshAccounts(): Promise<void>;
  /** Reports an error that has no place in the panel. */
  toast(error: BackendError): void;
}

export interface ScanState {
  /** The desktop scan backend, or `null` in browser mode. */
  backend: ScanBackend | null;
  /** The last snapshot; `idle` when no scan is shown. */
  status: ScanStatus;
  /** `scan_start` is in flight (the engine connects and plans inside that call). */
  starting: boolean;
  /** The account being started, while `starting`. */
  startingAccountId: number | null;
  /** The run being started, while `starting` (the panel words the wait by it). */
  startingRun: ScanRunRequest;
  /** Consecutive `scan_status` calls that failed; `0` once one answers. The panel notes a lost engine from 3. */
  pollFailures: number;
  /** A `scanRefused` error: the dialog with the reason. */
  refusal: BackendError | null;

  /** Sets the backend once at boot (`null` = desktop only). */
  attach(backend: ScanBackend | null): void;
  /**
   * Follows a run that another module started in the scan slot (the Trash move, spec 07 D11): polls `scan_status`
   * from this first snapshot, without switching the screen to an account.
   */
  follow(status: ScanStatus): void;
  /** Adopts a scan that already runs in this process (the page was reloaded): polls it, shows the account. */
  adopt(): Promise<void>;
  /**
   * Starts (or resumes: the engine resumes by itself) the run of an account: `auto` is a scan or a sync, `attachments`
   * the opt-in attachments pass.
   */
  start(accountId: number, run?: ScanRunRequest): Promise<void>;
  /** Stops the running scan cleanly; the progress is saved. */
  cancel(): Promise<void>;
  /** Hides the panel of a finished scan. */
  dismiss(): void;
  /** Closes the refusal dialog. */
  dismissRefusal(): void;
  /** Shows the saved results of an account (the "view results" button). */
  viewResults(accountId: number): Promise<void>;
}

function desktopOnly(): BackendError {
  return { code: "desktopOnly", message: "the scan is desktop only", details: null };
}

function failedStatus(
  accountId: number | null,
  error: BackendError,
  run: ScanRunRequest,
): ScanStatus {
  const kind = run === "attachments" ? "attachments" : "scan";
  return { ...IDLE_SCAN, phase: "failed", kind, accountId, error };
}

/** The default wiring: the application's stores. */
export function defaultScanDeps(): ScanDeps {
  const refreshData = async (): Promise<void> => {
    await backendStore.getState().reload(ACCOUNT_SOURCE);
  };
  return {
    now: () => performance.now(),
    refreshData,
    refreshDetail: () => backendStore.getState().refreshDetail(),
    showAccount: async (accountId) => {
      // Another source: the old path and the old selection mean nothing in the new data.
      viewStore.getState().goTo(0);
      await refreshData();
      const email = accountsStore.getState().connected.find((a) => a.id === accountId)?.email;
      const info = backendStore.getState().info;
      const account = info?.accounts.find((a) => a.email === email);
      viewStore.getState().setSources(account === undefined ? null : [...account.sources]);
    },
    refreshAccounts: () => accountsStore.getState().refresh(),
    toast: (error) => toastStore.getState().push(error),
  };
}

export function createScanStore(deps: ScanDeps = defaultScanDeps()): StoreApi<ScanState> {
  let timer: ReturnType<typeof setTimeout> | null = null;
  /** Bumped by everything that invalidates the polls and answers in flight. */
  let epoch = 0;
  let lastRefreshAt = Number.NEGATIVE_INFINITY;
  let lastRefreshedRevision = -1;

  return createStore<ScanState>()((set, get) => {
    const stopPolling = (): number => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      epoch += 1;
      return epoch;
    };

    /** A reload failure is a toast, once per run of failures: the next poll would only repeat it. */
    let refreshFailing = false;
    const refresh = async (): Promise<void> => {
      lastRefreshAt = deps.now();
      lastRefreshedRevision = get().status.revision;
      if (isDryRun(get().status)) return; // a verification changes nothing on screen
      if (get().status.kind === "attachments") {
        // The treemap's geometry cannot change in a pass: only the detail of the selected node does.
        deps.refreshDetail();
        return;
      }
      try {
        await deps.refreshData();
        refreshFailing = false;
      } catch (e) {
        if (!refreshFailing) deps.toast(toBackendError(e));
        refreshFailing = true;
      }
    };

    const schedule = (backend: ScanBackend, mine: number): void => {
      const slow = get().pollFailures >= BACKOFF_AFTER_FAILURES;
      timer = setTimeout(
        () => void poll(backend, mine),
        slow ? SLOW_POLL_INTERVAL_MS : POLL_INTERVAL_MS,
      );
    };

    /** Takes a snapshot from the engine: shows it, refreshes the treemap when due, polls on while it runs. */
    const apply = (backend: ScanBackend, mine: number, status: ScanStatus): void => {
      if (status.phase === "idle") {
        // The engine has no scan any more: nothing to follow.
        set({ status: IDLE_SCAN });
        return;
      }
      set({ status });
      if (isRunningScan(status.phase)) {
        const moved = status.revision !== lastRefreshedRevision;
        if (moved && deps.now() - lastRefreshAt >= REFRESH_INTERVAL_MS) void refresh();
        schedule(backend, mine);
        return;
      }
      // Terminal: one last reload, and the cards learn the new summary (a dry run changed nothing).
      if (isDryRun(status)) return;
      void refresh();
      void deps.refreshAccounts();
    };

    const poll = async (backend: ScanBackend, mine: number): Promise<void> => {
      timer = null;
      let status: ScanStatus;
      try {
        status = await backend.status();
      } catch {
        // A failed poll is transient: the scan lives in the engine. Keep the last known status (so Stop stays
        // reachable) and keep polling; the panel notes the loss once the failures persist.
        if (mine !== epoch) return;
        set({ pollFailures: get().pollFailures + 1 });
        schedule(backend, mine);
        return;
      }
      if (mine !== epoch) return;
      if (get().pollFailures !== 0) set({ pollFailures: 0 });
      apply(backend, mine, status);
    };

    const beginFollowing = (backend: ScanBackend, status: ScanStatus): void => {
      const mine = stopPolling();
      set({ pollFailures: 0 });
      lastRefreshAt = deps.now();
      lastRefreshedRevision = -1;
      refreshFailing = false;
      apply(backend, mine, status);
    };

    const show = async (accountId: number): Promise<void> => {
      try {
        await deps.showAccount(accountId);
      } catch (e) {
        deps.toast(toBackendError(e));
      }
    };

    return {
      backend: null,
      status: IDLE_SCAN,
      starting: false,
      startingAccountId: null,
      startingRun: "auto",
      pollFailures: 0,
      refusal: null,

      attach: (backend) => set({ backend }),

      follow: (status) => {
        const { backend } = get();
        if (backend === null) return;
        beginFollowing(backend, status);
      },

      adopt: async () => {
        const { backend } = get();
        if (backend === null) return;
        const mine = stopPolling();
        let status: ScanStatus;
        try {
          status = await backend.status();
        } catch (e) {
          deps.toast(toBackendError(e));
          return;
        }
        // A finished scan of an earlier moment is not news; only a running one is adopted.
        if (mine !== epoch || !isRunningScan(status.phase)) return;
        beginFollowing(backend, status);
        if (status.accountId !== null) await show(status.accountId);
      },

      start: async (accountId, run = "auto") => {
        const { backend, starting, status } = get();
        if (backend === null) {
          deps.toast(desktopOnly());
          return;
        }
        if (starting || isRunningScan(status.phase)) return;
        const mine = stopPolling();
        set({
          starting: true,
          startingAccountId: accountId,
          startingRun: run,
          status: { ...IDLE_SCAN, accountId },
          refusal: null,
        });
        let started: ScanStatus;
        try {
          started = await backend.start(accountId, run);
        } catch (e) {
          if (mine !== epoch) return;
          const error = toBackendError(e);
          set({ starting: false, startingAccountId: null, status: IDLE_SCAN });
          if (error.code === "scanRefused") {
            set({ refusal: error });
          } else if (error.code === "scanBusy" || error.code === "busy") {
            deps.toast(error);
          } else {
            // Authentication, network, store: shown in the panel, with the retry button.
            set({ status: failedStatus(accountId, error, run) });
          }
          return;
        }
        if (mine !== epoch) return;
        set({ starting: false, startingAccountId: null });
        beginFollowing(backend, started);
        await show(accountId);
      },

      cancel: async () => {
        const { backend, status } = get();
        if (backend === null || !isRunningScan(status.phase)) return;
        const mine = stopPolling();
        try {
          const snapshot = await backend.cancel();
          if (mine === epoch) apply(backend, mine, snapshot);
        } catch (e) {
          if (mine !== epoch) return;
          deps.toast(toBackendError(e));
          // The scan may still run: take the polling up again.
          schedule(backend, mine);
        }
      },

      dismiss: () => {
        const { status } = get();
        if (isRunningScan(status.phase)) return;
        stopPolling();
        set({ status: IDLE_SCAN });
      },

      dismissRefusal: () => set({ refusal: null }),

      viewResults: async (accountId) => {
        await show(accountId);
      },
    };
  });
}

export const scanStore = createScanStore();

export function useScan<T>(selector: (s: ScanState) => T): T {
  return useStore(scanStore, selector);
}
