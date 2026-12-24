// Spec 12 D3, I104: a change while something is going on. Nothing is restarted or lost that lives in a store, no
// typed code survives, and no screen keeps a text of the previous language, in both directions.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "@/App";
import { createMockAccountsBackend } from "@/backend/accounts/accounts.mock";
import { createMockScanBackend } from "@/backend/scan/scan.mock";
import { accountsStore, IDLE_LOGIN } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { languageStore } from "@/state/stores/language";
import { scanStore } from "@/state/stores/scan";
import { trashStore } from "@/state/stores/trash";
import { viewStore } from "@/state/stores/view";
import { makeInfo } from "@/test/fixtures";
import { foreignTexts } from "@/test/languages";
import { LANGUAGE_CODES } from "@/locale";
import type { UiLanguage } from "@/backend/types";
import { makeBatch } from "@/test/trashFixtures";
import { languageButton, readable, resetApp, restoreStores, switchTo } from "./support";

beforeEach(() => resetApp());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  restoreStores();
});

function chooseByMenu(name: "Français" | "English"): void {
  fireEvent.click(languageButton());
  fireEvent.click(screen.getByRole("menuitemradio", { name }));
}

/** The page shows `now` and holds no text of another registered language. */
const expectOnly = (now: UiLanguage): void => {
  expect(document.documentElement.lang).toBe(now);
  const text = readable();
  expect(foreignTexts(now).filter((foreign) => text.includes(foreign))).toEqual([]);
};

describe("during a mock scan", () => {
  it("nothing is restarted or cancelled, the progress goes on and ends", async () => {
    vi.useFakeTimers();
    const backend = await createMockScanBackend({ latencyMs: 0, startMs: 0 });
    if (backend === null) throw new Error("mock scan");
    const start = vi.spyOn(backend, "start");
    const cancel = vi.spyOn(backend, "cancel");
    act(() => scanStore.getState().attach(backend));
    await act(() => scanStore.getState().start(1));
    render(<App />);
    await act(() => vi.advanceTimersByTimeAsync(3_000));
    const before = scanStore.getState().status;
    expect(before.messagesDone).toBeGreaterThan(0);

    chooseByMenu("English");
    expect(scanStore.getState().status).toBe(before); // the same snapshot: not reset
    await act(() => vi.advanceTimersByTimeAsync(3_000));
    const after = scanStore.getState().status;
    expect(after.messagesDone).toBeGreaterThan(before.messagesDone);
    expect(after.elapsedSecs).toBeGreaterThan(before.elapsedSecs);
    expect(screen.getByRole("region", { name: "Scanning…" })).toBeInTheDocument();

    chooseByMenu("Français");
    await act(() => vi.advanceTimersByTimeAsync(20_000));
    expect(scanStore.getState().status.phase).toBe("done");
    expect(start).toHaveBeenCalledTimes(1);
    expect(cancel).not.toHaveBeenCalled();
  });
});

describe("what lives in the stores survives", () => {
  it("filters, search, path, selection, view and panels", () => {
    viewStore.setState({
      surface: "count",
      box: "sent",
      read: "unread",
      view: "list",
      search: "Bücher עברית",
      path: [{ axis: "domain", key: 1, label: "example.com" }],
      selected: { kind: "node", key: 2 },
    });
    render(<App />);
    const before = viewStore.getState();
    chooseByMenu("English");
    expect(viewStore.getState()).toBe(before);
    expect(screen.getByRole("textbox", { name: "Search" })).toHaveValue("Bücher עברית");
  });

  it("a crumb without a label is worded again in the new language", () => {
    viewStore.setState({ path: [{ axis: "domain", key: 0, label: "" }] });
    render(<App />);
    expect(screen.getByRole("navigation", { name: "Chemin" })).toHaveTextContent(
      "(domaine inconnu)",
    );
    chooseByMenu("English");
    expect(screen.getByRole("navigation", { name: "Path" })).toHaveTextContent("(unknown domain)");
  });
});

