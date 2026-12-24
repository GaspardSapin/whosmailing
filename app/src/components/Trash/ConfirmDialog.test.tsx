// The confirmation step (spec 07 section 11.2 point 3): verified numbers, the typed count above 1,000, hostile text
// rendered as text inside an isolate, and the sentences about Gmail's Trash.
import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { formatBytes } from "@/format/bytes";
import { t, tp } from "@/locale";
import type { ConfirmModel } from "@/state/stores/trash";
import { makeSample, nb } from "@/test/trashFixtures";
import { ConfirmDialog } from "./ConfirmDialog";

const HEBREW_ADDRESS = "\u05d0paypal.com\u05d1@evil.net";

function model(over: Partial<ConfirmModel> = {}): ConfirmModel {
  return {
    accountId: 1,
    batchId: 7,
    label: "example.com",
    count: 398,
    bytes: 24_000_000,
    checked: 412,
    gone: 0,
    protectedCount: 0,
    sample: [makeSample()],
    confirmCode: "3f9a1c07d2be",
    period: { firstDay: 16_001, lastDay: 20_800 },
    exclusions: { starred: 12, drafts: 0, sent: 3 },
    staleDays: null,
    needsTypedCount: false,
    nativeConfirm: true,
    ...over,
  };
}

function setup(m: ConfirmModel, labelDir: "ltr" | "auto" = "ltr") {
  const onConfirm = vi.fn();
  const onCancel = vi.fn();
  const view = render(
    <ConfirmDialog model={m} labelDir={labelDir} onConfirm={onConfirm} onCancel={onCancel} />,
  );
  return { onConfirm, onCancel, ...view };
}

