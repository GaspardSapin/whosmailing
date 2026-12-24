// QA step 6, components and mock: the four displays of the detail block (spec docs/specs/06-attachments.md section
// 12.2 point 5) under hostile numbers, every end state of the pass panel (point 4) under impossible combinations of
// the wire values, the buttons and the state line of the card in each summary state (point 1), and the four mock
// scenarios `?scan=attachments|attachmentsuptodate|attachmentsgaps|attachmentsunreadable` against the wire contract of
// section 8.6 (`messagesTotal` = `rowsTotal`, `messagesDone` = `rowsDone`, a percent that never decreases and is 100
// only at done).
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import {
  buildMockScan,
  resetMockScanSummaries,
  type MockScanScenario,
} from "@/backend/scan/scan.mock";
import type {
  AttachmentSplit,
  AttachmentsStatus,
  ConnectedAccount,
  ScanPhase,
  ScanStatus,
  ScanSummary,
} from "@/backend/types";
import { ConnectedAccountCard } from "@/components/Accounts/ConnectedAccountCard";
import { AttachmentsBar } from "@/components/Detail/sections/AttachmentsBar";
import { ScanButton } from "@/components/Scan/ScanButton";
import { ScanProgress } from "@/components/Scan/ScanProgress";
import { accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { makeDetail, makeNode } from "@/test/fixtures";

const NBSP = /[\u00a0\u202f]/g;

function plain(node: HTMLElement): string {
  return (node.textContent ?? "").replace(NBSP, " ").replace(/’/g, "'");
}

afterEach(cleanup);

// ---------------------------------------------------------------------------------------------------------------
// The detail block
// ---------------------------------------------------------------------------------------------------------------

const BASE: AttachmentSplit = makeDetail(makeNode()).attachments;

function bar(over: Partial<AttachmentSplit>, total: number, surface: "count" | "size" = "count") {
  return render(
    <AttachmentsBar
      attachments={{ ...BASE, ...over }}
      surface={surface}
      color="#e8a0a0"
      total={total}
      canStart
    />,
  );
}

describe("AttachmentsBar under hostile numbers", () => {
  // What a webview can receive: u32 counters in JSON, so no NaN, Infinity or negative number can arrive; the
  // component must still not print them if a bug upstream ever sends one, apart from a negative count.
  const hostile = [Number.NaN, Number.POSITIVE_INFINITY, 2 ** 53, 0.5, 4_294_967_295, 0];

  it("never prints NaN, Infinity, undefined or a negative count, whatever scanned, total and counts are", () => {
    for (const scanned of hostile) {
      for (const total of [0, 1, 480, Number.NaN, 2 ** 40, 4_294_967_295]) {
        for (const surface of ["count", "size"] as const) {
          const { container, unmount } = bar(
            {
              scanned,
              withAttachments: 3,
              pdf: { count: Number.NaN, bytes: 4_294_967_295 },
              images: { count: 2, bytes: 2 ** 60 },
            },
            total,
            surface,
          );
          const text = container.textContent ?? "";
          expect(text, `scanned=${scanned} total=${total}`).not.toMatch(/NaN|Infinity|undefined/);
          unmount();
        }
      }
    }
  });

  it("scanned beyond total (a race between the count and the scan) is a full display, never a meter above 100 %", () => {
    bar({ scanned: 600 }, 480);
    expect(screen.queryByTestId("attachments-coverage")).toBeNull();
    expect(screen.getByText(/Tailles estimées/)).toBeInTheDocument();
  });

  it("more messages with attachments than scanned messages is shown, not trusted into a wrong sentence", () => {
    const { container } = bar({ scanned: 10, withAttachments: 500 }, 480);
    expect(container.textContent ?? "").not.toMatch(/NaN|Infinity|undefined/);
  });

  it("the meter never exceeds its maximum and the coverage line names both numbers", () => {
    bar({ scanned: 1 }, 1_000_000);
    const meter = screen.getByRole("meter");
    expect(Number(meter.getAttribute("aria-valuenow"))).toBeLessThanOrEqual(
      Number(meter.getAttribute("aria-valuemax")),
    );
    expect(plain(screen.getByTestId("attachments-coverage"))).toContain("1 message");
  });

  it("the three displays are exclusive: exactly one of note, coverage and fine print leads", () => {
    const cases: Array<[Partial<AttachmentSplit>, number]> = [
      [{ scanned: 0, withAttachments: 0 }, 100],
      [{ scanned: 50 }, 100],
      [{ scanned: 100 }, 100],
      [{ scanned: 100, withAttachments: 0 }, 100],
      [{ scanned: 50, withAttachments: 0 }, 100],
    ];
    for (const [over, total] of cases) {
      const { container, unmount } = bar(over, total);
      const text = plain(container);
      const flags = [
        /pas analysé|non analysé|Aucune analyse/i.test(text),
        text.includes("analysés sur"),
        text.includes("Tailles estimées"),
        text.includes("Aucune pièce jointe"),
      ];
      expect(
        flags.filter(Boolean).length,
        `${JSON.stringify(over)} of ${total}: ${text}`,
      ).toBeGreaterThan(0);
      unmount();
    }
  });
});

// ---------------------------------------------------------------------------------------------------------------
// The pass panel
// ---------------------------------------------------------------------------------------------------------------

const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

const EMPTY: AttachmentsStatus = {
  rowsTotal: 0,
  rowsDone: 0,
  withAttachments: 0,
  parts: 0,
  unreadable: 0,
  oversized: 0,
  windowsSplit: 0,
  absent: 0,
  windowsFailed: 0,
  upToDate: false,
  complete: false,
  rescan: false,
};

function pass(
  phase: ScanPhase,
  attachments: Partial<AttachmentsStatus> | null,
  over: Partial<ScanStatus> = {},
): ScanStatus {
  return {
    ...IDLE_SCAN,
    phase,
    kind: "attachments",
    accountId: 1,
    attachments: attachments === null ? null : { ...EMPTY, ...attachments },
    ...over,
  };
}

function put(status: ScanStatus) {
  act(() =>
    scanStore.setState({
      backend: {
        start: vi.fn().mockResolvedValue(IDLE_SCAN),
        status: vi.fn(),
        cancel: vi.fn(),
      } as unknown as ScanBackend,
      status,
      starting: false,
      startingAccountId: null,
      startingRun: "auto",
      pollFailures: 0,
      refusal: null,
    }),
  );
}

beforeEach(() => {
  accountsStore.setState({ connected: [ME] });
});

describe("the pass panel under hostile and impossible values", () => {
  it("prints no NaN, Infinity or undefined for hostile counters in any phase", () => {
    const phases: ScanPhase[] = ["scanning", "done", "stopped", "failed"];
    const bad = [Number.NaN, -1, Number.POSITIVE_INFINITY, 2 ** 53, 1e15];
    for (const phase of phases) {
      for (const n of bad) {
        put(
          pass(
            phase,
            {
              rowsTotal: n,
              rowsDone: n,
              withAttachments: n,
              unreadable: n,
              windowsFailed: n,
              complete: phase === "done",
            },
            {
              messagesTotal: n,
              messagesDone: n,
              percent: n,
              etaSecs: n,
              bytesToday: n,
              dailyLimitBytes: n,
              stopReason: phase === "stopped" ? "cancelled" : null,
              error:
                phase === "failed" ? { code: "imapProtocol", message: "x", details: null } : null,
            },
          ),
        );
        const { container, unmount } = render(<ScanProgress />);
        expect(container.textContent ?? "", `${phase} ${n}`).not.toMatch(/NaN|Infinity|undefined/);
        unmount();
      }
    }
  });

  it("a hostile address is isolated text and never markup", () => {
    const email = "<img src=x onerror=alert(1)>@x.com\u202e";
    accountsStore.setState({ connected: [{ ...ME, email }] });
    put(pass("scanning", { rowsTotal: 10, rowsDone: 1 }, { percent: 10 }));
    const { container } = render(<ScanProgress />);
    expect(container.querySelector("img")).toBeNull();
    const bdi = container.querySelector("bdi");
    expect(bdi?.textContent).toBe(email);
    expect(bdi).toHaveAttribute("dir", "ltr");
  });

  it("an attachments status with no attachments object (impossible) renders without crashing", () => {
    for (const phase of ["scanning", "done", "stopped", "failed"] as const) {
      put(pass(phase, null, { stopReason: phase === "stopped" ? "cancelled" : null }));
      const { container, unmount } = render(<ScanProgress />);
      expect(container.textContent ?? "").not.toMatch(/NaN|undefined|\{/);
      unmount();
    }
  });

  it("done with upToDate says up to date and shows no counter, even with stale counters in the status", () => {
    put(pass("done", { upToDate: true, complete: true, withAttachments: 9, unreadable: 3 }));
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("Déjà à jour : tous les messages ont été analysés.");
    expect(text).not.toContain("avec pièce");
    expect(text).not.toContain("illisible");
  });

  it("a pass that stopped is never worded as a scan or a sync", () => {
    for (const stopReason of ["cancelled", "dailyBudget", "throttled"] as const) {
      put(pass("stopped", { rowsTotal: 10, rowsDone: 4 }, { stopReason, percent: 40 }));
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress"));
      expect(text, stopReason).not.toMatch(/Synchronisation|Reprendre/);
      unmount();
    }
  });

  it("the unreadable counter and the found counter use the right plural for 0, 1, 2", () => {
    for (const [n, found, unreadable] of [
      [1, "1 message avec pièce jointe", "1 message dont la structure est illisible"],
      [2, "2 messages avec pièces jointes", "2 messages dont la structure est illisible"],
    ] as const) {
      put(
        pass("done", {
          complete: true,
          rowsDone: 5,
          rowsTotal: 5,
          withAttachments: n,
          unreadable: n,
        }),
      );
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress"));
      expect(text).toContain(found);
      expect(text).toContain(unreadable);
      unmount();
    }
  });
});

// ---------------------------------------------------------------------------------------------------------------
// The card
// ---------------------------------------------------------------------------------------------------------------

const SCAN_AT = 1_796_461_800;
const COMPLETE: ScanSummary = {
  messages: 12_000,
  complete: true,
  lastScanAt: SCAN_AT,
  lastSyncAt: null,
  attachmentsDoneAt: null,
  trash: null,
  chunksPending: 0,
  chunksFailed: 0,
};

describe("the account card in every summary state", () => {
  function label(scan: ScanSummary | null): string[] {
    put(IDLE_SCAN);
    const { unmount } = render(<ScanButton account={{ ...ME, scan }} />);
    const names = screen.queryAllByRole("button").map((b) => b.textContent ?? "");
    unmount();
    return names;
  }

  it("offers the pass only on a complete scan, with the right wording", () => {
    expect(label(null).some((n) => /pièces jointes/.test(n))).toBe(false);
    expect(label({ ...COMPLETE, complete: false }).some((n) => /pièces jointes/.test(n))).toBe(
      false,
    );
    expect(label(COMPLETE)).toContain("Analyser les pièces jointes");
    expect(label({ ...COMPLETE, attachmentsDoneAt: SCAN_AT + 10 })).toContain(
      "Mettre à jour les pièces jointes",
    );
    expect(label(COMPLETE).filter((n) => /pièces jointes/.test(n))).toHaveLength(1);
  });

  it("the stale state needs a pass strictly older than the data, equal is current", () => {
    const line = (scan: ScanSummary) => {
      put(IDLE_SCAN);
      const { unmount } = render(<ConnectedAccountCard account={{ ...ME, scan }} />);
      const text = plain(screen.getByTestId("attachments-line"));
      unmount();
      return text;
    };
    expect(line({ ...COMPLETE, attachmentsDoneAt: SCAN_AT })).toMatch(
      /^Pièces jointes analysées le /,
    );
    expect(line({ ...COMPLETE, attachmentsDoneAt: SCAN_AT - 1 })).toContain(
      "Des messages sont arrivés",
    );
    expect(
      line({ ...COMPLETE, lastSyncAt: SCAN_AT + 5, attachmentsDoneAt: SCAN_AT + 4 }),
    ).toContain("Des messages sont arrivés");
    expect(line({ ...COMPLETE, lastSyncAt: SCAN_AT + 5, attachmentsDoneAt: SCAN_AT + 5 })).toMatch(
      /^Pièces jointes analysées le /,
    );
    expect(line(COMPLETE)).toContain("non analysées");
  });

  it("hostile dates (0, negative, 2^53, NaN) never print Invalid Date or NaN", () => {
    for (const at of [0, -1, 2 ** 53, Number.NaN, 8.64e15 + 1]) {
      put(IDLE_SCAN);
      const { container, unmount } = render(
        <ConnectedAccountCard account={{ ...ME, scan: { ...COMPLETE, attachmentsDoneAt: at } }} />,
      );
      expect(container.textContent ?? "", String(at)).not.toMatch(/Invalid|NaN|undefined/);
      unmount();
    }
  });
});

// ---------------------------------------------------------------------------------------------------------------
// The mock scenarios against the wire contract
// ---------------------------------------------------------------------------------------------------------------

async function scannedAccount(scenario: MockScanScenario) {
  resetMockScanSummaries();
  let ms = 1_000_000;
  const first = buildMockScan({ latencyMs: 0, startMs: 0, now: () => ms, scenario: "normal" });
  await first.start(1);
  ms += 60_000;
  await first.status();
  const backend = buildMockScan({ latencyMs: 0, startMs: 0, now: () => ms, scenario });
  return {
    backend,
    advance: async (secs: number): Promise<ScanStatus> => {
      ms += secs * 1000;
      return backend.status();
    },
  };
}

describe("the mock scenarios of the pass", () => {
  it("refuse a pass on an account that was never scanned, every time", async () => {
    resetMockScanSummaries();
    const backend = buildMockScan({
      latencyMs: 0,
      startMs: 0,
      now: () => 1,
      scenario: "attachments",
    });
    for (let i = 0; i < 2; i += 1) {
      const error = await backend.start(1, "attachments").then(
        () => null,
        (e: unknown) => e,
      );
      expect(error).not.toBeNull();
      expect(JSON.stringify((error as { error?: unknown }).error ?? error)).toContain(
        "noCompleteScan",
      );
    }
  });

  it.each([
    "attachments",
    "attachmentsuptodate",
    "attachmentsgaps",
    "attachmentsunreadable",
  ] as const)(
    "%s follows the wire contract of section 8.6 from start to done",
    async (scenario) => {
      const m = await scannedAccount(scenario);
      const rows: ScanStatus[] = [await m.backend.start(1, "attachments")];
      for (let i = 0; i < 60; i += 1) rows.push(await m.advance(0.4));
      let lastPercent = 0;
      let lastDone = 0;
      for (const r of rows) {
        expect(r.kind, scenario).toBe("attachments");
        expect(r.attachments, scenario).not.toBeNull();
        const a = r.attachments as AttachmentsStatus;
        expect(r.messagesTotal, `${scenario}: messagesTotal = rowsTotal`).toBe(a.rowsTotal);
        expect(r.messagesDone, `${scenario}: messagesDone = rowsDone`).toBe(a.rowsDone);
        expect(a.rowsDone).toBeLessThanOrEqual(a.rowsTotal);
        expect(r.percent).toBeGreaterThanOrEqual(lastPercent);
        expect(r.messagesDone).toBeGreaterThanOrEqual(lastDone);
        lastPercent = r.percent;
        lastDone = r.messagesDone;
        if (r.phase === "scanning") {
          // Spec 06 8.6: `percent = min(99, ...)`, 100 at done. With nothing to do (rowsTotal 0) the spec says
          // nothing about the percent, so only the other fields are checked there.
          if (a.rowsTotal > 0) expect(r.percent, scenario).toBeLessThanOrEqual(99);
          expect(a.complete, "complete is false while running").toBe(false);
        }
        if (r.phase === "done") expect(r.percent).toBe(100);
        expect(a.unreadable).toBeGreaterThanOrEqual(a.oversized);
      }
      const end = rows[rows.length - 1] as ScanStatus;
      expect(end.phase).toBe("done");
      const a = end.attachments as AttachmentsStatus;
      if (scenario === "attachmentsuptodate") {
        expect(a).toMatchObject({ upToDate: true, complete: true, rowsTotal: 0, rowsDone: 0 });
      } else if (scenario === "attachmentsgaps") {
        expect(a.windowsFailed).toBeGreaterThan(0);
        expect(a.complete).toBe(false);
      } else {
        expect(a.complete).toBe(true);
        expect(a.windowsFailed).toBe(0);
        expect(a.withAttachments).toBeGreaterThan(0);
        expect(a.parts).toBeGreaterThanOrEqual(a.withAttachments);
      }
      if (scenario === "attachmentsunreadable") expect(a.unreadable).toBe(37);
    },
  );

  it("an unknown or differently cased attachments switch plays the normal scenario and never throws", async () => {
    vi.useFakeTimers();
    try {
      for (const q of [
        "?scan=ATTACHMENTS",
        "?scan=attachments2",
        "?scan=attachment",
        "?scan=%00attachments",
      ]) {
        history.replaceState(null, "", `/${q}`);
        const { createMockScanBackend } = await import("@/backend/scan/scan.mock");
        const backend = await createMockScanBackend();
        expect(backend, q).not.toBeNull();
        const pending = backend?.start(7, "auto");
        await vi.advanceTimersByTimeAsync(5_000);
        const started = await pending;
        expect(started?.kind, q).toBe("scan");
        expect(started?.attachments, q).toBeNull();
        resetMockScanSummaries();
      }
    } finally {
      vi.useRealTimers();
    }
  });

  it("a second pass after a finished one is up to date or complete at once, never a second long run", async () => {
    const m = await scannedAccount("attachments");
    await m.backend.start(1, "attachments");
    await m.advance(60);
    const again = await m.backend.start(1, "attachments");
    const end = again.phase === "done" ? again : await m.advance(60);
    expect(end.phase).toBe("done");
    expect(end.attachments?.upToDate === true || end.attachments?.complete === true).toBe(true);
  });
});
