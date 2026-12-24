// Shared set-up of the spec 12 QA suite: every test starts in French with the default view and no stored choice.
import { act, screen } from "@testing-library/react";
import { setLanguage } from "@/locale";
import type { UiLanguage } from "@/backend/types";
import { accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { languageStore } from "@/state/stores/language";
import { levelStore } from "@/state/stores/level";
import { scanStore } from "@/state/stores/scan";
import { trashStore } from "@/state/stores/trash";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo, makeLevel, makeNodes } from "@/test/fixtures";

const INITIAL = {
  accounts: accountsStore.getState(),
  scan: scanStore.getState(),
  trash: trashStore.getState(),
};

export function switchTo(language: UiLanguage): void {
  setLanguage(language);
  languageStore.setState({ language, refocus: false });
}

export function resetApp(language: UiLanguage = "fr"): void {
  localStorage.clear();
  switchTo(language);
  viewStore.setState({ ...DEFAULT_PREFS, path: [], selected: null, search: "" });
  backendStore.setState({ status: "ready", info: makeInfo(), error: null });
  levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "ready" });
}

export function restoreStores(): void {
  act(() => {
    accountsStore.setState(INITIAL.accounts, true);
    scanStore.setState(INITIAL.scan, true);
    trashStore.setState(INITIAL.trash, true);
    levelStore.setState({ level: null, levelStatus: "idle" });
    backendStore.setState({ status: "idle", error: null });
  });
  localStorage.clear();
  switchTo("fr");
}

/** The header button, found by the accessible name of spec 12 section 2 in either language. */
export function languageButton(): HTMLButtonElement {
  return screen.getByRole<HTMLButtonElement>("button", { name: /^(Langue\s:|Language:)/ });
}

/** Every text a person can read or hear: the text of the page and the naming attributes. */
export function readable(): string {
  const names = ["aria-label", "aria-valuetext", "aria-description", "title", "placeholder", "alt"];
  const attributes = [...document.querySelectorAll("*")].flatMap((e) =>
    names.map((a) => e.getAttribute(a) ?? ""),
  );
  return `${document.body.textContent ?? ""} ${attributes.join(" ")}`;
}
