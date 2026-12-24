// The scan line and the sign-out lock of the connected account card (spec docs/specs/04-scan.md section 11.1
// points 1 and 7).
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import type { ConnectedAccount, ScanStatus, ScanSummary } from "@/backend/types";
import { accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { ConnectedAccountCard } from "./ConnectedAccountCard";

function account(scan: ScanSummary | null, over: Partial<ConnectedAccount> = {}): ConnectedAccount {
  return { id: 4, email: "me@gmail.com", method: "oauth", credentials: "present", scan, ...over };
}

const SUMMARY: ScanSummary = {
  messages: 12_000,
  complete: true,
  lastScanAt: 1_796_461_800,
  lastSyncAt: null,
  attachmentsDoneAt: null,
  trash: null,
  chunksPending: 0,
  chunksFailed: 0,
};

function put(status: ScanStatus = IDLE_SCAN, starting = false): void {
  act(() =>
    scanStore.setState({
      backend: { start: vi.fn(), status: vi.fn(), cancel: vi.fn() } as unknown as ScanBackend,
      status,
      starting,
      startingAccountId: null,
      refusal: null,
    }),
  );
}

function openMenu(): HTMLElement {
  fireEvent.click(screen.getByRole("button", { name: "Options du compte" }));
  return screen.getByRole("menu");
}

beforeEach(() => {
  accountsStore.setState({ connected: [], disconnect: null, backend: null });
  put();
});

describe("the scan line", () => {
  it("says never scanned", () => {
    render(<ConnectedAccountCard account={account(null)} />);
    expect(screen.getByText("Jamais analysé")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Analyser" })).toBeInTheDocument();
  });

  it("counts the messages of a complete scan, with the French plural", () => {
    const { rerender } = render(<ConnectedAccountCard account={account(SUMMARY)} />);
    expect(screen.getByText(/12\s000 messages analysés/)).toBeInTheDocument();
    rerender(<ConnectedAccountCard account={account({ ...SUMMARY, messages: 1 })} />);
    expect(screen.getByText("1 message analysé")).toBeInTheDocument();
    rerender(<ConnectedAccountCard account={account({ ...SUMMARY, messages: 0 })} />);
    expect(screen.getByText("0 message analysé")).toBeInTheDocument();
  });

  it("shows the date of the later of the last scan and the last sync", () => {
    const { rerender } = render(<ConnectedAccountCard account={account(SUMMARY)} />);
    expect(screen.getByText(/Synchronisé le .*2026/)).toBeInTheDocument();
    expect(screen.getByText(/Synchronisé le .*déc\./)).toBeInTheDocument();
    // 1,797,100,000 s is 2026-12-12: a later sync wins over the 2026-12-05 scan.
    rerender(<ConnectedAccountCard account={account({ ...SUMMARY, lastSyncAt: 1_797_100_000 })} />);
    expect(screen.getByText(/Synchronisé le 12 déc\. 2026/)).toBeInTheDocument();
    rerender(<ConnectedAccountCard account={account({ ...SUMMARY, lastScanAt: null })} />);
    expect(screen.queryByText(/Synchronisé le/)).toBeNull();
    rerender(<ConnectedAccountCard account={account({ ...SUMMARY, complete: false })} />);
    expect(screen.queryByText(/Synchronisé le/)).toBeNull();
  });

  it("offers Synchroniser, not Analyser à nouveau, for a complete scan", () => {
    render(<ConnectedAccountCard account={account(SUMMARY)} />);
    expect(screen.getByRole("button", { name: "Synchroniser" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Analyser à nouveau" })).toBeNull();
  });

  it("says incomplete, with the resume button", () => {
    render(
      <ConnectedAccountCard account={account({ ...SUMMARY, complete: false, chunksPending: 2 })} />,
    );
    expect(screen.getByText("Analyse incomplète")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reprendre l’analyse" })).toBeInTheDocument();
  });

  it("has no scan line and no button when the credentials are missing", () => {
    render(
      <ConnectedAccountCard account={account(null, { method: "oauth", credentials: "missing" })} />,
    );
    expect(screen.queryByText("Jamais analysé")).toBeNull();
    expect(screen.queryByRole("button", { name: "Analyser" })).toBeNull();
    expect(screen.getByText("Reconnexion nécessaire")).toBeInTheDocument();
  });
});

describe("signing out while the scan runs", () => {
  const running: ScanStatus = { ...IDLE_SCAN, phase: "scanning", accountId: 4 };

  it("disables Se déconnecter on the account being scanned, with the reason", () => {
    put(running);
    render(<ConnectedAccountCard account={account(null)} />);
    const menu = openMenu();
    const item = within(menu).getByRole("menuitem", { name: "Se déconnecter" });
    expect(item).toBeDisabled();
    expect(item).toHaveAttribute("title", "Une analyse est déjà en cours.");
    expect(within(menu).getByRole("menuitem", { name: "Se reconnecter" })).toBeEnabled();
  });

  it("also while the scan of this account is starting", () => {
    act(() => scanStore.setState({ starting: true, startingAccountId: 4 }));
    render(<ConnectedAccountCard account={account(null)} />);
    expect(within(openMenu()).getByRole("menuitem", { name: "Se déconnecter" })).toBeDisabled();
  });

  it("leaves the other accounts alone", () => {
    put({ ...running, accountId: 9 });
    render(<ConnectedAccountCard account={account(null)} />);
    expect(within(openMenu()).getByRole("menuitem", { name: "Se déconnecter" })).toBeEnabled();
  });

  it("is enabled again once the scan is over, and asks for the confirmation", () => {
    put({ ...running, phase: "done" });
    render(<ConnectedAccountCard account={account(null)} />);
    const item = within(openMenu()).getByRole("menuitem", { name: "Se déconnecter" });
    expect(item).toBeEnabled();
    fireEvent.click(item);
    expect(accountsStore.getState().disconnect?.account.id).toBe(4);
  });
});
