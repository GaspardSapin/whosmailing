// QA of the observation fix seen from the page (spec docs/specs/07-trash.md 2026-12-22: D8, D15, sections 11.2 and
// 11.3, 16): the 0.9.0 case in the window, and the French result texts for one, many, and moved plus failed.
//
import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { StoreApi } from "zustand/vanilla";
import type { TrashBackend } from "@/backend/trash";
import type { ScanStatus } from "@/backend/types";
import { ConfirmDialog } from "@/components/Trash/ConfirmDialog";
import { TrashMoveDialog } from "@/components/Trash/TrashMoveDialog";
import { t, tp } from "@/locale";
import {
  createTrashStore,
  trashStore,
  type TrashDeps,
  type TrashState,
} from "@/state/stores/trash";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { makeBatch, makeReport, makeSummary, nb, trashStatus } from "@/test/trashFixtures";

interface Rig {
  store: StoreApi<TrashState>;
  apply: ReturnType<typeof vi.fn>;
  push(s: ScanStatus): void;
}

function rig(): Rig {
  let listener: ((s: ScanStatus) => void) | null = null;
  const apply = vi.fn().mockResolvedValue(trashStatus("scanning"));
  const backend = { plan: vi.fn(), apply, batches: vi.fn().mockResolvedValue([]) };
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
    refreshAccounts: vi.fn().mockResolvedValue(undefined),
  };
  const store = createTrashStore(deps);
  store.getState().attach(backend as unknown as TrashBackend);
  return { store, apply, push: (s) => listener?.(s) };
}

/** A real move showed this batch: aborted, confirmed, every item `Failed` although Gmail moved it (0.9.0). */
const STUCK = makeBatch({
  id: 7,
  state: "aborted",
  count: 120,
  moved: 0,
  failed: 120,
  confirmedAt: 1_799_999_000,
  createdAt: 1_799_998_000,
  nativeConfirm: true,
});

/** What the dry run reports for that batch (the engine skips `Sending` and `Failed` items: spec 07 8.3 step 2). */
const NOTHING = makeReport({
  checked: 0,
  verified: 0,
  verifiedBytes: 0,
  gone: 0,
  protected: 0,
  sample: [],
});

