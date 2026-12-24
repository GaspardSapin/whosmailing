// The Trash move store (spec docs/specs/07-trash.md section 11.2): the flow "plan, verify (a dry run), confirm, move,
// result" and the list of batches. `backend` is `null` in browser mode (the Trash move is desktop only): every action
// then does nothing but report `desktopOnly`, and the UI never offers one.
//
// The run is not polled here. A Trash move run lives in the scan slot (spec 07 D11), so the scan store polls
// `scan_status` and this store watches the snapshots it produces: the end of the verification gives the confirmation
// numbers (`TrashRunStatus.outcome`, a `TrashVerifyReport`), the end of the move gives the result (a
// `TrashSummary`). The confirm code never leaves the store except as the argument of `apply`; the webview names
// only an account, a `Query`, a `PathStep`, a batch id and that code. Failures are shown by their `error.<code>` text
// (`error.trashRefused.<reason>` for a refusal), never the English message.
import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import { toBackendError } from "@/backend/backend";
import { groupSeparator } from "@/format/number";
import { currentLanguage } from "@/locale/current";
import type { TrashBackend } from "@/backend/trash";
import type {
  BackendError,
  PathStep,
  TrashBatchView,
  TrashExclusions,
  TrashPlan,
  TrashSample,
  TrashSummary,
  TrashVerifyReport,
  Query,
  ScanStatus,
} from "@/backend/types";
import { accountsStore } from "../accounts";
import { scanStore } from "../scan";

/** Above this many messages the confirmation asks to type the count (spec 07 section 11.2 point 3). */
export const TYPED_COUNT_ABOVE = 1_000;
/** A draft older than this is expired (spec 07 D15); the header card ignores it. */
export const DRAFT_LIFETIME_SECS = 86_400;
/** Above this many days since the last sync the dialog tells the user to synchronize first. */
export const STALE_AFTER_DAYS = 7;

/** Where the flow is. `closed` means no dialog. */
export type TrashStep =
  "closed" | "planning" | "verifying" | "confirm" | "moving" | "declined" | "result" | "error";

/** Everything the confirmation dialog shows (from the verification, completed by the plan when there is one). */
export interface ConfirmModel {
  readonly accountId: number;
  readonly batchId: number;
  /** Untrusted display text of the selected node. */
  readonly label: string;
  /** What the confirmation is about: messages that were verified, and their size. */
  readonly count: number;
  readonly bytes: number;
  /** Messages looked at (the plan's count). */
  readonly checked: number;
  readonly gone: number;
  readonly protectedCount: number;
  readonly sample: readonly TrashSample[];
  /** The code of the batch: the argument of the move. */
  readonly confirmCode: string;
  /** `null` when the flow started from the batch list (no plan in hand). */
  readonly period: { readonly firstDay: number; readonly lastDay: number } | null;
  readonly exclusions: TrashExclusions | null;
  readonly staleDays: number | null;
  /** The user must type `count` to enable the button. */
  readonly needsTypedCount: boolean;
  /**
   * The desktop can show its native confirmation window on this system (`TrashPlan.nativeConfirm` or
   * `TrashBatchView.nativeConfirm`, spec 08 D5). `false`: the dialog explains and offers no move. Only an explicit
   * `true` enables it: an unknown value means disabled.
   */
  readonly nativeConfirm: boolean;
  /**
   * Messages an earlier run sent that Gmail no longer shows in All Mail (most likely in the Trash), derived from the
   * batch row of a resume; absent when there are none or it cannot be derived. They are not part of `count`.
   */
  readonly sentEarlier?: number;
}

/** The batch list of the panel. */
export interface BatchesState {
  status: "idle" | "loading" | "ready" | "error";
  list: readonly TrashBatchView[];
  error: BackendError | null;
  /** When the list was read, in milliseconds (the panel judges the age of a draft against it). */
  loadedAtMs: number;
}

/** What the store needs from the rest of the application; tests pass fakes. */
export interface TrashDeps {
  /** The clock, in milliseconds. */
  now(): number;
  /** Hands a run started in the scan slot to the scan store, which polls it. */
  followScan(status: ScanStatus): void;
  /** Stops the run in the scan slot cleanly. */
  cancelScan(): Promise<void>;
  /** Hides the finished run's panel. */
  dismissScan(): void;
  /** Calls `listener` with every snapshot of the scan store; returns the unsubscribe function. */
  watchScan(listener: (status: ScanStatus) => void): () => void;
  /** Re-reads the connected accounts (their scan summary changed). */
  refreshAccounts(): Promise<void>;
}

