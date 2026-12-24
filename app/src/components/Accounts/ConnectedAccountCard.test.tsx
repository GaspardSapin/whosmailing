// The connected account card and the disconnect confirmation (spec 03 section 14).
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import type { ConnectedAccount } from "@/backend/types";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { AccountsDialogs } from "./AccountsDialogs";
import { ConnectedAccountCard } from "./ConnectedAccountCard";

const OK: ConnectedAccount = {
  id: 4,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};
const REVOKED: ConnectedAccount = {
  id: 5,
  email: "old@gmail.com",
  method: "oauth",
  credentials: "missing",
  scan: null,
};

let backend: AccountsBackend;

beforeEach(() => {
  backend = {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn(),
    loginStatus: vi.fn(),
    loginCancel: vi.fn(),
    folders: vi.fn().mockResolvedValue({
      folders: [],
      missingSpecialUse: [],
      dropped: 0,
      capabilities: [],
    }),
    logout: vi.fn().mockResolvedValue({ revoked: true, credentialsDeleted: true, method: "oauth" }),
    loginAppPassword: vi.fn(),
    openAppPasswordPage: vi.fn(),
  };
  accountsStore.setState({
    backend,
    connected: [OK],
    login: IDLE_LOGIN,
    dialog: "closed",
    email: "",
    formError: null,
    foldersView: null,
    disconnect: null,
  });
});

function openMenu(): HTMLElement {
  fireEvent.click(screen.getByRole("button", { name: "Options du compte" }));
  return screen.getByRole("menu");
}

describe("ConnectedAccountCard", () => {
  it("shows the address in a ltr isolate and the Connecté state", () => {
    render(<ConnectedAccountCard account={OK} />);
    const email = screen.getByText("me@gmail.com");
    expect(email.tagName).toBe("BDI");
    expect(email).toHaveAttribute("dir", "ltr");
    expect(screen.getByText("Connect\u00e9")).toBeInTheDocument();
  });

  it("shows Reconnexion nécessaire when the credentials are missing, and no folders item", () => {
    render(<ConnectedAccountCard account={REVOKED} />);
    expect(screen.getByText("Reconnexion n\u00e9cessaire")).toBeInTheDocument();
    openMenu();
    expect(screen.queryByRole("menuitem", { name: "Voir les dossiers" })).toBeNull();
    expect(screen.getByRole("menuitem", { name: "Se reconnecter" })).toBeInTheDocument();
  });

  it("renders a hostile address as text", () => {
    const hostile = { ...OK, email: "\u05d0<b>x</b>@evil.test" };
    render(<ConnectedAccountCard account={hostile} />);
    expect(screen.getByText(hostile.email)).toHaveAttribute("dir", "ltr");
    expect(document.querySelector("b")).toBeNull();
  });

  it("opens a menu with the three items; Escape closes it and returns the focus", () => {
    render(<ConnectedAccountCard account={OK} />);
    const button = screen.getByRole("button", { name: "Options du compte" });
    expect(button).toHaveAttribute("aria-expanded", "false");
    const menu = openMenu();
    expect(button).toHaveAttribute("aria-expanded", "true");
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual([
      "Voir les dossiers",
      "Se reconnecter",
      "Se d\u00e9connecter",
    ]);
    expect(screen.getAllByRole("menuitem")[0]).toHaveFocus();
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(screen.getAllByRole("menuitem")[1]).toHaveFocus();
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    expect(screen.getAllByRole("menuitem")[2]).toHaveFocus();
    fireEvent.keyDown(menu, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button).toHaveFocus();
  });

  it("closes on a pointer press outside", () => {
    render(<ConnectedAccountCard account={OK} />);
    openMenu();
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("Voir les dossiers opens the folders dialog", async () => {
    accountsStore.setState({ connected: [OK] });
    render(
      <>
        <ConnectedAccountCard account={OK} />
        <AccountsDialogs />
      </>,
    );
    openMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Voir les dossiers" }));
    });
    expect(backend.folders).toHaveBeenCalledWith(4);
    expect(screen.getByRole("dialog", { name: "Dossiers" })).toBeInTheDocument();
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("Se reconnecter opens the form with the address", () => {
    render(
      <>
        <ConnectedAccountCard account={REVOKED} />
        <AccountsDialogs />
      </>,
    );
    openMenu();
    fireEvent.click(screen.getByRole("menuitem", { name: "Se reconnecter" }));
    expect(screen.getByLabelText("Adresse Gmail")).toHaveValue("old@gmail.com");
  });
});

describe("DisconnectConfirm", () => {
  function disconnect(): void {
    render(
      <>
        <ConnectedAccountCard account={OK} />
        <AccountsDialogs />
      </>,
    );
    openMenu();
    fireEvent.click(screen.getByRole("menuitem", { name: "Se d\u00e9connecter" }));
  }

  it("asks first, with the address isolated in the sentence, and nothing happens on Annuler", () => {
    disconnect();
    const dialog = screen.getByRole("dialog", { name: "Se d\u00e9connecter" });
    expect(dialog.textContent).toContain(
      "Retirer chez Google l\u2019acc\u00e8s de WhosMailing \u00e0 me@gmail.com et supprimer de cet ordinateur les informations de connexion\u00a0?",
    );
    expect(within(dialog).getByText("me@gmail.com")).toHaveAttribute("dir", "ltr");
    fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(backend.logout).not.toHaveBeenCalled();
  });

  it("keeps a hostile address out of the French text flow", () => {
    const hostile = { ...OK, email: "\u05d0@evil.test" };
    accountsStore.setState({ connected: [hostile] });
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().askDisconnect(hostile));
    const bdi = screen.getByText(hostile.email);
    expect(bdi.tagName).toBe("BDI");
    expect(bdi).toHaveAttribute("dir", "ltr");
  });

  it("confirms, logs out, and reports the result", async () => {
    disconnect();
    await act(async () => {
      fireEvent.click(
        screen.getAllByRole("button", { name: "Se d\u00e9connecter" })[0] as HTMLElement,
      );
    });
    expect(backend.logout).toHaveBeenCalledWith(4);
    expect(screen.getByRole("status")).toHaveTextContent("Compte d\u00e9connect\u00e9.");
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Fermer" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says so when Google could not be reached to revoke the access", async () => {
    vi.mocked(backend.logout).mockResolvedValueOnce({
      revoked: false,
      credentialsDeleted: true,
      method: "oauth",
    });
    disconnect();
    await act(async () => {
      fireEvent.click(
        screen.getAllByRole("button", { name: "Se d\u00e9connecter" })[0] as HTMLElement,
      );
    });
    expect(screen.getByRole("alert").textContent).toBe(
      "L\u2019acc\u00e8s n\u2019a pas pu \u00eatre retir\u00e9 chez Google\u00a0; vous pouvez le retirer vous-m\u00eame dans les r\u00e9glages de votre compte Google. Les informations de connexion sont supprim\u00e9es de cet ordinateur.",
    );
  });

  it("shows the French error when the logout fails", async () => {
    vi.mocked(backend.logout).mockRejectedValueOnce({
      code: "keyringUnavailable",
      message: "ENGLISH-MESSAGE",
      details: null,
    });
    disconnect();
    await act(async () => {
      fireEvent.click(
        screen.getAllByRole("button", { name: "Se d\u00e9connecter" })[0] as HTMLElement,
      );
    });
    expect(screen.getByRole("alert").textContent).toContain(
      "Le coffre de mots de passe du syst\u00e8me est inaccessible",
    );
    expect(document.body.textContent).not.toContain("ENGLISH-MESSAGE");
  });
});
