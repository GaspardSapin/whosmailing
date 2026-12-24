// The scan components: the panel in every phase and stop reason, the buttons of an account, the permanent notes and
// the refusal dialog (spec docs/specs/04-scan.md section 11). The last block runs the whole thing against the mock
// scan backend and the real store on a fake clock.
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import { buildMockScan, resetMockScanSummaries } from "@/backend/scan/scan.mock";
import type {
  BackendError,
  ConnectedAccount,
  ScanPhase,
  ScanStatus,
  SyncStatus,
} from "@/backend/types";
import { accountsStore } from "@/state/stores/accounts";
import { createScanStore, IDLE_SCAN, scanStore, type ScanDeps } from "@/state/stores/scan";
import { ScanButton } from "./ScanButton";
import { ScanNotes } from "./ScanNotes";
import { ScanProgress } from "./ScanProgress";
import { ScanRefusedDialog } from "./ScanRefusedDialog";

const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

/** The text of a node with the no-break spaces turned into plain spaces, so the expectations read naturally. */
function plain(node: HTMLElement): string {
  return (node.textContent ?? "").replace(/[\u00a0\u202f]/g, " ");
}

function status(phase: ScanPhase, over: Partial<ScanStatus> = {}): ScanStatus {
  return { ...IDLE_SCAN, phase, accountId: 1, ...over };
}

const RUNNING = status("scanning", {
  messagesTotal: 1_000_000,
  messagesDone: 420_000,
  percent: 42,
  messagesPerSec: 18_400,
  etaSecs: 31,
  connectionsActive: 6,
  connectionsTarget: 6,
  bytesToday: 512_000_000,
  dailyLimitBytes: 2_500_000_000,
});

const noop = vi.fn();

function put(over: Partial<ReturnType<typeof scanStore.getState>>): void {
  act(() =>
    scanStore.setState({
      backend: { start: vi.fn(), status: vi.fn(), cancel: vi.fn() } as unknown as ScanBackend,
      status: IDLE_SCAN,
      starting: false,
      startingAccountId: null,
      pollFailures: 0,
      refusal: null,
      ...over,
    }),
  );
}

beforeEach(() => {
  noop.mockReset();
  accountsStore.setState({ connected: [ME] });
});

