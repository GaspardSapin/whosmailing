// QA step 3, accounts components: every error code of spec 03 section 8.2 in the dialog, Escape during a running
// login, hostile server text (folder names, addresses) rendered as text only, the elapsed bar on odd numbers, the
// retry rule, the disconnect confirmation. The backend is a scripted fake; nothing here touches the network.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import { BackendFailure } from "@/backend/backend";
import type {
  ConnectedAccount,
  FolderList as FolderListData,
  FolderView,
  LoginPhase,
  LoginStatus,
} from "@/backend/types";
import { AccountsDialogs } from "@/components/Accounts/AccountsDialogs";
import { ConnectedAccountCard } from "@/components/Accounts/ConnectedAccountCard";
import { FolderList } from "@/components/Accounts/FolderList";
import { errorText } from "@/locale";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";

const CODES = [
  "authNotConfigured",
  "authBusy",
  "authCancelled",
  "authTimedOut",
  "authDenied",
  "authFailed",
  "authRevoked",
  "keyringUnavailable",
  "browserUnavailable",
  "imapAuthFailed",
  "networkUnavailable",
  "tlsFailed",
  "imapProtocol",
  "mailboxNotFound",
  "accountNotFound",
  "invalidEmail",
] as const;

function status(phase: LoginPhase, over: Partial<LoginStatus> = {}): LoginStatus {
  return { ...IDLE_LOGIN, phase, timeoutSecs: 300, ...over };
}

function folder(name: string, over: Partial<FolderView> = {}): FolderView {
  return {
    name,
    wireName: name,
    delimiter: "/",
    specialUse: null,
    isInbox: false,
    selectable: true,
    ...over,
  };
}

function list(folders: FolderView[], over: Partial<FolderListData> = {}): FolderListData {
  return { folders, missingSpecialUse: [], dropped: 0, capabilities: [], ...over };
}

let backend: AccountsBackend;

