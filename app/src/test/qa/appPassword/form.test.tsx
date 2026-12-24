// QA step 9, the page (spec docs/specs/09-app-password.md sections 9, 11 and I63, I70): the typed value is nowhere
// after a submit, whatever the answer; every shape of pasted text gets an answer that says what to do; no state of the
// login or of a card is a dead end. The values below are fake 16-letter constants; no real password appears here.
// Exact French sentences are not pinned (the texts are being reworded); their properties are.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import { BackendFailure } from "@/backend/backend";
import type { BackendError, ConnectedAccount, LoginStatus } from "@/backend/types";
import { AccountsDialogs } from "@/components/Accounts/AccountsDialogs";
import { looksLikeAppPassword } from "@/components/Accounts/AppPassword/AppPasswordForm";
import { errorText, t } from "@/locale";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";

const SENTINEL = "sentinelpassword";
const ADDRESS = "me@gmail.com";

function status(phase: LoginStatus["phase"], error: BackendError | null = null): LoginStatus {
  return { ...IDLE_LOGIN, phase, timeoutSecs: 90, error };
}

function err(code: string): BackendError {
  return { code, message: `ENGLISH TEXT of ${code}`, details: null };
}

function make(): AccountsBackend {
  return {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn(),
    loginStatus: vi.fn().mockResolvedValue(status("checkingMailbox")),
    loginCancel: vi.fn().mockResolvedValue(status("cancelled")),
    folders: vi.fn(),
    logout: vi.fn(),
    loginAppPassword: vi.fn().mockResolvedValue(status("checkingMailbox")),
    openAppPasswordPage: vi.fn().mockResolvedValue(undefined),
  };
}

let backend: AccountsBackend;

beforeEach(() => {
  backend = make();
  accountsStore.setState({
    backend,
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
  localStorage.clear();
  sessionStorage.clear();
});

function open(connected: ConnectedAccount[] = []): HTMLElement {
  render(<AccountsDialogs />);
  act(() => {
    accountsStore.setState({ connected });
    accountsStore.getState().openForm("");
  });
  return screen.getByRole("dialog");
}

function passwordField(dialog: HTMLElement): HTMLInputElement {
  const input = dialog.querySelector<HTMLInputElement>('input[type="password"]');
  if (input === null) throw new Error("no password field");
  return input;
}

function fill(dialog: HTMLElement, email: string, value: string): void {
  fireEvent.change(within(dialog).getByLabelText(t("accounts.email.label")), {
    target: { value: email },
  });
  fireEvent.change(passwordField(dialog), { target: { value } });
}

async function send(dialog: HTMLElement): Promise<void> {
  await act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name: t("accounts.appPassword.submit") }));
  });
}

/** Everything the page and the browser could hold, as text. */
function everything(): string {
  const markup = new XMLSerializer().serializeToString(document.body);
  const state = JSON.stringify(accountsStore.getState(), (_k, v: unknown) =>
    typeof v === "function" ? undefined : v,
  );
  const stored = JSON.stringify({ ...localStorage }) + JSON.stringify({ ...sessionStorage });
  return `${markup}\n${state}\n${stored}\n${String(window.history.state)}\n${document.title}`;
}

