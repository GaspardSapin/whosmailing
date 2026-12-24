// Spec 12 I104: a screen shows one language. The main views and dialogs are rendered in every registered language and
// no text of another one (nor, in an ASCII language, any other letter: the data here is ASCII) is left, in the text or
// in the attributes a person reads. A
// choice made during a running mock scan changes the texts and neither stops nor restarts the run.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "@/App";
import { createMockAccountsBackend } from "@/backend/accounts/accounts.mock";
import { createMockScanBackend } from "@/backend/scan/scan.mock";
import { LANGUAGE_CODES, setLanguage, t } from "@/locale";
import { accountsStore, IDLE_LOGIN } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { languageStore } from "@/state/stores/language";
import { levelStore } from "@/state/stores/level";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { trashStore } from "@/state/stores/trash";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo, makeLevel, makeNodes } from "@/test/fixtures";
import { makeBatch } from "@/test/trashFixtures";
import { foreignTexts, isAsciiLanguage } from "@/test/languages";

const INITIAL = {
  accounts: accountsStore.getState(),
  scan: scanStore.getState(),
  trash: trashStore.getState(),
};

beforeEach(() => {
  setLanguage("en");
  languageStore.setState({ language: "en", refocus: false });
  viewStore.setState({ ...DEFAULT_PREFS, path: [], selected: { kind: "node", key: 1 } });
  backendStore.setState({ status: "ready", info: makeInfo() });
  levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "ready" });
});

afterEach(() => {
  act(() => {
    accountsStore.setState(INITIAL.accounts, true);
    scanStore.setState(INITIAL.scan, true);
    trashStore.setState(INITIAL.trash, true);
    levelStore.setState({ level: null, levelStatus: "idle" });
  });
  setLanguage("fr");
  languageStore.setState({ language: "fr", refocus: false });
});

function readable(): string {
  const attributes = [...document.querySelectorAll("*")].flatMap((e) =>
    ["aria-label", "title", "placeholder"].map((a) => e.getAttribute(a) ?? ""),
  );
  // The hidden or closed menu entries name other languages in their own name; the menu is closed here.
  return `${document.body.textContent ?? ""} ${attributes.join(" ")}`;
}

/** The page holds no text of another registered language than the one shown. */
function expectOneLanguage(): void {
  const language = languageStore.getState().language;
  const text = readable();
  expect(foreignTexts(language).filter((foreign) => text.includes(foreign))).toEqual([]);
  if (isAsciiLanguage(language)) expect(/(?![\x00-\x7f])\p{L}/u.exec(text)?.[0] ?? "").toBe("");
}

async function connectAccount(): Promise<void> {
  const backend = await createMockAccountsBackend({ latencyMs: 0, trashAccount: true });
  if (backend === null) throw new Error("mock accounts");
  // The mock's folder names are a French mailbox's: server data, not a text of the page.
  act(() =>
    accountsStore.getState().attach({
      ...backend,
      list: () => backend.list(),
      logout: (id) => backend.logout(id),
      folders: async (id) => {
        const list = await backend.folders(id);
        return { ...list, folders: list.folders.map((f, i) => ({ ...f, name: `box-${i}` })) };
      },
    }),
  );
  await act(() => accountsStore.getState().refresh());
}

