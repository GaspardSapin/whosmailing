// The whole flow on the mock backends (spec 07 section 11.4): the real stores, the mock Trash move and the mock scan
// sharing one slot, fake timers. Scenarios: confirm (small), confirmlarge (typed count), stopped, failed, refused.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { buildMockScan, resetMockScanSummaries } from "@/backend/scan/scan.mock";
import { buildMockTrash } from "@/backend/trash/trash.mock";
import { setMockTrashRun } from "@/backend/trash/mockSlot";
import type { MockTrashScenario } from "@/backend/trash/mockSwitch";
import type { PathStep, Query } from "@/backend/types";
import { errorText, t, tp } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import { trashStore } from "@/state/stores/trash";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { nb } from "@/test/trashFixtures";
import { TrashMoveDialog } from "./TrashMoveDialog";

const INITIAL = trashStore.getState();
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
  generation: 1,
};
const NODE: PathStep = { axis: "domain", key: 3 };

function setup(scenario: MockTrashScenario, refusalReason?: string) {
  resetMockScanSummaries();
  setMockTrashRun(null);
  trashStore.setState(INITIAL, true);
  scanStore.setState({ status: IDLE_SCAN, starting: false, pollFailures: 0 });
  scanStore.getState().attach(buildMockScan({ latencyMs: 0, startMs: 0, scenario: "normal" }));
  trashStore.getState().attach(
    buildMockTrash({
      latencyMs: 0,
      scenario,
      ...(refusalReason === undefined ? {} : { refusalReason }),
    }),
  );
  vi.spyOn(accountsStore.getState(), "refresh").mockResolvedValue(undefined);
  return render(<TrashMoveDialog />);
}

async function advance(ms: number): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function start(): Promise<void> {
  await act(async () => {
    await trashStore.getState().open(1, QUERY, NODE);
  });
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  trashStore.setState(INITIAL, true);
  scanStore.setState({ status: IDLE_SCAN });
  setMockTrashRun(null);
});

describe("the flow on the mock backends", () => {
  it("plan, verification, confirmation, move and result", async () => {
    setup("confirm");
    await start();
    expect(screen.getByRole("heading", { name: t("trash.verify.title") })).toBeInTheDocument();
    await advance(2_000);
    expect(screen.getByRole("heading", { name: t("trash.confirm.title") })).toBeInTheDocument();
    expect(screen.getByText(/^37 messages/)).toBeInTheDocument();
    expect(screen.queryByRole("textbox")).toBeNull();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    });
    await advance(1_000);
    expect(screen.getByRole("button", { name: t("trash.run.stop") })).toBeInTheDocument();
    await advance(6_000);
    expect(screen.getByRole("status")).toHaveTextContent(
      nb(tp("trash.result.done", 37, { moved: 37 })),
    );
    expect(screen.getByText(t("trash.result.undo").replace(/\u00a0/g, " "))).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
    });
    expect(trashStore.getState().step).toBe("closed");
    expect(scanStore.getState().status.phase).toBe("idle");
  });

  it("confirmlarge asks to type the count before the button works", async () => {
    setup("confirmlarge");
    await start();
    await advance(3_000);
    const go = screen.getByRole("button", { name: t("trash.confirm.continue") });
    expect(go).toBeDisabled();
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "24310" } });
    expect(go).toBeEnabled();
  });

  it("Stop during the move ends on the stopped result with Relancer, then the move resumes", async () => {
    setup("applying");
    await start();
    await advance(3_000);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    });
    await advance(5_000);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.run.stop") }));
    });
    await advance(600);
    expect(screen.getByText(nb(t("trash.result.stopped")))).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.result.retry") }));
    });
    expect(trashStore.getState().step).toBe("moving");
  });

  it("awaiting: the open window is announced and Arrêter stays disabled while it lasts", async () => {
    setup("awaiting");
    await start();
    await advance(3_000);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    });
    await advance(5_000);
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.run.awaiting")));
    expect(screen.getByRole("button", { name: t("trash.run.stop") })).toBeDisabled();
    await advance(600_000);
    expect(trashStore.getState().step).toBe("moving");
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.run.awaiting")));
  });

  it("declined: nothing was moved, it is neither a result nor an error, and Reprendre goes back", async () => {
    setup("declined");
    await start();
    await advance(3_000);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    });
    await advance(5_000);
    await advance(2_000);
    expect(trashStore.getState().step).toBe("declined");
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.result.declined")));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText(nb(t("trash.result.undo")))).toBeNull();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.result.resume") }));
    });
    expect(trashStore.getState().step).toBe("confirm");
    expect(screen.getByRole("button", { name: t("trash.confirm.continue") })).toBeEnabled();
  });

  it("unprotected: the verification says the batch can only be confirmed from the command line", async () => {
    setup("unprotected");
    await start();
    await advance(100);
    expect(screen.getByRole("alert")).toHaveTextContent(
      nb(errorText("trashRefused", { reason: "unprotectedPlan" })),
    );
    expect(screen.queryByRole("button", { name: t("trash.result.retry") })).toBeNull();
  });

  it("a refused plan shows the text of its reason", async () => {
    setup("plantoolarge");
    await start();
    expect(screen.getByRole("alert")).toHaveTextContent(
      nb(errorText("trashRefused", { reason: "planTooLarge" })),
    );
  });

  it("a verification that fails shows the protocol error and no confirmation", async () => {
    setup("mismatch");
    await start();
    await advance(3_000);
    expect(screen.getByRole("alert")).toHaveTextContent(errorText("imapProtocol", null));
    expect(screen.queryByRole("button", { name: /Envoyer/ })).toBeNull();
  });

  it("a move that fails shows the error with Relancer", async () => {
    setup("failed");
    await start();
    await advance(3_000);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    });
    await advance(9_000);
    expect(screen.getByRole("alert")).toHaveTextContent(errorText("imapProtocol", null));
    expect(screen.getByRole("button", { name: t("trash.result.retry") })).toBeInTheDocument();
  });

  it("Annuler during a long verification stops it and closes the dialog", async () => {
    setup("verifying");
    await start();
    await advance(5_000);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.cancel") }));
    });
    await advance(600);
    expect(trashStore.getState().step).toBe("closed");
  });
});
