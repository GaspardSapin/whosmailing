// QA step 8, the platform gate seen from the page (spec docs/specs/08-polish-packaging.md D5, I44, section 14): on a
// system where the native window is not verified the page never offers a move, from a fresh plan or from the batch
// list. Written from the spec and the public store and component API.
//
// QA-S8-1 and QA-S8-1b are the two defects this suite reproduced; both are fixed (commit fc35b2f) and run like the rest.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { StoreApi } from "zustand/vanilla";
import type { TrashBackend } from "@/backend/trash";
import type { BackendError, PathStep, Query, ScanStatus } from "@/backend/types";
import { ConfirmDialog } from "@/components/Trash/ConfirmDialog";
import { errorText, t } from "@/locale";
import {
  createTrashStore,
  type ConfirmModel,
  type TrashDeps,
  type TrashState,
} from "@/state/stores/trash";
import {
  CODE,
  makeBatch,
  makePlan,
  makeReport,
  makeSample,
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
  plan: ReturnType<typeof vi.fn>;
  refreshAccounts: ReturnType<typeof vi.fn>;
  push(s: ScanStatus): void;
}

function rig(nativeConfirm: boolean): Rig {
  let listener: ((s: ScanStatus) => void) | null = null;
  const apply = vi.fn().mockResolvedValue(trashStatus("scanning"));
  const plan = vi.fn().mockResolvedValue(makePlan({ nativeConfirm }));
  const refreshAccounts = vi.fn().mockResolvedValue(undefined);
  const backend = { plan, apply, batches: vi.fn().mockResolvedValue([makeBatch()]) };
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
  return { store, apply, plan, refreshAccounts, push: (s) => listener?.(s) };
}

const codesSent = (r: Rig): (string | null)[] =>
  r.apply.mock.calls.map((c) => (c[0] as { confirmCode: string | null }).confirmCode);

function model(over: Partial<ConfirmModel> = {}): ConfirmModel {
  return {
    accountId: 1,
    batchId: 7,
    label: "example.com",
    count: 398,
    bytes: 24_000_000,
    checked: 412,
    gone: 0,
    protectedCount: 0,
    sample: [makeSample()],
    confirmCode: CODE,
    period: { firstDay: 16_001, lastDay: 20_800 },
    exclusions: { starred: 12, drafts: 0, sent: 3 },
    staleDays: null,
    needsTypedCount: false,
    nativeConfirm: false,
    ...over,
  };
}