describe.each(LANGUAGE_CODES)("one language per screen: %s", (language) => {
  beforeEach(() => {
    setLanguage(language);
    languageStore.setState({ language, refocus: false });
  });

  describe("every main view and dialog", () => {
    it("the shell, treemap and list, with the welcome card and the about panel", () => {
      render(<App />);
      expectOneLanguage();
      act(() => viewStore.getState().setView("list"));
      expectOneLanguage();
      fireEvent.click(screen.getByRole("button", { name: t("about.open") }));
      expectOneLanguage();
    });

    it("the add-account dialog, both ways, and the account card with its menu", async () => {
      await connectAccount();
      render(<App />);
      act(() => accountsStore.setState({ dialog: "form", login: IDLE_LOGIN }));
      expectOneLanguage();
      act(() => accountsStore.getState().openForm("me@gmail.com", "google"));
      expectOneLanguage();
    });

    it("the trash confirmation and the panel of moves", () => {
      render(<App />);
      act(() =>
        trashStore.setState({
          step: "confirm",
          accountId: 1,
          confirm: {
            accountId: 1,
            batchId: 7,
            label: "example.com",
            count: 1_200,
            bytes: 25_000_000,
            checked: 1_200,
            gone: 2,
            protectedCount: 1,
            sample: [
              { party: "a@example.com", partyIsSuspicious: false, size: 1_000, day: 20_000 },
            ],
            confirmCode: "3f9a1c07d2be",
            period: { firstDay: 15_000, lastDay: 20_000 },
            exclusions: { starred: 1, drafts: 2, sent: 3 },
            staleDays: 12,
            needsTypedCount: true,
            nativeConfirm: true,
            sentEarlier: 4,
          },
        }),
      );
      expectOneLanguage();
      act(() =>
        trashStore.setState({
          step: "closed",
          confirm: null,
          panelOpen: true,
          batches: {
            status: "ready",
            loadedAtMs: Date.now(),
            error: null,
            list: [makeBatch({ createdAt: Math.floor(Date.now() / 1000), moved: 3 })],
          },
        }),
      );
      expectOneLanguage();
    });
  });

  describe("the account dialogs, the welcome card and the trash outcomes", () => {
    const account = (method: "oauth" | "appPassword") => ({
      id: 1,
      email: "me@gmail.com",
      method,
      credentials: "present" as const,
      scan: null,
    });

    it("the folders dialog and the disconnect confirmation, at every step and both ways", async () => {
      await connectAccount();
      render(<App />);
      const id = accountsStore.getState().connected[0]?.id;
      if (id === undefined) throw new Error("mock account");
      await act(() => accountsStore.getState().showFolders(id));
      expect(screen.getByRole("dialog")).toHaveTextContent("box-0");
      expectOneLanguage();
      act(() => accountsStore.setState({ dialog: "closed", foldersView: null }));
      for (const method of ["oauth", "appPassword"] as const) {
        const base = { account: account(method), result: null, error: null };
        for (const step of ["confirm", "working"] as const) {
          act(() => accountsStore.setState({ disconnect: { ...base, step } }));
          expectOneLanguage();
        }
        act(() =>
          accountsStore.setState({
            disconnect: {
              ...base,
              step: "done",
              result: { revoked: false, credentialsDeleted: true, method },
            },
          }),
        );
        expectOneLanguage();
        act(() =>
          accountsStore.setState({
            disconnect: {
              ...base,
              step: "failed",
              error: { code: "keyringUnavailable", message: "", details: null },
            },
          }),
        );
        expectOneLanguage();
      }
    });

    it("the login progress, in every phase", () => {
      render(<App />);
      const phases = [
        "starting",
        "waitingForBrowser",
        "exchangingCode",
        "checkingMailbox",
        "done",
        "cancelled",
        "failed",
      ] as const;
      for (const phase of phases) {
        act(() =>
          accountsStore.setState({
            dialog: "progress",
            login: {
              ...IDLE_LOGIN,
              phase,
              elapsedSecs: 3,
              timeoutSecs: 300,
              account: phase === "done" ? account("oauth") : null,
              error: phase === "failed" ? { code: "authDenied", message: "", details: null } : null,
            },
          }),
        );
        expect(screen.getByRole("dialog")).toBeInTheDocument();
        expectOneLanguage();
      }
    });

    it("the refused-scan dialog, for every reason", () => {
      render(<App />);
      for (const reason of ["allMailHidden", "sentHidden", "demoDatabase", "noCompleteScan"]) {
        act(() =>
          scanStore.setState({
            refusal: { code: "scanRefused", message: "", details: { reason } },
          }),
        );
        expect(screen.getByRole("dialog")).toBeInTheDocument();
        expectOneLanguage();
      }
    });

    it("the welcome card of the first run", async () => {
      const backend = await createMockAccountsBackend({ latencyMs: 0 });
      if (backend === null) throw new Error("mock accounts");
      act(() => accountsStore.getState().attach({ ...backend, list: () => Promise.resolve([]) }));
      act(() =>
        backendStore.setState({
          info: makeInfo({ source: { kind: "demo", count: 1000, seed: "1" } }),
        }),
      );
      render(<App />);
      expect(screen.getByTestId("welcome-card")).toBeInTheDocument();
      expectOneLanguage();
    });

    it("the declined and error steps of a move, and the batch panel in every state", () => {
      render(<App />);
      const failure = { code: "trashRefused", message: "", details: { reason: "planExpired" } };
      for (const step of ["declined", "error", "planning", "verifying"] as const) {
        act(() =>
          trashStore.setState({
            step,
            accountId: 1,
            batchId: 7,
            label: "example.com",
            error: step === "error" ? failure : null,
          }),
        );
        expect(screen.getByRole("dialog")).toBeInTheDocument();
        expectOneLanguage();
      }
      const now = Math.floor(Date.now() / 1000);
      const states = ["draft", "confirmed", "running", "done", "aborted"] as const;
      act(() =>
        trashStore.setState({
          step: "closed",
          panelOpen: true,
          batches: {
            status: "ready",
            loadedAtMs: Date.now(),
            error: null,
            list: states.map((state, i) =>
              makeBatch({ id: i + 1, state, createdAt: now, moved: 1, confirmedAt: now }),
            ),
          },
        }),
      );
      expectOneLanguage();
      for (const status of ["loading", "error"] as const) {
        act(() =>
          trashStore.setState({
            batches: {
              status,
              loadedAtMs: Date.now(),
              list: [],
              error: status === "error" ? failure : null,
            },
          }),
        );
        expectOneLanguage();
      }
    });
  });
});

describe("a choice during a mock scan", () => {
  it("changes the texts and leaves the run alone", async () => {
    setLanguage("fr");
    languageStore.setState({ language: "fr" });
    const backend = await createMockScanBackend({ latencyMs: 0, startMs: 0 });
    if (backend === null) throw new Error("mock scan");
    const cancel = vi.spyOn(backend, "cancel");
    const start = vi.spyOn(backend, "start");
    act(() => scanStore.getState().attach(backend));
    await act(() => scanStore.getState().start(1));
    render(<App />);
    expect(screen.getByRole("region", { name: "Analyse en cours\u2026" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /^Langue/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "English" }));
    expect(screen.getByRole("region", { name: "Scanning\u2026" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Analyse en cours\u2026" })).toBeNull();
    expect(scanStore.getState().status.phase).not.toBe(IDLE_SCAN.phase);
    expect(start).toHaveBeenCalledTimes(1);
    expect(cancel).not.toHaveBeenCalled();
    await act(() => scanStore.getState().cancel());
  });
});
