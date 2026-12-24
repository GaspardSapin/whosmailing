// The app-password way of the add-account dialog (spec docs/specs/09-app-password.md sections 9.1 and 11, I63, I70):
// the tabs and their order, the steps and the button that has Rust open Google's page, the one uncontrolled password
// field (emptied at once on success and on every error), the local format check, the notes, and that the typed text
// is kept nowhere. The sentinel below is a fake 16-letter value; no real password appears anywhere.
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import { BackendFailure } from "@/backend/backend";
import type { ConnectedAccount, LoginStatus } from "@/backend/types";
import { errorText, t } from "@/locale";
import { nb } from "@/test/trashFixtures";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { AccountsDialogs } from "../AccountsDialogs";
import { MAX_PASSWORD_INPUT, looksLikeAppPassword } from "./AppPasswordForm";

const SENTINEL = "qwertyuiopasdfgh";
const SPACED = "qwer tyui opas dfgh";

function checking(): LoginStatus {
  return { ...IDLE_LOGIN, phase: "checkingMailbox", timeoutSecs: 90 };
}

/** The whole page as markup (text and attributes), to prove a value or an address is nowhere in it. */
function pageMarkup(): string {
  return new XMLSerializer().serializeToString(document.body).replace(/ xmlns="[^"]*"/g, "");
}

let backend: AccountsBackend;

function make(): AccountsBackend {
  return {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn(),
    loginStatus: vi.fn().mockResolvedValue(checking()),
    loginCancel: vi.fn(),
    folders: vi.fn(),
    logout: vi.fn(),
    loginAppPassword: vi.fn().mockResolvedValue(checking()),
    openAppPasswordPage: vi.fn().mockResolvedValue(undefined),
  };
}

function open(email = "", connected: ConnectedAccount[] = []): HTMLElement {
  render(<AccountsDialogs />);
  act(() => {
    accountsStore.setState({ connected });
    accountsStore.getState().openForm(email);
  });
  return screen.getByRole("dialog");
}

function field(dialog: HTMLElement): HTMLInputElement {
  const input = dialog.querySelector<HTMLInputElement>('input[type="password"]');
  if (input === null) throw new Error("no password field");
  return input;
}

async function submit(dialog: HTMLElement, email: string, value: string): Promise<void> {
  fireEvent.change(within(dialog).getByLabelText(t("accounts.email.label")), {
    target: { value: email },
  });
  fireEvent.change(field(dialog), { target: { value } });
  await act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name: t("accounts.appPassword.submit") }));
  });
}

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
afterEach(() => vi.useRealTimers());

describe("looksLikeAppPassword", () => {
  it("accepts 16 letters a to z once spaces, tabs and no-break spaces are removed, and nothing else", () => {
    expect(looksLikeAppPassword(SENTINEL)).toBe(true);
    expect(looksLikeAppPassword(SPACED)).toBe(true);
    expect(looksLikeAppPassword(" qwer\ttyui\u00a0opasdfgh ")).toBe(true);
    for (const bad of [
      "",
      "abc",
      `${SENTINEL}x`,
      "QWERTYUIOPASDFGH",
      "qwertyuiopasdfg1",
      "qwertyuiopasdfgé",
    ]) {
      expect(looksLikeAppPassword(bad), bad).toBe(false);
    }
  });
});

describe("the tabs", () => {
  it("shows the app password first and Google one click away, and keeps the address when switching", () => {
    const dialog = open();
    const tabs = within(dialog).getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent)).toEqual([
      t("accounts.method.appPassword"),
      t("accounts.method.google"),
    ]);
    expect(tabs[0]).toHaveAttribute("aria-selected", "true");
    expect(within(dialog).getByRole("tabpanel")).toBeInTheDocument();
    fireEvent.change(within(dialog).getByLabelText(t("accounts.email.label")), {
      target: { value: "me@gmail.com" },
    });
    fireEvent.click(tabs[1] as HTMLElement);
    expect(within(dialog).getByRole("button", { name: t("accounts.start") })).toBeInTheDocument();
    expect(within(dialog).getByLabelText(t("accounts.email.label"))).toHaveValue("me@gmail.com");
    expect(dialog.querySelector('input[type="password"]')).toBeNull();
    expect(within(dialog).getByText(/ne voit jamais votre mot de passe/)).toBeInTheDocument();
  });

  it("moves between the tabs with the arrow keys", () => {
    const dialog = open();
    const [first] = within(dialog).getAllByRole("tab");
    fireEvent.keyDown(first as HTMLElement, { key: "ArrowRight" });
    expect(accountsStore.getState().tab).toBe("google");
  });
});

