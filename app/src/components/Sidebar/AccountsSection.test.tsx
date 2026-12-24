// The accounts section of the sidebar: desktop only in browser mode, enabled on the desktop, connected cards
// under the data accounts (spec 03 section 10.2).
import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo } from "@/test/fixtures";
import { AccountsSection } from "./AccountsSection";

const DESKTOP_ONLY = "Disponible uniquement dans l\u2019application de bureau.";

function backend(): AccountsBackend {
  return {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn(),
    loginStatus: vi.fn(),
    loginCancel: vi.fn(),
    folders: vi.fn(),
    logout: vi.fn(),
    loginAppPassword: vi.fn(),
    openAppPasswordPage: vi.fn(),
  };
}

beforeEach(() => {
  viewStore.setState({ ...DEFAULT_PREFS, sources: null });
  backendStore.setState({ status: "ready", info: makeInfo(), error: null });
  accountsStore.setState({
    backend: null,
    connected: [],
    login: IDLE_LOGIN,
    dialog: "closed",
    email: "",
    formError: null,
    foldersView: null,
    disconnect: null,
  });
});

describe("AccountsSection", () => {
  it("browser mode: the add button is disabled, titled, and a visible line says why", () => {
    render(<AccountsSection />);
    const add = screen.getByRole("button", { name: "Ajouter un compte" });
    expect(add).toBeDisabled();
    expect(add).toHaveAttribute("title", DESKTOP_ONLY);
    expect(screen.getByText(DESKTOP_ONLY)).toBeVisible();
    expect(add).toHaveAccessibleDescription(DESKTOP_ONLY);
    fireEvent.click(add);
    expect(accountsStore.getState().dialog).toBe("closed");
  });

  it("desktop mode: the button is enabled, has no desktop-only line, and opens the form", () => {
    accountsStore.setState({ backend: backend() });
    render(<AccountsSection />);
    const add = screen.getByRole("button", { name: "Ajouter un compte" });
    expect(add).toBeEnabled();
    expect(add).not.toHaveAttribute("title");
    expect(screen.queryByText(DESKTOP_ONLY)).toBeNull();
    fireEvent.click(add);
    expect(accountsStore.getState().dialog).toBe("form");
  });

  it("the data account keeps its card and its disabled options button", () => {
    accountsStore.setState({ backend: backend() });
    render(<AccountsSection />);
    expect(screen.getByRole("button", { name: /D\u00e9mo/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Options du compte" })).toBeDisabled();
  });

  it("lists the connected accounts under the data accounts, before the add button", () => {
    accountsStore.setState({
      backend: backend(),
      connected: [
        { id: 1, email: "me@gmail.com", method: "oauth", credentials: "present", scan: null },
        { id: 2, email: "old@gmail.com", method: "oauth", credentials: "missing", scan: null },
      ],
    });
    render(<AccountsSection />);
    const cards = screen.getAllByTestId("connected-account");
    expect(cards).toHaveLength(2);
    expect(screen.getByText("Reconnexion n\u00e9cessaire")).toBeInTheDocument();
    const demo = screen.getByRole("button", { name: /D\u00e9mo/ });
    const add = screen.getByRole("button", { name: "Ajouter un compte" });
    expect(
      demo.compareDocumentPosition(cards[0] as HTMLElement) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(cards[1]?.compareDocumentPosition(add)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  it("connected accounts do not touch the sources filter", () => {
    accountsStore.setState({
      backend: backend(),
      connected: [
        { id: 1, email: "me@gmail.com", method: "oauth", credentials: "present", scan: null },
      ],
    });
    render(<AccountsSection />);
    fireEvent.click(screen.getByText("me@gmail.com"));
    expect(viewStore.getState().sources).toBeNull();
  });
});
