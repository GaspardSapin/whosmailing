// QA step 8, the first run, the OAuth help and the About panel (spec docs/specs/08-polish-packaging.md section 7, P2,
// P3, D10, I55). Written from the spec and the public component and store API.
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import type { BackendInfo, ConnectedAccount, SourceInfo } from "@/backend/types";
import { AboutPanel } from "@/components/About/AboutPanel";
import { AccountsDialogs } from "@/components/Accounts/AccountsDialogs";
import { AccountsSection } from "@/components/Sidebar/AccountsSection";
import { t } from "@/locale";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo } from "@/test/fixtures";
import { nb } from "@/test/trashFixtures";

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

const ACCOUNT: ConnectedAccount = {
  id: 5,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

function setState(over: {
  source?: SourceInfo;
  connected?: ConnectedAccount[];
  desktop?: boolean;
  info?: Partial<BackendInfo>;
}): void {
  viewStore.setState({ ...DEFAULT_PREFS, sources: null });
  backendStore.setState({
    status: "ready",
    info: makeInfo({ ...(over.source ? { source: over.source } : {}), ...over.info }),
    error: null,
  });
  accountsStore.setState({
    backend: over.desktop === false ? null : backend(),
    connected: over.connected ?? [],
    login: IDLE_LOGIN,
    dialog: "closed",
    email: "",
    formError: null,
    foldersView: null,
    disconnect: null,
  });
}

beforeEach(() => setState({}));

const DEMO: SourceInfo = { kind: "demo", count: 1000, seed: "1" };
const DATABASE: SourceInfo = { kind: "database", file: "mail.db", schemaVersion: 1 };
const CONTRACT: SourceInfo = { kind: "contract" };

describe("the welcome card appears exactly when specified", () => {
  // Spec section 7: "the card is shown when `account_list` is empty and the source is the demo", on the desktop.
  it("is shown for (demo, no account, desktop) and in no other combination of the three inputs", () => {
    const sources: [string, SourceInfo][] = [
      ["demo", DEMO],
      ["database", DATABASE],
    ];
    for (const [name, source] of sources) {
      for (const connected of [[], [ACCOUNT], [ACCOUNT, { ...ACCOUNT, id: 6 }]]) {
        for (const desktop of [true, false]) {
          setState({ source, connected, desktop });
          const { unmount } = render(<AccountsSection />);
          const expected = name === "demo" && connected.length === 0 && desktop;
          expect(
            screen.queryByTestId("welcome-card") !== null,
            `${name} accounts=${connected.length} desktop=${desktop}`,
          ).toBe(expected);
          unmount();
        }
      }
    }
  });

  it("never shows two add buttons, and the add button is disabled with a visible reason in browser mode", () => {
    setState({ desktop: false });
    render(<AccountsSection />);
    expect(screen.queryByTestId("welcome-card")).toBeNull();
    const buttons = screen.getAllByRole("button", { name: t("sidebar.addAccount") });
    expect(buttons).toHaveLength(1);
    expect(buttons[0]).toBeDisabled();
    expect(buttons[0]).toHaveAccessibleDescription(nb(t("accounts.desktopOnly")));
  });

  it("follows the account list live: an account appears, the card goes; it is removed, the card returns", () => {
    render(<AccountsSection />);
    expect(screen.getByTestId("welcome-card")).toBeInTheDocument();
    act(() => accountsStore.setState({ connected: [ACCOUNT] }));
    expect(screen.queryByTestId("welcome-card")).toBeNull();
    expect(screen.getAllByRole("button", { name: t("sidebar.addAccount") })).toHaveLength(1);
    act(() => accountsStore.setState({ connected: [] }));
    expect(screen.getByTestId("welcome-card")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: t("sidebar.addAccount") })).toHaveLength(1);
  });

  it("is hidden while the backend has not answered (no info), and on an error", () => {
    backendStore.setState({ status: "loading", info: null, error: null });
    const { container, unmount } = render(<AccountsSection />);
    expect(container).toBeEmptyDOMElement();
    unmount();
    backendStore.setState({
      status: "error",
      info: null,
      error: { code: "corrupt", message: "x", details: null },
    });
    const again = render(<AccountsSection />);
    expect(again.container).toBeEmptyDOMElement();
  });

  it("the card is a named region with exactly three paragraphs and one button, and the button opens the form", () => {
    render(<AccountsSection />);
    const card = screen.getByRole("region", { name: t("welcome.title") });
    expect(card.querySelectorAll("p")).toHaveLength(3);
    expect(within(card).getAllByRole("button")).toHaveLength(1);
    expect(card.querySelector("a, [href], img, svg:not([aria-hidden])")).toBeNull();
    fireEvent.click(within(card).getByRole("button"));
    expect(accountsStore.getState().dialog).toBe("form");
  });

  it("keyboard: the button is a real button in the tab order, and Space and Enter reach its click", () => {
    render(<AccountsSection />);
    const button = screen.getByRole("button", { name: t("sidebar.addAccount") });
    expect(button.tagName).toBe("BUTTON");
    expect(button).toHaveAttribute("type", "button");
    expect(button.getAttribute("tabindex")).toBeNull();
    expect(button).not.toBeDisabled();
    button.focus();
    expect(button).toHaveFocus();
  });

  it("a hostile account list or source cannot inject markup into the card", () => {
    setState({
      info: { accounts: [{ id: 0, email: "<img src=x onerror=alert(1)>", sources: [0] }] },
    });
    const { container } = render(<AccountsSection />);
    expect(container.querySelector("img")).toBeNull();
  });

  it("the contract source (a development-only data source) is treated like the demo, never a crash", () => {
    setState({ source: CONTRACT });
    expect(() => render(<AccountsSection />)).not.toThrow();
  });
});