export interface TrashState {
  /** The desktop backend, or `null` in browser mode. */
  backend: TrashBackend | null;
  step: TrashStep;
  /** The account of the flow; `null` when closed. */
  accountId: number | null;
  /** The batch of the flow; `null` before the plan. */
  batchId: number | null;
  /** Untrusted display text of the node (known after the plan or from the batch list). */
  label: string;
  /**
   * The direction of the label's isolate: `ltr` for an address or a host (a Hebrew letter in a sender must not
   * reorder it), `auto` for a year or a user label.
   */
  labelDir: "ltr" | "auto";
  /** The plan, when the flow started from the detail panel. */
  plan: TrashPlan | null;
  /** The confirmation numbers, in the steps `confirm` and later. */
  confirm: ConfirmModel | null;
  /** How the move ended, in the steps `result` and `declined` (a declined window holds a `declined` summary). */
  summary: TrashSummary | null;
  /**
   * Items in the whole batch (`itemsTotal` of the run status of this batch, every run since the plan), kept when the
   * run ends; `null` when unknown. The summary counts the whole batch, so the untreated rest is this minus them.
   */
  batchTotal: number | null;
  /** The move stopped on request or by the engine (resumable). */
  stopped: boolean;
  /** The failure shown in the step `error`, or the one that ended a move. */
  error: BackendError | null;
  /**
   * This system cannot show the native confirmation window: learned from a plan, a batch list or the shell's refusal
   * (`unsupportedPlatform`), and kept for the session, so no later confirmation offers a move.
   */
  platformUnsupported: boolean;
  /** The batch list of the panel. */
  batches: BatchesState;
  /** The panel of batches is open. */
  panelOpen: boolean;

  /** Sets the backend once at boot (`null` = desktop only). */
  attach(backend: TrashBackend | null): void;
  /** Plans the node of the current view, then verifies it (the dialog opens at once). */
  open(accountId: number, query: Query, node: PathStep): Promise<void>;
  /** Verifies a batch of the list again (fresh numbers, then the confirmation). */
  resume(accountId: number, batch: TrashBatchView): Promise<void>;
  /** The confirmation: sends the move with the batch's code. */
  confirmMove(): Promise<void>;
  /** Moves again after a stop or a partial result, with the code already known. */
  retryMove(): Promise<void>;
  /**
   * After a declined native window: back to the confirmation, with the numbers of the last verification (nothing was
   * moved, the batch is still staged). The user decides again; no request is sent.
   */
  backToConfirm(): void;
  /** Stops the verification or the move (cleanly); the dialog stays on the outcome. */
  stop(): Promise<void>;
  /** Closes the dialog (stops a verification first, never a move). */
  close(): Promise<void>;
  /** Opens the panel of batches and reads them. */
  openPanel(accountId: number): Promise<void>;
  closePanel(): void;
  /** Reads the account's batches again. */
  refreshBatches(accountId: number): Promise<void>;
}

/** The shell's refusal of a move on a system without the verified native window (`trashRefused`). */
function isUnsupportedPlatform(error: BackendError): boolean {
  return (
    error.code === "trashRefused" &&
    error.details !== null &&
    (error.details as Record<string, unknown>)["reason"] === "unsupportedPlatform"
  );
}

function desktopOnly(): BackendError {
  return { code: "desktopOnly", message: "the Trash move is desktop only", details: null };
}

const EMPTY_BATCHES: BatchesState = { status: "idle", list: [], error: null, loadedAtMs: 0 };

/**
 * `true` when the typed text is the count: plain digits, or digits in groups of three separated by one space (plain or
 * no-break) or by the thousands separator of the current language, spaces around ignored. Then compared exactly.
 */
