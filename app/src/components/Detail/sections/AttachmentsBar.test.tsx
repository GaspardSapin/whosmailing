// The four displays of the attachments block (spec docs/specs/06-attachments.md section 12.2 point 5): nothing
// scanned, some scanned (coverage line and meter), all scanned (fine print on sizes), none of the scanned ones has an
// attachment. The split is never extrapolated to the messages that were not scanned.
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { AttachmentSplit } from "@/backend/types";
import { t } from "@/locale";
import { makeDetail, makeNode } from "@/test/fixtures";
import { AttachmentsBar } from "./AttachmentsBar";

const RAW = { normalizer: (text: string) => text };
const BASE: AttachmentSplit = makeDetail(makeNode()).attachments;

function bar(over: Partial<AttachmentSplit>, total: number, canStart = false) {
  return render(
    <AttachmentsBar
      attachments={{ ...BASE, ...over }}
      surface="count"
      color="#e8a0a0"
      total={total}
      canStart={canStart}
    />,
  );
}

describe("AttachmentsBar", () => {
  it("scanned 0: the not-analysed note, and where to start only on the desktop", () => {
    const { unmount } = bar({ scanned: 0, withAttachments: 0 }, 500);
    expect(screen.getByText(t("detail.attachments.notScanned"))).toBeInTheDocument();
    expect(screen.queryByText(t("detail.attachments.howTo"))).toBeNull();
    expect(screen.queryByTestId("attachments-coverage")).toBeNull();
    unmount();
    bar({ scanned: 0, withAttachments: 0 }, 500, true);
    expect(screen.getByText(t("detail.attachments.howTo"))).toBeInTheDocument();
  });

  it("0 < scanned < total: the split of the scanned rows, a coverage line and a thin meter", () => {
    const { container } = bar({ scanned: 120 }, 480);
    const coverage = screen.getByTestId("attachments-coverage");
    expect(coverage.textContent).toBe(
      t("detail.attachments.partial", { scanned: 120, total: 480 }),
    );
    expect(coverage.textContent).toContain("120 messages analysés sur 480");
    const meter = screen.getByRole("meter");
    expect(meter).toHaveAttribute("aria-valuenow", "120");
    expect(meter).toHaveAttribute("aria-valuemax", "480");
    expect(container.querySelector("[data-kind='pdf']")).not.toBeNull();
    expect(screen.queryByText(t("detail.attachments.estimated"))).toBeNull();
  });

  it("scanned == total with attachments: the split and the fine print on estimated sizes", () => {
    const { container } = bar({ scanned: 480 }, 480);
    expect(screen.queryByTestId("attachments-coverage")).toBeNull();
    expect(container.querySelector("[data-kind='pdf']")).not.toBeNull();
    expect(screen.getByText(t("detail.attachments.estimated"), RAW)).toBeInTheDocument();
  });

  it("scanned > 0 and no attachment: says so, with the coverage line when partial", () => {
    const { unmount } = bar({ scanned: 480, withAttachments: 0 }, 480);
    expect(screen.getByText(t("detail.attachments.none"))).toBeInTheDocument();
    expect(screen.queryByTestId("attachments-coverage")).toBeNull();
    unmount();
    bar({ scanned: 120, withAttachments: 0 }, 480);
    expect(
      screen.getByText(t("detail.attachments.noneOfScanned", { scanned: 120 })),
    ).toBeInTheDocument();
    expect(screen.getByTestId("attachments-coverage")).toBeInTheDocument();
    expect(screen.queryByText(t("detail.attachments.none"))).toBeNull();
  });
});
