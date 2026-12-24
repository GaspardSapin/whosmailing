// The panel of batches (spec 07 section 11.2 point 6): staged and history, Reprendre, hostile labels, a failed read.
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ConnectedAccount } from "@/backend/types";
import { errorText, t } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { trashStore } from "@/state/stores/trash";
import { viewStore, DEFAULT_PREFS } from "@/state/stores/view";
import { makeInfo } from "@/test/fixtures";
import { makeBatch } from "@/test/trashFixtures";
import { isResumable, TrashMovePanel } from "./TrashMovePanel";

const INITIAL = trashStore.getState();
const NOW = 1_800_000_000;

const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: {
    messages: 10,
    complete: true,
    lastScanAt: 1,
    lastSyncAt: null,
    attachmentsDoneAt: null,
    chunksPending: 0,
    chunksFailed: 0,
    trash: null,
  },
};

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW * 1000);
  trashStore.setState(INITIAL, true);
  trashStore.setState({ backend: { plan: vi.fn(), batches: vi.fn(), apply: vi.fn() } });
  act(() => {
    viewStore.setState({ ...DEFAULT_PREFS, sources: null });
    backendStore.setState({
      status: "ready",
      info: makeInfo({
        source: { kind: "database", file: "whosmailing.db", schemaVersion: 1 },
        accounts: [{ id: 1, email: "me@gmail.com", sources: [0] }],
      }),
    });
    accountsStore.setState({ connected: [ME] });
  });
});
afterEach(() => {
  vi.useRealTimers();
  trashStore.setState(INITIAL, true);
});

function open(list: ReturnType<typeof makeBatch>[], extra = {}) {
  act(() =>
    trashStore.setState({
      panelOpen: true,
      batches: { status: "ready", list, error: null, loadedAtMs: NOW * 1000 },
      ...extra,
    }),
  );
}

describe("isResumable", () => {
  it("a fresh draft and a confirmed unfinished batch are; expired, done, superseded are not", () => {
    expect(isResumable(makeBatch({ createdAt: NOW - 10 }), NOW)).toBe(true);
    expect(isResumable(makeBatch({ createdAt: NOW - 90_000 }), NOW)).toBe(false);
    expect(isResumable(makeBatch({ state: "done", confirmedAt: 1 }), NOW)).toBe(false);
    expect(isResumable(makeBatch({ state: "aborted", confirmedAt: 5 }), NOW)).toBe(true);
    expect(isResumable(makeBatch({ state: "aborted", confirmedAt: null }), NOW)).toBe(false);
    expect(isResumable(makeBatch({ state: "running", confirmedAt: 5 }), NOW)).toBe(true);
  });
});

describe("TrashMovePanel", () => {
  it("renders nothing while closed", () => {
    const { container } = render(<TrashMovePanel />);
    expect(container.querySelector("dialog")).toBeNull();
  });

  it("lists the staged draft with Reprendre and the history without", () => {
    open([
      makeBatch({ id: 9, createdAt: NOW - 100 }),
      makeBatch({ id: 3, state: "done", label: "old.example", confirmedAt: 1, moved: 1820 }),
    ]);
    render(<TrashMovePanel />);
    expect(screen.getByRole("heading", { name: t("trash.panel.staged") })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: t("trash.panel.history") })).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: t("trash.panel.resume") })).toHaveLength(1);
    expect(screen.getByText(t("trash.state.done"))).toBeInTheDocument();
    expect(screen.getByText(/1\s820 déplacés/)).toBeInTheDocument();
  });

  it("Reprendre verifies the batch again through the store", () => {
    const resume = vi.fn().mockResolvedValue(undefined);
    const batch = makeBatch({ id: 9, createdAt: NOW - 100 });
    open([batch], { resume });
    render(<TrashMovePanel />);
    fireEvent.click(screen.getByRole("button", { name: t("trash.panel.resume") }));
    expect(resume).toHaveBeenCalledWith(1, batch);
  });

  it("renders a hostile label as text in a left-to-right bdi", () => {
    const hostile = "<img src=x onerror=alert(1)>";
    open([makeBatch({ label: hostile, createdAt: NOW - 5 })]);
    const { container } = render(<TrashMovePanel />);
    expect(container.querySelector("img")).toBeNull();
    const bdi = [...container.querySelectorAll("bdi")].find((b) => b.textContent === hostile);
    expect(bdi?.getAttribute("dir")).toBe("ltr");
  });

  it("says when there is no batch, and shows a failed read by its code", () => {
    open([]);
    const { rerender } = render(<TrashMovePanel />);
    expect(screen.getByText(t("trash.panel.empty"))).toBeInTheDocument();
    act(() =>
      trashStore.setState({
        batches: {
          status: "error",
          list: [],
          error: { code: "store", message: "x", details: null },
          loadedAtMs: NOW * 1000,
        },
      }),
    );
    rerender(<TrashMovePanel />);
    expect(screen.getByRole("alert")).toHaveTextContent(errorText("store", null));
  });

  it("Fermer closes the panel; it hides while the dialog flow is open", () => {
    open([]);
    const { container } = render(<TrashMovePanel />);
    fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
    expect(trashStore.getState().panelOpen).toBe(false);
    open([], { step: "planning" });
    expect(container.querySelector("dialog")).toBeNull();
    expect(within(document.body).queryByText(t("trash.panel.title"))).toBeNull();
  });
});
