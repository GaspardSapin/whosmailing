// What the app password changes on the account card, in the disconnect confirmation and in the OAuth help
// (spec docs/specs/09-app-password.md sections 9.1 and 17, D6, D15, I69).
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import type { ConnectedAccount } from "@/backend/types";
import { errorText, t } from "@/locale";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { nb } from "@/test/trashFixtures";
import { ScanProgress } from "@/components/Scan/ScanProgress";
import { OAuthClientHelp } from "@/components/Welcome/OAuthClientHelp";
import { AccountsDialogs } from "../AccountsDialogs";
import { ConnectedAccountCard } from "../ConnectedAccountCard";

const PASSWORD: ConnectedAccount = {
  id: 2,
  email: "me@gmail.com",
  method: "appPassword",
  credentials: "present",
  scan: null,
};
const GOOGLE: ConnectedAccount = { ...PASSWORD, id: 3, method: "oauth" };
const REJECTED: ConnectedAccount = { ...PASSWORD, credentials: "rejected" };

const SCAN_INITIAL = scanStore.getState();
let backend: AccountsBackend;

beforeEach(() => {
  backend = {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn(),
    loginStatus: vi.fn(),
    loginCancel: vi.fn(),
    folders: vi.fn(),
    logout: vi
      .fn()
      .mockResolvedValue({ revoked: false, credentialsDeleted: true, method: "appPassword" }),
    loginAppPassword: vi.fn(),
    openAppPasswordPage: vi.fn().mockResolvedValue(undefined),
  };
  accountsStore.setState({
    backend,
    connected: [PASSWORD],
    login: IDLE_LOGIN,
    dialog: "closed",
    email: "",
    formError: null,
    tab: "appPassword",
    loginMethod: "oauth",
    foldersView: null,
    disconnect: null,
  });
});

describe("the card", () => {
  it("shows the method badge of each way", () => {
    const { rerender } = render(<ConnectedAccountCard account={PASSWORD} />);
    expect(screen.getByTestId("method-badge")).toHaveTextContent(
      t("accounts.method.badge.appPassword"),
    );
    rerender(<ConnectedAccountCard account={GOOGLE} />);
    expect(screen.getByTestId("method-badge")).toHaveTextContent(t("accounts.method.badge.google"));
  });

  it("a refused password says so, hides the scan lines and offers a new password at once", () => {
    render(<ConnectedAccountCard account={REJECTED} />);
    const card = screen.getByTestId("connected-account");
    expect(card).toHaveTextContent(nb(t("accounts.credentialsRejected")));
    expect(card).not.toHaveTextContent(t("accounts.connected"));
    fireEvent.click(within(card).getByRole("button", { name: t("accounts.menu.newPassword") }));
    expect(accountsStore.getState()).toMatchObject({
      dialog: "form",
      tab: "appPassword",
      email: "me@gmail.com",
    });
  });

  it("the menu of a refused account has the new-password item, not folders", () => {
    render(<ConnectedAccountCard account={REJECTED} />);
    fireEvent.click(screen.getByRole("button", { name: t("sidebar.accountOptions") }));
    const items = screen.getAllByRole("menuitem").map((i) => i.textContent);
    expect(items).toContain(t("accounts.menu.newPassword"));
    expect(items).not.toContain(t("accounts.menu.folders"));
  });

  it("Se reconnecter opens the tab of the account's own way", () => {
    const { rerender } = render(<ConnectedAccountCard account={PASSWORD} />);
    fireEvent.click(screen.getByRole("button", { name: t("sidebar.accountOptions") }));
    fireEvent.click(screen.getByRole("menuitem", { name: t("accounts.menu.reconnect") }));
    expect(accountsStore.getState().tab).toBe("appPassword");
    rerender(<ConnectedAccountCard account={GOOGLE} />);
    fireEvent.click(screen.getByRole("button", { name: t("sidebar.accountOptions") }));
    fireEvent.click(screen.getByRole("menuitem", { name: t("accounts.menu.reconnect") }));
    expect(accountsStore.getState().tab).toBe("google");
  });
});

describe("the card of a refused password and its scan buttons", () => {
  const SCANNED: ConnectedAccount = {
    ...REJECTED,
    scan: {
      messages: 12,
      complete: true,
      lastScanAt: 1_800_000_000,
      lastSyncAt: null,
      attachmentsDoneAt: 1_800_000_100,
      chunksPending: 0,
      chunksFailed: 0,
      trash: null,
    },
  };

  beforeEach(() => {
    scanStore.setState({ backend: {} as never, starting: false, status: IDLE_SCAN });
  });
  afterEach(() => scanStore.setState(SCAN_INITIAL, true));

  it("Synchroniser and the attachments pass are disabled with the reason; the results stay viewable", () => {
    render(<ConnectedAccountCard account={SCANNED} />);
    expect(screen.getByRole("button", { name: t("scan.view") })).toBeEnabled();
    const sync = screen.getByRole("button", { name: t("scan.sync") });
    const attachments = screen.getByRole("button", { name: t("accounts.attachments.update") });
    for (const button of [sync, attachments]) {
      expect(button).toBeDisabled();
      expect(button).toHaveAttribute("title", t("accounts.rejectedHint"));
    }
    expect(screen.getByRole("button", { name: t("accounts.menu.newPassword") })).toBeEnabled();
  });

  it("an account never scanned cannot start a scan while its password is refused", () => {
    render(<ConnectedAccountCard account={REJECTED} />);
    expect(screen.getByRole("button", { name: t("scan.start") })).toBeDisabled();
  });

  it("a card with a good password keeps every button", () => {
    render(<ConnectedAccountCard account={{ ...SCANNED, credentials: "present" }} />);
    for (const name of [t("scan.view"), t("scan.sync"), t("accounts.attachments.update")]) {
      expect(screen.getByRole("button", { name })).toBeEnabled();
    }
  });
});

