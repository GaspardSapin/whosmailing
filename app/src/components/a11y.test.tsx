// Accessibility assertions that cost nothing (spec docs/specs/08-polish-packaging.md P9): roles, names, Escape, and the
// motion and contrast media queries of the progress bars. The manual checklist is in `docs/DEVELOPMENT.md`.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AboutPanel } from "@/components/About/AboutPanel";
import { TrashMoveDialog } from "@/components/Trash/TrashMoveDialog";
import { FirstRun } from "@/components/Welcome/FirstRun";
import { OAuthClientHelp } from "@/components/Welcome/OAuthClientHelp";
import { t } from "@/locale";
import { backendStore } from "@/state/stores/backend";
import { trashStore, type ConfirmModel } from "@/state/stores/trash";
import { makeInfo } from "@/test/fixtures";
import { CODE, makeSample } from "@/test/trashFixtures";

const HERE = dirname(fileURLToPath(import.meta.url));
const INITIAL = trashStore.getState();

const MODEL: ConfirmModel = {
  accountId: 1,
  batchId: 7,
  label: "example.com",
  count: 398,
  bytes: 24_000_000,
  checked: 412,
  gone: 0,
  protectedCount: 0,
  sample: [makeSample()],
  confirmCode: CODE,
  period: null,
  exclusions: null,
  staleDays: null,
  needsTypedCount: false,
  nativeConfirm: true,
};

beforeEach(() => {
  backendStore.setState({ status: "ready", info: makeInfo(), error: null });
});
afterEach(() => trashStore.setState(INITIAL, true));

describe("roles and names", () => {
  it("every new region and dialog is named, every button has a name", () => {
    const { unmount } = render(
      <>
        <FirstRun />
        <OAuthClientHelp />
        <AboutPanel />
      </>,
    );
    expect(screen.getByRole("region", { name: t("welcome.title") })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: t("oauthHelp.title") })).toBeInTheDocument();
    for (const button of screen.getAllByRole("button")) {
      expect((button.textContent ?? "").trim(), "button without a visible name").not.toBe("");
    }
    unmount();
  });

  it("the Trash move confirmation is a named modal dialog and Escape asks to close it", () => {
    const close = vi.fn().mockResolvedValue(undefined);
    act(() =>
      trashStore.setState({
        step: "confirm",
        batchId: 7,
        accountId: 1,
        label: "example.com",
        confirm: MODEL,
        close,
      }),
    );
    const { container } = render(<TrashMoveDialog />);
    expect(screen.getByRole("dialog", { name: new RegExp(t("trash.title")) })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: t("trash.confirm.title") })).toBeInTheDocument();
    fireEvent(
      container.querySelector("dialog") as HTMLElement,
      new Event("cancel", { cancelable: true }),
    );
    expect(close).toHaveBeenCalledTimes(1);
  });
});

describe("motion and high contrast", () => {
  it("the progress bars of the dialogs and the scan panel honor reduced motion and forced colors", () => {
    for (const file of ["Accounts/Dialog.module.css", "Scan/Scan.module.css"]) {
      const css = readFileSync(join(HERE, file), "utf-8");
      expect(css, file).toContain("prefers-reduced-motion: reduce");
      expect(css, file).toContain("forced-colors: active");
    }
  });

  it("the global stylesheet draws a visible focus ring", () => {
    const css = readFileSync(join(HERE, "..", "styles", "global.css"), "utf-8");
    expect(css).toContain(":focus-visible");
  });
});