export function typedCountMatches(typed: string, count: number): boolean {
  const separator = groupSeparator().replace(/[.\\\]^-]/g, "\\$&");
  const spaces = " \u00a0\u202f";
  const grouped = new RegExp(`^\\d{1,3}([${spaces}${separator}]\\d{3})+$`);
  const text = typed.trim();
  if (!/^\d+$/.test(text) && !grouped.test(text)) return false;
  return Number(text.replace(/\D/g, "")) === count;
}

/** The newest draft that has not expired, or `null`: what the header card shows as staged. */
export function stagedDraft(
  batches: readonly TrashBatchView[],
  nowMs: number,
): TrashBatchView | null {
  const nowSecs = Math.floor(nowMs / 1_000);
  const drafts = batches.filter(
    (b) => b.state === "draft" && b.createdAt + DRAFT_LIFETIME_SECS > nowSecs,
  );
  return drafts.reduce<TrashBatchView | null>(
    (best, b) => (best === null || b.id > best.id ? b : best),
    null,
  );
}

/** The default wiring: the scan store carries the run. */
export function defaultTrashDeps(): TrashDeps {
  return {
    now: () => Date.now(),
    followScan: (status) => scanStore.getState().follow(status),
    cancelScan: () => scanStore.getState().cancel(),
    dismissScan: () => scanStore.getState().dismiss(),
    watchScan: (listener) => scanStore.subscribe((s) => listener(s.status)),
    refreshAccounts: () => accountsStore.getState().refresh(),
  };
}

interface Context {
  readonly accountId: number;
  readonly batchId: number;
  readonly label: string;
  readonly plan: TrashPlan | null;
  /** What the plan or the batch view said about the native window (only an explicit `true` counts). */
  readonly nativeConfirm: boolean;
  /** The batch row of a resume (counts of the earlier runs); `null` for a fresh plan. */
  readonly batch: TrashBatchView | null;
}

/**
 * Messages of a resumed batch that an earlier run sent and that Gmail no longer shows in All Mail: the batch count
 * minus what is recorded moved, gone or protected, minus what this verification still checks. The engine leaves them
 * out of the report (it writes nothing in a dry run). `undefined` when it cannot be derived (a fresh plan, a field
 * that is not a safe integer) or is zero.
 */
function sentEarlierOf(batch: TrashBatchView | null, checked: number): number | undefined {
  if (batch === null) return undefined;
  // Forged or incoherent numbers (negative, fractional, huge) derive nothing: the dialog keeps today's text.
  const parts = [batch.count, batch.moved, batch.gone, batch.protected, checked];
  if (!parts.every((v) => Number.isSafeInteger(v) && v >= 0)) return undefined;
  const n = batch.count - batch.moved - batch.gone - batch.protected - checked;
  return n > 0 && n <= batch.count ? n : undefined;
}

function confirmFrom(
  ctx: Context,
  report: TrashVerifyReport,
  platformUnsupported: boolean,
): ConfirmModel {
  const plan = ctx.plan;
  return {
    accountId: ctx.accountId,
    batchId: ctx.batchId,
    label: ctx.label,
    count: report.verified,
    bytes: report.verifiedBytes,
    checked: report.checked,
    gone: report.gone,
    protectedCount: report.protected,
    sample: report.sample,
    confirmCode: report.confirmCode,
    period: plan === null ? null : { firstDay: plan.firstDay, lastDay: plan.lastDay },
    exclusions: plan === null ? null : plan.exclusions,
    staleDays: plan === null ? null : plan.staleDays,
    needsTypedCount: report.verified > TYPED_COUNT_ABOVE || plan?.needsTypedCount === true,
    nativeConfirm: ctx.nativeConfirm && !platformUnsupported,
    sentEarlier: sentEarlierOf(ctx.batch, report.checked),
  };
}

