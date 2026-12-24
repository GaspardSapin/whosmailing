// QA step 7, round 2: the native confirmation window seen from the page (spec docs/specs/07-trash.md D20, I44 and
// sections 11.2, 11.3, 11.5): the awaiting and declined states, no success and no error shown after a refusal, the new
// wording, and an adversarial order of events. Written from the spec and the public store and component API.
import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StoreApi } from "zustand/vanilla";
import type { TrashBackend } from "@/backend/trash";
import type { PathStep, Query, ScanStatus } from "@/backend/types";
import { TrashMoveDialog } from "@/components/Trash/TrashMoveDialog";
import { ScanTrashMove } from "@/components/Scan/ScanTrashMove";
import { t } from "@/locale";
import {
  createTrashStore,
  trashStore,
  type TrashDeps,
  type TrashState,
} from "@/state/stores/trash";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import {
  CODE,
  makeBatch,
  makePlan,
  makeReport,
  makeSummary,
  nb,
  trashStatus,
} from "@/test/trashFixtures";

const QUERY: Query = {
  surface: "size",
  box: "all",
  read: "all",
  sources: [],
  groupBy: ["domain", "message"],
  path: [],
  search: null,
  limit: 200,
  sort: "surface",
  descending: true,
  generation: 3,
};
const NODE: PathStep = { axis: "domain", key: 12 };

interface Rig {
  store: StoreApi<TrashState>;
  apply: ReturnType<typeof vi.fn>;
  refreshAccounts: ReturnType<typeof vi.fn>;
  push(s: ScanStatus): void;
}

function rig(): Rig {
  let listener: ((s: ScanStatus) => void) | null = null;
  const apply = vi.fn().mockResolvedValue(trashStatus("scanning"));
  const refreshAccounts = vi.fn().mockResolvedValue(undefined);
  const backend = {
    plan: vi.fn().mockResolvedValue(makePlan()),
    apply,
    batches: vi.fn().mockResolvedValue([makeBatch()]),
  };
  const deps: TrashDeps = {
    now: () => 1_800_000_000_000,
    followScan: vi.fn(),
    cancelScan: vi.fn().mockResolvedValue(undefined),
    dismissScan: vi.fn(),
    watchScan: (l) => {
      listener = l;
      return () => {
        listener = null;
      };
    },
    refreshAccounts,
  };
  const store = createTrashStore(deps);
  store.getState().attach(backend as unknown as TrashBackend);
  return { store, apply, refreshAccounts, push: (s) => listener?.(s) };
}

const declined = (over: Partial<ScanStatus> = {}): ScanStatus =>
  trashStatus(
    "stopped",
    { dryRun: false, stage: "moving" },
    { stopReason: "cancelled", ...over },
    makeSummary({
      state: "declined",
      moved: 0,
      movedBytes: 0,
      gone: 0,
      protected: 0,
      movedAt: null,
    }),
  );

const codes = (r: Rig): (string | null)[] =>
  r.apply.mock.calls.map((c) => (c[0] as { confirmCode: string | null }).confirmCode);

async function toMoving(r: Rig): Promise<void> {
  await r.store.getState().open(1, QUERY, NODE);
  r.push(trashStatus("done", {}, {}, makeReport()));
  expect(r.store.getState().step).toBe("confirm");
  await r.store.getState().confirmMove();
  expect(r.store.getState().step).toBe("moving");
}

describe("the awaiting stage", () => {
  it("keeps the flow in the moving step and sends nothing more", async () => {
    const r = rig();
    await toMoving(r);
    const before = r.apply.mock.calls.length;
    for (let i = 0; i < 5; i++) {
      r.push(
        trashStatus("scanning", {
          dryRun: false,
          stage: "awaitingConfirmation",
          verified: 398,
        }),
      );
    }
    const s = r.store.getState();
    expect([s.step, s.error, s.summary]).toEqual(["moving", null, null]);
    expect(r.apply.mock.calls.length).toBe(before);
    expect(r.refreshAccounts).not.toHaveBeenCalled();
  });
});

describe("a declined window", () => {
  let r: Rig;
  beforeEach(async () => {
    r = rig();
    await toMoving(r);
  });

  it("is neither a result nor an error, and does not refresh the accounts as a success would", () => {
    r.push(declined());
    const s = r.store.getState();
    expect(s.step).toBe("declined");
    expect(s.error).toBeNull();
    expect(s.summary?.state).toBe("declined");
    expect(s.summary?.moved).toBe(0);
    expect(s.stopped).toBe(false);
    expect(r.refreshAccounts).not.toHaveBeenCalled();
  });

  it("is declined whichever terminal phase the engine reports, unless it failed", async () => {
    for (const phase of ["done", "stopped"] as const) {
      const g = rig();
      await toMoving(g);
      g.push(
        trashStatus(phase, { dryRun: false }, {}, makeSummary({ state: "declined", moved: 0 })),
      );
      expect(g.store.getState().step).toBe("declined");
    }
  });

  it("a failed phase with a declined summary is an error, never a quiet decline", () => {
    r.push(
      trashStatus(
        "failed",
        { dryRun: false },
        { error: { code: "imapProtocol", message: "x", details: null } },
        makeSummary({ state: "declined", moved: 0 }),
      ),
    );
    const s = r.store.getState();
    expect(s.step).toBe("error");
    expect(s.error?.code).toBe("imapProtocol");
  });

  it("returns to the confirmation without a request, and a second confirmation sends the same code once", async () => {
    r.push(declined());
    const calls = r.apply.mock.calls.length;
    r.store.getState().backToConfirm();
    expect(r.store.getState().step).toBe("confirm");
    expect(r.apply.mock.calls.length).toBe(calls);
    await Promise.all([r.store.getState().confirmMove(), r.store.getState().confirmMove()]);
    expect(codes(r).filter((c) => c !== null)).toEqual([CODE, CODE]);
    expect(r.apply.mock.calls.length).toBe(calls + 1);
  });

  it("stop, retry and confirm are inert, close resets everything", async () => {
    r.push(declined());
    const calls = r.apply.mock.calls.length;
    await r.store.getState().confirmMove();
    await r.store.getState().retryMove();
    await r.store.getState().stop();
    expect(r.apply.mock.calls.length).toBe(calls);
    expect(r.store.getState().step).toBe("declined");
    await r.store.getState().close();
    const s = r.store.getState();
    expect([s.step, s.summary, s.confirm, s.error]).toEqual(["closed", null, null, null]);
  });

  it("a declined run of another batch, or a dry run, changes nothing", () => {
    r.push(
      trashStatus(
        "stopped",
        { dryRun: false, batchId: 99 },
        {},
        makeSummary({ batchId: 99, state: "declined" }),
      ),
    );
    expect(r.store.getState().step).toBe("moving");
    r.push(trashStatus("stopped", { dryRun: true }, {}, makeSummary({ state: "declined" })));
    expect(r.store.getState().step).not.toBe("declined");
  });

  it("a stale declined snapshot arriving after a close never reopens the flow", async () => {
    await r.store.getState().stop();
    r.push(declined());
    await r.store.getState().backToConfirm();
    await r.store.getState().close();
    r.push(declined());
    expect(r.store.getState().step).toBe("closed");
  });
});