describe("the confirmation dialog off the verified platforms", () => {
  it("never calls onConfirm: not by click, Enter, Space, a double click or a typed count", () => {
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    render(
      <ConfirmDialog
        model={model({ needsTypedCount: true, count: 24_310 })}
        labelDir="ltr"
        onConfirm={onConfirm}
        onCancel={onCancel}
      />,
    );
    const go = screen.getByRole("button", { name: t("trash.confirm.continue") });
    const input = screen.getByRole("textbox");
    // The exact count typed: on a verified platform this would enable the button.
    fireEvent.change(input, { target: { value: "24310" } });
    expect(go).toBeDisabled();
    for (const event of [
      () => fireEvent.click(go),
      () => fireEvent.doubleClick(go),
      () => fireEvent.keyDown(go, { key: "Enter" }),
      () => fireEvent.keyUp(go, { key: " " }),
      () => fireEvent.keyDown(input, { key: "Enter" }),
      () => fireEvent.submit(input),
    ]) {
      event();
    }
    expect(onConfirm).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.disabled.platform")));
    expect(screen.queryByText(t("trash.confirm.nativeNote"))).toBeNull();
    // Annuler stays the way out.
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.cancel") }));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("the same dialog on a verified platform does work, so the tests above prove the gate, not a dead button", () => {
    const onConfirm = vi.fn();
    render(
      <ConfirmDialog
        model={model({ nativeConfirm: true })}
        labelDir="ltr"
        onConfirm={onConfirm}
        onCancel={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("the explanation is the locale text, names the command line, and holds no path or URL", () => {
    const text = nb(t("trash.disabled.platform"));
    expect(text).toMatch(/ligne de commande/);
    expect(text).not.toMatch(/https?:|[A-Za-z]:\\|\/home\/|\/Users\//);
    expect(nb(errorText("trashRefused", { reason: "unsupportedPlatform" }))).toMatch(
      /rien n’a été fait/,
    );
  });
});

describe("the store off the verified platforms", () => {
  it("a fresh plan that says nativeConfirm false leads to a confirmation that says it, and sends no code by itself", async () => {
    const r = rig(false);
    await r.store.getState().open(1, QUERY, NODE);
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().step).toBe("confirm");
    expect(r.store.getState().confirm?.nativeConfirm).toBe(false);
    expect(codesSent(r)).toEqual([null]);
  });

  it("the shell's refusal is an error, never a result: no summary, no refresh, the batch stays a draft", async () => {
    const r = rig(true);
    await r.store.getState().open(1, QUERY, NODE);
    r.push(trashStatus("done", {}, {}, makeReport()));
    const refusal: BackendError = {
      code: "trashRefused",
      message: "x",
      details: { reason: "unsupportedPlatform" },
    };
    r.apply.mockRejectedValueOnce(refusal);
    await r.store.getState().confirmMove();
    const s = r.store.getState();
    expect(s.step).toBe("error");
    expect(s.error?.details).toEqual({ reason: "unsupportedPlatform" });
    expect(s.summary).toBeNull();
    expect(r.refreshAccounts).not.toHaveBeenCalled();
    expect(errorText(s.error?.code ?? "", s.error?.details ?? null)).toBe(
      errorText("trashRefused", { reason: "unsupportedPlatform" }),
    );
  });

  it("QA-S8-1: a batch resumed from the list keeps the platform the session learned (confirm.nativeConfirm stays false)", async () => {
    const r = rig(false);
    // The user planned on this system: the plan said the window is not available here.
    await r.store.getState().open(1, QUERY, NODE);
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().confirm?.nativeConfirm).toBe(false);
    await r.store.getState().close();
    expect(r.store.getState().step).toBe("closed");
    // The same system, a resume from the batch list: there is no plan in hand, so the page must not assume the
    // window exists.
    await r.store.getState().resume(1, makeBatch());
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().step).toBe("confirm");
    expect(r.store.getState().confirm?.nativeConfirm).toBe(false);
  });

  it("QA-S8-1b: after the shell refuses with unsupportedPlatform the page learns it and offers no retry", async () => {
    const r = rig(true);
    await r.store.getState().open(1, QUERY, NODE);
    r.push(trashStatus("done", {}, {}, makeReport()));
    r.apply.mockRejectedValueOnce({
      code: "trashRefused",
      message: "x",
      details: { reason: "unsupportedPlatform" },
    } satisfies BackendError);
    await r.store.getState().confirmMove();
    expect(r.store.getState().step).toBe("error");
    // The Failure step offers `Relancer` whenever `confirm !== null`: on this error it can only be refused again.
    expect(r.store.getState().confirm).toBeNull();
    const sent = codesSent(r).length;
    await r.store.getState().retryMove();
    expect(codesSent(r).length).toBe(sent);
  });
});

describe("no way to a move from the page without the user's click", () => {
  it("retryMove and confirmMove are no-ops outside their steps, on every step reachable without a click", async () => {
    const r = rig(false);
    await act(async () => {
      await r.store.getState().retryMove();
      await r.store.getState().confirmMove();
    });
    expect(codesSent(r)).toEqual([]);
    await r.store.getState().open(1, QUERY, NODE);
    // Still verifying: neither works yet.
    await r.store.getState().confirmMove();
    await r.store.getState().retryMove();
    expect(codesSent(r)).toEqual([null]);
    // A hostile snapshot with a different batch id does not make a confirmation appear.
    r.push(trashStatus("done", { batchId: 99 }, {}, makeReport()));
    expect(r.store.getState().step).not.toBe("confirm");
    await r.store.getState().confirmMove();
    expect(codesSent(r)).toEqual([null]);
  });
});
