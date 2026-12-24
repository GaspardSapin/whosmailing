// The language button and its menu (spec 12 section 2, I110, I111): names, roles, keyboard, the remount of the tree,
// Escape without going up a level, and the block during a move to Trash.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { App } from "@/App";
import { BootGate } from "@/components/Feedback/BootGate";
import { Header } from "@/components/Header/Header";
import { handleGlobalKey } from "@/components/Shell/Shell";
import { LANGUAGE_CODES, LANGUAGES, setLanguage } from "@/locale";
import { backendStore } from "@/state/stores/backend";
import { languageStore } from "@/state/stores/language";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { trashStore } from "@/state/stores/trash";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { trashStatus } from "@/test/trashFixtures";
import { LanguageMenu } from "./LanguageMenu";

const TRASH = trashStore.getState();

beforeEach(() => {
  setLanguage("fr");
  languageStore.setState({ language: "fr", refocus: false });
  viewStore.setState({ ...DEFAULT_PREFS, path: [], selected: null });
});

afterEach(() => {
  act(() => {
    trashStore.setState(TRASH, true);
    scanStore.setState({ status: IDLE_SCAN });
    backendStore.setState({ status: "idle", error: null });
  });
  setLanguage("fr");
  languageStore.setState({ language: "fr", refocus: false });
});

const button = (): HTMLElement => screen.getByRole("button", { name: /^(Langue\s:|Language:)/ });
const entries = (): HTMLElement[] => screen.getAllByRole("menuitemradio");

describe("LanguageMenu", () => {
  it("shows its own name in an accessible name that contains it, and lists every language", () => {
    render(<LanguageMenu />);
    expect(button()).toHaveAccessibleName(/^Langue\s:\sFran\u00e7ais$/);
    expect(button()).toHaveTextContent("Fran\u00e7ais");
    expect(button().querySelectorAll("svg")).toHaveLength(2);
    expect(button()).toHaveAttribute("aria-haspopup", "menu");
    expect(button()).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(button());
    expect(button()).toHaveAttribute("aria-expanded", "true");
    expect(button()).toHaveAttribute("aria-controls", screen.getByRole("menu").id);
    expect(entries().map((e) => [e.textContent, e.lang, e.getAttribute("aria-checked")])).toEqual(
      LANGUAGE_CODES.map((code) => [LANGUAGES[code].ownName, code, String(code === "fr")]),
    );
    expect(entries()[0]?.querySelector("svg")).not.toBeNull(); // a check mark as well as aria-checked
    expect(entries()[1]?.querySelector("svg")).toBeNull();
  });

  it("opens with Down on the current entry and with Up on the last; moving changes nothing", () => {
    render(<LanguageMenu />);
    fireEvent.keyDown(button(), { key: "ArrowDown" });
    expect(entries()[0]).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowDown" });
    expect(entries()[1]).toHaveFocus();
    expect(languageStore.getState().language).toBe("fr");
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    fireEvent.keyDown(button(), { key: "ArrowUp" });
    expect(entries().at(-1)).toHaveFocus();
  });

  it("works with a long list: Home, End and focus over 40 entries", () => {
    const many = Array.from({ length: 40 }, (_, i) => ({ code: `x${i}`, ownName: `Lang ${i}` }));
    render(<LanguageMenu entries={many} />);
    fireEvent.click(button());
    const menu = screen.getByRole("menu");
    fireEvent.keyDown(menu, { key: "End" });
    expect(entries()[39]).toHaveFocus();
    fireEvent.keyDown(menu, { key: "Home" });
    expect(entries()[0]).toHaveFocus();
  });

  it("a choice applies at once and the remounted button takes the focus back", () => {
    act(() => backendStore.setState({ status: "ready" }));
    render(<App />);
    const before = button();
    fireEvent.click(before);
    fireEvent.click(screen.getByRole("menuitemradio", { name: "English" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button()).not.toBe(before); // the tree was remounted
    expect(button()).toHaveAccessibleName("Language: English");
    expect(button()).toHaveFocus();
    expect(document.documentElement.lang).toBe("en");
    expect(screen.getByText("All messages")).toBeInTheDocument();
    expect(screen.queryByText("Tous les messages")).toBeNull();
  });

  it("choosing the current language closes and keeps the focus", () => {
    render(<LanguageMenu />);
    fireEvent.click(button());
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Fran\u00e7ais" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button()).toHaveFocus();
  });

  it("Escape in the menu closes it without going up a level", () => {
    viewStore.setState({ path: [{ axis: "domain", key: 1, label: "example.com" }] });
    window.addEventListener("keydown", handleGlobalKey);
    render(<LanguageMenu />);
    fireEvent.click(button());
    fireEvent.keyDown(screen.getByRole("menuitemradio", { name: "English" }), { key: "Escape" });
    window.removeEventListener("keydown", handleGlobalKey);
    expect(viewStore.getState().path).toHaveLength(1);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button()).toHaveFocus();
  });

  it("is disabled, with the reason, while the trash dialog is open", () => {
    render(<LanguageMenu />);
    fireEvent.click(button());
    act(() => trashStore.setState({ step: "confirm" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button()).toBeDisabled();
    expect(button()).toHaveAttribute(
      "title",
      "Terminez d\u2019abord le d\u00e9placement vers la corbeille.",
    );
  });

  it("is disabled while a trash move runs in the scan slot, not while a scan runs", () => {
    render(<LanguageMenu />);
    act(() => scanStore.setState({ status: trashStatus("scanning") }));
    expect(button()).toBeDisabled();
    act(() => scanStore.setState({ status: { ...IDLE_SCAN, kind: "scan", phase: "scanning" } }));
    expect(button()).toBeEnabled();
  });

  it("is in the header and on the loading and failure screens", () => {
    const header = render(<Header />);
    expect(button()).toBeInTheDocument();
    header.unmount();
    act(() => backendStore.setState({ status: "loading", error: null }));
    const loading = render(<BootGate>x</BootGate>);
    expect(button()).toBeInTheDocument();
    loading.unmount();
    act(() =>
      backendStore.setState({
        status: "error",
        error: { code: "io", message: "", details: null },
      }),
    );
    render(<BootGate>x</BootGate>);
    expect(button()).toBeInTheDocument();
  });
});
