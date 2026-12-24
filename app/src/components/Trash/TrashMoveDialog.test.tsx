// The modal of the Trash move flow, step by step (spec 07 section 11.2 points 2 to 5), driven through the store.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BackendFailure } from "@/backend/backend";
import type { TrashBackend } from "@/backend/trash";
import { errorText, t, tp } from "@/locale";
import { trashStore, type ConfirmModel } from "@/state/stores/trash";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { CODE, makeRun, makeSample, makeSummary, trashStatus, nb } from "@/test/trashFixtures";
import { TrashMoveDialog } from "./TrashMoveDialog";

const INITIAL = trashStore.getState();

const MODEL: ConfirmModel = {
  accountId: 1,
  batchId: 7,
  label: "example.com",
  count: 398,
  bytes: 24_000_000,
  checked: 412,
  gone: 9,
  protectedCount: 5,
  sample: [makeSample()],
  confirmCode: CODE,
  period: null,
  exclusions: null,
  staleDays: null,
  needsTypedCount: false,
  nativeConfirm: true,
};

function fakeBackend(): TrashBackend & { apply: ReturnType<typeof vi.fn> } {
  return {
    plan: vi.fn(),
    batches: vi.fn().mockResolvedValue([]),
    apply: vi.fn().mockResolvedValue(trashStatus("scanning", { dryRun: false })),
  };
}

function put(state: Partial<ReturnType<typeof trashStore.getState>>): void {
  act(() => trashStore.setState({ batchId: 7, accountId: 1, label: "example.com", ...state }));
}

beforeEach(() => {
  trashStore.setState(INITIAL, true);
  scanStore.setState({ status: IDLE_SCAN });
});
afterEach(() => trashStore.setState(INITIAL, true));

