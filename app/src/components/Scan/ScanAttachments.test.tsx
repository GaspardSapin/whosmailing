// The attachments pass in the scan components (spec docs/specs/06-attachments.md section 12.2 points 1 and 4): the
// second button and the state line of the account card, and the panel of a run of kind `attachments` in every phase.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import type {
  AttachmentsStatus,
  ConnectedAccount,
  ScanPhase,
  ScanStatus,
  ScanSummary,
} from "@/backend/types";
import { ConnectedAccountCard } from "@/components/Accounts/ConnectedAccountCard";
import { accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { attachmentsState } from "./attachmentsState";
import { ScanButton } from "./ScanButton";
import { ScanProgress } from "./ScanProgress";

const SCAN_AT = 1_796_461_800;
const SYNC_AT = 1_797_100_000;
const DONE_AT = 1_797_200_000;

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

const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: COMPLETE,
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

function plain(node: HTMLElement): string {
  return (node.textContent ?? "").replace(/[\u00a0\u202f]/g, " ");
}

function pass(
  phase: ScanPhase,
  attachments: Partial<AttachmentsStatus> = {},
  over: Partial<ScanStatus> = {},
): ScanStatus {
  return {
    ...IDLE_SCAN,
    phase,
    kind: "attachments",
    accountId: 1,
    attachments: { ...EMPTY, ...attachments },
    ...over,
  };
}

function put(over: Partial<ReturnType<typeof scanStore.getState>> = {}) {
  const start = vi.fn().mockResolvedValue(IDLE_SCAN);
  act(() =>
    scanStore.setState({
      backend: { start, status: vi.fn(), cancel: vi.fn() } as unknown as ScanBackend,
      status: IDLE_SCAN,
      starting: false,
      startingAccountId: null,
      startingRun: "auto",
      pollFailures: 0,
      refusal: null,
      ...over,
    }),
  );
  return start;
}

beforeEach(() => {
  accountsStore.setState({ connected: [ME] });
  put();
});

describe("attachmentsState", () => {
  it("is never, current or stale against the later of the scan and the sync", () => {
    expect(attachmentsState(COMPLETE)).toBe("never");
    expect(attachmentsState({ ...COMPLETE, attachmentsDoneAt: DONE_AT })).toBe("current");
    expect(attachmentsState({ ...COMPLETE, attachmentsDoneAt: SCAN_AT + 1 })).toBe("current");
    expect(
      attachmentsState({ ...COMPLETE, lastSyncAt: SYNC_AT, attachmentsDoneAt: SYNC_AT - 1 }),
    ).toBe("stale");
    expect(attachmentsState({ ...COMPLETE, attachmentsDoneAt: SCAN_AT - 1 })).toBe("stale");
  });
});

describe("the attachments button", () => {
  it("is the third button of a complete scan, 'Analyser' until a pass ran, then 'Mettre à jour'", () => {
    const { rerender } = render(<ScanButton account={ME} />);
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual([
      "Voir les résultats",
      "Synchroniser",
      "Analyser les pièces jointes",
    ]);
    rerender(<ScanButton account={{ ...ME, scan: { ...COMPLETE, attachmentsDoneAt: DONE_AT } }} />);
    expect(
      screen.getByRole("button", { name: "Mettre à jour les pièces jointes" }),
    ).toBeInTheDocument();
  });

  it("is absent on a scan that is not complete or was never run", () => {
    const { rerender } = render(<ScanButton account={{ ...ME, scan: null }} />);
    expect(screen.queryByRole("button", { name: /pièces jointes/ })).toBeNull();
    rerender(<ScanButton account={{ ...ME, scan: { ...COMPLETE, complete: false } }} />);
    expect(screen.queryByRole("button", { name: /pièces jointes/ })).toBeNull();
  });

  it("starts the pass of this account, with the closed run kind", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    act(() => scanStore.setState({ start }));
    render(<ScanButton account={ME} />);
    fireEvent.click(screen.getByRole("button", { name: "Analyser les pièces jointes" }));
    expect(start).toHaveBeenCalledWith(1, "attachments");
  });

  it("is disabled while any run works, and in browser mode with the reason", () => {
    put({ status: pass("scanning") });
    const { unmount } = render(<ScanButton account={ME} />);
    for (const b of screen.getAllByRole("button"))
      expect((b as HTMLButtonElement).disabled).toBe(true);
    unmount();
    put({ backend: null });
    render(<ScanButton account={ME} />);
    const button = screen.getByRole("button", { name: "Analyser les pièces jointes" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    expect(button).toHaveAttribute("title", "Disponible uniquement dans l’application de bureau.");
  });
});

describe("the account card state line", () => {
  it("says never, with the cost note", () => {
    render(<ConnectedAccountCard account={ME} />);
    expect(screen.getByTestId("attachments-line")).toHaveTextContent(
      "Pièces jointes : non analysées",
    );
    expect(screen.getByText(/jamais leur contenu/)).toBeInTheDocument();
  });

  it("says the date of the last pass when it is current, with no cost note", () => {
    render(
      <ConnectedAccountCard
        account={{ ...ME, scan: { ...COMPLETE, attachmentsDoneAt: DONE_AT } }}
      />,
    );
    expect(plain(screen.getByTestId("attachments-line"))).toMatch(/^Pièces jointes analysées le /);
    expect(screen.queryByText(/jamais leur contenu/)).toBeNull();
  });

  it("says that mail arrived since when the pass is older than the data", () => {
    const scan = { ...COMPLETE, lastSyncAt: SYNC_AT, attachmentsDoneAt: SCAN_AT };
    render(<ConnectedAccountCard account={{ ...ME, scan }} />);
    expect(screen.getByTestId("attachments-line")).toHaveTextContent(
      "Des messages sont arrivés depuis la dernière analyse des pièces jointes.",
    );
    expect(
      screen.getByRole("button", { name: "Mettre à jour les pièces jointes" }),
    ).toBeInTheDocument();
  });

  it("shows no attachments line on an incomplete scan", () => {
    render(<ConnectedAccountCard account={{ ...ME, scan: { ...COMPLETE, complete: false } }} />);
    expect(screen.queryByTestId("attachments-line")).toBeNull();
  });
});

describe("the attachments panel", () => {
  it("words the wait of scan_start as a pass, not a sync", () => {
    put({ starting: true, startingAccountId: 1, startingRun: "attachments" });
    render(<ScanProgress />);
    expect(screen.getByRole("heading", { level: 3 })).toHaveTextContent(
      "Analyse des pièces jointes de me@gmail.com",
    );
  });

  it("shows the title with the address isolated left to right", () => {
    put({ status: pass("scanning", { rowsTotal: 10, rowsDone: 1 }) });
    render(<ScanProgress />);
    const address = screen.getByText("me@gmail.com");
    expect(address.tagName).toBe("BDI");
    expect(address).toHaveAttribute("dir", "ltr");
  });

  it("shows messages done of total, an exact percent, counters, eta and bytes today", () => {
    put({
      status: pass(
        "scanning",
        { rowsTotal: 1_000_000, rowsDone: 620_000, withAttachments: 14_210, unreadable: 3 },
        {
          messagesTotal: 1_000_000,
          messagesDone: 620_000,
          percent: 62,
          etaSecs: 40,
          messagesPerSec: 9000,
          connectionsActive: 6,
          bytesToday: 212_000_000,
          dailyLimitBytes: 2_500_000_000,
        },
      ),
    });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("Lecture de la structure des messages…");
    expect(text).toContain("620 000 messages sur 1 000 000");
    expect(text).toContain("62 %");
    expect(text).not.toContain("estimation");
    expect(text).toContain("14 210 messages avec pièces jointes");
    expect(text).toContain("3 messages dont la structure est illisible");
    expect(text).toContain("Temps restant estimé : 40 s");
    expect(text).toContain("Téléchargé aujourd’hui");
    expect(screen.getByRole("button", { name: "Arrêter" })).toBeInTheDocument();
  });

  it("hides the counters that are zero", () => {
    put({ status: pass("scanning", { rowsTotal: 10, rowsDone: 5 }, { percent: 50 }) });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).not.toContain("avec pièce");
    expect(text).not.toContain("illisible");
  });

  it("done and complete: the done text and the counters, a Close button", () => {
    put({
      status: pass("done", {
        rowsTotal: 12_500,
        rowsDone: 12_500,
        withAttachments: 1,
        unreadable: 2,
        complete: true,
      }),
    });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("Analyse des pièces jointes terminée.");
    expect(text).toContain("1 message avec pièce jointe");
    expect(text).toContain(
      "2 messages dont la structure est illisible (comptés sans pièce jointe)",
    );
    expect(screen.getByRole("button", { name: "Fermer" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /pièces jointes/ })).toBeNull();
  });

  it("up to date: says so, with no counters", () => {
    put({ status: pass("done", { upToDate: true, complete: true }) });
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent(
      "Déjà à jour : tous les messages ont été analysés.",
    );
    expect(screen.queryByTestId("attachments-counters")).toBeNull();
  });

  it("done with failed windows: the gaps text with the plural and a button that starts a pass", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    put({ status: pass("done", { windowsFailed: 2, complete: false }) });
    act(() => scanStore.setState({ start }));
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent(
      "Analyse terminée, mais 2 lots n’ont pas pu être lus. Relancez l’analyse.",
    );
    fireEvent.click(screen.getByRole("button", { name: "Mettre à jour les pièces jointes" }));
    expect(start).toHaveBeenCalledWith(1, "attachments");
  });

  it("incomplete with no failed window says the local data does not match, never up to date (S6-7)", () => {
    put({ status: pass("done", { windowsFailed: 0, complete: false, upToDate: false }) });
    render(<ScanProgress />);
    const line = plain(screen.getByRole("status"));
    expect(line).toContain("les données locales ne correspondent pas à la base");
    expect(line).not.toContain("à jour");
    expect(line).not.toContain("0 lot");
  });

  it("one failed window uses the singular", () => {
    put({ status: pass("done", { windowsFailed: 1, complete: false }) });
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent("1 lot n’a pas pu être lu");
  });

  it.each([
    ["cancelled", "Analyse arrêtée. Relancez-la pour la terminer."],
    ["dailyBudget", "Limite quotidienne de téléchargement de Gmail presque atteinte."],
    ["throttled", "Gmail limite les requêtes de ce compte depuis trop longtemps."],
  ] as const)("stopped for %s: its own text", (stopReason, text) => {
    put({ status: pass("stopped", { rowsTotal: 10, rowsDone: 4 }, { stopReason, percent: 40 }) });
    render(<ScanProgress />);
    expect(screen.getByTestId("scan-progress")).toHaveTextContent(text);
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "40");
  });

  it("failed: the failure line and the error.<code> text", () => {
    put({
      status: pass(
        "failed",
        {},
        { error: { code: "imapAuthFailed", message: "x", details: null } },
      ),
    });
    render(<ScanProgress />);
    expect(screen.getByTestId("scan-progress")).toHaveTextContent(
      "L’analyse des pièces jointes a échoué.",
    );
    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Réessayer" })).toBeInTheDocument();
  });
});