describe("the app-password tab", () => {
  it("has the three steps, the warning, where the password is kept, and the help for an account without the page", () => {
    const dialog = open();
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(3);
    expect(within(dialog).getByText(nb(t("accounts.appPassword.neverReal")))).toBeInTheDocument();
    expect(within(dialog).getByText(/Gestionnaire d’identification/)).toBeInTheDocument();
    expect(within(dialog).getByText(/n’affiche pas cette page/)).toBeInTheDocument();
    expect(
      within(dialog).getByText(nb(t("accounts.appPassword.unavailable.title"))),
    ).toBeInTheDocument();
  });

  it("the field is a password input, off for autofill, bounded, labelled, with its hint", () => {
    const dialog = open();
    const input = field(dialog);
    expect(input).toHaveAttribute("type", "password");
    expect(input).toHaveAttribute("autocomplete", "off");
    expect(input).toHaveAttribute("maxlength", String(MAX_PASSWORD_INPUT));
    expect(input).toHaveAttribute("spellcheck", "false");
    expect(input).toHaveAttribute("dir", "ltr");
    expect(input).toHaveAccessibleDescription(t("accounts.appPassword.field.hint"));
  });

  it("the button asks Rust to open Google's page, names no address, and rests for two seconds", async () => {
    vi.useFakeTimers();
    const dialog = open();
    const button = within(dialog).getByRole("button", {
      name: t("accounts.appPassword.openPage"),
    });
    await act(async () => {
      fireEvent.click(button);
    });
    expect(backend.openAppPasswordPage).toHaveBeenCalledTimes(1);
    expect(backend.openAppPasswordPage).toHaveBeenCalledWith();
    expect(button).toBeDisabled();
    expect(pageMarkup()).not.toMatch(/https?:|google\.com/i);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_200);
    });
    expect(button).toBeEnabled();
  });

  it("the submit button needs an address", () => {
    const dialog = open();
    const go = within(dialog).getByRole("button", { name: t("accounts.appPassword.submit") });
    expect(go).toBeDisabled();
    fireEvent.change(within(dialog).getByLabelText(t("accounts.email.label")), {
      target: { value: " me@gmail.com " },
    });
    expect(go).toBeEnabled();
  });
});