describe("TrashMoveDialog", () => {
  it("renders nothing while the flow is closed", () => {
    const { container } = render(<TrashMoveDialog />);
    expect(container.querySelector("dialog")).toBeNull();
  });

  it("planning: a status line and Annuler", () => {
    put({ step: "planning", batchId: null });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.planning")));
    expect(screen.getByRole("button", { name: t("trash.confirm.cancel") })).toBeInTheDocument();
  });

  it("verifying: the read-only title and note, the progress from scan_status, Annuler stops it", () => {
    const backend = fakeBackend();
    put({ step: "verifying", backend });
    const stop = vi.fn().mockResolvedValue(undefined);
    scanStore.setState({
      status: trashStatus("scanning", {
        verified: 150,
        gone: 20,
        protected: 10,
        itemsTotal: 400,
      }),
    });
    trashStore.setState({ stop });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("heading", { name: t("trash.verify.title") })).toBeInTheDocument();
    expect(screen.getByText(nb(t("trash.verify.readOnly")))).toBeInTheDocument();
    expect(
      screen.getByText(nb(t("trash.verify.progress", { done: 180, total: 400 }))),
    ).toBeInTheDocument();
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "45");
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.cancel") }));
    expect(stop).toHaveBeenCalledTimes(1);
  });

  it("confirm: the dialog sends the move with the code, then shows the progress", async () => {
    const backend = fakeBackend();
    put({ step: "confirm", confirm: MODEL, backend });
    render(<TrashMoveDialog />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    });
    expect(backend.apply).toHaveBeenCalledWith({
      accountId: 1,
      batchId: 7,
      confirmCode: CODE,
      language: "fr",
    });
    expect(trashStore.getState().step).toBe("moving");
    expect(screen.getByRole("button", { name: t("trash.run.stop") })).toBeInTheDocument();
  });

  it("confirm: a typed text that is not the number says so, and only then", () => {
    const model = { ...MODEL, count: 1_200, needsTypedCount: true };
    put({ step: "confirm", confirm: model, backend: fakeBackend() });
    render(<TrashMoveDialog />);
    const field = screen.getByRole("textbox");
    const send = screen.getByRole("button", { name: t("trash.confirm.continue") });
    const note = t("trash.confirm.typeCount.mismatch");
    expect(screen.queryByText(note)).toBeNull();
    fireEvent.change(field, { target: { value: "1199" } });
    expect(screen.getByText(note)).toBeInTheDocument();
    expect(field).toHaveAttribute("aria-invalid", "true");
    expect(send).toBeDisabled();
    fireEvent.change(field, { target: { value: "1\u202f200" } });
    expect(screen.queryByText(note)).toBeNull();
    expect(send).toBeEnabled();
  });

  it("moving: moved of verified, the stage, and Arrêter; observing has its own text", () => {
    put({ step: "moving" });
    scanStore.setState({
      status: trashStatus("scanning", {
        dryRun: false,
        stage: "moving",
        verified: 398,
        moved: 100,
      }),
    });
    const { rerender } = render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(
      nb(t("trash.run.moving", { done: 100, total: 398 })),
    );
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "25");
    act(() =>
      scanStore.setState({
        status: trashStatus("scanning", {
          dryRun: false,
          stage: "observing",
          verified: 398,
          moved: 398,
        }),
      }),
    );
    rerender(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.run.observing")));
  });

  it("moving: Arrêter calls stop; Escape does not close a move", () => {
    const stop = vi.fn().mockResolvedValue(undefined);
    const close = vi.fn().mockResolvedValue(undefined);
    put({ step: "moving", stop, close });
    const { container } = render(<TrashMoveDialog />);
    fireEvent.click(screen.getByRole("button", { name: t("trash.run.stop") }));
    expect(stop).toHaveBeenCalledTimes(1);
    fireEvent(
      container.querySelector("dialog") as HTMLElement,
      new Event("cancel", { cancelable: true }),
    );
    expect(close).not.toHaveBeenCalled();
    expect(trashStore.getState().step).toBe("moving");
  });

  it("moving at the stage awaitingConfirmation: the window is announced, Arrêter is disabled, no progress", () => {
    const stop = vi.fn().mockResolvedValue(undefined);
    put({ step: "moving", stop });
    scanStore.setState({
      status: trashStatus("scanning", {
        dryRun: false,
        stage: "awaitingConfirmation",
        verified: 398,
      }),
    });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.run.awaiting")));
    const button = screen.getByRole("button", { name: t("trash.run.stop") });
    expect(button).toBeDisabled();
    fireEvent.click(button);
    expect(stop).not.toHaveBeenCalled();
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("declined: says nothing was moved, is not an alert or a success, and goes back to the confirmation", () => {
    const backToConfirm = vi.fn();
    const close = vi.fn().mockResolvedValue(undefined);
    put({
      step: "declined",
      summary: makeSummary({ state: "declined", moved: 0, movedBytes: 0, movedAt: null }),
      confirm: MODEL,
      backToConfirm,
      close,
    });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.result.declined")));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText(nb(tp("trash.result.done", 0, { moved: 0 })))).toBeNull();
    expect(screen.queryByText(t("trash.result.undo"))).toBeNull();
    expect(screen.queryByRole("button", { name: t("trash.result.retry") })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("trash.result.resume") }));
    expect(backToConfirm).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("declined: Escape closes the dialog (nothing is running)", () => {
    const close = vi.fn().mockResolvedValue(undefined);
    put({
      step: "declined",
      summary: makeSummary({ state: "declined", moved: 0 }),
      confirm: MODEL,
      close,
    });
    const { container } = render(<TrashMoveDialog />);
    fireEvent(
      container.querySelector("dialog") as HTMLElement,
      new Event("cancel", { cancelable: true }),
    );
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("error: an unprotected batch says it can only be confirmed from the command line", () => {
    put({
      step: "error",
      error: {
        code: "trashRefused",
        message: "english text that must not show",
        details: { reason: "unprotectedPlan" },
      },
    });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("alert")).toHaveTextContent(
      nb(errorText("trashRefused", { reason: "unprotectedPlan" })),
    );
    expect(screen.getByRole("alert")).toHaveTextContent(/ligne de commande/);
    expect(screen.queryByText(/english text/)).toBeNull();
  });

  it("result: how many are in Gmail's Trash, the way back, what vanished, and Fermer", () => {
    const close = vi.fn().mockResolvedValue(undefined);
    put({ step: "result", summary: makeSummary(), confirm: MODEL, close });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(
      nb(tp("trash.result.done", 398, { moved: 398 })),
    );
    expect(screen.getByText(nb(t("trash.result.undo")))).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: t("trash.result.retry") })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
    expect(close).toHaveBeenCalled();
  });

  it("result: a partial move names the failures and offers Relancer", () => {
    const retryMove = vi.fn().mockResolvedValue(undefined);
    put({
      step: "result",
      summary: makeSummary({ state: "aborted", moved: 384, failed: 14 }),
      confirm: MODEL,
      retryMove,
    });
    render(<TrashMoveDialog />);
    expect(
      screen.getByText(nb(tp("trash.result.partial", 14, { failed: 14 }))),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: t("trash.result.retry") }));
    expect(retryMove).toHaveBeenCalled();
  });

  it("result: a stopped move says nothing is lost and offers Relancer", () => {
    put({
      step: "result",
      stopped: true,
      summary: makeSummary({ state: "aborted", moved: 100 }),
      confirm: MODEL,
    });
    render(<TrashMoveDialog />);
    expect(screen.getByText(nb(t("trash.result.stopped")))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeInTheDocument();
  });

  it("result: nothing moved says so, without the Trash sentence", () => {
    put({
      step: "result",
      summary: makeSummary({ moved: 0, movedBytes: 0 }),
      confirm: MODEL,
    });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.result.nothing")));
    expect(screen.queryByText(t("trash.result.undo"))).toBeNull();
  });

  it("result: failed items with nothing moved never claim that nothing was moved, and relaunch stays offered", () => {
    put({
      step: "result",
      summary: makeSummary({ moved: 0, movedBytes: 0, gone: 0, protected: 0, failed: 120 }),
      confirm: MODEL,
    });
    render(<TrashMoveDialog />);
    expect(screen.queryByText(nb(t("trash.result.nothing")))).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent(
      nb(tp("trash.result.partial", 120, { failed: 120 })),
    );
    expect(screen.getByRole("status")).toHaveTextContent(/Corbeille de Gmail/);
    expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeInTheDocument();
  });

  it("result: failed items with a rest say both, and the rest sentence is plural", () => {
    put({
      step: "result",
      summary: makeSummary({ moved: 0, movedBytes: 0, gone: 0, protected: 0, failed: 120 }),
      confirm: MODEL,
      batchTotal: 600,
    });
    render(<TrashMoveDialog />);
    const text = nb(document.body.textContent ?? "");
    expect(text).toContain(nb(tp("trash.result.partial", 120, { failed: 120 })));
    expect(text).toContain(nb(tp("trash.result.rest", 480, { n: 480 })));
    expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeInTheDocument();
  });

  it("result: failed items without a rest add no rest sentence", () => {
    put({
      step: "result",
      summary: makeSummary({ moved: 0, movedBytes: 0, gone: 0, protected: 0, failed: 412 }),
      confirm: MODEL,
      batchTotal: 412,
    });
    render(<TrashMoveDialog />);
    expect(document.body.textContent).not.toContain("Il reste");
  });

  it("result: moved with a rest says the rest in the singular for one message, and offers Relancer", () => {
    put({
      step: "result",
      summary: makeSummary({ moved: 400, gone: 5, protected: 6, failed: 0 }),
      confirm: MODEL,
      batchTotal: 412,
    });
    render(<TrashMoveDialog />);
    expect(nb(document.body.textContent ?? "")).toContain(nb(tp("trash.result.rest", 1, { n: 1 })));
    expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeInTheDocument();
  });

  it("result: an unknown total says nothing about a rest, even with a confirmation in hand", () => {
    put({
      step: "result",
      summary: makeSummary({ moved: 10, gone: 0, protected: 0, failed: 0 }),
      confirm: MODEL,
      batchTotal: null,
    });
    render(<TrashMoveDialog />);
    expect(document.body.textContent).not.toContain("Il reste");
  });

  it("error: the refusal text of its reason, never the English message, no retry before a confirmation", () => {
    const error = {
      code: "trashRefused",
      message: "english text that must not show",
      details: { reason: "planExpired" },
    };
    put({ step: "error", error });
    render(<TrashMoveDialog />);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(nb(errorText("trashRefused", { reason: "planExpired" })));
    expect(alert).toHaveTextContent("expiré");
    expect(alert).not.toHaveTextContent("english text");
    expect(screen.queryByRole("button", { name: t("trash.result.retry") })).toBeNull();
  });

  it("error after the confirmation: Relancer and the note that moved mail is in Gmail's Trash", () => {
    put({
      step: "error",
      confirm: MODEL,
      error: { code: "imapProtocol", message: "x", details: null },
    });
    render(<TrashMoveDialog />);
    expect(screen.getByText(nb(t("trash.error.rerun")))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeInTheDocument();
  });

  it("names the dialog by the Trash move and its label, the label isolated", () => {
    put({ step: "planning", label: "<b>x</b>", labelDir: "auto" });
    const { container } = render(<TrashMoveDialog />);
    const dialog = container.querySelector("dialog") as HTMLElement;
    const name = document.getElementById(dialog.getAttribute("aria-labelledby") ?? "");
    expect(name).toHaveTextContent(nb(t("trash.title")));
    expect(name?.querySelector("b")).toBeNull();
    expect(name?.querySelector("bdi")?.textContent).toBe("<b>x</b>");
  });

  it("the run counters of another batch are not shown", () => {
    put({ step: "moving" });
    scanStore.setState({
      status: trashStatus("scanning", { batchId: 99, dryRun: false, verified: 50, moved: 25 }),
    });
    render(<TrashMoveDialog />);
    expect(screen.getByRole("status")).toHaveTextContent(
      nb(t("trash.run.moving", { done: 0, total: 0 })),
    );
    expect(makeRun().batchId).toBe(7);
    expect(BackendFailure).toBeDefined();
  });
});