describe("the 0.9.0 case in the window: resume a batch of failed items", () => {
  async function resumed() {
    const r = rig();
    await r.store.getState().resume(1, STUCK);
    r.push(trashStatus("done", { dryRun: true, batchId: 7 }, {}, NOTHING));
    return r;
  }

  it("the resume sends one dry run (no code) and lands on the confirmation with a count of zero", async () => {
    const r = await resumed();
    expect(r.apply).toHaveBeenCalledTimes(1);
    expect((r.apply.mock.calls[0]?.[0] as { confirmCode: unknown }).confirmCode).toBeNull();
    const s = r.store.getState();
    expect(s.step).toBe("confirm");
    expect(s.confirm?.count).toBe(0);
    expect(s.confirm?.gone).toBe(0);
    expect(s.confirm?.nativeConfirm).toBe(true);
  });

  it("the dialog is a state the user can leave, and it never offers a move of zero messages", async () => {
    const r = await resumed();
    const model = r.store.getState().confirm;
    expect(model).not.toBeNull();
    const onCancel = vi.fn();
    render(<ConfirmDialog model={model!} labelDir="ltr" onConfirm={vi.fn()} onCancel={onCancel} />);
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.cancel") }));
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(screen.queryByText(t("trash.confirm.continue"))).toBeNull();
  });

  it("QA-OBS-1 (fixed): the dialog of a batch that still holds failed items is not the false `nothing left` card and offers a way to finish it", async () => {
    // 120 messages are in Gmail's Trash and the batch says `failed 120`; the dry run reports 0 to verify and 0 gone.
    // The page must not claim they no longer exist or were protected, and must offer the update that records them.
    const r = await resumed();
    const model = r.store.getState().confirm!;
    expect(model.sentEarlier).toBe(120);
    render(<ConfirmDialog model={model} labelDir="ltr" onConfirm={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.queryByText(t("trash.confirm.nothing"))).toBeNull();
    expect(screen.queryByText(/Laissés tels quels/)).toBeNull();
    const update = screen.getByRole("button", { name: t("trash.confirm.update") });
    expect((update as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByRole("button", { name: t("trash.confirm.continue") })).toBeNull();
  });
});

describe("the French result texts", () => {
  const INITIAL = trashStore.getState();
  afterEach(() => {
    trashStore.setState(INITIAL, true);
    scanStore.setState({ status: IDLE_SCAN });
  });

  function show(moved: number, failed: number, stopped = false) {
    trashStore.setState({
      step: "result",
      batchId: 7,
      accountId: 1,
      label: "example.com",
      stopped,
      summary: makeSummary({
        moved,
        failed,
        gone: 0,
        protected: 0,
        state: failed > 0 ? "aborted" : "done",
      }),
      confirm: {
        accountId: 1,
        batchId: 7,
        label: "example.com",
        count: moved + failed,
        bytes: 1,
        checked: moved + failed,
        gone: 0,
        protectedCount: 0,
        sample: [],
        confirmCode: "3f9a1c07d2be",
        period: null,
        exclusions: null,
        staleDays: null,
        needsTypedCount: false,
        nativeConfirm: true,
      },
    });
    return render(<TrashMoveDialog />);
  }

  const FORBIDDEN = [
    /n’a pas pu être déplacé/,
    /impossible de déplacer/i,
    /échec/i,
    /a échoué/i,
    /erreur/i,
  ];

  it("one, a few and many failed items: the plural form, the number, the action and no word of failure", () => {
    for (const failed of [1, 2, 5, 120, 1_820, 24_310]) {
      const { unmount } = show(0, failed);
      const warn = nb(tp("trash.result.partial", failed, { failed }));
      const text = document.body.textContent ?? "";
      expect(nb(text)).toContain(warn);
      expect(warn).toMatch(/Corbeille/);
      expect(warn).toMatch(/Relancer/);
      for (const bad of FORBIDDEN) expect(warn).not.toMatch(bad);
      // With failed items the outcome is unknown, so the dialog never claims nothing moved.
      expect(nb(text)).not.toContain(t("trash.result.nothing"));
      expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeEnabled();
      unmount();
    }
  });

  it("singular grammar: one message, `il`, never `ils`; plural: `ils`", () => {
    expect(nb(tp("trash.result.partial", 1, { failed: 1 }))).toMatch(/de 1 message\. Il est/);
    expect(nb(tp("trash.result.partial", 2, { failed: 2 }))).toMatch(/de 2 messages\. Ils sont/);
    expect(nb(tp("trash.result.partial", 0, { failed: 0 }))).not.toMatch(/\{/);
  });

  it("moved and failed together show both sentences, the undo line and Relancer, in that order", () => {
    for (const [moved, failed] of [
      [1, 1],
      [5, 1],
      [1, 5],
      [120, 120],
    ] as const) {
      const { unmount } = show(moved, failed);
      const text = nb(document.body.textContent ?? "");
      const done = nb(tp("trash.result.done", moved, { moved }));
      const partial = nb(tp("trash.result.partial", failed, { failed }));
      expect(text).toContain(done);
      expect(text).toContain(partial);
      expect(text.indexOf(done)).toBeLessThan(text.indexOf(partial));
      expect(text).toContain(nb(t("trash.result.undo")));
      expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeEnabled();
      unmount();
    }
  });

  it("nothing moved and nothing failed says nothing moved, with no retry", () => {
    show(0, 0);
    expect(nb(document.body.textContent ?? "")).toContain(t("trash.result.nothing"));
    expect(screen.queryByRole("button", { name: t("trash.result.retry") })).toBeNull();
  });

  it("stopped together with failed items shows both warnings", () => {
    show(3, 2, true);
    const text = nb(document.body.textContent ?? "");
    expect(text).toContain(nb(tp("trash.result.partial", 2, { failed: 2 })));
    expect(text).toContain(nb(t("trash.result.stopped")));
  });

  it("trash.result.partial says: not confirmed, look in the Corbeille, relaunching is safe, never `n’a pas pu être déplacé`", () => {
    for (const failed of [1, 2, 120, 24310]) {
      const text = nb(tp("trash.result.partial", failed, { failed }));
      expect(text).toContain(nb(failed.toLocaleString("fr-FR")));
      expect(text).toMatch(/n’a pas pu confirmer/);
      expect(text).toMatch(/Corbeille/);
      expect(text).toMatch(/Relancer est sans risque/);
      expect(text).not.toMatch(/pas pu être déplacé/);
      expect(text).not.toMatch(/échou/i);
    }
  });
});

describe("the batch list keeps such a batch resumable", () => {
  it("an aborted batch with a confirmation date is in `En attente`, with Reprendre, even with zero moved and 120 failed", async () => {
    const { isResumable } = await import("@/components/Trash/TrashMovePanel");
    expect(isResumable(STUCK, 1_800_000_000)).toBe(true);
  });

  it("a finished batch (done) and an expired draft are not", async () => {
    const { isResumable } = await import("@/components/Trash/TrashMovePanel");
    expect(isResumable(makeBatch({ state: "done", confirmedAt: 1 }), 1_800_000_000)).toBe(false);
    expect(isResumable(makeBatch({ createdAt: 1_800_000_000 - 90_000 }), 1_800_000_000)).toBe(
      false,
    );
  });
});

// ---------------------------------------------------------------------------------------------------------------
// After the fix of QA-OBS-1: the update of a resumed batch ("sent earlier"). No exact sentence is pinned.
// ---------------------------------------------------------------------------------------------------------------

describe("the update of a resumed batch", () => {
  async function resumedWith(over: Parameters<typeof makeBatch>[0], report = NOTHING) {
    const r = rig();
    await r.store
      .getState()
      .resume(1, makeBatch({ id: 7, state: "aborted", confirmedAt: 1, ...over }));
    r.push(trashStatus("done", { dryRun: true, batchId: 7 }, {}, report));
    return r;
  }

  it("120 failed plus one queued item now gone is 120 sent earlier, not 121, and the update is offered", async () => {
    const r = await resumedWith(
      { count: 121, moved: 0, gone: 0, protected: 0, failed: 120, nativeConfirm: true },
      makeReport({ checked: 1, verified: 0, gone: 1, protected: 0, verifiedBytes: 0, sample: [] }),
    );
    const model = r.store.getState().confirm!;
    expect(model).toMatchObject({ count: 0, gone: 1, sentEarlier: 120 });
    render(<ConfirmDialog model={model} labelDir="ltr" onConfirm={vi.fn()} onCancel={vi.fn()} />);
    expect(document.body.textContent).toContain("120");
    expect(document.body.textContent).not.toContain("121");
    expect(screen.getByRole("button", { name: t("trash.confirm.update") })).toBeTruthy();
  });

  it("with something left to move the move button is the usual one and the earlier ones are only mentioned", async () => {
    const r = await resumedWith(
      { count: 120, moved: 0, failed: 20, nativeConfirm: true },
      makeReport({ checked: 100, verified: 100, gone: 0, protected: 0 }),
    );
    const model = r.store.getState().confirm!;
    expect(model).toMatchObject({ count: 100, sentEarlier: 20 });
    render(<ConfirmDialog model={model} labelDir="ltr" onConfirm={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.getByRole("button", { name: t("trash.confirm.continue") })).toBeTruthy();
    expect(screen.queryByRole("button", { name: t("trash.confirm.update") })).toBeNull();
  });

  it("the update never asks for the typed count, even on a batch that needs it", async () => {
    const r = await resumedWith(
      { count: 5_000, moved: 0, failed: 5_000, nativeConfirm: true },
      makeReport({ checked: 0, verified: 0, gone: 0, protected: 0, sample: [] }),
    );
    const model = { ...r.store.getState().confirm!, needsTypedCount: true };
    const onConfirm = vi.fn();
    render(<ConfirmDialog model={model} labelDir="ltr" onConfirm={onConfirm} onCancel={vi.fn()} />);
    expect(screen.queryByRole("textbox")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.update") }));
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("the update sends the real run once with the code of the dry run; a double click and two calls send once", async () => {
    const r = await resumedWith({ count: 120, moved: 0, failed: 120, nativeConfirm: true });
    const code = r.store.getState().confirm!.confirmCode;
    await Promise.all([r.store.getState().confirmMove(), r.store.getState().confirmMove()]);
    await r.store.getState().confirmMove();
    expect(r.apply).toHaveBeenCalledTimes(2); // the dry run of the resume, then exactly one real run
    expect(r.apply.mock.calls[1]?.[0]).toMatchObject({ batchId: 7, confirmCode: code });
    expect(r.store.getState().step).toBe("moving");
  });

  it("a double click on the update button, wired to the store, sends one real run", async () => {
    const r = await resumedWith({ count: 120, moved: 0, failed: 120, nativeConfirm: true });
    const model = r.store.getState().confirm!;
    render(
      <ConfirmDialog
        model={model}
        labelDir="ltr"
        onConfirm={() => void r.store.getState().confirmMove()}
        onCancel={vi.fn()}
      />,
    );
    const button = screen.getByRole("button", { name: t("trash.confirm.update") });
    fireEvent.click(button);
    fireEvent.click(button);
    await Promise.resolve();
    expect(r.apply).toHaveBeenCalledTimes(2); // the dry run of the resume and one real run
  });

  it("platform gate: where the native window is not verified the update is disabled, says so, and sends nothing", async () => {
    const r = await resumedWith({ count: 120, moved: 0, failed: 120, nativeConfirm: false });
    const model = r.store.getState().confirm!;
    expect(model.nativeConfirm).toBe(false);
    render(<ConfirmDialog model={model} labelDir="ltr" onConfirm={vi.fn()} onCancel={vi.fn()} />);
    const update = screen.getByRole("button", { name: t("trash.confirm.update") });
    expect((update as HTMLButtonElement).disabled).toBe(true);
    expect(document.body.textContent).toContain(t("trash.disabled.platform"));
    await r.store.getState().confirmMove();
    expect(r.apply).toHaveBeenCalledTimes(1); // only the dry run
  });

  it("an unknown native flag in the batch view disables the update too", async () => {
    for (const nativeConfirm of [undefined, null, "true", 1] as unknown[]) {
      const r = rig();
      const batch = {
        ...makeBatch({ id: 7, state: "aborted", count: 120, failed: 120 }),
        nativeConfirm,
      };
      await r.store.getState().resume(1, batch as never);
      r.push(trashStatus("done", { dryRun: true, batchId: 7 }, {}, NOTHING));
      expect(r.store.getState().confirm?.nativeConfirm, String(nativeConfirm)).toBe(false);
      await r.store.getState().confirmMove();
      expect(r.apply).toHaveBeenCalledTimes(1);
    }
  });

  it("a forged or inconsistent batch view never throws and never gives a negative, fractional or unsafe sent-earlier", async () => {
    const numbers = [Number.NaN, Infinity, -Infinity, -5, 1.5, 2 ** 53, Number.MAX_VALUE, 0];
    for (const bad of numbers) {
      for (const field of ["count", "moved", "gone", "protected", "failed"] as const) {
        const r = rig();
        const batch = makeBatch({
          id: 7,
          state: "aborted",
          count: 120,
          failed: 120,
          nativeConfirm: true,
        });
        await r.store.getState().resume(1, { ...batch, [field]: bad });
        r.push(trashStatus("done", { dryRun: true, batchId: 7 }, {}, NOTHING));
        const model = r.store.getState().confirm;
        expect(model, `${field}=${bad}`).not.toBeNull();
        const n = model!.sentEarlier;
        if (n !== undefined) {
          expect(Number.isSafeInteger(n) && n > 0, `${field}=${bad}: ${n}`).toBe(true);
        }
        expect(() =>
          render(
            <ConfirmDialog model={model!} labelDir="ltr" onConfirm={vi.fn()} onCancel={vi.fn()} />,
          ).unmount(),
        ).not.toThrow();
      }
    }
  });

  it("a report with forged numbers (negative, fractional or huge `checked`) never gives a negative, fractional or unsafe sent-earlier", async () => {
    for (const checked of [-1_000, 1.5, Number.NaN, 2 ** 40]) {
      const r = rig();
      await r.store
        .getState()
        .resume(
          1,
          makeBatch({ id: 7, state: "aborted", count: 120, failed: 120, nativeConfirm: true }),
        );
      r.push(
        trashStatus("done", { dryRun: true, batchId: 7 }, {}, makeReport({ ...NOTHING, checked })),
      );
      const n = r.store.getState().confirm?.sentEarlier;
      if (n !== undefined) {
        expect(Number.isSafeInteger(n) && n > 0, `checked=${checked}: ${n}`).toBe(true);
      }
    }
  });
});

describe("hardening of the sent-earlier count", () => {
  it("QA-OBS-3: a batch view or a report with forged numbers never shows more messages sent earlier than the batch holds", async () => {
    const cases: Array<[string, Partial<ReturnType<typeof makeBatch>>, number]> = [
      ["moved=-5", { moved: -5 }, 0],
      ["gone=-100", { gone: -100 }, 0],
      ["checked=-1000", {}, -1_000],
    ];
    for (const [name, over, checked] of cases) {
      const r = rig();
      const batch = makeBatch({
        id: 7,
        state: "aborted",
        count: 120,
        failed: 120,
        nativeConfirm: true,
      });
      await r.store.getState().resume(1, { ...batch, ...over });
      r.push(
        trashStatus("done", { dryRun: true, batchId: 7 }, {}, makeReport({ ...NOTHING, checked })),
      );
      const n = r.store.getState().confirm?.sentEarlier;
      expect(n === undefined || n <= 120, `${name}: ${n} earlier for a batch of 120`).toBe(true);
    }
  });
});