describe("the password field and the secret", () => {
  it("sends the value once, spaces removed by Rust and not by the page, then the field is empty", async () => {
    const dialog = open();
    const input = field(dialog);
    await submit(dialog, " me@gmail.com ", SPACED);
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
    expect(backend.loginAppPassword).toHaveBeenCalledWith("me@gmail.com", SPACED);
    expect(input.value).toBe("");
    expect(accountsStore.getState()).toMatchObject({
      dialog: "progress",
      loginMethod: "appPassword",
    });
  });

  it("an instant local message for a wrong format: nothing is sent and the field is empty", async () => {
    const dialog = open();
    const input = field(dialog);
    await submit(dialog, "me@gmail.com", "this is my real google password");
    expect(backend.loginAppPassword).not.toHaveBeenCalled();
    expect(input.value).toBe("");
    const alert = within(dialog).getByRole("alert");
    expect(alert).toHaveTextContent(errorText("appPasswordFormat", null).replace(/\u00a0/g, " "));
    expect(alert).toHaveTextContent("Le champ a été vidé");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(accountsStore.getState().dialog).toBe("form");
  });

  it("an empty field is a format error too, never a call", async () => {
    const dialog = open();
    await submit(dialog, "me@gmail.com", "");
    expect(backend.loginAppPassword).not.toHaveBeenCalled();
    expect(within(dialog).getByRole("alert")).toBeInTheDocument();
  });

  it("Rust refusing the format brings the form back, the field empty and the address kept", async () => {
    vi.mocked(backend.loginAppPassword).mockRejectedValue(
      new BackendFailure({ code: "appPasswordFormat", message: "x", details: null }),
    );
    const dialog = open();
    await submit(dialog, "me@gmail.com", SENTINEL);
    const again = screen.getByRole("dialog");
    expect(field(again).value).toBe("");
    expect(within(again).getByLabelText(t("accounts.email.label"))).toHaveValue("me@gmail.com");
    expect(within(again).getByRole("alert")).toHaveTextContent("Ce n’est pas un mot de passe");
    expect(within(again).getByRole("alert")).toHaveTextContent("Le champ a été vidé");
  });

  it("an invalid address is shown under the address field, not under the password", async () => {
    vi.mocked(backend.loginAppPassword).mockRejectedValue(
      new BackendFailure({ code: "invalidEmail", message: "x", details: null }),
    );
    const dialog = open();
    await submit(dialog, "nope", SENTINEL);
    const again = screen.getByRole("dialog");
    expect(within(again).getByLabelText(t("accounts.email.label"))).toHaveAccessibleDescription(
      errorText("invalidEmail", null),
    );
    expect(field(again).value).toBe("");
  });

  it("Gmail refusing it is a failed login in French; the retry is a new empty form, never a second send", async () => {
    vi.mocked(backend.loginStatus).mockResolvedValue({
      ...IDLE_LOGIN,
      phase: "failed",
      timeoutSecs: 90,
      error: { code: "appPasswordRejected", message: "ENGLISH", details: null },
    });
    const dialog = open();
    await submit(dialog, "me@gmail.com", SENTINEL);
    await act(async () => {
      await accountsStore.getState().cancelLogin();
    });
    act(() =>
      accountsStore.setState({
        login: {
          ...IDLE_LOGIN,
          phase: "failed",
          error: { code: "appPasswordRejected", message: "ENGLISH", details: null },
        },
      }),
    );
    const failed = screen.getByRole("dialog");
    expect(within(failed).getByRole("alert")).toHaveTextContent("Gmail a refusé ce mot de passe");
    expect(failed.textContent).not.toContain("ENGLISH");
    fireEvent.click(within(failed).getByRole("button", { name: t("accounts.appPassword.retry") }));
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
    const form = screen.getByRole("dialog");
    expect(field(form).value).toBe("");
    expect(within(form).getByLabelText(t("accounts.email.label"))).toHaveValue("me@gmail.com");
  });

  it("the value is in no store, no DOM text and no attribute after the call, on success and on errors", async () => {
    const dialog = open();
    await submit(dialog, "me@gmail.com", SENTINEL);
    const dump = JSON.stringify(accountsStore.getState());
    expect(dump).not.toContain(SENTINEL);
    expect(pageMarkup()).not.toContain(SENTINEL);
    act(() => accountsStore.getState().openForm("me@gmail.com"));
    await submit(screen.getByRole("dialog"), "me@gmail.com", "short");
    expect(JSON.stringify(accountsStore.getState())).not.toContain("short");
    expect(pageMarkup()).not.toContain("short");
  });
});

describe("the notes about an address that already exists", () => {
  const google: ConnectedAccount = {
    id: 1,
    email: "me@gmail.com",
    method: "oauth",
    credentials: "present",
    scan: null,
  };

  it("an account connected with Google: the switch note says WhosMailing will try to remove the Google access", () => {
    const dialog = open("ME@gmail.com", [google]);
    expect(within(dialog).getByRole("status")).toHaveTextContent(
      nb(t("accounts.appPassword.switchNote")),
    );
  });

  it("an account that already has an app password: the replace note", () => {
    const dialog = open("me@gmail.com", [{ ...google, method: "appPassword" }]);
    expect(within(dialog).getByRole("status")).toHaveTextContent(
      t("accounts.appPassword.replaceNote"),
    );
  });

  it("no note for a new address", () => {
    const dialog = open("new@gmail.com", [google]);
    expect(within(dialog).queryByRole("status")).toBeNull();
  });
});