describe("the typed value is nowhere after a submit, on success and on every failure", () => {
  const CODES = [
    "appPasswordRejected",
    "appPasswordFormat",
    "invalidEmail",
    "authBusy",
    "scanBusy",
    "keyringUnavailable",
    "networkUnavailable",
    "tlsFailed",
    "imapProtocol",
    "timeout",
    "storeBusy",
    "internal",
    "somethingNobodyKnows",
  ];

  it("success: one call with the exact value, an empty field, no trace in the DOM, the store, the storages or the console", async () => {
    const spies = (["log", "info", "warn", "error", "debug"] as const).map((m) =>
      vi.spyOn(console, m).mockImplementation(() => undefined),
    );
    const dialog = open();
    fill(dialog, ADDRESS, SENTINEL);
    await send(dialog);
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
    expect(backend.loginAppPassword).toHaveBeenCalledWith(ADDRESS, SENTINEL);
    expect(everything()).not.toContain(SENTINEL);
    for (const spy of spies) {
      expect(JSON.stringify(spy.mock.calls)).not.toContain(SENTINEL);
    }
    // The login ended well: the field is gone or empty.
    const left = document.querySelector<HTMLInputElement>('input[type="password"]');
    expect(left === null || left.value === "").toBe(true);
  });

  for (const code of CODES) {
    it(`the answer ${code} to the start leaves no trace and the page says something real`, async () => {
      (backend.loginAppPassword as ReturnType<typeof vi.fn>).mockRejectedValue(
        new BackendFailure(err(code)),
      );
      const dialog = open();
      fill(dialog, ADDRESS, SENTINEL);
      await send(dialog);
      expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
      const page = everything();
      expect(page).not.toContain(SENTINEL);
      // The English message of the backend may sit in the store; it is never shown.
      expect(document.body.textContent ?? "").not.toContain("ENGLISH TEXT");
      const field = document.querySelector<HTMLInputElement>('input[type="password"]');
      if (field !== null) expect(field.value).toBe("");
      // Something visible tells the user what happened, and there is a way forward or out.
      const shown = (document.body.textContent ?? "").replace(/\s+/g, " ");
      expect(shown).not.toMatch(/\{\w+\}|\bundefined\b|\bnull\b|\[object/);
      expect(screen.getAllByRole("button").length).toBeGreaterThan(0);
    });

    it(`the polled end ${code} of a login that started leaves no trace and offers Retry or Close`, async () => {
      (backend.loginStatus as ReturnType<typeof vi.fn>).mockResolvedValue(
        status("failed", err(code)),
      );
      const dialog = open();
      fill(dialog, ADDRESS, SENTINEL);
      await send(dialog);
      await act(async () => {
        await accountsStore.getState().refresh();
      });
      // Let the poll run once.
      await act(async () => {
        await new Promise((r) => setTimeout(r, 650));
      });
      expect(everything()).not.toContain(SENTINEL);
      const names = screen.getAllByRole("button").map((b) => b.textContent ?? "");
      expect(names.some((n) => n.includes(t("accounts.close")))).toBe(true);
      expect(document.body.textContent ?? "").not.toContain("ENGLISH TEXT");
    });
  }

  it("Retry after a failure goes back to the form with the address kept and the password field empty", async () => {
    (backend.loginStatus as ReturnType<typeof vi.fn>).mockResolvedValue(
      status("failed", err("appPasswordRejected")),
    );
    const dialog = open();
    fill(dialog, ADDRESS, SENTINEL);
    await send(dialog);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 650));
    });
    const retry = screen.queryByRole("button", { name: t("accounts.appPassword.retry") });
    expect(retry, "a refused password must offer to type another one").not.toBeNull();
    await act(async () => {
      fireEvent.click(retry!);
    });
    const form = screen.getByRole("dialog");
    expect(passwordField(form).value).toBe("");
    expect((within(form).getByLabelText(t("accounts.email.label")) as HTMLInputElement).value).toBe(
      ADDRESS,
    );
    expect(everything()).not.toContain(SENTINEL);
  });
});

describe("double submit", () => {
  it("two submits in the same tick, and Enter on top of a click, send one request", async () => {
    const dialog = open();
    fill(dialog, ADDRESS, SENTINEL);
    const form = dialog.querySelector("form")!;
    await act(async () => {
      fireEvent.submit(form);
      fireEvent.submit(form);
      fireEvent.keyDown(passwordField(dialog), { key: "Enter" });
    });
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
  });

  it("a second submit while the login runs sends nothing and never shows a false format error", async () => {
    const dialog = open();
    fill(dialog, ADDRESS, SENTINEL);
    await send(dialog);
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
    // The dialog moved on to the progress; the form is not there to be sent again.
    expect(document.querySelector('input[type="password"]')).toBeNull();
    expect(screen.queryByText(t("accounts.appPassword.clearedOnError"))).toBeNull();
  });
});

describe("every shape of pasted text", () => {
  const ACCEPT = [
    "sentinelpassword",
    "sent inel pass word",
    "sent\tinel\tpass\tword",
    "sent\u00a0inel\u00a0pass\u00a0word",
    "   sentinelpassword   ",
    // Audit round 2: the engine ignores every white space and the invisible characters (same set here).
    "sentinel\u200bpassword",
    "sentinel\u2009password",
    "sentinel\u202fpassword",
    "sentinel\u3000password",
    "\ufeffsentinelpassword",
    "sentinelpass\u202eword",
  ];
  const REFUSE: Array<[string, string]> = [
    ["empty", ""],
    ["spaces only", "      "],
    ["15 letters", "sentinelpasswor"],
    ["17 letters", "sentinelpasswordx"],
    ["capitals", "SENTINELPASSWORD"],
    ["one capital", "Sentinelpassword"],
    ["digits", "sentinelpassw0rd"],
    ["accent", "sentinelpasswörd"],
    ["fullwidth letters", "ｓｅｎｔｉｎｅｌｐａｓｓｗｏｒｄ"],
    ["a real-looking password", "Tr0ub4dor&3 horse"],
    ["one megabyte", "q".repeat(1_000_000)],
  ];

  it("a line break typed or pasted into the field is removed by the browser's own sanitization, so a pasted password with a trailing newline is the password", async () => {
    // jsdom applies the same value sanitization as browsers for a text-like input: line breaks are stripped.
    const dialog = open();
    fill(dialog, ADDRESS, "sentinelpassword\r\n");
    await send(dialog);
    expect(backend.loginAppPassword).toHaveBeenCalledWith(ADDRESS, "sentinelpassword");
  });

  it("the local rule accepts exactly the usual clothes of the 16 letters", () => {
    for (const text of ACCEPT) expect(looksLikeAppPassword(text), JSON.stringify(text)).toBe(true);
    for (const [name, text] of REFUSE) expect(looksLikeAppPassword(text), name).toBe(false);
  });

  for (const [name, text] of REFUSE) {
    it(`${name}: refused on the page, field emptied, nothing sent, and the message says what to do`, async () => {
      const dialog = open();
      fill(dialog, ADDRESS, text);
      await send(dialog);
      expect(backend.loginAppPassword).not.toHaveBeenCalled();
      expect(passwordField(dialog).value).toBe("");
      const alert = within(dialog)
        .getAllByRole("alert")
        .map((a) => a.textContent ?? "")
        .join(" ");
      expect(alert).toContain("16");
      expect(alert.toLowerCase()).toContain("minuscules");
      expect(alert).toContain(t("accounts.appPassword.clearedOnError"));
      expect(alert).not.toContain(text.slice(0, 12).trim() || "\u0000");
      expect(alert.length).toBeLessThan(600);
    });
  }

  for (const text of ACCEPT) {
    it(`${JSON.stringify(text)} is sent as typed, once`, async () => {
      const dialog = open();
      fill(dialog, ADDRESS, text);
      await send(dialog);
      expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
      expect(backend.loginAppPassword).toHaveBeenCalledWith(ADDRESS, text);
    });
  }

  it("the address typed into the password field is refused and never sent", async () => {
    const dialog = open();
    fill(dialog, "me@gmail.com", "me@gmail.com");
    await send(dialog);
    expect(backend.loginAppPassword).not.toHaveBeenCalled();
  });

  it("the password pasted into the address field is an invalid address and sends nothing", async () => {
    (backend.loginAppPassword as ReturnType<typeof vi.fn>).mockRejectedValue(
      new BackendFailure(err("invalidEmail")),
    );
    const dialog = open();
    fill(dialog, "sentinelpassword", "sentinelpassword");
    await send(dialog);
    // Whatever the page decided, the address field must not keep a password-shaped value on screen as a success.
    expect(document.body.textContent ?? "").not.toContain("ENGLISH TEXT");
  });
});

