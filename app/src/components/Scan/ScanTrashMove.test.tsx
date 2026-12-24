// The scan panel for a Trash move run (spec 07 section 11.2 point 4): shown only when the flow dialog is closed.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { t, tp } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import { trashStore } from "@/state/stores/trash";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { makeSummary, nb, trashStatus } from "@/test/trashFixtures";
import { ScanProgress } from "./ScanProgress";

const INITIAL = trashStore.getState();

function show(status: ReturnType<typeof trashStatus>, step: "closed" | "moving" = "closed") {
  act(() => {
    accountsStore.setState({ connected: [] });
    trashStore.setState({ step });
    scanStore.setState({ status, starting: false });
  });
}

afterEach(() => {
  trashStore.setState(INITIAL, true);
  scanStore.setState({ status: IDLE_SCAN });
});

describe("ScanProgress, kind trash", () => {
  it("shows the stage, a bar and Arrêter for a running move", () => {
    const cancel = vi.fn().mockResolvedValue(undefined);
    scanStore.setState({ cancel });
    show(
      trashStatus(
        "scanning",
        { dryRun: false, stage: "moving", verified: 398, moved: 100 },
        { percent: 25 },
      ),
    );
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent(
      nb(t("trash.run.moving", { done: 100, total: 398 })),
    );
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "25");
    fireEvent.click(screen.getByRole("button", { name: t("trash.run.stop") }));
    expect(cancel).toHaveBeenCalled();
  });

  it("is hidden while the dialog of the flow is open", () => {
    show(trashStatus("scanning", { dryRun: false }), "moving");
    const { container } = render(<ScanProgress />);
    expect(container.querySelector("section")).toBeNull();
  });

  it("shows the end: moved, the way back, partial and stopped", () => {
    show(
      trashStatus(
        "stopped",
        { dryRun: false },
        { stopReason: "cancelled" },
        makeSummary({ state: "aborted", moved: 200, failed: 3 }),
      ),
    );
    render(<ScanProgress />);
    expect(screen.getByText(nb(tp("trash.result.done", 200, { moved: 200 })))).toBeInTheDocument();
    expect(screen.getByText(nb(tp("trash.result.partial", 3, { failed: 3 })))).toBeInTheDocument();
    expect(screen.getByText(nb(t("trash.result.stopped")))).toBeInTheDocument();
  });

  it("shows the open native window: the awaiting text, no bar, Arrêter disabled", () => {
    const cancel = vi.fn().mockResolvedValue(undefined);
    scanStore.setState({ cancel });
    show(trashStatus("scanning", { dryRun: false, stage: "awaitingConfirmation" }));
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.run.awaiting")));
    expect(screen.queryByRole("progressbar")).toBeNull();
    const stop = screen.getByRole("button", { name: t("trash.run.stop") });
    expect(stop).toBeDisabled();
    fireEvent.click(stop);
    expect(cancel).not.toHaveBeenCalled();
  });

  it("a declined window says nothing was moved: no Trash sentence, no alert, no 'stopped' warning", () => {
    show(
      trashStatus(
        "stopped",
        { dryRun: false, stage: "awaitingConfirmation" },
        { stopReason: "cancelled" },
        makeSummary({ state: "declined", moved: 0, movedBytes: 0, movedAt: null }),
      ),
    );
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.result.declined")));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText(nb(t("trash.result.stopped")))).toBeNull();
    expect(screen.queryByText(nb(t("trash.result.nothing")))).toBeNull();
    expect(screen.queryByText(t("trash.result.undo"))).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
    expect(scanStore.getState().status.phase).toBe("idle");
  });

  it("shows a failure by its code and closes the panel", () => {
    show(
      trashStatus(
        "failed",
        { dryRun: false },
        { error: { code: "imapProtocol", message: "x", details: null } },
      ),
    );
    render(<ScanProgress />);
    expect(screen.getByRole("alert")).toHaveTextContent("serveur Gmail");
    fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
    expect(scanStore.getState().status.phase).toBe("idle");
  });

  it("says how many messages were never treated, from the run's total, and says nothing at zero", () => {
    show(
      trashStatus(
        "done",
        { dryRun: false, itemsTotal: 600 },
        {},
        makeSummary({ moved: 0, movedBytes: 0, gone: 0, protected: 0, failed: 120 }),
      ),
    );
    const { unmount } = render(<ScanProgress />);
    expect(nb(document.body.textContent ?? "")).toContain(
      nb(tp("trash.result.rest", 480, { n: 480 })),
    );
    expect(screen.queryByText(nb(t("trash.result.nothing")))).toBeNull();
    unmount();
    show(
      trashStatus(
        "done",
        { dryRun: false, itemsTotal: 120 },
        {},
        makeSummary({ moved: 0, movedBytes: 0, gone: 0, protected: 0, failed: 120 }),
      ),
    );
    render(<ScanProgress />);
    expect(document.body.textContent).not.toContain("pas encore été traité");
  });
});