describe("the local check ignores what the engine ignores", () => {
  const CODE = "abcdefghijklmnop";
  const IGNORED = [
    0x09,
    0x0a,
    0x0b,
    0x0c,
    0x0d,
    0x20,
    0x85,
    0xa0,
    0xad,
    0x1680,
    0x2028,
    0x2029,
    0x202f,
    0x205f,
    0x2060,
    0x3000,
    0xfeff,
    ...Array.from({ length: 11 }, (_, i) => 0x2000 + i), // U+2000 to U+200A, white space
    ...Array.from({ length: 5 }, (_, i) => 0x200b + i), // U+200B to U+200F, invisible
    ...Array.from({ length: 5 }, (_, i) => 0x202a + i), // U+202A to U+202E, bidi controls
    ...Array.from({ length: 4 }, (_, i) => 0x2066 + i), // U+2066 to U+2069, bidi isolates
  ];

  it("accepts the code with any one of them inside, in front or behind", () => {
    for (const cp of IGNORED) {
      const c = String.fromCodePoint(cp);
      const label = `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
      expect(looksLikeAppPassword(`${c}${CODE.slice(0, 4)}${c}${CODE.slice(4)}${c}`), label).toBe(
        true,
      );
    }
  });

  it("still refuses what is not exactly 16 letters a to z", () => {
    for (const bad of [
      "abcdefghijklmno",
      `${CODE}q`,
      "ABCDEFGHIJKLMNOP",
      "abcdefghijklmnoé",
      "abcd-efghijklmnop",
      "abcdefghijklmn0p",
    ]) {
      expect(looksLikeAppPassword(bad), bad).toBe(false);
    }
    expect(looksLikeAppPassword(`${CODE.slice(0, 15)}\u200b`)).toBe(false);
  });
});

describe("the size limit agrees with the engine", () => {
  const ZW = "\u200b";
  it("16 letters each followed by two zero-width spaces and a space pass whole, in the field too", () => {
    const pasted = [..."abcdefghijklmnop"].map((c) => `${c}${ZW}${ZW} `).join("");
    expect(pasted.length).toBe(64);
    expect(new TextEncoder().encode(pasted).length).toBeGreaterThanOrEqual(128);
    expect(looksLikeAppPassword(pasted)).toBe(true);
    expect(MAX_PASSWORD_INPUT).toBeGreaterThanOrEqual(pasted.length);
  });

  it("exactly 256 UTF-8 bytes is fine, one more is refused", () => {
    const CODE = "abcdefghijklmnop";
    const pad = (bytes: number) => CODE + " ".repeat(bytes - CODE.length);
    expect(new TextEncoder().encode(pad(256)).length).toBe(256);
    expect(looksLikeAppPassword(pad(256))).toBe(true);
    expect(looksLikeAppPassword(pad(257))).toBe(false);
    // Bytes, not characters: 3-byte U+200B counts three times.
    const zw = CODE + ZW.repeat(80); // 16 + 240 = 256 bytes
    expect(new TextEncoder().encode(zw).length).toBe(256);
    expect(looksLikeAppPassword(zw)).toBe(true);
    expect(looksLikeAppPassword(`${zw}${ZW}`)).toBe(false);
  });

  it("a paste of 16 letters with invisible padding is sent whole; over 256 bytes the page refuses with the usual message", async () => {
    const dialog = open();
    const padded = [..."abcdefghijklmnop"].map((c) => `${c}${ZW}${ZW} `).join("");
    await submit(dialog, "me@gmail.com", padded);
    expect(backend.loginAppPassword).toHaveBeenCalledWith("me@gmail.com", padded);
  });

  it("over 256 bytes: the usual format message, the field emptied, nothing sent", async () => {
    const dialog = open();
    const input = field(dialog);
    expect(input.maxLength).toBe(MAX_PASSWORD_INPUT);
    await submit(dialog, "me@gmail.com", `abcdefghijklmnop${ZW.repeat(81)}`);
    expect(backend.loginAppPassword).not.toHaveBeenCalled();
    expect(input.value).toBe("");
    expect(within(dialog).getByRole("alert")).toHaveTextContent(
      errorText("appPasswordFormat", null).replace(/\u00a0/g, " "),
    );
  });
});