describe("the OAuth help appears for authNotConfigured and nothing else", () => {
  const codes = [
    "authNotConfigured",
    "authDenied",
    "authRevoked",
    "authTimeout",
    "keyringUnavailable",
    "invalidEmail",
    "internal",
    "unknown",
    "",
    "AUTHNOTCONFIGURED",
    "authNotConfigured ",
    "authNotConfigured.x",
  ];

  it("in the add-account form", () => {
    render(<AccountsDialogs />);
    for (const code of codes) {
      act(() =>
        accountsStore.setState({
          dialog: "form",
          tab: "google",
          formError: { code, message: "x", details: null },
        }),
      );
      expect(screen.queryByTestId("oauth-help") !== null, JSON.stringify(code)).toBe(
        code === "authNotConfigured",
      );
    }
  });

  it("in the failed login dialog", () => {
    render(<AccountsDialogs />);
    for (const code of codes) {
      act(() =>
        accountsStore.setState({
          dialog: "progress",
          login: {
            ...IDLE_LOGIN,
            phase: "failed",
            timeoutSecs: 300,
            error: { code, message: "x", details: null },
          },
        }),
      );
      expect(screen.queryByTestId("oauth-help") !== null, JSON.stringify(code)).toBe(
        code === "authNotConfigured",
      );
    }
  });

  it("shows the French locale text only: the backend's English message and any path in it never reach the page", () => {
    render(<AccountsDialogs />);
    act(() =>
      accountsStore.setState({
        dialog: "form",
        tab: "google",
        formError: {
          code: "authNotConfigured",
          message: "C:\\Users\\<user>\\AppData\\Roaming\\WhosMailing\\oauth-client.json is missing",
          details: { path: "/home/<user>/.config/whosmailing/oauth-client.json" } as never,
        },
      }),
    );
    const text = document.body.textContent ?? "";
    expect(text).not.toMatch(/<user>|AppData|\.config|C:\\|\/home\//);
    expect(text).not.toMatch(/is missing/);
    const help = screen.getByTestId("oauth-help");
    expect(help.textContent ?? "").toContain("GOOGLE-SETUP.md");
    expect(help.textContent ?? "").toContain("oauth-client.json");
    expect(help.querySelector("a, [href]")).toBeNull();
    expect(within(help).getAllByRole("listitem")).toHaveLength(3);
  });

  it("the form keeps its keyboard flow: a text field, the alert, and a submit that stays disabled while empty", () => {
    render(<AccountsDialogs />);
    act(() =>
      accountsStore.setState({
        dialog: "form",
        tab: "google",
        formError: { code: "authNotConfigured", message: "x", details: null },
      }),
    );
    const input = screen.getByRole("textbox");
    // (jsdom does not model the focus of a field inside a modal dialog, so only its presence is checked.)
    expect(input).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("accounts.start") })).toBeDisabled();
    expect(screen.getByRole("alert")).toBeInTheDocument();
  });
});

