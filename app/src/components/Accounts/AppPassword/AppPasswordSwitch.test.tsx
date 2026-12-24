// What the finished login says after a switch of method, and the hint about the clipboard (audit S9-2, S9-3, S9-4;
// spec docs/specs/09-app-password.md D4).
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import type { ConnectedAccount, LoginStatus, ReplacedAccess } from "@/backend/types";
import { t } from "@/locale";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { nb } from "@/test/trashFixtures";
import { AccountsDialogs } from "../AccountsDialogs";

const ACCOUNT: ConnectedAccount = {
  id: 4,
  email: "me@gmail.com",
  method: "appPassword",
  credentials: "present",
  scan: null,
};
const SCAN_INITIAL = scanStore.getState();
let backend: AccountsBackend;

function finish(
  method: "oauth" | "appPassword",
  replaced: ReplacedAccess | null,
  account = ACCOUNT,
): void {
  const login = {
    ...IDLE_LOGIN,
    phase: "done",
    timeoutSecs: 300,
    account: { ...account, method },
    folders: null,
    replaced,
  } satisfies LoginStatus;
  act(() => accountsStore.setState({ dialog: "progress", login, loginMethod: method }));
}

beforeEach(() => {
  backend = {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn(),
    loginStatus: vi.fn(),
    loginCancel: vi.fn(),
    folders: vi.fn(),
    logout: vi.fn(),
    loginAppPassword: vi.fn(),
    openAppPasswordPage: vi.fn().mockResolvedValue(undefined),
  };
  scanStore.setState({ backend: null, starting: false, status: IDLE_SCAN });
  accountsStore.setState({ backend, connected: [], login: IDLE_LOGIN, dialog: "closed" });
});

afterEach(() => scanStore.setState(SCAN_INITIAL, true));

describe("after a switch", () => {
  it("Google to app password, old access revoked: nothing is promised or warned about", () => {
    render(<AccountsDialogs />);
    finish("appPassword", { method: "oauth", removedHere: true, revokedAtGoogle: true });
    expect(screen.queryByText(t("accounts.disconnect.revokeOldFailed"))).toBeNull();
    expect(screen.queryByText(nb(t("accounts.replaced.appPasswordStillWorks")))).toBeNull();
  });

  it("Google to app password, old access not revoked: says so and where to remove it", () => {
    render(<AccountsDialogs />);
    finish("appPassword", { method: "oauth", removedHere: true, revokedAtGoogle: false });
    const text = screen.getByText(t("accounts.disconnect.revokeOldFailed"));
    expect(text).toHaveAttribute("role", "alert");
    expect(text.textContent).toMatch(/Sécurité/);
  });

  it("app password to Google: the old password still works until deleted, with the button to the page", () => {
    render(<AccountsDialogs />);
    finish("oauth", { method: "appPassword", removedHere: true, revokedAtGoogle: false });
    const dialog = screen.getByRole("dialog");
    expect(
      within(dialog).getByText(nb(t("accounts.replaced.appPasswordStillWorks"))),
    ).toBeVisible();
    fireEvent.click(
      within(dialog).getByRole("button", { name: t("accounts.disconnect.openPage") }),
    );
    expect(backend.openAppPasswordPage).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["oauth", "google:"],
    ["appPassword", "apppassword:"],
  ] as const)(
    "the old %s credential could not be deleted here: the line names the entry that starts with %s",
    (old, prefix) => {
      render(<AccountsDialogs />);
      finish(old === "oauth" ? "appPassword" : "oauth", {
        method: old,
        removedHere: false,
        revokedAtGoogle: true,
      });
      const line = screen.getByText(nb(t("accounts.replaced.notRemovedHere", { prefix })));
      expect(line).toHaveAttribute("role", "alert");
      expect(line.textContent).toMatch(/Gestionnaire d’identification/);
      expect(nb(line.textContent ?? "")).toContain(`« ${prefix} »`);
      expect(line.textContent).toMatch(/\.WhosMailing/);
      expect(line.textContent).not.toContain(old === "oauth" ? "apppassword:" : "google:");
    },
  );

  it("nothing is said when the old credential was removed here", () => {
    render(<AccountsDialogs />);
    finish("appPassword", { method: "oauth", removedHere: true, revokedAtGoogle: true });
    expect(screen.queryByText(/Gestionnaire d’identification/)).toBeNull();
  });

  it("no switch: none of these notes", () => {
    render(<AccountsDialogs />);
    finish("oauth", null);
    expect(screen.queryByText(t("accounts.disconnect.revokeOldFailed"))).toBeNull();
    expect(screen.queryByText(nb(t("accounts.replaced.appPasswordStillWorks")))).toBeNull();
    expect(screen.queryByText(/Gestionnaire d’identification/)).toBeNull();
  });
});

describe("the clipboard hint", () => {
  it("shows after a password sign-in only, as a quiet hint", () => {
    render(<AccountsDialogs />);
    finish("appPassword", null);
    const hint = screen.getByText(nb(t("accounts.appPassword.clipboardHint")));
    expect(hint).not.toHaveAttribute("role");
    expect(hint.textContent).toMatch(/Windows \+ V/);
    expect(hint.textContent).not.toMatch(/copiez un autre texte/);
    act(() => accountsStore.setState({ loginMethod: "oauth" }));
    expect(screen.queryByText(nb(t("accounts.appPassword.clipboardHint")))).toBeNull();
  });
});

describe("the text that introduces the code", () => {
  it("is short and plain: what the code allows, and no longer that it only serves WhosMailing", () => {
    const text = t("accounts.appPassword.intro");
    expect(text).not.toMatch(/ne sert qu/);
    expect(text).toMatch(/Traitez-le comme un mot de passe/);
    expect(text).toMatch(/lire, envoyer, supprimer/);
    expect(text.length).toBeLessThan(180);
  });

  it("the rest is in a folded section next to the other one", () => {
    const know = t("accounts.appPassword.know");
    for (const part of [
      /pas de date d’expiration/,
      /Ne le partagez pas/,
      /l’annule/,
      /à tout moment/,
    ]) {
      expect(know).toMatch(part);
    }
    accountsStore.setState({ dialog: "form", tab: "appPassword" });
    render(<AccountsDialogs />);
    const details = screen.getByText(t("accounts.appPassword.know.title")).closest("details");
    expect(details).not.toBeNull();
    expect(details).not.toHaveAttribute("open");
    expect(within(details as HTMLElement).getByText(nb(know))).toBeInTheDocument();
    expect(
      screen.getByText(nb(t("accounts.appPassword.unavailable.title"))).closest("details"),
    ).not.toBe(details);
  });
});
