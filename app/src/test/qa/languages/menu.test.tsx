// Spec 12 section 2 and I110, I111, through the whole application: mouse, keyboard only, focus after the remount,
// Escape, Tab, the outside click, a long list, and the block during a trash dialog or move.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { App } from "@/App";
import { LanguageMenu } from "@/components/LanguageMenu/LanguageMenu";
import { languageStore } from "@/state/stores/language";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { trashStore } from "@/state/stores/trash";
import { viewStore } from "@/state/stores/view";
import { trashStatus } from "@/test/trashFixtures";
import { LANGUAGE_CODES, LANGUAGES } from "@/locale";
import { languageButton, resetApp, restoreStores } from "./support";

/** The own name of the last language of the registry: these tests stay right when one is added. */
const LAST = Object.values(LANGUAGES).at(-1)?.ownName ?? "";
beforeEach(() => resetApp());
afterEach(restoreStores);

const entry = (name: string): HTMLElement => screen.getByRole("menuitemradio", { name });
const key = (k: string): boolean =>
  fireEvent.keyDown(document.activeElement ?? document.body, { key: k });

describe("keyboard only, in the application", () => {
  it("Down, arrows that wrap, a choice, focus on the new button, and back again", () => {
    render(<App />);
    languageButton().focus();
    key("ArrowDown");
    expect(entry("Français")).toHaveFocus();
    key("ArrowUp");
    expect(entry(LAST)).toHaveFocus(); // wraps
    key("ArrowDown");
    expect(entry("Français")).toHaveFocus(); // wraps
    key("End");
    expect(entry(LAST)).toHaveFocus();
    key("Home");
    key("ArrowDown");
    expect(entry("English")).toHaveFocus();
    // A native button turns Enter and Space into a click, which jsdom does not do.
    fireEvent.click(document.activeElement as HTMLElement);
    expect(languageButton()).toHaveAccessibleName("Language: English");
    expect(languageButton()).toHaveFocus();
    expect(screen.queryByRole("menu")).toBeNull();
    key("ArrowUp");
    expect(entry(LAST)).toHaveFocus();
    key("Home");
    fireEvent.click(document.activeElement as HTMLElement);
    expect(languageButton()).toHaveAccessibleName(/^Langue\s:\sFrançais$/);
    expect(languageButton()).toHaveFocus();
    expect(document.documentElement.lang).toBe("fr");
  });

  it("entries carry their own lang and one is checked, in both languages", () => {
    render(<App />);
    const names = LANGUAGE_CODES.map((code) => LANGUAGES[code].ownName);
    for (const [i, checked] of names.entries()) {
      fireEvent.click(languageButton());
      expect(screen.getAllByRole("menuitemradio").map((e) => e.lang)).toEqual([...LANGUAGE_CODES]);
      expect(
        screen.getAllByRole("menuitemradio", { checked: true }).map((e) => e.textContent),
      ).toEqual([checked]);
      fireEvent.click(entry(names[(i + 1) % names.length] ?? ""));
    }
  });

  it("Escape closes without going up a level; the next Escape goes up", () => {
    viewStore.setState({ path: [{ axis: "domain", key: 1, label: "example.com" }] });
    render(<App />);
    languageButton().focus();
    key("ArrowDown");
    key("Escape");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(languageButton()).toHaveFocus();
    expect(viewStore.getState().path).toHaveLength(1);
    key("Escape");
    expect(viewStore.getState().path).toHaveLength(0);
  });

  it("Tab closes the menu, changes nothing and leaves from the button", () => {
    render(<App />);
    languageButton().focus();
    key("ArrowDown");
    key("ArrowDown");
    const allowed = key("Tab");
    expect(allowed).toBe(true); // the browser still moves the focus
    expect(screen.queryByRole("menu")).toBeNull();
    expect(languageButton()).toHaveFocus();
    expect(languageStore.getState().language).toBe("fr");
  });

  it("an outside click closes; a second click on the button closes", () => {
    render(<App />);
    fireEvent.click(languageButton());
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(languageButton());
    fireEvent.pointerDown(languageButton());
    fireEvent.click(languageButton());
    expect(screen.queryByRole("menu")).toBeNull();
    expect(languageButton()).toHaveAttribute("aria-expanded", "false");
  });

  it("20 quick changes leave one button, one menu at most and the last choice", () => {
    render(<App />);
    for (let i = 0; i < 20; i += 1) {
      fireEvent.click(languageButton());
      fireEvent.click(entry(i % 2 === 0 ? "English" : "Français"));
    }
    expect(screen.getAllByRole("button", { name: /^(Langue\s:|Language:)/ })).toHaveLength(1);
    expect(languageStore.getState().language).toBe("fr");
  });
});

describe("forty languages", () => {
  const many = Array.from({ length: 40 }, (_, i) => ({ code: `x${i}`, ownName: `Lang ${i}` }));

  it("keeps the given order, walks every entry, wraps, and scrolls the focused one into view", () => {
    const seen: string[] = [];
    const original = window.HTMLElement.prototype.scrollIntoView;
    window.HTMLElement.prototype.scrollIntoView = function scrollIntoView(this: HTMLElement) {
      seen.push(this.textContent ?? "");
    };
    try {
      render(<LanguageMenu entries={many} />);
      fireEvent.click(languageButton());
      expect(screen.getAllByRole("menuitemradio").map((e) => e.textContent)).toEqual(
        many.map((m) => m.ownName),
      );
      expect(entry("Lang 0")).toHaveFocus(); // none checked: the first
      for (let i = 1; i <= 40; i += 1) key("ArrowDown");
      expect(entry("Lang 0")).toHaveFocus();
      key("ArrowUp");
      expect(entry("Lang 39")).toHaveFocus();
      expect(seen).toContain("Lang 39");
      expect(languageStore.getState().language).toBe("fr");
    } finally {
      window.HTMLElement.prototype.scrollIntoView = original;
    }
  });
});

describe("blocked while a trash dialog or move is there", () => {
  it.each(["planning", "verifying", "confirm", "moving", "declined", "result", "error"] as const)(
    "dialog step %s",
    (step) => {
      render(<App />);
      const before = languageButton();
      act(() => trashStore.setState({ step, accountId: 1, batchId: 7, label: "example.com" }));
      expect(before).toBeDisabled();
      expect(before.title).not.toBe("");
      fireEvent.click(before);
      expect(screen.queryByRole("menu")).toBeNull();
      expect(languageStore.getState().language).toBe("fr");
    },
  );

  it.each(["connecting", "planning", "scanning", "finishing"] as const)(
    "a move in phase %s, dialog closed",
    (phase) => {
      render(<App />);
      act(() => scanStore.setState({ status: trashStatus(phase) }));
      expect(languageButton()).toBeDisabled();
    },
  );

  it.each(["done", "stopped", "failed"] as const)("a move that ended (%s) frees it", (phase) => {
    render(<App />);
    act(() => scanStore.setState({ status: trashStatus(phase) }));
    expect(languageButton()).toBeEnabled();
  });

  it.each(["scan", "attachments"] as const)("a running %s does not block", (kind) => {
    render(<App />);
    act(() => scanStore.setState({ status: { ...IDLE_SCAN, kind, phase: "scanning" } }));
    expect(languageButton()).toBeEnabled();
  });
});