export function createTrashStore(deps: TrashDeps): StoreApi<TrashState> {
  /** Bumped by everything that invalidates the answers in flight (a close, a new flow). */
  let epoch = 0;
  /**
   * `true` from the moment a run of this flow was handed to the scan store until its end. A snapshot that is not of
   * this run (the finished run of an earlier flow, still in the scan store) is ignored.
   */
  let armed = false;
  /** What the plan or the batch view of the current flow said about the native window; unknown is `false`. */
  let flowNative = false;
  /** The batch row of the current flow when it is a resume. */
  let flowBatch: TrashBatchView | null = null;

  const store = createStore<TrashState>()((set, get) => {
    const fail = (error: BackendError): void => set({ step: "error", error });

    const context = (): Context | null => {
      const { accountId, batchId, label, plan } = get();
      if (accountId === null || batchId === null) return null;
      return { accountId, batchId, label, plan, nativeConfirm: flowNative, batch: flowBatch };
    };

    /** Step 1 of the dialog: the dry run. */
    const verify = async (mine: number, ctx: Context): Promise<void> => {
      const { backend } = get();
      if (backend === null) return;
      set({
        step: "verifying",
        confirm: null,
        summary: null,
        batchTotal: null,
        stopped: false,
        error: null,
      });
      armed = false;
      deps.dismissScan();
      let status: ScanStatus;
      try {
        status = await backend.apply({
          accountId: ctx.accountId,
          batchId: ctx.batchId,
          confirmCode: null,
          language: currentLanguage(),
        });
      } catch (e) {
        if (mine === epoch) fail(toBackendError(e));
        return;
      }
      if (mine !== epoch) return;
      armed = true;
      deps.followScan(status);
    };

    /** The step the end of a run leads to. */
    const settle = (status: ScanStatus): void => {
      const { step, batchId } = get();
      const run = status.trash;
      if (!armed || run === null || run.batchId !== batchId) return;
      const terminal =
        status.phase === "done" || status.phase === "stopped" || status.phase === "failed";
      if (!terminal) return;
      armed = false;
      const ctx = context();
      if (step === "verifying" && run.dryRun) {
        if (status.phase === "failed") {
          fail(status.error ?? { code: "internal", message: "no error", details: null });
        } else if (
          status.phase === "stopped" ||
          run.outcome === null ||
          !("checked" in run.outcome)
        ) {
          set({ step: "closed", confirm: null });
          deps.dismissScan();
        } else if (ctx !== null) {
          set({
            step: "confirm",
            confirm: confirmFrom(ctx, run.outcome, get().platformUnsupported),
          });
          deps.dismissScan();
        }
        return;
      }
      if (step === "moving" && !run.dryRun) {
        const outcome = run.outcome;
        const summary = outcome !== null && "state" in outcome ? outcome : null;
        if (summary?.state === "declined" && status.phase !== "failed") {
          // The user answered "Annuler" in the native window: nothing was written. Not a result, not an error.
          set({ step: "declined", summary, stopped: false, error: null });
          const { accountId } = get();
          if (accountId !== null) void get().refreshBatches(accountId);
          return;
        }
        if (status.phase === "failed") {
          set({ step: "error", error: status.error, summary, batchTotal: run.itemsTotal });
        } else {
          set({
            step: "result",
            summary,
            batchTotal: run.itemsTotal,
            stopped: status.phase === "stopped",
            error: null,
          });
        }
        void deps.refreshAccounts();
        const { accountId } = get();
        if (accountId !== null) void get().refreshBatches(accountId);
      }
    };

    deps.watchScan((status) => {
      if (status.kind === "trash") settle(status);
    });

    return {
      backend: null,
      step: "closed",
      accountId: null,
      batchId: null,
      label: "",
      labelDir: "ltr",
      plan: null,
      confirm: null,
      summary: null,
      batchTotal: null,
      stopped: false,
      error: null,
      platformUnsupported: false,
      batches: EMPTY_BATCHES,
      panelOpen: false,

      attach: (backend) => set({ backend }),

      open: async (accountId, query, node) => {
        const { backend, step } = get();
        if (backend === null) {
          fail(desktopOnly());
          return;
        }
        if (step !== "closed") return;
        epoch += 1;
        const mine = epoch;
        set({
          step: "planning",
          accountId,
          batchId: null,
          label: "",
          labelDir: node.axis === "year" || node.axis === "label" ? "auto" : "ltr",
          plan: null,
          confirm: null,
          summary: null,
          batchTotal: null,
          stopped: false,
          error: null,
          panelOpen: false,
        });
        let plan: TrashPlan;
        try {
          plan = await backend.plan({ accountId, query, node });
        } catch (e) {
          if (mine === epoch) fail(toBackendError(e));
          return;
        }
        if (mine !== epoch) return;
        flowNative = plan.nativeConfirm === true;
        flowBatch = null;
        set({
          batchId: plan.batchId,
          label: plan.label,
          plan,
          ...(flowNative ? {} : { platformUnsupported: true }),
        });
        void get().refreshBatches(accountId);
        await verify(mine, {
          accountId,
          batchId: plan.batchId,
          label: plan.label,
          plan,
          nativeConfirm: flowNative,
          batch: null,
        });
      },

      resume: async (accountId, batch) => {
        const { backend, step } = get();
        if (backend === null || step !== "closed") return;
        epoch += 1;
        const mine = epoch;
        flowNative = batch.nativeConfirm === true;
        flowBatch = batch;
        if (!flowNative) set({ platformUnsupported: true });
        set({
          accountId,
          batchId: batch.id,
          label: batch.label,
          labelDir: "ltr",
          plan: null,
          panelOpen: false,
        });
        await verify(mine, {
          accountId,
          batchId: batch.id,
          label: batch.label,
          plan: null,
          nativeConfirm: flowNative,
          batch,
        });
      },

      confirmMove: async () => {
        const { backend, step, confirm } = get();
        if (backend === null || step !== "confirm" || confirm === null) return;
        // The button is disabled there; the store does not send a code either (spec 08 D5).
        if (!confirm.nativeConfirm) return;
        const mine = epoch;
        set({ step: "moving", summary: null, batchTotal: null, stopped: false, error: null });
        armed = false;
        deps.dismissScan();
        let status: ScanStatus;
        try {
          status = await backend.apply({
            accountId: confirm.accountId,
            batchId: confirm.batchId,
            confirmCode: confirm.confirmCode,
            language: currentLanguage(),
          });
        } catch (e) {
          if (mine !== epoch) return;
          const error = toBackendError(e);
          if (isUnsupportedPlatform(error)) {
            // The shell says the native window does not exist here: remember it, and offer no retry (it can only be
            // refused again).
            set({ step: "error", error, confirm: null, platformUnsupported: true });
          } else {
            fail(error);
          }
          return;
        }
        if (mine !== epoch) return;
        armed = true;
        deps.followScan(status);
      },

      retryMove: async () => {
        const { step, confirm } = get();
        if (step !== "result" && step !== "error") return;
        if (confirm === null) return;
        set({ step: "confirm" });
        await get().confirmMove();
      },

      backToConfirm: () => {
        const { step, confirm } = get();
        if (step !== "declined" || confirm === null) return;
        set({ step: "confirm", summary: null, batchTotal: null, stopped: false, error: null });
      },

      stop: async () => {
        const { step } = get();
        if (step !== "verifying" && step !== "moving") return;
        await deps.cancelScan();
      },

      close: async () => {
        const { step } = get();
        if (step === "closed") return;
        if (step === "moving") return; // a move is stopped with Stop, never dismissed
        epoch += 1;
        armed = false;
        if (step === "verifying") await deps.cancelScan();
        const { accountId } = get();
        set({
          step: "closed",
          confirm: null,
          summary: null,
          batchTotal: null,
          stopped: false,
          error: null,
          plan: null,
          batchId: null,
          label: "",
        });
        deps.dismissScan();
        if (accountId !== null) void get().refreshBatches(accountId);
      },

      openPanel: async (accountId) => {
        set({ panelOpen: true });
        await get().refreshBatches(accountId);
      },

      closePanel: () => set({ panelOpen: false }),

      refreshBatches: async (accountId) => {
        const { backend } = get();
        if (backend === null) return;
        set({ batches: { ...get().batches, status: "loading", error: null } });
        try {
          const list = await backend.batches(accountId);
          set({
            batches: { status: "ready", list, error: null, loadedAtMs: deps.now() },
            // Any row that is not an explicit `true` says this system has no native window.
            ...(list.some((b) => b.nativeConfirm !== true) ? { platformUnsupported: true } : {}),
          });
        } catch (e) {
          set({
            batches: {
              status: "error",
              list: [],
              error: toBackendError(e),
              loadedAtMs: deps.now(),
            },
          });
        }
      },
    };
  });
  return store;
}

export const trashStore = createTrashStore(defaultTrashDeps());

export function useTrash<T>(selector: (s: TrashState) => T): T {
  return useStore(trashStore, selector);
}
