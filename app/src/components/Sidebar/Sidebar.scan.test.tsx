// The scan panel and notes inside the sidebar (spec docs/specs/04-scan.md section 11.1 points 2 and 6): the panel
// sits above the accounts, the permanent notes right under them, and neither exists without a scan backend.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import { accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { makeInfo } from "@/test/fixtures";
import { Sidebar } from "./Sidebar";

const backend = { start: vi.fn(), status: vi.fn(), cancel: vi.fn() } as unknown as ScanBackend;

beforeEach(() => {
  backendStore.setState({ status: "ready", info: makeInfo(), error: null });
  accountsStore.setState({
    connected: [
      { id: 1, email: "me@gmail.com", method: "oauth", credentials: "present", scan: null },
    ],
  });
  act(() =>
    scanStore.setState({ backend, status: IDLE_SCAN, starting: false, startingAccountId: null }),
  );
});

describe("Sidebar with the scan", () => {
  it("shows the panel before the accounts and the notes after them", () => {
    act(() =>
      scanStore.setState({
        status: { ...IDLE_SCAN, phase: "scanning", accountId: 1, percent: 10 },
      }),
    );
    render(<Sidebar />);
    const panel = screen.getByTestId("scan-progress");
    const accounts = screen.getByRole("heading", { name: "Comptes" });
    const notes = screen.getByTestId("scan-notes");
    expect(panel.compareDocumentPosition(accounts) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0);
    expect(accounts.compareDocumentPosition(notes) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0);
  });

  it("shows no panel while idle, but the notes", () => {
    render(<Sidebar />);
    expect(screen.queryByTestId("scan-progress")).toBeNull();
    expect(screen.getByTestId("scan-notes")).toBeInTheDocument();
  });

  it("shows neither in browser mode", () => {
    act(() => scanStore.setState({ backend: null }));
    render(<Sidebar />);
    expect(screen.queryByTestId("scan-progress")).toBeNull();
    expect(screen.queryByTestId("scan-notes")).toBeNull();
  });

  it("the footer button syncs the account on screen, and says why when it cannot", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    const real = scanStore.getState().start;
    render(<Sidebar />);
    const button = screen.getByRole("button", { name: "Synchroniser" });
    expect(button).toBeDisabled(); // demo data on screen
    act(() => {
      scanStore.setState({ start });
      backendStore.setState({
        info: makeInfo({
          source: { kind: "database", file: "mail.db", schemaVersion: 1 },
          accounts: [{ id: 1, email: "me@gmail.com", sources: [1] }],
        }),
      });
      accountsStore.setState({
        connected: [
          {
            id: 1,
            email: "me@gmail.com",
            method: "oauth",
            credentials: "present",
            scan: {
              complete: true,
              messages: 10,
              lastScanAt: 1,
              lastSyncAt: null,
              attachmentsDoneAt: null,
              chunksPending: 0,
              chunksFailed: 0,
              trash: null,
            },
          },
        ],
      });
    });
    expect(button).toBeEnabled();
    expect(button).not.toHaveAttribute("title");
    fireEvent.click(button);
    expect(start).toHaveBeenCalledWith(1);
    act(() => scanStore.setState({ starting: true }));
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("title", "Attendez la fin de l\u2019op\u00e9ration en cours.");
    act(() => scanStore.setState({ starting: false, start: real }));
  });
});