describe("the add-account form half filled", () => {
  // In a browser the dialog is modal, so the button cannot be reached; a change that came anyway must keep no code.
  it.each(LANGUAGE_CODES)("keeps no typed code anywhere (to %s)", async (to) => {
    switchTo(LANGUAGE_CODES.find((code) => code !== to) ?? to);
    const backend = await createMockAccountsBackend({ latencyMs: 0 });
    if (backend === null) throw new Error("mock accounts");
    const login = vi.spyOn(accountsStore.getState(), "startAppPasswordLogin");
    act(() => accountsStore.getState().attach(backend));
    act(() => accountsStore.getState().openForm("me@example.com", "appPassword"));
    render(<App />);
    const code = "abcdwxyzabcdwxyz";
    const field = document.querySelector<HTMLInputElement>('input[type="password"]');
    if (field === null) throw new Error("password field");
    fireEvent.change(field, { target: { value: code } });

    act(() => languageStore.getState().choose(to));

    const fresh = document.querySelector<HTMLInputElement>('input[type="password"]');
    expect(fresh).not.toBeNull();
    expect(fresh).not.toBe(field);
    expect(fresh?.value).toBe("");
    expect(new XMLSerializer().serializeToString(document.body)).not.toContain(code);
    expect([...document.querySelectorAll("input")].map((i) => i.value)).not.toContain(code);
    expect(JSON.stringify(accountsStore.getState())).not.toContain(code);
    expect(JSON.stringify({ ...localStorage })).not.toContain(code);
    expect(login).not.toHaveBeenCalled();
    expect(accountsStore.getState().tab).toBe("appPassword");
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expectOnly(to);
  });
});

describe("one language per screen, in both directions", () => {
  const account = { id: 1, email: "me@example.com", method: "appPassword", scan: null } as const;
  const screens: Record<string, () => void> = {
    treemap: () => {},
    list: () => viewStore.setState({ view: "list" }),
    detail: () => viewStore.setState({ selected: { kind: "node", key: 1 } }),
    welcome: () =>
      backendStore.setState({
        info: makeInfo({ source: { kind: "demo", count: 1000, seed: "1" } }),
      }),
    addGoogle: () => accountsStore.getState().openForm("me@example.com", "google"),
    addCode: () => accountsStore.getState().openForm("me@example.com", "appPassword"),
    progress: () =>
      accountsStore.setState({
        dialog: "progress",
        login: { ...IDLE_LOGIN, phase: "waitingForBrowser", elapsedSecs: 3, timeoutSecs: 300 },
      }),
    disconnect: () =>
      accountsStore.setState({
        disconnect: {
          account: { ...account, credentials: "present" },
          step: "confirm",
          result: null,
          error: null,
        },
      }),
    moves: () =>
      trashStore.setState({
        panelOpen: true,
        batches: {
          status: "ready",
          loadedAtMs: Date.now(),
          error: null,
          list: [makeBatch({ createdAt: Math.floor(Date.now() / 1000) })],
        },
      }),
    loadFailure: () =>
      backendStore.setState({
        status: "error",
        error: { code: "io", message: "x", details: null },
      }),
    loading: () => backendStore.setState({ status: "loading" }),
  };

  it.each(Object.keys(screens))("%s", (name) => {
    act(() => screens[name]?.());
    render(<App />);
    // Every other language in turn, then back to the first.
    for (const to of [...LANGUAGE_CODES.slice(1), ...LANGUAGE_CODES.slice(0, 1)]) {
      act(() => languageStore.getState().choose(to));
      expectOnly(to);
    }
  });
});

describe("long titles in the sidebar (spec 12 section 7, layouts)", () => {
  // Seen in headless Edge: the French title of a sync is cut after "me@..." at every window size, with no tooltip.
  it("QA: the title of a running scan keeps its full text in a tooltip", async () => {
    const backend = await createMockScanBackend({ latencyMs: 0, startMs: 0 });
    if (backend === null) throw new Error("mock scan");
    const accounts = await createMockAccountsBackend({ latencyMs: 0, trashAccount: true });
    if (accounts === null) throw new Error("mock accounts");
    act(() => accountsStore.getState().attach(accounts));
    await act(() => accountsStore.getState().refresh());
    const id = accountsStore.getState().connected[0]?.id ?? 0;
    act(() => scanStore.getState().attach(backend));
    await act(() => scanStore.getState().start(id));
    render(<App />);
    const title = screen.getByRole("heading", { level: 3, name: /me@gmail\.com/ });
    expect(title.closest("[title]")?.getAttribute("title")).toContain(title.textContent ?? "?");
    await act(() => scanStore.getState().cancel());
  });
});
