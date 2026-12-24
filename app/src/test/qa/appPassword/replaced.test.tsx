// QA step 9, UI: what the page says after a login that replaced the other method (spec 09 D4, section 11 point 5),
// the "À savoir sur ce code" section, and the switch notes of the form. Driven through the store and the real
// components; no exact sentence is pinned, only which text appears, which never does, and what it never claims.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import type { ConnectedAccount, LoginStatus, ReplacedAccess } from "@/backend/types";
import { AccountsDialogs } from "@/components/Accounts/AccountsDialogs";
import { t } from "@/locale";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";

const ADDRESS = "me@gmail.com";

function account(method: ConnectedAccount["method"]): ConnectedAccount {
  return { id: 1, email: ADDRESS, method, credentials: "present", scan: null };
}

function done(replaced: ReplacedAccess | null, method: ConnectedAccount["method"]): LoginStatus {
  return {
    ...IDLE_LOGIN,
    phase: "done",
    timeoutSecs: 90,
    account: account(method),
    folders: null,
    replaced,
  };
}

function backend(): AccountsBackend {
  return {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn(),
    loginStatus: vi.fn().mockResolvedValue(IDLE_LOGIN),
    loginCancel: vi.fn(),
    folders: vi.fn(),
    logout: vi.fn(),
    loginAppPassword: vi.fn(),
    openAppPasswordPage: vi.fn().mockResolvedValue(undefined),
  };
}

beforeEach(() => {
  accountsStore.setState({
    backend: backend(),
    connected: [],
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
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function showDone(
  replaced: ReplacedAccess | null,
  method: ConnectedAccount["method"],
): HTMLElement {
  render(<AccountsDialogs />);
  act(() => {
    accountsStore.setState({
      dialog: "progress",
      loginMethod: method,
      login: done(replaced, method),
    });
  });
  return screen.getByRole("dialog");
}

const STILL_WORKS = (): string => t("accounts.replaced.appPasswordStillWorks");
const REVOKE_FAILED = (): string => t("accounts.disconnect.revokeOldFailed");
const norm = (s: string): string => s.replace(/\s/g, " ");

describe("what the page says about the access a login replaced", () => {
  it("a first login or the same method again says nothing about an old access", () => {
    const dialog = showDone(null, "appPassword");
    const text = norm(dialog.textContent ?? "");
    expect(text).not.toContain(norm(STILL_WORKS()));
    expect(text).not.toContain(norm(REVOKE_FAILED()));
  });

  it("Google replaced by a password, grant revoked: no warning about the old Google access", () => {
    const dialog = showDone(
      { method: "oauth", removedHere: true, revokedAtGoogle: true },
      "appPassword",
    );
    const text = norm(dialog.textContent ?? "");
    expect(text).not.toContain(norm(REVOKE_FAILED()));
    expect(text).not.toContain(norm(STILL_WORKS()));
  });

  it("Google replaced by a password, grant NOT confirmed revoked (offline): the page says to remove it at Google", () => {
    const dialog = showDone(
      { method: "oauth", removedHere: true, revokedAtGoogle: false },
      "appPassword",
    );
    expect(norm(dialog.textContent ?? "")).toContain(norm(REVOKE_FAILED()));
    expect(norm(dialog.textContent ?? "")).not.toContain(norm(STILL_WORKS()));
  });

  it("a password replaced by Google: the old code still works, where to remove it, one button to the Google page, never called revoked", async () => {
    const dialog = showDone(
      { method: "appPassword", removedHere: true, revokedAtGoogle: false },
      "oauth",
    );
    const text = norm(dialog.textContent ?? "");
    expect(text).toContain(norm(STILL_WORKS()));
    // The warning never claims the code was revoked or cancelled by WhosMailing.
    const warning = norm(STILL_WORKS()).toLowerCase();
    const claim = /révoqué|annulé par whosmailing|a été supprimé chez google/;
    expect("ce code est annulé par whosmailing.").toMatch(claim); // positive control (spec 11 I98)
    expect(warning).not.toMatch(claim);
    const open = within(dialog).getByRole("button", { name: t("accounts.appPassword.openPage") });
    await act(async () => {
      fireEvent.click(open);
    });
    const b = accountsStore.getState().backend;
    expect(b?.openAppPasswordPage).toHaveBeenCalledTimes(1);
  });

  it("the old-access warnings are alerts a screen reader announces", () => {
    const dialog = showDone(
      { method: "appPassword", removedHere: true, revokedAtGoogle: false },
      "oauth",
    );
    const alerts = within(dialog).getAllByRole("alert");
    expect(alerts.some((a) => norm(a.textContent ?? "").includes(norm(STILL_WORKS())))).toBe(true);
  });

  it("an old credential that could not be removed from this computer: recorded, the page stays usable (observation)", () => {
    // `removedHere: false` has no text of its own on the page (the CLI prints one). The grant, if any, was revoked
    // at Google, so nothing a user must do is lost; this test only proves the page does not break.
    const dialog = showDone(
      { method: "oauth", removedHere: false, revokedAtGoogle: true },
      "appPassword",
    );
    expect(within(dialog).getAllByRole("button").length).toBeGreaterThan(0);
  });
});

describe("the text of the form and its switch notes", () => {
  function openForm(connected: ConnectedAccount[], email: string): HTMLElement {
    render(<AccountsDialogs />);
    act(() => {
      accountsStore.setState({ connected });
      accountsStore.getState().openForm(email, "appPassword");
    });
    return screen.getByRole("dialog");
  }

  it("the section 'À savoir sur ce code' is there, closed by default, and opens to its text", () => {
    const dialog = openForm([], "");
    const summary = within(dialog).getByText(t("accounts.appPassword.know.title"));
    const details = summary.closest("details");
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    act(() => {
      if (details) details.open = true;
    });
    expect(norm(details?.textContent ?? "")).toContain(norm(t("accounts.appPassword.know")));
    // What it must tell a beginner: no expiry date, do not share, a changed Google password cancels it.
    const know = norm(t("accounts.appPassword.know")).toLowerCase();
    expect(know).toMatch(/expiration|expire/);
    expect(know).toMatch(/partag/);
    expect(know).toMatch(/mot de passe google/);
  });

  it("an address already connected with Google shows the switch note, an address with a password shows the replace note, a new address none", () => {
    const google = account("oauth");
    const dialog = openForm([google], ADDRESS);
    // The note depends on the typed address.
    fireEvent.change(within(dialog).getByLabelText(t("accounts.email.label")), {
      target: { value: ADDRESS },
    });
    expect(norm(dialog.textContent ?? "")).toContain(norm(t("accounts.appPassword.switchNote")));
    cleanup();
    const second = openForm([account("appPassword")], ADDRESS);
    fireEvent.change(within(second).getByLabelText(t("accounts.email.label")), {
      target: { value: ADDRESS },
    });
    expect(norm(second.textContent ?? "")).toContain(norm(t("accounts.appPassword.replaceNote")));
    expect(norm(second.textContent ?? "")).not.toContain(
      norm(t("accounts.appPassword.switchNote")),
    );
    cleanup();
    const fresh = openForm([google], "someone.else@gmail.com");
    fireEvent.change(within(fresh).getByLabelText(t("accounts.email.label")), {
      target: { value: "someone.else@gmail.com" },
    });
    const text = norm(fresh.textContent ?? "");
    expect(text).not.toContain(norm(t("accounts.appPassword.switchNote")));
    expect(text).not.toContain(norm(t("accounts.appPassword.replaceNote")));
  });
});