describe("ScanProgress", () => {
  it("renders nothing when idle", () => {
    put({});
    const { container } = render(<ScanProgress />);
    expect(container).toBeEmptyDOMElement();
  });

  it("shows the connection text and no Stop button while scan_start is in flight", () => {
    put({ starting: true, startingAccountId: 1 });
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent("Connexion à Gmail…");
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it.each([
    ["connecting", "Connexion à Gmail…"],
    ["planning", "Préparation de l’analyse…"],
  ] as const)("shows %s as text with a Stop button, no bar yet", (phase, text) => {
    put({ status: status(phase) });
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent(text);
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.getByRole("button", { name: "Arrêter" })).toBeInTheDocument();
  });

  it("shows the title with the address isolated left to right", () => {
    put({ status: RUNNING });
    render(<ScanProgress />);
    const address = screen.getByText("me@gmail.com");
    expect(address.tagName).toBe("BDI");
    expect(address).toHaveAttribute("dir", "ltr");
    expect(screen.getByRole("heading", { level: 3 })).toHaveTextContent("Analyse de me@gmail.com");
  });

  it("shows every figure of a running scan, the percent worded as an estimate", () => {
    put({ status: RUNNING });
    render(<ScanProgress />);
    const panel = screen.getByTestId("scan-progress");
    const text = plain(panel);
    expect(text).toContain("Analyse en cours…");
    expect(text).toContain("42 % analysé (estimation)");
    expect(text).toContain("420 000 sur 1 000 000 messages");
    expect(text).toContain("18 400 messages/s");
    expect(text).toContain("Temps restant estimé : 31 s");
    expect(text).toContain("6 connexions");
    expect(text).toContain("Téléchargé aujourd’hui : 512 Mo sur 2,5 Go");
    const bar = screen.getByRole("progressbar");
    expect(bar).toHaveAttribute("aria-valuenow", "42");
  });

  it("hides what is unknown: no total, no rate, no ETA, no connection, no limit", () => {
    put({ status: status("scanning", { percent: 3 }) });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).not.toMatch(/sur .* messages|messages\/s|Temps restant|connexion|Téléchargé/);
    expect(text).toContain("3 % analysé (estimation)");
  });

  it("clamps a percent outside 0..100", () => {
    put({ status: status("scanning", { percent: 250 }) });
    render(<ScanProgress />);
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100");
  });

  it("shows the throttling banner with the seconds left, and a singular connection", () => {
    put({
      status: { ...RUNNING, throttledForSecs: 12, messagesPerSec: 0, connectionsActive: 1 },
    });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("Gmail ralentit les requêtes. Reprise automatique dans 12 s.");
    expect(text).toContain("1 connexion");
    expect(text).not.toContain("1 connexions");
  });

  it("shows no banner when not throttled", () => {
    put({ status: RUNNING });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).not.toContain("ralentit");
  });

  it("shows the saving phase", () => {
    put({ status: { ...RUNNING, phase: "finishing", percent: 100 } });
    render(<ScanProgress />);
    expect(screen.getByRole("status")).toHaveTextContent("Enregistrement…");
  });

  it("notes a lost engine only once the poll failures persist", () => {
    put({ status: RUNNING, pollFailures: 2 });
    const { rerender } = render(<ScanProgress />);
    expect(screen.queryByText(/Impossible de lire la progression/)).toBeNull();
    put({ status: RUNNING, pollFailures: 3 });
    rerender(<ScanProgress />);
    expect(screen.getByText(/Impossible de lire la progression/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Arrêter" })).toBeEnabled();
  });

  it("the Stop button calls cancel", () => {
    const cancel = vi.fn().mockResolvedValue(undefined);
    put({ status: RUNNING, cancel });
    render(<ScanProgress />);
    fireEvent.click(screen.getByRole("button", { name: "Arrêter" }));
    expect(cancel).toHaveBeenCalledTimes(1);
  });

  it("shows the restart and skipped notes, with their plural forms", () => {
    put({ status: { ...RUNNING, restarted: true, skippedMessages: 1 } });
    const { rerender } = render(<ScanProgress />);
    let text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain(
      "Gmail a renouvelé l’identifiant de ce dossier : l’analyse a recommencé",
    );
    expect(text).toContain("1 message n’a pas pu être lu et a été ignoré.");
    put({ status: { ...RUNNING, skippedMessages: 3 } });
    rerender(<ScanProgress />);
    text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("3 messages n’ont pas pu être lus et ont été ignorés.");
    expect(text).not.toContain("renouvelé");
  });

  describe("done", () => {
    it("says it is over and offers to close", () => {
      const dismiss = vi.fn();
      put({ status: status("done", { percent: 100, messagesDone: 5, messagesTotal: 5 }), dismiss });
      render(<ScanProgress />);
      expect(screen.getByRole("status")).toHaveTextContent("Analyse terminée.");
      expect(screen.queryByRole("button", { name: "Arrêter" })).toBeNull();
      expect(screen.queryByRole("button", { name: "Analyser à nouveau" })).toBeNull();
      fireEvent.click(screen.getByRole("button", { name: "Fermer" }));
      expect(dismiss).toHaveBeenCalledTimes(1);
    });

    it("says how many chunks could not be read and offers a new scan", () => {
      const start = vi.fn().mockResolvedValue(undefined);
      put({ status: status("done", { chunksFailed: 2, percent: 100 }), start });
      render(<ScanProgress />);
      expect(plain(screen.getByRole("status"))).toBe(
        "Analyse terminée, mais 2 lots n’ont pas pu être lus. Relancez l’analyse pour les reprendre.",
      );
      fireEvent.click(screen.getByRole("button", { name: "Analyser à nouveau" }));
      expect(start).toHaveBeenCalledWith(1);
    });

    it("uses the singular for one failed chunk", () => {
      put({ status: status("done", { chunksFailed: 1 }) });
      render(<ScanProgress />);
      expect(plain(screen.getByRole("status"))).toContain("1 lot n’a pas pu être lu");
    });
  });

  describe("stopped", () => {
    it.each([
      ["cancelled", "Analyse arrêtée. La progression est enregistrée : vous pouvez la reprendre."],
      [
        "dailyBudget",
        "Limite quotidienne de téléchargement de Gmail presque atteinte. La progression est enregistrée : reprenez l’analyse demain.",
      ],
      [
        "throttled",
        "Gmail limite les requêtes de ce compte depuis trop longtemps. La progression est enregistrée : réessayez plus tard.",
      ],
    ] as const)("%s has its own text and a Resume button", (reason, text) => {
      const start = vi.fn().mockResolvedValue(undefined);
      put({
        status: status("stopped", {
          stopReason: reason,
          percent: 45,
          messagesDone: 5,
          messagesTotal: 10,
        }),
        start,
      });
      render(<ScanProgress />);
      expect(plain(screen.getByRole("status"))).toBe(text);
      expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "45");
      expect(plain(screen.getByTestId("scan-progress"))).toContain("5 sur 10 messages");
      fireEvent.click(screen.getByRole("button", { name: "Reprendre l’analyse" }));
      expect(start).toHaveBeenCalledWith(1);
    });

    it("falls back to a plain text when no reason is given", () => {
      put({ status: status("stopped") });
      render(<ScanProgress />);
      expect(screen.getByRole("status")).toHaveTextContent("Analyse interrompue.");
    });
  });

  describe("failed", () => {
    it("shows the error text of the code, never the English message, with Retry", () => {
      const start = vi.fn().mockResolvedValue(undefined);
      const error: BackendError = { code: "authRevoked", message: "SECRET english", details: null };
      put({ status: status("failed", { error }), start });
      render(<ScanProgress />);
      const alert = screen.getByRole("alert");
      expect(alert).toHaveTextContent("L’autorisation a expiré ou a été retirée.");
      expect(screen.getByTestId("scan-progress")).not.toHaveTextContent("SECRET");
      expect(screen.getByText("L’analyse a échoué.")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Réessayer" }));
      expect(start).toHaveBeenCalledWith(1);
    });

    it("has no Retry when the account is unknown, but can still be closed", () => {
      put({ status: status("failed", { accountId: null, error: null }) });
      render(<ScanProgress />);
      expect(screen.queryByRole("button", { name: "Réessayer" })).toBeNull();
      expect(screen.getByRole("button", { name: "Fermer" })).toBeInTheDocument();
      expect(screen.queryByRole("alert")).toBeNull();
    });
  });

  it("isolates a hostile address and never renders markup", () => {
    accountsStore.setState({
      connected: [{ ...ME, email: "\u202e<b>x</b>@gmail.com" }],
    });
    put({ status: RUNNING });
    render(<ScanProgress />);
    const heading = screen.getByRole("heading", { level: 3 });
    expect(heading.querySelector("b")).toBeNull();
    expect(heading.querySelector("bdi")).toHaveAttribute("dir", "ltr");
  });

  it("has a name even when the address is unknown", () => {
    accountsStore.setState({ connected: [] });
    put({ status: RUNNING });
    render(<ScanProgress />);
    expect(screen.getByRole("region", { name: "Analyse en cours…" })).toBeInTheDocument();
  });
});

describe("ScanButton", () => {
  it("offers Analyser for an account never scanned", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    put({ start });
    render(<ScanButton account={ME} />);
    fireEvent.click(screen.getByRole("button", { name: "Analyser" }));
    expect(start).toHaveBeenCalledWith(1);
  });

  it("offers Reprendre l’analyse for an incomplete scan", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    put({ start });
    const account = {
      ...ME,
      scan: {
        messages: 5,
        complete: false,
        lastScanAt: 1,
        lastSyncAt: null,
        attachmentsDoneAt: null,
        trash: null,
        chunksPending: 3,
        chunksFailed: 0,
      },
    };
    render(<ScanButton account={account} />);
    expect(screen.queryByRole("button", { name: "Analyser" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Reprendre l’analyse" }));
    expect(start).toHaveBeenCalledWith(1);
  });

  it("offers Voir les résultats and Synchroniser for a complete scan", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    const viewResults = vi.fn().mockResolvedValue(undefined);
    put({ start, viewResults });
    const account = {
      ...ME,
      scan: {
        messages: 5,
        complete: true,
        lastScanAt: 1,
        lastSyncAt: null,
        attachmentsDoneAt: null,
        trash: null,
        chunksPending: 0,
        chunksFailed: 0,
      },
    };
    render(<ScanButton account={account} />);
    fireEvent.click(screen.getByRole("button", { name: "Voir les résultats" }));
    expect(viewResults).toHaveBeenCalledWith(1);
    fireEvent.click(screen.getByRole("button", { name: "Synchroniser" }));
    expect(start).toHaveBeenCalledWith(1);
  });

  it("disables every button while a scan starts or runs", () => {
    const account = {
      ...ME,
      scan: {
        messages: 5,
        complete: true,
        lastScanAt: 1,
        lastSyncAt: null,
        attachmentsDoneAt: null,
        trash: null,
        chunksPending: 0,
        chunksFailed: 0,
      },
    };
    put({ status: RUNNING });
    const { rerender } = render(<ScanButton account={account} />);
    for (const button of screen.getAllByRole("button")) expect(button).toBeDisabled();
    put({ status: IDLE_SCAN, starting: true, startingAccountId: 2 });
    rerender(<ScanButton account={account} />);
    for (const button of screen.getAllByRole("button")) expect(button).toBeDisabled();
    put({ status: status("done") });
    rerender(<ScanButton account={account} />);
    for (const button of screen.getAllByRole("button")) expect(button).toBeEnabled();
  });

  it("is disabled with the desktop-only text in browser mode", () => {
    put({ backend: null });
    render(<ScanButton account={ME} />);
    const button = screen.getByRole("button", { name: "Analyser" });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("title", "Disponible uniquement dans l’application de bureau.");
  });

  it("has no button for an account whose credentials are missing", () => {
    put({});
    const { container } = render(
      <ScanButton account={{ ...ME, method: "oauth", credentials: "missing" }} />,
    );
    expect(container).toBeEmptyDOMElement();
  });
});

describe("ScanNotes", () => {
  it("shows the read-only and the not-scanned lines once an account is connected", () => {
    put({});
    render(<ScanNotes />);
    const notes = screen.getByTestId("scan-notes");
    expect(plain(notes)).toContain(
      "Lecture seule : seuls les en-têtes sont téléchargés. L’analyse ne lit pas le contenu des messages, n’en déplace et n’en supprime aucun.",
    );
    expect(plain(notes)).toContain("Les dossiers Spam et Corbeille ne sont pas analysés.");
  });

  it("is hidden with no connected account or in browser mode", () => {
    put({});
    accountsStore.setState({ connected: [] });
    const { container, rerender } = render(<ScanNotes />);
    expect(container).toBeEmptyDOMElement();
    accountsStore.setState({ connected: [ME] });
    put({ backend: null });
    rerender(<ScanNotes />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("ScanRefusedDialog", () => {
  const refusal = (reason?: string): BackendError => ({
    code: "scanRefused",
    message: "x",
    details: reason === undefined ? null : { reason },
  });

  it("renders nothing without a refusal", () => {
    put({});
    const { container } = render(<ScanRefusedDialog />);
    expect(container).toBeEmptyDOMElement();
  });

  it.each([
    [
      "allMailHidden",
      "Le dossier « Tous les messages » est masqué dans les réglages IMAP de Gmail",
    ],
    ["sentHidden", "Le dossier « Messages envoyés » est masqué dans les réglages IMAP de Gmail"],
    ["demoDatabase", "Cette base contient des données de démonstration."],
    ["mailboxTooLarge", "Cette boîte contient plus de messages que WhosMailing n’en accepte."],
    ["noCompleteScan", "Aucune analyse complète n’existe encore pour ce compte"],
    ["fullScanNeeded", "une nouvelle analyse complète est nécessaire"],
  ])("shows the text of the reason %s", (reason, text) => {
    put({ refusal: refusal(reason) });
    render(<ScanRefusedDialog />);
    const dialog = screen.getByRole("dialog", { name: "Analyse impossible" });
    expect(plain(within(dialog).getByRole("alert"))).toContain(text);
  });

  it("falls back to the generic text for an unknown or missing reason", () => {
    put({ refusal: refusal("somethingNew") });
    const { rerender } = render(<ScanRefusedDialog />);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "L’analyse ne peut pas démarrer pour ce compte.",
    );
    put({ refusal: refusal() });
    rerender(<ScanRefusedDialog />);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "L’analyse ne peut pas démarrer pour ce compte.",
    );
  });

  it("closes through its button", () => {
    const dismissRefusal = vi.fn();
    put({ refusal: refusal("sentHidden"), dismissRefusal });
    render(<ScanRefusedDialog />);
    fireEvent.click(screen.getByRole("button", { name: "Fermer" }));
    expect(dismissRefusal).toHaveBeenCalledTimes(1);
  });
});

describe("ScanProgress for a sync", () => {
  const SYNC: SyncStatus = {
    stage: "newMessages",
    newMessages: 0,
    updated: 0,
    removed: 0,
    recovered: 0,
    changesSkipped: 0,
    upToDate: false,
    modseqReset: false,
    complete: false,
  };
  function sync(phase: ScanPhase, over: Partial<SyncStatus> = {}, rest: Partial<ScanStatus> = {}) {
    return status(phase, { kind: "sync", sync: { ...SYNC, ...over }, ...rest });
  }

  it("titles the panel and says the stage of the run", () => {
    const stages = [
      ["newMessages", "Recherche des nouveaux messages…"],
      ["changes", "Mise à jour des messages lus et des libellés…"],
      ["deletions", "Recherche des messages supprimés…"],
    ] as const;
    for (const [stage, text] of stages) {
      put({ status: sync("scanning", { stage }, { percent: 40 }) });
      const { unmount } = render(<ScanProgress />);
      expect(screen.getByRole("status")).toHaveTextContent(text);
      expect(screen.getByRole("heading", { level: 3 })).toHaveTextContent(
        "Synchronisation de me@gmail.com",
      );
      expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "40");
      expect(plain(screen.getByTestId("scan-progress"))).toContain("40 % analysé (estimation)");
      unmount();
    }
  });

  it("shows the counters with French plurals, the recovered one only when above zero, and no X sur Y", () => {
    put({
      status: sync("scanning", { newMessages: 1, updated: 342, removed: 0 }, { messagesTotal: 9 }),
    });
    const { rerender } = render(<ScanProgress />);
    const counters = plain(screen.getByTestId("sync-counters"));
    expect(counters).toContain("1 nouveau message");
    expect(counters).toContain("342 messages modifiés");
    expect(counters).toContain("0 message supprimé");
    expect(counters).not.toContain("récupéré");
    expect(plain(screen.getByTestId("scan-progress"))).not.toContain("sur 9 messages");
    put({ status: sync("scanning", { newMessages: 12, removed: 57, recovered: 3 }) });
    rerender(<ScanProgress />);
    expect(plain(screen.getByTestId("sync-counters"))).toContain("12 nouveaux messages");
    expect(plain(screen.getByTestId("sync-counters"))).toContain("57 messages supprimés");
    expect(plain(screen.getByTestId("sync-counters"))).toContain("3 messages récupérés");
  });

  it("uses the sync title while scan_start is in flight for an account whose scan is complete", () => {
    accountsStore.setState({
      connected: [
        {
          ...ME,
          scan: {
            messages: 5,
            complete: true,
            lastScanAt: 1,
            lastSyncAt: null,
            attachmentsDoneAt: null,
            trash: null,
            chunksPending: 0,
            chunksFailed: 0,
          },
        },
      ],
    });
    put({ starting: true, startingAccountId: 1 });
    render(<ScanProgress />);
    expect(screen.getByRole("heading", { level: 3 })).toHaveTextContent("Synchronisation de");
  });

  it("says up to date, with no counters", () => {
    put({ status: sync("done", { upToDate: true, complete: true }, { percent: 100 }) });
    render(<ScanProgress />);
    expect(plain(screen.getByRole("status"))).toBe(
      "Déjà à jour : rien n’a changé depuis la dernière synchronisation.",
    );
    expect(screen.queryByTestId("sync-counters")).toBeNull();
    expect(screen.queryByRole("button", { name: "Synchroniser" })).toBeNull();
  });

  it("says done with the counters, and the reset of the change log when it happened", () => {
    put({
      status: sync("done", { updated: 5120, complete: true, modseqReset: true }, { percent: 100 }),
    });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("Synchronisation terminée.");
    expect(text).toContain("5120 messages modifiés".replace("5120", "5 120"));
    expect(text).toContain("Gmail a repris à zéro son suivi des changements");
  });

  it("says the gaps with the right plural and offers Synchroniser again", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    for (const [n, text] of [
      [1, "1 modification n’a pas pu être lue."],
      [2, "2 modifications n’ont pas pu être lues."],
    ] as const) {
      put({ status: sync("done", { changesSkipped: n, complete: false }), start });
      const { unmount } = render(<ScanProgress />);
      expect(plain(screen.getByRole("status"))).toContain(text);
      unmount();
    }
    render(<ScanProgress />);
    fireEvent.click(screen.getByRole("button", { name: "Synchroniser" }));
    expect(start).toHaveBeenCalledWith(1);
  });

  it.each([
    ["cancelled", "Synchronisation arrêtée. Relancez-la pour la terminer."],
    ["dailyBudget", "Relancez la synchronisation demain."],
    [
      "throttled",
      "Gmail limite les requêtes de ce compte depuis trop longtemps. Réessayez plus tard.",
    ],
  ] as const)("says the stop reason %s in sync words", (reason, text) => {
    put({ status: sync("stopped", {}, { stopReason: reason }) });
    render(<ScanProgress />);
    expect(plain(screen.getByRole("status"))).toContain(text);
    expect(screen.getByRole("button", { name: "Synchroniser" })).toBeTruthy();
  });

  it("shows a failed sync with the error text and the retry button", () => {
    put({
      status: sync("failed", {}, { error: { code: "authRevoked", message: "x", details: null } }),
    });
    render(<ScanProgress />);
    expect(screen.getByText("La synchronisation a échoué.")).toBeTruthy();
    expect(screen.getByRole("alert")).toHaveTextContent("Reconnectez ce compte");
    expect(screen.getByRole("button", { name: "Réessayer" })).toBeTruthy();
  });

  it("never prints X sur Y messages for a sync, in any phase, even when a total is sent", () => {
    for (const phase of ["scanning", "finishing", "done", "stopped"] as const) {
      put({ status: sync(phase, { newMessages: 3 }, { messagesTotal: 777, messagesDone: 3 }) });
      const { unmount } = render(<ScanProgress />);
      expect(plain(screen.getByTestId("scan-progress")), phase).not.toMatch(/ sur \d/);
      unmount();
    }
  });

  it("keeps the restarted note", () => {
    put({ status: sync("done", { complete: true }, { restarted: true }) });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("Gmail a renouvelé l’identifiant");
  });
});

describe("the whole flow on the mock backend, with fake timers", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    resetMockScanSummaries();
  });
  afterEach(() => vi.useRealTimers());

  function deps(): ScanDeps {
    return {
      now: () => Date.now(),
      refreshData: vi.fn().mockResolvedValue(undefined),
      refreshDetail: vi.fn(),
      showAccount: vi.fn().mockResolvedValue(undefined),
      refreshAccounts: vi.fn().mockResolvedValue(undefined),
      toast: vi.fn(),
    };
  }

  /** Renders the panel against a private store (the component reads the global one, so mirror it). */
  function mirror(store: ReturnType<typeof createScanStore>): () => void {
    scanStore.setState(store.getState());
    return store.subscribe((s) => act(() => scanStore.setState(s)));
  }

  it("goes from the start to done, and a budget stop to Reprendre and done", async () => {
    const backend = buildMockScan({
      latencyMs: 0,
      startMs: 0,
      now: () => Date.now(),
      scenario: "budget",
    });
    const store = createScanStore(deps());
    store.getState().attach(backend);
    const stop = mirror(store);
    render(<ScanProgress />);

    await act(async () => {
      await store.getState().start(1);
    });
    expect(screen.getByRole("status")).toHaveTextContent("Analyse en cours…");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(plain(screen.getByRole("status"))).toContain(
      "La progression est enregistrée : reprenez l’analyse demain.",
    );

    await act(async () => {
      await store.getState().start(1);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(20_000);
    });
    expect(screen.getByRole("status")).toHaveTextContent("Analyse terminée.");
    stop();
  });
});