describe("the disconnect confirmation of an app-password account", () => {
  it("says WhosMailing cannot remove the password at Google, offers Google's page, and never claims a revocation", async () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().askDisconnect(PASSWORD));
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveTextContent(nb(t("accounts.disconnect.confirmAppPassword")));
    expect(dialog).not.toHaveTextContent("Retirer chez Google l’accès");
    await act(async () => {
      fireEvent.click(
        within(dialog).getByRole("button", { name: t("accounts.disconnect.openPage") }),
      );
    });
    expect(backend.openAppPasswordPage).toHaveBeenCalledTimes(1);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: t("accounts.menu.disconnect") }));
    });
    const done = screen.getByRole("dialog");
    expect(done).toHaveTextContent(t("accounts.disconnect.doneAppPassword"));
    expect(done).not.toHaveTextContent(t("accounts.disconnect.revokeFailed"));
    expect(
      within(done).getByRole("button", { name: t("accounts.disconnect.openPage") }),
    ).toBeEnabled();
  });

  it("an OAuth account keeps its own text", () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().askDisconnect(GOOGLE));
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "Retirer chez Google l’accès de WhosMailing",
    );
    expect(screen.queryByRole("button", { name: t("accounts.disconnect.openPage") })).toBeNull();
  });
});

describe("the OAuth help", () => {
  it("points to the simpler way: one click to the app-password tab, in the form and after a failure", () => {
    render(<OAuthClientHelp />);
    act(() => accountsStore.setState({ dialog: "form", tab: "google" }));
    fireEvent.click(screen.getByRole("button", { name: t("oauthHelp.usePassword") }));
    expect(accountsStore.getState().tab).toBe("appPassword");
    act(() => accountsStore.setState({ dialog: "progress", tab: "google", email: "me@gmail.com" }));
    fireEvent.click(screen.getByRole("button", { name: t("oauthHelp.usePassword") }));
    expect(accountsStore.getState()).toMatchObject({
      dialog: "form",
      tab: "appPassword",
      email: "me@gmail.com",
    });
  });
});

describe("the French text of a refused password", () => {
  it("does not send people to an IMAP setting Gmail no longer has", () => {
    const text = t("error.appPasswordRejected");
    expect(text).not.toMatch(/IMAP|POP|Transfert/);
    expect(text).toMatch(/Vérifiez l’adresse/);
    expect(text).toMatch(/créez un nouveau mot de passe/);
    expect(text).toMatch(/collez-le/);
  });
});

describe("an app-password account whose password is gone from this PC", () => {
  const MISSING: ConnectedAccount = { ...PASSWORD, credentials: "missing" };

  it("the card asks for a new password, with the same action as a refused one", () => {
    render(<ConnectedAccountCard account={MISSING} />);
    const card = screen.getByTestId("connected-account");
    expect(card).toHaveTextContent(nb(t("accounts.credentialsMissing.appPassword")));
    expect(card).not.toHaveTextContent(t("accounts.credentialsMissing"));
    fireEvent.click(within(card).getByRole("button", { name: t("accounts.menu.newPassword") }));
    expect(accountsStore.getState().dialog).toBe("form");
    expect(accountsStore.getState().tab).toBe("appPassword");
  });

  it("a Google account keeps the reconnection text and no password button", () => {
    render(<ConnectedAccountCard account={{ ...GOOGLE, credentials: "missing" }} />);
    const card = screen.getByTestId("connected-account");
    expect(card).toHaveTextContent(t("accounts.credentialsMissing"));
    expect(within(card).queryByRole("button", { name: t("accounts.menu.newPassword") })).toBeNull();
  });

  it("authRevoked has its own text, with no 7 days, no OAuth and no Google sign-in", () => {
    const own = errorText("authRevoked", null, "appPassword");
    expect(own).toBe(t("error.authRevoked.appPassword"));
    expect(own).toMatch(/n’est plus enregistré sur cet ordinateur/);
    expect(own).not.toMatch(/7 jours|OAuth|test chez Google|jeton|token/i);
    expect(errorText("authRevoked", null, "oauth")).toBe(t("error.authRevoked"));
    expect(errorText("authRevoked", null)).toBe(t("error.authRevoked"));
    expect(errorText("imapAuthFailed", null, "appPassword")).not.toMatch(/IMAP/);
    expect(errorText("networkUnavailable", null, "appPassword")).toBe(
      t("error.networkUnavailable"),
    );
  });

  it("a failed login by app password shows the app-password text, not the OAuth one", () => {
    accountsStore.setState({
      dialog: "progress",
      loginMethod: "appPassword",
      login: {
        ...IDLE_LOGIN,
        phase: "failed",
        error: { code: "authRevoked", message: "", details: null },
      },
    });
    render(<AccountsDialogs />);
    expect(screen.getByRole("alert")).toHaveTextContent(nb(t("error.authRevoked.appPassword")));
  });

  it("a failed scan of that account shows the app-password text, a Google account the old one", () => {
    const failed = (accountId: number) =>
      scanStore.setState({
        status: {
          ...IDLE_SCAN,
          phase: "failed",
          kind: "scan",
          accountId,
          error: { code: "authRevoked", message: "", details: null },
        },
      });
    accountsStore.setState({ connected: [PASSWORD, GOOGLE] });
    failed(2);
    const { unmount } = render(<ScanProgress />);
    expect(screen.getByRole("alert")).toHaveTextContent(nb(t("error.authRevoked.appPassword")));
    unmount();
    failed(3);
    render(<ScanProgress />);
    expect(screen.getByRole("alert")).toHaveTextContent(nb(t("error.authRevoked")));
  });
});
