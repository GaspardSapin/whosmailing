// The About panel (spec docs/specs/08-polish-packaging.md P2): version, license, source as text, notices file name.
import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { t } from "@/locale";
import { backendStore } from "@/state/stores/backend";
import { makeInfo } from "@/test/fixtures";
import { nb } from "@/test/trashFixtures";
import { AboutPanel } from "./AboutPanel";

beforeEach(() => {
  backendStore.setState({ status: "ready", info: makeInfo({ version: "1.2.3" }), error: null });
});

function open(): HTMLElement {
  render(<AboutPanel />);
  fireEvent.click(screen.getByRole("button", { name: t("about.open") }));
  return screen.getByRole("dialog", { name: t("about.title") });
}

describe("AboutPanel", () => {
  it("is closed until asked, then names the version, the license and the notices file", () => {
    render(<AboutPanel />);
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("about.open") }));
    const dialog = screen.getByRole("dialog", { name: t("about.title") });
    expect(dialog).toHaveTextContent(nb(t("about.version", { version: "1.2.3" })));
    expect(dialog).toHaveTextContent("AGPL-3.0-only");
    expect(dialog).toHaveTextContent("THIRD-PARTY-NOTICES.md");
  });

  it("names SOURCE.txt and never shows a URL or a link", () => {
    const dialog = open();
    expect(dialog).toHaveTextContent("SOURCE.txt");
    expect(dialog.textContent ?? "").not.toMatch(/https?:/);
    expect(dialog.querySelector("a, [href]")).toBeNull();
  });

  it("Escape closes it and the focus returns to the button that opened it", () => {
    const dialog = open();
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: t("about.open") })).toHaveFocus();
  });

  it("Fermer closes it", () => {
    open();
    fireEvent.click(screen.getByRole("button", { name: t("common.close") }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