beforeEach(() => {
  backend = {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn().mockResolvedValue(status("waitingForBrowser")),
    loginStatus: vi.fn().mockResolvedValue(status("waitingForBrowser")),
    loginCancel: vi.fn().mockResolvedValue(status("cancelled")),
    folders: vi.fn().mockResolvedValue(list([])),
    logout: vi.fn().mockResolvedValue({ revoked: true, credentialsDeleted: true, method: "oauth" }),
    loginAppPassword: vi.fn(),
    openAppPasswordPage: vi.fn(),
  };
  accountsStore.setState({
    backend,
    connected: [],
    login: IDLE_LOGIN,
    dialog: "closed",
    email: "me@gmail.com",
    formError: null,
    foldersView: null,
    disconnect: null,
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function show(login: LoginStatus): void {
  act(() => accountsStore.setState({ dialog: "progress", login }));
}

describe("every account error code reaches the user as French text", () => {
  for (const code of CODES) {
    it(code, () => {
      render(<AccountsDialogs />);
      show(
        status(code === "authCancelled" ? "cancelled" : "failed", {
          error: {
            code,
            message: "ENGLISH MESSAGE MUST NOT SHOW",
            details: code === "authTimedOut" ? { secs: 42 } : null,
          },
        }),
      );
      const dialog = screen.getByRole("dialog");
      expect(within(dialog).queryByText(/ENGLISH MESSAGE/)).toBeNull();
      expect(dialog.textContent ?? "").not.toMatch(/\{\w+\}|error\.|undefined|NaN/);
      if (code === "authCancelled") {
        expect(within(dialog).getByText("Connexion annulée.")).toBeInTheDocument();
      } else {
        const alert = within(dialog).getByRole("alert");
        expect(alert.textContent).toBe(
          errorText(code, code === "authTimedOut" ? { secs: 42 } : null),
        );
        if (code === "authTimedOut") expect(alert.textContent).toContain("42");
      }
      // The read-only line is always there; Retry exists except for a refused certificate.
      expect(
        within(dialog).getByText(/en lecture seule\. WhosMailing ne déplace/),
      ).toBeInTheDocument();
      const retry = within(dialog).queryByRole("button", { name: "Réessayer" });
      if (code === "tlsFailed") expect(retry).toBeNull();
      else expect(retry).not.toBeNull();
    });
  }

  it("a code the UI does not know shows a text, never a blank or a raw key", () => {
    render(<AccountsDialogs />);
    show(status("failed", { error: { code: "somethingNew", message: "x", details: null } }));
    const alert = within(screen.getByRole("dialog")).getByRole("alert");
    expect((alert.textContent ?? "").length).toBeGreaterThan(5);
    expect(alert.textContent).not.toMatch(/error\.somethingNew|undefined/);
  });

  it("a failed login with no error at all still says it failed and offers Retry", () => {
    render(<AccountsDialogs />);
    show(status("failed"));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("La connexion a échoué.")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Réessayer" })).toBeInTheDocument();
  });
});

describe("Escape and the buttons during a login", () => {
  it("Escape while waiting for the browser cancels the login and closes the dialog", async () => {
    render(<AccountsDialogs />);
    show(status("waitingForBrowser"));
    const dialog = screen.getByRole("dialog");
    const event = new Event("cancel", { cancelable: true });
    await act(async () => {
      dialog.dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(true);
    expect(accountsStore.getState().dialog).toBe("closed");
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Escape after the end of a login only closes it (nothing to cancel)", async () => {
    render(<AccountsDialogs />);
    show(status("failed", { error: { code: "authDenied", message: "x", details: null } }));
    await act(async () => {
      screen.getByRole("dialog").dispatchEvent(new Event("cancel", { cancelable: true }));
    });
    expect(accountsStore.getState().dialog).toBe("closed");
    expect(backend.loginCancel).not.toHaveBeenCalled();
  });

  it("Escape in the form closes it without any call", async () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("", "google"));
    await act(async () => {
      screen.getByRole("dialog").dispatchEvent(new Event("cancel", { cancelable: true }));
    });
    expect(accountsStore.getState().dialog).toBe("closed");
    expect(backend.loginCancel).not.toHaveBeenCalled();
    expect(backend.loginStart).not.toHaveBeenCalled();
  });

  it("a click on the backdrop (the dialog element itself) cancels nothing", async () => {
    render(<AccountsDialogs />);
    show(status("waitingForBrowser"));
    fireEvent.click(screen.getByRole("dialog"));
    expect(accountsStore.getState().dialog).toBe("progress");
    expect(backend.loginCancel).not.toHaveBeenCalled();
  });

  it("the Cancel button shows Connexion annulée and a way to start again", async () => {
    render(<AccountsDialogs />);
    show(status("waitingForBrowser"));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
    });
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("Connexion annulée.")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Réessayer" })).toBeInTheDocument();
  });
});

describe("the form with hostile text", () => {
  it("a 100,000-character paste is cut by the field, trimmed and sent once", async () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("", "google"));
    const input = screen.getByRole("textbox") as HTMLInputElement;
    expect(input.maxLength).toBeLessThanOrEqual(320);
    fireEvent.change(input, { target: { value: `  ${"a".repeat(100_000)}@gmail.com  ` } });
    await act(async () => {
      fireEvent.submit(input.closest("form") as HTMLFormElement);
    });
    expect(backend.loginStart).toHaveBeenCalledTimes(1);
    const sent = (backend.loginStart as ReturnType<typeof vi.fn>).mock.calls[0]?.[0] as string;
    expect(sent).toBe(sent.trim());
  });

  it("whitespace only cannot be submitted; Enter in the empty field starts nothing", async () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("", "google"));
    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "   \t " } });
    expect(screen.getByRole("button", { name: "Continuer dans le navigateur" })).toBeDisabled();
    await act(async () => {
      fireEvent.submit(input.closest("form") as HTMLFormElement);
    });
    expect(backend.loginStart).not.toHaveBeenCalled();
  });

  it("an address with right-to-left and markup characters stays text, in a ltr input", () => {
    render(<AccountsDialogs />);
    act(() =>
      accountsStore.getState().openForm("‮<img src=x onerror=alert(1)>@gmail.com", "google"),
    );
    const input = screen.getByRole("textbox") as HTMLInputElement;
    expect(input).toHaveAttribute("dir", "ltr");
    expect(input.value).toContain("<img");
    expect(document.querySelector("img")).toBeNull();
  });

  it("invalidEmail from the engine puts the French field error under the input and keeps the text", async () => {
    (backend.loginStart as ReturnType<typeof vi.fn>).mockRejectedValueOnce(
      new BackendFailure({ code: "invalidEmail", message: "x", details: null }),
    );
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("not an address", "google"));
    await act(async () => {
      fireEvent.submit(screen.getByRole("textbox").closest("form") as HTMLFormElement);
    });
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("alert").textContent).toBe(errorText("invalidEmail", null));
    expect((screen.getByRole("textbox") as HTMLInputElement).value).toBe("not an address");
  });
});