describe("ConfirmDialog", () => {
  it("shows the verified count and size, the Trash sentence and the two buttons", () => {
    setup(model());
    expect(
      screen.getByText(nb(tp("trash.confirm.summary", 398, { size: formatBytes(24_000_000) }))),
    ).toBeInTheDocument();
    expect(screen.getByText(nb(t("trash.confirm.where")))).toBeInTheDocument();
    expect(screen.getByText(/30 jours/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("trash.confirm.continue") })).toBeEnabled();
    expect(screen.getByRole("button", { name: t("trash.confirm.cancel") })).toBeInTheDocument();
  });

  it("the button says Continuer for any count and the native window is announced", () => {
    setup(model({ count: 1, bytes: 900 }));
    expect(screen.getByRole("button", { name: t("trash.confirm.continue") })).toBeInTheDocument();
    expect(screen.getByText(t("trash.confirm.nativeNote"))).toBeInTheDocument();
  });

  it("on a platform where the native window is not verified: explains, offers no move, keeps Annuler", () => {
    const { onConfirm, onCancel } = setup(model({ nativeConfirm: false }));
    expect(screen.getByRole("status")).toHaveTextContent(nb(t("trash.disabled.platform")));
    const go = screen.getByRole("button", { name: t("trash.confirm.continue") });
    expect(go).toBeDisabled();
    fireEvent.click(go);
    expect(onConfirm).not.toHaveBeenCalled();
    expect(screen.queryByText(t("trash.confirm.nativeNote"))).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.cancel") }));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("confirm and cancel call their handlers", () => {
    const { onConfirm, onCancel } = setup(model());
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.continue") }));
    fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.cancel") }));
    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("lists the ten-message sample with size, date and sender, the sender isolated left to right", () => {
    setup(model({ sample: [makeSample({ party: HEBREW_ADDRESS }), makeSample({ size: 10 })] }));
    const table = screen.getByRole("table");
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(3);
    const sender = [...table.querySelectorAll("bdi")].find((b) => b.textContent === HEBREW_ADDRESS);
    expect(sender?.getAttribute("dir")).toBe("ltr");
  });

  it("renders a hostile label as text in a bdi, with the direction it is given", () => {
    const hostile = "<img src=x onerror=alert(1)>";
    const { container } = setup(model({ label: hostile }), "auto");
    expect(container.querySelector("img")).toBeNull();
    const label = [...container.querySelectorAll("bdi")].find((b) => b.textContent === hostile);
    expect(label?.getAttribute("dir")).toBe("auto");
    const address = setup(model({ label: HEBREW_ADDRESS }), "ltr");
    const bdi = [...address.container.querySelectorAll("bdi")].find(
      (b) => b.textContent === HEBREW_ADDRESS,
    );
    expect(bdi?.getAttribute("dir")).toBe("ltr");
  });

  it("says what was left out and what vanished, only when there is something", () => {
    const { rerender, onConfirm, onCancel } = setup(model({ gone: 9, protectedCount: 5 }));
    expect(
      screen.getByText(nb(t("trash.confirm.leftOut", { starred: 12, drafts: 0, sent: 3 }))),
    ).toBeInTheDocument();
    expect(
      screen.getByText(nb(t("trash.confirm.vanished", { gone: 9, protected: 5 }))),
    ).toBeInTheDocument();
    rerender(
      <ConfirmDialog
        model={model({ exclusions: { starred: 0, drafts: 0, sent: 0 } })}
        labelDir="ltr"
        onConfirm={onConfirm}
        onCancel={onCancel}
      />,
    );
    expect(screen.queryByText(/laissés de côté/i)).toBeNull();
    expect(screen.queryByText(/Laissés tels quels/)).toBeNull();
  });

  it("shows the period when the plan is known, and not when the flow started from the list", () => {
    const { rerender, onConfirm, onCancel } = setup(model());
    expect(screen.getByText(/Période/)).toBeInTheDocument();
    rerender(
      <ConfirmDialog
        model={model({ period: null, exclusions: null })}
        labelDir="ltr"
        onConfirm={onConfirm}
        onCancel={onCancel}
      />,
    );
    expect(screen.queryByText(/Période/)).toBeNull();
  });

  it("warns that the last sync is old, from 8 days", () => {
    const { rerender, onConfirm, onCancel } = setup(model({ staleDays: 7 }));
    expect(screen.queryByText(/dernière synchronisation/)).toBeNull();
    rerender(
      <ConfirmDialog
        model={model({ staleDays: 12 })}
        labelDir="ltr"
        onConfirm={onConfirm}
        onCancel={onCancel}
      />,
    );
    expect(screen.getByText(nb(t("trash.confirm.stale", { days: 12 })))).toBeInTheDocument();
  });

  describe("above 1,000 messages", () => {
    it("keeps the button disabled until the count is typed exactly", () => {
      const { onConfirm } = setup(model({ count: 24_310, needsTypedCount: true }));
      const go = screen.getByRole("button", { name: t("trash.confirm.continue") });
      const input = screen.getByRole("textbox", { name: t("trash.confirm.typeCount.label") });
      expect(go).toBeDisabled();
      for (const wrong of ["24 31", "24311", "abc", "24,310"]) {
        fireEvent.change(input, { target: { value: wrong } });
        expect(go, wrong).toBeDisabled();
      }
      fireEvent.change(input, { target: { value: "24310" } });
      expect(go).toBeEnabled();
      fireEvent.change(input, { target: { value: "24 310" } });
      expect(go).toBeEnabled();
      fireEvent.click(go);
      expect(onConfirm).toHaveBeenCalledTimes(1);
    });

    it("names the number to type", () => {
      setup(model({ count: 24_310, needsTypedCount: true }));
      expect(screen.getByText(nb(t("trash.confirm.typeCount", { n: 24_310 })))).toBeInTheDocument();
    });

    it("has no field below the threshold", () => {
      setup(model());
      expect(screen.queryByRole("textbox")).toBeNull();
    });
  });

  it("with nothing left to move it says so and offers no move", () => {
    setup(model({ count: 0, bytes: 0, gone: 400, protectedCount: 12, sample: [] }));
    expect(screen.getByText(nb(t("trash.confirm.nothing")))).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Envoyer/ })).toBeNull();
    expect(screen.queryByText(t("trash.confirm.where"))).toBeNull();
  });

  describe("messages an earlier run sent that Gmail no longer shows", () => {
    const empty = { count: 0, bytes: 0, sample: [], exclusions: null };

    it.each([1, 120])(
      "nothing to move, %i sent earlier: says it, offers Mettre à jour, no false claim",
      (n) => {
        const { onConfirm } = setup(model({ ...empty, sentEarlier: n }));
        expect(screen.getByText(nb(tp("trash.confirm.earlier", n, { n })))).toBeInTheDocument();
        expect(screen.queryByText(/Laissés tels quels/)).toBeNull();
        expect(screen.queryByText(t("trash.confirm.continue"))).toBeNull();
        expect(screen.queryByRole("textbox")).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: t("trash.confirm.update") }));
        expect(onConfirm).toHaveBeenCalledTimes(1);
        // The system window does not open for an update: its note is not shown.
        expect(screen.queryByText(t("trash.confirm.nativeNote"))).toBeNull();
      },
    );

    it.each([1, 5])(
      "something to move and %i sent earlier: one more sentence, the normal button",
      (n) => {
        setup(model({ sentEarlier: n }));
        expect(screen.getByText(nb(tp("trash.confirm.earlierPlus", n, { n })))).toBeInTheDocument();
        expect(screen.getByRole("button", { name: t("trash.confirm.continue") })).toBeEnabled();
        expect(screen.queryByRole("button", { name: t("trash.confirm.update") })).toBeNull();
      },
    );

    it("an unknown or zero number keeps today's text", () => {
      setup(model({ ...empty, gone: 3, sentEarlier: undefined }));
      expect(screen.getByText(nb(t("trash.confirm.nothing")))).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: t("trash.confirm.update") })).toBeNull();
    });

    it("the platform gate wins: the update button is disabled when the window is unavailable", () => {
      const { onConfirm } = setup(model({ ...empty, sentEarlier: 4, nativeConfirm: false }));
      const button = screen.getByRole("button", { name: t("trash.confirm.update") });
      expect(button).toBeDisabled();
      fireEvent.click(button);
      expect(onConfirm).not.toHaveBeenCalled();
    });
  });
});