describe("any order of events", () => {
  it("never sends a code that was not asked for, and never shows a result after a decline", async () => {
    let seed = 7_202_612;
    const next = (n: number): number => {
      seed = (Math.imul(seed, 1_103_515_245) + 12_345) >>> 0;
      return seed % n;
    };
    for (let round = 0; round < 150; round++) {
      const g = rig();
      let asked = 0;
      let lastDeclined = false;
      for (let i = 0; i < 14; i++) {
        const s = g.store.getState();
        switch (next(9)) {
          case 0:
            await s.open(1, QUERY, NODE);
            break;
          case 1:
            g.push(trashStatus("done", {}, {}, makeReport()));
            break;
          case 2:
            if (s.step === "confirm") asked++;
            await s.confirmMove();
            lastDeclined = false;
            break;
          case 3:
            g.push(trashStatus("scanning", { dryRun: false, stage: "awaitingConfirmation" }));
            break;
          case 4:
            g.push(declined());
            if (g.store.getState().step === "declined") lastDeclined = true;
            break;
          case 5:
            g.push(trashStatus("done", { dryRun: false }, {}, makeSummary()));
            lastDeclined = false;
            break;
          case 6:
            g.store.getState().backToConfirm();
            lastDeclined = false;
            break;
          case 7:
            await s.stop();
            break;
          default:
            await s.close();
            lastDeclined = false;
        }
        const now = g.store.getState();
        if (lastDeclined) expect(["declined", "closed"]).toContain(now.step);
        expect(codes(g).filter((c) => c !== null).length).toBeLessThanOrEqual(asked);
      }
    }
  });
});

describe("what the page shows", () => {
  const INITIAL = trashStore.getState();
  beforeEach(() => {
    trashStore.setState(INITIAL, true);
    scanStore.setState({ status: IDLE_SCAN });
  });
  afterEach(() => {
    trashStore.setState(INITIAL, true);
    scanStore.setState({ status: IDLE_SCAN });
  });

  it("the dialog after a decline shows the new sentence and no success, no undo hint, no alert", () => {
    act(() =>
      trashStore.setState({
        step: "declined",
        batchId: 7,
        accountId: 1,
        summary: makeSummary({ state: "declined", moved: 0 }),
      }),
    );
    render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.result.declined")));
    expect(screen.queryByRole("alert")).toBeNull();
    for (const key of ["trash.result.undo", "trash.error.title", "trash.result.stopped"] as const) {
      expect(screen.queryByText(nb(t(key)))).toBeNull();
    }
    expect(document.body.textContent).not.toMatch(/Corbeille de Gmail, récupérables/);
  });

  it("the scan panel after a decline is the same sentence, with Fermer only", () => {
    act(() => scanStore.setState({ status: declined() }));
    render(<ScanTrashMove status={declined()} />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.result.declined")));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText(nb(t("trash.result.nothing")))).toBeNull();
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual([t("common.close")]);
  });

  it("the scan panel while the window is open: the sentence, no bar, a disabled Arrêter", () => {
    const status = trashStatus("scanning", { dryRun: false, stage: "awaitingConfirmation" });
    render(<ScanTrashMove status={status} />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.run.awaiting")));
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.getByRole("button", { name: t("trash.run.stop") })).toBeDisabled();
  });

  it("the confirmation says Continuer and names the system window, not a move button", () => {
    act(() =>
      trashStore.setState({
        step: "confirm",
        batchId: 7,
        accountId: 1,
        label: "example.com",
        confirm: {
          accountId: 1,
          batchId: 7,
          label: "example.com",
          count: 398,
          bytes: 24_000_000,
          checked: 412,
          gone: 0,
          protectedCount: 0,
          sample: [],
          confirmCode: CODE,
          period: null,
          exclusions: null,
          staleDays: null,
          needsTypedCount: false,
          nativeConfirm: true,
        },
      }),
    );
    render(<TrashMoveDialog />);
    expect(screen.getByRole("button", { name: t("trash.confirm.continue") })).toBeEnabled();
    expect(screen.getByText(nb(t("trash.confirm.nativeNote")))).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Envoyer .* à la corbeille/ })).toBeNull();
  });
});