describe("the elapsed bar", () => {
  const cases: [string, Partial<LoginStatus>][] = [
    ["past the timeout", { elapsedSecs: 9_999, timeoutSecs: 300 }],
    ["negative", { elapsedSecs: -7, timeoutSecs: 300 }],
    ["no timeout known yet", { elapsedSecs: 3, timeoutSecs: 0 }],
    ["huge", { elapsedSecs: 4_294_967_295, timeoutSecs: 4_294_967_295 }],
  ];
  for (const [name, over] of cases) {
    it(`stays inside 0..100 % when ${name}`, () => {
      render(<AccountsDialogs />);
      show(status("waitingForBrowser", over));
      const bar = screen.queryByRole("progressbar");
      if (bar !== null) {
        const now = Number(bar.getAttribute("aria-valuenow"));
        const max = Number(bar.getAttribute("aria-valuemax"));
        expect(now).toBeGreaterThanOrEqual(0);
        expect(now).toBeLessThanOrEqual(max);
        const fill = bar.firstElementChild as HTMLElement;
        const width = parseFloat(fill.style.width);
        expect(width).toBeGreaterThanOrEqual(0);
        expect(width).toBeLessThanOrEqual(100);
      }
      expect(screen.getByRole("dialog").textContent ?? "").not.toMatch(/NaN|undefined|Infinity/);
    });
  }
});

describe("folder names are hostile text", () => {
  const hostile = [
    "<script>window.__pwned = 1</script>",
    '<img src=x onerror="window.__pwned = 1">',
    "[Gmail]/‮evil",
    "العربية/עברית",
    "é́́́́́́́́",
    "x".repeat(256),
    "a‍b",
    "&amp; &lt;b&gt;",
    "javascript:alert(1)",
  ];

  it("renders as text only: no element, no handler, no navigation", () => {
    const folders = [
      folder("INBOX", { isInbox: true }),
      ...hostile.map((name, i) => folder(name, { specialUse: i === 0 ? "all" : null })),
    ];
    const { container } = render(<FolderList list={list(folders)} />);
    expect(container.querySelector("script, img, a, iframe, object, svg")).toBeNull();
    expect((window as unknown as { __pwned?: number }).__pwned).toBeUndefined();
    expect(container.textContent).toContain("<script>");
    // One row for the inbox, one for the \All role; the other eight plain labels are only counted.
    expect(container.querySelectorAll("li")).toHaveLength(2);
    expect(container.textContent).toMatch(/8 autres libellés/);
  });

  it("many rows, duplicate roles and an unknown role do not break the list", () => {
    const folders = [
      ...Array.from({ length: 300 }, (_, i) => folder(`Dup ${i}`, { specialUse: "sent" })),
      folder("Mystery", { specialUse: "teleport" as unknown as FolderView["specialUse"] }),
      folder("[Gmail]", { selectable: false }),
    ];
    const { container } = render(<FolderList list={list(folders)} />);
    expect(container.querySelectorAll("li").length).toBe(300);
    // The unknown role is a plain label (counted), the Noselect container is not a label at all.
    expect(container.textContent).toMatch(/1 autre libellé/);
  });

  it("a hidden All Mail raises the alert with the French role names, in role order", () => {
    const { container } = render(
      <FolderList
        list={list([folder("INBOX", { isInbox: true })], {
          missingSpecialUse: ["junk", "all", "trash"],
        })}
      />,
    );
    const alert = container.querySelector("[role=alert]");
    expect(alert?.textContent).toContain("Tous les messages, Corbeille, Spam");
  });

  it("an empty list shows no row, no count and no warning", () => {
    const { container } = render(<FolderList list={list([])} />);
    expect(container.querySelectorAll("li")).toHaveLength(0);
    expect(container.querySelector("[role=alert]")).toBeNull();
    expect(container.textContent).not.toMatch(/autre/);
  });
});

describe("the account card and the disconnect confirmation", () => {
  const hostileAccount: ConnectedAccount = {
    id: 9,
    email: "‮<b>x</b>@gmail.com",
    method: "oauth",
    credentials: "present",
    scan: null,
  };

  it("the address is a ltr isolate and never markup", () => {
    accountsStore.setState({ connected: [hostileAccount] });
    const { container } = render(<ConnectedAccountCard account={hostileAccount} />);
    expect(container.querySelector("b")).toBeNull();
    const el = screen.getByText(/<b>x<\/b>/);
    expect(el).toHaveAttribute("dir", "ltr");
  });

  it("the confirmation names the address, says nothing is deleted, and a double click sends one logout", async () => {
    accountsStore.setState({ connected: [hostileAccount] });
    render(
      <>
        <ConnectedAccountCard account={hostileAccount} />
        <AccountsDialogs />
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Options du compte" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Se déconnecter" }));
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain(
      "Les messages et les données déjà analysées ne sont pas touchés",
    );
    expect(dialog.textContent).toContain("<b>x</b>");
    const confirm = within(dialog)
      .getAllByRole("button")
      .find((b) => /déconnecter|révoquer|confirmer/i.test(b.textContent ?? ""));
    expect(confirm, "a confirm button").toBeDefined();
    await act(async () => {
      fireEvent.click(confirm as HTMLElement);
      fireEvent.click(confirm as HTMLElement);
    });
    expect(backend.logout).toHaveBeenCalledTimes(1);
    expect(backend.logout).toHaveBeenCalledWith(9);
  });
});