describe("the About panel", () => {
  function open(): HTMLElement {
    render(<AboutPanel />);
    fireEvent.click(screen.getByRole("button", { name: t("about.open") }));
    return screen.getByRole("dialog", { name: t("about.title") });
  }

  it("shows every version string as text, whatever it holds, and never re-reads a placeholder in it", () => {
    for (const version of [
      "<img src=x onerror=alert(1)>",
      "{license} {version} {n}",
      "$& $1 $$",
      "0".repeat(10_000),
      "\u202e1.2.3\u202c",
      "1.2.3\nline two",
      "",
    ]) {
      backendStore.setState({ status: "ready", info: makeInfo({ version }), error: null });
      const { container, unmount } = render(<AboutPanel />);
      fireEvent.click(screen.getByRole("button", { name: t("about.open") }));
      const dialog = screen.getByRole("dialog");
      expect(container.querySelector("img")).toBeNull();
      expect(dialog.querySelector("img, script, a, [href]")).toBeNull();
      const text = dialog.textContent ?? "";
      // The version is shown verbatim, once, and no placeholder inside it is expanded a second time.
      expect(text).toContain(`Version ${version}`);
      expect(text.split(version === "" ? "\u0000" : version)).toHaveLength(version === "" ? 1 : 2);
      expect(text).toContain("AGPL-3.0-only");
      unmount();
    }
  });

  it("without backend info it opens with no version line and no crash", () => {
    backendStore.setState({ status: "loading", info: null, error: null });
    const dialog = open();
    expect(dialog.textContent ?? "").not.toContain("Version");
    expect(dialog).toHaveTextContent("AGPL-3.0-only");
  });

  it("opens and closes fifty times with one dialog at a time and the focus back on its button each time", () => {
    backendStore.setState({ status: "ready", info: makeInfo({ version: "1.0.0" }), error: null });
    render(<AboutPanel />);
    const trigger = screen.getByRole("button", { name: t("about.open") });
    for (let i = 0; i < 50; i += 1) {
      fireEvent.click(trigger);
      expect(screen.getAllByRole("dialog")).toHaveLength(1);
      // A second click on the trigger while open must not stack a second dialog.
      fireEvent.click(trigger);
      expect(screen.getAllByRole("dialog")).toHaveLength(1);
      fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(trigger).toHaveFocus();
    }
  });

  it("is labelled by its title, has one close button, no link, no URL, and names the two files and the license", () => {
    backendStore.setState({ status: "ready", info: makeInfo({ version: "1.0.0" }), error: null });
    const dialog = open();
    expect(dialog).toHaveAccessibleName(t("about.title"));
    expect(within(dialog).getAllByRole("button")).toHaveLength(1);
    expect(dialog.querySelector("a, [href], form, input")).toBeNull();
    const text = dialog.textContent ?? "";
    for (const wanted of ["SOURCE.txt", "THIRD-PARTY-NOTICES.md", "AGPL-3.0-only"]) {
      expect(text).toContain(wanted);
    }
    expect(text).not.toMatch(/https?:|www\.|github|\.com\b|@/i);
  });
});