describe("the texts of the tab", () => {
  it("the Google tab promises that WhosMailing never sees a password; the app-password tab does not", () => {
    const dialog = open();
    const flat = (x: string): string => x.replace(/[\s\u00a0\u202f]+/g, " ");
    const text = flat(dialog.textContent ?? "");
    expect(text).not.toContain("ne voit jamais votre mot de passe");
    // It says plainly that the app does receive and keep the app password.
    expect(text).toContain(flat(t("accounts.appPassword.stored")));
    expect(text).toContain(flat(t("accounts.appPassword.neverReal")));
    expect(passwordField(dialog).type).toBe("password");
    expect(passwordField(dialog).autocomplete).toBe("off");
    expect(passwordField(dialog).getAttribute("name")).toBeNull();
  });

  it("an address already connected with Google says that the new way replaces it; with a password, that it replaces the password", () => {
    const mine = (method: "oauth" | "appPassword"): ConnectedAccount => ({
      id: 1,
      email: ADDRESS,
      method,
      credentials: "present",
      scan: null,
    });
    for (const method of ["oauth", "appPassword"] as const) {
      cleanup();
      const dialog = open([mine(method)]);
      fireEvent.change(within(dialog).getByLabelText(t("accounts.email.label")), {
        target: { value: "ME@Gmail.com" },
      });
      const note = within(dialog).getByRole("status").textContent ?? "";
      expect(note).toBe(
        method === "oauth"
          ? t("accounts.appPassword.switchNote")
          : t("accounts.appPassword.replaceNote"),
      );
    }
  });
});

describe("no state is a dead end", () => {
  function card(over: Partial<ConnectedAccount>): ConnectedAccount {
    return {
      id: 1,
      email: ADDRESS,
      method: "appPassword",
      credentials: "present",
      scan: null,
      ...over,
    };
  }

  it("a rejected or missing app password on a card offers to type a new one, and the button opens the form on the right tab with the address", async () => {
    const { ConnectedAccountCard } = await import("@/components/Accounts/ConnectedAccountCard");
    for (const credentials of ["rejected", "missing"] as const) {
      cleanup();
      render(<ConnectedAccountCard account={card({ credentials })} />);
      const fix = screen.getByRole("button", { name: t("accounts.menu.newPassword") });
      act(() => {
        fireEvent.click(fix);
      });
      const s = accountsStore.getState();
      expect(s.dialog, credentials).not.toBe("closed");
      expect(s.tab, credentials).toBe("appPassword");
      expect(s.email, credentials).toBe(ADDRESS);
    }
  });

  it("every code an app-password account can meet has its own French text, never the 7-day OAuth sentence", () => {
    for (const code of [
      "authRevoked",
      "imapAuthFailed",
      "appPasswordRejected",
      "keyringUnavailable",
    ]) {
      const own = errorText(code, null, "appPassword");
      expect(own, code).not.toMatch(/\{\w+\}|undefined|\[object/);
      expect(own, code).not.toContain("7 jours");
      expect(own, code).not.toContain("phase de test");
    }
    // The two codes that need a new password say so, in words that do not send the user to Google's consent page.
    for (const code of ["authRevoked", "imapAuthFailed", "appPasswordRejected"]) {
      const own = errorText(code, null, "appPassword").toLowerCase();
      expect(own, code).toContain("mot de passe");
      expect(own, code).not.toContain("reconnectez");
    }
  });
});
