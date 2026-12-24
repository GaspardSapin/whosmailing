// The first-run welcome card and the OAuth help (spec docs/specs/08-polish-packaging.md section 7, P3).
import { fireEvent, render, screen, within } from "@testing-library/react";
import { act } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import type { ConnectedAccount } from "@/backend/types";
import { AccountsDialogs } from "@/components/Accounts/AccountsDialogs";
import { AccountsSection } from "@/components/Sidebar/AccountsSection";
import { t } from "@/locale";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo } from "@/test/fixtures";
import { nb } from "@/test/trashFixtures";
import { FirstRun } from "./FirstRun";
import { OAuthClientHelp } from "./OAuthClientHelp";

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

const CONNECTED: ConnectedAccount = {
  id: 5,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

beforeEach(() => {
  viewStore.setState({ ...DEFAULT_PREFS, sources: null });
  backendStore.setState({ status: "ready", info: makeInfo(), error: null });
  accountsStore.setState({
    backend: backend(),
    connected: [],
    login: IDLE_LOGIN,
    dialog: "closed",
    email: "",
    formError: null,
    foldersView: null,
    disconnect: null,
  });
});

describe("the welcome card", () => {
  it("says what WhosMailing does, that the demo is generated and how to connect, in three lines", () => {
    render(<FirstRun />);
    const card = screen.getByRole("region", { name: t("welcome.title") });
    for (const key of ["welcome.what", "welcome.demo", "welcome.connect"] as const) {
      expect(within(card).getByText(nb(t(key)))).toBeInTheDocument();
    }
    expect(card.querySelectorAll("p")).toHaveLength(3);
  });

  it("the button opens the add-account form", () => {
    render(<FirstRun />);
    fireEvent.click(screen.getByRole("button", { name: t("sidebar.addAccount") }));
    expect(accountsStore.getState().dialog).toBe("form");
  });

  it("is shown on the demo with an empty account list, in place of the plain add button", () => {
    render(<AccountsSection />);
    expect(screen.getByTestId("welcome-card")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: t("sidebar.addAccount") })).toHaveLength(1);
  });

  it("is hidden once an account is connected", () => {
    accountsStore.setState({ connected: [CONNECTED] });
    render(<AccountsSection />);
    expect(screen.queryByTestId("welcome-card")).toBeNull();
    expect(screen.getByRole("button", { name: t("sidebar.addAccount") })).toBeEnabled();
  });

  it("is hidden when the data is a database", () => {
    backendStore.setState({
      info: makeInfo({ source: { kind: "database", file: "mail.db", schemaVersion: 1 } }),
    });
    render(<AccountsSection />);
    expect(screen.queryByTestId("welcome-card")).toBeNull();
  });

  it("is hidden in browser mode, where no account can be added", () => {
    accountsStore.setState({ backend: null });
    render(<AccountsSection />);
    expect(screen.queryByTestId("welcome-card")).toBeNull();
    expect(screen.getByRole("button", { name: t("sidebar.addAccount") })).toBeDisabled();
  });
});

describe("the OAuth client help", () => {
  it("is a titled region with three numbered steps and never shows a path", () => {
    const { container } = render(<OAuthClientHelp />);
    const help = screen.getByRole("region", { name: t("oauthHelp.title") });
    const steps = within(help).getAllByRole("listitem");
    expect(steps).toHaveLength(3);
    expect(container.querySelector("ol")).not.toBeNull();
    expect(steps[1]).toHaveTextContent("oauth-client.json");
    expect(help.textContent ?? "").not.toMatch(/[A-Za-z]:\\|\/home\/|\/Users\//);
    expect(container.querySelector("a")).toBeNull();
  });
});

describe("the sign-in dialog when no OAuth client is configured", () => {
  const error = { code: "authNotConfigured", message: "x", details: null };

  it("the form shows the refusal text and the numbered help", () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.setState({ dialog: "form", tab: "google", formError: error }));
    expect(screen.getByRole("alert")).toHaveTextContent(/client OAuth Google/);
    expect(screen.getByTestId("oauth-help")).toBeInTheDocument();
  });

  it("a failed login shows the help next to the usual buttons", () => {
    render(<AccountsDialogs />);
    act(() =>
      accountsStore.setState({
        dialog: "progress",
        login: { ...IDLE_LOGIN, phase: "failed", timeoutSecs: 300, error },
      }),
    );
    expect(screen.getByTestId("oauth-help")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("accounts.retry") })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("accounts.close") })).toBeInTheDocument();
  });

  it("any other error shows no help", () => {
    render(<AccountsDialogs />);
    act(() =>
      accountsStore.setState({
        dialog: "form",
        formError: { code: "invalidEmail", message: "x", details: null },
      }),
    );
    expect(screen.queryByTestId("oauth-help")).toBeNull();
  });
});
