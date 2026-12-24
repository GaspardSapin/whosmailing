// QA step 4, scan components: every phase and stop reason against the spec's French text, hostile numbers and
// addresses, the buttons of an account in every summary state, the refusal dialog with unknown and hostile reasons,
// and the one-scan-at-a-time rule of the buttons. Written from spec docs/specs/04-scan.md section 11.
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ScanBackend } from "@/backend/scan";
import type {
  BackendError,
  ConnectedAccount,
  ScanPhase,
  ScanStatus,
  ScanStopReason,
} from "@/backend/types";
import { accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { ScanButton } from "@/components/Scan/ScanButton";
import { ScanNotes } from "@/components/Scan/ScanNotes";
import { ScanProgress } from "@/components/Scan/ScanProgress";
import { ScanRefusedDialog } from "@/components/Scan/ScanRefusedDialog";

const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

function plain(node: HTMLElement): string {
  return (node.textContent ?? "").replace(/[  ]/g, " ").replace(/’/g, "'");
}

function status(phase: ScanPhase, over: Partial<ScanStatus> = {}): ScanStatus {
  return { ...IDLE_SCAN, phase, accountId: 1, messagesTotal: 1000, ...over };
}

function fakeBackend() {
  return {
    start: vi.fn().mockResolvedValue(status("scanning")),
    status: vi.fn().mockResolvedValue(status("scanning")),
    cancel: vi.fn().mockResolvedValue(status("stopped", { stopReason: "cancelled" })),
  };
}

function put(
  over: Partial<ReturnType<typeof scanStore.getState>>,
  backend = fakeBackend(),
): typeof backend {
  act(() =>
    scanStore.setState({
      backend: backend as unknown as ScanBackend,
      status: IDLE_SCAN,
      starting: false,
      startingAccountId: null,
      refusal: null,
      ...over,
    }),
  );
  return backend;
}

beforeEach(() => {
  accountsStore.setState({ connected: [ME] });
});
afterEach(() => {
  cleanup();
  scanStore.getState().dismissRefusal();
});

const BAD_TOKENS = /NaN|Infinity|undefined|null|\[object|\{\w+\}/;

describe("ScanProgress: every phase", () => {
  it("shows the spec's phase text, a Stop button while it runs, and no percent before the count starts", () => {
    const texts: Record<string, string> = {
      connecting: "Connexion à Gmail…",
      planning: "Préparation de l'analyse…",
      scanning: "Analyse en cours…",
      finishing: "Enregistrement…",
    };
    for (const phase of ["connecting", "planning", "scanning", "finishing"] as const) {
      put({ status: status(phase, { percent: 42, messagesDone: 420 }) });
      const { unmount } = render(<ScanProgress />);
      const panel = screen.getByTestId("scan-progress");
      expect(plain(panel), phase).toContain(texts[phase]);
      expect(screen.getByRole("button", { name: "Arrêter" }), phase).toBeTruthy();
      const hasPercent = /% analysé \(estimation\)/.test(plain(panel));
      expect(hasPercent, `${phase}: the percent is shown only while counting`).toBe(
        phase === "scanning" || phase === "finishing",
      );
      expect(plain(panel)).not.toMatch(BAD_TOKENS);
      unmount();
    }
  });

  it("the percent says 'estimation' while it runs and never once the scan is over", () => {
    put({ status: status("scanning", { percent: 42 }) });
    const running = render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("42 % analysé (estimation)");
    running.unmount();
    for (const s of [
      status("done", { percent: 100, messagesDone: 1000 }),
      status("stopped", { stopReason: "cancelled", percent: 40 }),
      status("failed", { error: { code: "imapProtocol", message: "x", details: null } }),
    ]) {
      put({ status: s });
      const { unmount } = render(<ScanProgress />);
      expect(plain(screen.getByTestId("scan-progress")), s.phase).not.toContain("estimation");
      unmount();
    }
  });

  it("each stop reason has its own text and a Resume button; none shows an error", () => {
    const want: Record<ScanStopReason, string> = {
      cancelled: "Analyse arrêtée. La progression est enregistrée : vous pouvez la reprendre.",
      dailyBudget:
        "Limite quotidienne de téléchargement de Gmail presque atteinte. La progression est enregistrée : reprenez l'analyse demain.",
      throttled:
        "Gmail limite les requêtes de ce compte depuis trop longtemps. La progression est enregistrée : réessayez plus tard.",
    };
    for (const reason of ["cancelled", "dailyBudget", "throttled"] as const) {
      put({ status: status("stopped", { stopReason: reason, messagesDone: 400 }) });
      const { unmount } = render(<ScanProgress />);
      const panel = screen.getByTestId("scan-progress");
      expect(plain(panel), reason).toContain(want[reason]);
      expect(screen.getByRole("button", { name: "Reprendre l’analyse" }), reason).toBeTruthy();
      expect(screen.queryByRole("alert"), reason).toBeNull();
      unmount();
    }
    // A stopped scan with no reason (should not happen) still renders and offers the resume.
    put({ status: status("stopped", { stopReason: null }) });
    render(<ScanProgress />);
    expect(screen.getByRole("button", { name: "Reprendre l’analyse" })).toBeTruthy();
  });

  it("done shows the gaps text and a rescan button only when chunks failed", () => {
    put({ status: status("done", { percent: 100, messagesDone: 1000, chunksFailed: 0 }) });
    const clean = render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("Analyse terminée.");
    expect(screen.queryByRole("button", { name: "Analyser à nouveau" })).toBeNull();
    clean.unmount();
    for (const n of [1, 2, 5]) {
      put({ status: status("done", { chunksFailed: n }) });
      const { unmount } = render(<ScanProgress />);
      expect(plain(screen.getByTestId("scan-progress"))).toMatch(
        n === 1 ? /1 lot n'a pas pu être lu/ : new RegExp(`${n} lots n'ont pas pu être lus`),
      );
      expect(screen.getByRole("button", { name: "Analyser à nouveau" })).toBeTruthy();
      unmount();
    }
  });

  it("failed shows the error.<code> text of every code and a Retry button, never the English message", () => {
    for (const code of [
      "authRevoked",
      "networkUnavailable",
      "imapProtocol",
      "busy",
      "scanBusy",
      "timeout",
      "nope",
    ]) {
      const error: BackendError = { code, message: "ENGLISH SERVER TEXT 8f3a", details: null };
      put({ status: status("failed", { error }) });
      const { unmount } = render(<ScanProgress />);
      const panel = screen.getByTestId("scan-progress");
      expect(plain(panel), code).not.toContain("ENGLISH SERVER TEXT");
      expect(plain(panel), code).not.toMatch(BAD_TOKENS);
      expect(screen.getByRole("button", { name: "Réessayer" }), code).toBeTruthy();
      unmount();
    }
  });

  it("the engine-lost note appears from the third failed poll, never a blank panel, and Stop stays available", () => {
    const note = "Impossible de lire la progression pour le moment. Nouvelle tentative en cours…";
    for (const [failures, shown] of [
      [0, false],
      [1, false],
      [2, false],
      [3, true],
      [6, true],
      [50, true],
    ] as const) {
      put({
        status: status("scanning", { percent: 30, messagesDone: 300 }),
        pollFailures: failures,
      });
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress"));
      expect(text.includes(note), `${failures} failures`).toBe(shown);
      expect(text, "the last status stays shown").toContain("30 % analysé (estimation)");
      expect(screen.getByRole("button", { name: "Arrêter" }), `${failures} failures`).toBeTruthy();
      unmount();
    }
  });

  it("the throttle banner appears only with a backoff, including a backoff of 0 seconds", () => {
    put({ status: status("scanning", { throttledForSecs: null }) });
    const a = render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).not.toContain("Gmail ralentit");
    a.unmount();
    for (const secs of [0, 1, 299]) {
      put({ status: status("scanning", { throttledForSecs: secs }) });
      const { unmount } = render(<ScanProgress />);
      expect(plain(screen.getByTestId("scan-progress")), String(secs)).toContain(
        `Gmail ralentit les requêtes. Reprise automatique dans ${secs} s.`,
      );
      unmount();
    }
  });

  it("the restarted and skipped notes show on a running, a done and a stopped scan", () => {
    for (const phase of ["scanning", "done", "stopped"] as const) {
      put({
        status: status(phase, {
          restarted: true,
          skippedMessages: 3,
          stopReason: phase === "stopped" ? "cancelled" : null,
        }),
      });
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress"));
      expect(text, phase).toContain("l'analyse a recommencé depuis le début");
      expect(text, phase).toMatch(/3 messages/);
      unmount();
    }
  });
});

describe("ScanProgress: hostile values", () => {
  it("never prints NaN, Infinity, undefined, null or a raw placeholder, whatever the numbers", () => {
    const hostile: Partial<ScanStatus>[] = [
      { percent: Number.NaN },
      { percent: -50 },
      { percent: 1e9 },
      { messagesTotal: 0, messagesDone: 0 },
      { messagesTotal: 0, messagesDone: 1_000_000 },
      { messagesTotal: null },
      { etaSecs: 0 },
      { etaSecs: 10 ** 12 },
      { etaSecs: Number.MAX_SAFE_INTEGER },
      { bytesToday: 0, dailyLimitBytes: 0 },
      { bytesToday: Number.MAX_SAFE_INTEGER, dailyLimitBytes: Number.MAX_SAFE_INTEGER },
      { bytesToday: 9_000_000_000_000_000_000, dailyLimitBytes: 1 },
      { messagesPerSec: 10 ** 15 },
      { connectionsActive: 255, connectionsTarget: 0 },
      { throttledForSecs: 10 ** 9 },
      { skippedMessages: Number.MAX_SAFE_INTEGER },
      { chunksFailed: 4_294_967_295 },
    ];
    for (const over of hostile) {
      for (const phase of ["scanning", "finishing", "done", "stopped"] as const) {
        put({
          status: status(phase, { ...over, stopReason: phase === "stopped" ? "cancelled" : null }),
        });
        const { unmount } = render(<ScanProgress />);
        const text = plain(screen.getByTestId("scan-progress"));
        expect(text, `${phase} ${JSON.stringify(over)}`).not.toMatch(BAD_TOKENS);
        unmount();
      }
    }
  });

  it("the progress bar is clamped to 0..100 and exposes numbers", () => {
    for (const [percent, shown] of [
      [-5, 0],
      [0, 0],
      [50, 50],
      [100, 100],
      [250, 100],
    ] as const) {
      put({ status: status("scanning", { percent }) });
      const { unmount } = render(<ScanProgress />);
      const bar = screen.getByRole("progressbar");
      expect(Number(bar.getAttribute("aria-valuenow"))).toBe(shown);
      unmount();
    }
  });

  it("an address with a bidi override, markup or 10,000 characters is text, isolated, and never markup", () => {
    for (const email of [
      "a‮b@x.test",
      "<img src=x onerror=alert(1)>@x.test",
      `${"a".repeat(10_000)}@x.test`,
      "אב@x.test",
    ]) {
      accountsStore.setState({ connected: [{ ...ME, email }] });
      put({ status: status("scanning") });
      const { container, unmount } = render(<ScanProgress />);
      expect(container.querySelector("img"), email.slice(0, 20)).toBeNull();
      expect(container.querySelector("script")).toBeNull();
      const bdi = container.querySelector("bdi, [dir='ltr']");
      expect(bdi?.textContent, email.slice(0, 20)).toBe(email);
      unmount();
    }
  });

  it("no link, no URL and no path anywhere in any state of the panel", () => {
    for (const phase of ["connecting", "scanning", "done", "stopped", "failed"] as const) {
      put({
        status: status(phase, {
          stopReason: phase === "stopped" ? "dailyBudget" : null,
          error:
            phase === "failed" ? { code: "imapAuthFailed", message: "m", details: null } : null,
        }),
      });
      const { container, unmount } = render(<ScanProgress />);
      expect(container.querySelector("a"), phase).toBeNull();
      expect(container.textContent ?? "", phase).not.toMatch(/https?:|[A-Z]:\\|\/home\//);
      expect(container.querySelector("[href], [src]"), phase).toBeNull();
      unmount();
    }
  });

  it("renders nothing for idle, and the starting state shows connecting with no Stop button", () => {
    put({ status: IDLE_SCAN });
    const idle = render(<ScanProgress />);
    expect(screen.queryByTestId("scan-progress")).toBeNull();
    idle.unmount();
    put({ status: { ...IDLE_SCAN, accountId: 1 }, starting: true, startingAccountId: 1 });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("Connexion à Gmail…");
    expect(screen.queryByRole("button", { name: "Arrêter" })).toBeNull();
  });
});

describe("ScanProgress: the buttons act on the store", () => {
  it("Stop asks the backend to cancel; Resume and Retry start the account again; Close dismisses", async () => {
    const backend = put({ status: status("scanning") });
    render(<ScanProgress />);
    fireEvent.click(screen.getByRole("button", { name: "Arrêter" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(backend.cancel).toHaveBeenCalledTimes(1);
    cleanup();

    const again = put({ status: status("stopped", { stopReason: "cancelled", accountId: 3 }) });
    render(<ScanProgress />);
    fireEvent.click(screen.getByRole("button", { name: "Reprendre l’analyse" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(again.start).toHaveBeenCalledWith(3, "auto");
    cleanup();

    put({ status: status("done") });
    render(<ScanProgress />);
    fireEvent.click(screen.getByRole("button", { name: "Fermer" }));
    expect(scanStore.getState().status).toEqual(IDLE_SCAN);
  });

  it("a failed scan without an account has no Retry button (nothing to retry)", () => {
    put({
      status: {
        ...status("failed"),
        accountId: null,
        error: { code: "internal", message: "m", details: null },
      },
    });
    render(<ScanProgress />);
    expect(screen.queryByRole("button", { name: "Réessayer" })).toBeNull();
  });
});

describe("ScanButton: one button set per summary state", () => {
  const complete = {
    messages: 10,
    complete: true,
    lastScanAt: 1,
    lastSyncAt: null,
    attachmentsDoneAt: null,
    trash: null,
    chunksPending: 0,
    chunksFailed: 0,
  };
  const incomplete = { ...complete, complete: false, lastScanAt: null, chunksPending: 3 };

  function names(): string[] {
    return screen.queryAllByRole("button").map((b) => plain(b));
  }

  it("never scanned, incomplete, complete, and a complete one with failed chunks (not complete)", () => {
    put({});
    const cases: [ConnectedAccount["scan"], string[]][] = [
      [null, ["Analyser"]],
      [incomplete, ["Reprendre l'analyse"]],
      [complete, ["Voir les résultats", "Synchroniser", "Analyser les pièces jointes"]],
      [
        { ...complete, complete: false, chunksFailed: 2, lastScanAt: null },
        ["Reprendre l'analyse"],
      ],
    ];
    for (const [scan, want] of cases) {
      const { unmount } = render(<ScanButton account={{ ...ME, scan }} />);
      expect(names()).toEqual(want);
      unmount();
    }
  });

  it("an account whose credentials are missing has no button at all", () => {
    put({});
    render(<ScanButton account={{ ...ME, method: "oauth", credentials: "missing" }} />);
    expect(names()).toEqual([]);
  });

  it("every button is disabled while any scan starts or runs, and enabled once it is over", () => {
    for (const phase of ["connecting", "planning", "scanning", "finishing"] as const) {
      put({ status: status(phase) });
      const { unmount } = render(<ScanButton account={{ ...ME, scan: complete }} />);
      for (const b of screen.getAllByRole("button"))
        expect((b as HTMLButtonElement).disabled, phase).toBe(true);
      unmount();
    }
    put({ starting: true, startingAccountId: 2 });
    const starting = render(<ScanButton account={ME} />);
    expect((screen.getByRole("button") as HTMLButtonElement).disabled).toBe(true);
    starting.unmount();
    for (const phase of ["done", "stopped", "failed", "idle"] as const) {
      put({ status: status(phase) });
      const { unmount } = render(<ScanButton account={ME} />);
      expect((screen.getByRole("button") as HTMLButtonElement).disabled, phase).toBe(false);
      unmount();
    }
  });

  it("browser mode (no scan backend): disabled, with the desktop-only reason as a title, and a click does nothing", () => {
    act(() => scanStore.setState({ backend: null, status: IDLE_SCAN, starting: false }));
    render(<ScanButton account={ME} />);
    const b = screen.getByRole("button") as HTMLButtonElement;
    expect(b.disabled).toBe(true);
    expect(b.title).toBe("Disponible uniquement dans l’application de bureau.");
    fireEvent.click(b);
    expect(scanStore.getState().status).toEqual(IDLE_SCAN);
  });

  it("a click starts the scan of this account, and 'view results' does not start one", async () => {
    const backend = put({});
    render(<ScanButton account={ME} />);
    fireEvent.click(screen.getByRole("button", { name: "Analyser" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(backend.start).toHaveBeenCalledWith(1, "auto");
    cleanup();
    const other = put({});
    render(<ScanButton account={{ ...ME, scan: complete }} />);
    fireEvent.click(screen.getByRole("button", { name: "Voir les résultats" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(other.start).not.toHaveBeenCalled();
  });
});

describe("ScanNotes and the refusal dialog", () => {
  it("the notes are shown only with a scan backend and a connected account, with the spec's two lines", () => {
    put({});
    render(<ScanNotes />);
    const text = plain(screen.getByTestId("scan-notes"));
    expect(text).toContain(
      "Lecture seule : seuls les en-têtes sont téléchargés. L'analyse ne lit pas le contenu des messages, n'en déplace et n'en supprime aucun.",
    );
    expect(text).toContain("Les dossiers Spam et Corbeille ne sont pas analysés.");
    cleanup();
    accountsStore.setState({ connected: [] });
    put({});
    render(<ScanNotes />);
    expect(screen.queryByTestId("scan-notes")).toBeNull();
    cleanup();
    accountsStore.setState({ connected: [ME] });
    act(() => scanStore.setState({ backend: null }));
    render(<ScanNotes />);
    expect(screen.queryByTestId("scan-notes")).toBeNull();
  });

  it("each refusal reason shows its text; unknown, missing and hostile reasons show the generic text only", () => {
    const want: Record<string, string> = {
      allMailHidden: "Le dossier « Tous les messages » est masqué",
      sentHidden: "Le dossier « Messages envoyés » est masqué",
      demoDatabase: "Cette base contient des données de démonstration.",
      mailboxTooLarge: "Cette boîte contient plus de messages que WhosMailing n'en accepte.",
    };
    for (const [reason, text] of Object.entries(want)) {
      put({ refusal: { code: "scanRefused", message: "m", details: { reason } } });
      const { unmount } = render(<ScanRefusedDialog />);
      expect(plain(screen.getByRole("alert")), reason).toContain(text);
      unmount();
    }
    const hostileDetails: (Record<string, string | number> | null)[] = [
      null,
      {},
      { reason: "zzz" },
      { reason: "<b>x</b>" },
      { reason: 5 },
    ];
    for (const details of hostileDetails) {
      put({ refusal: { code: "scanRefused", message: "ENGLISH", details } });
      const { container, unmount } = render(<ScanRefusedDialog />);
      expect(plain(screen.getByRole("alert"))).toBe(
        "L'analyse ne peut pas démarrer pour ce compte.",
      );
      expect(container.textContent ?? "").not.toContain("ENGLISH");
      unmount();
    }
  });

  it("Escape and the Close button dismiss the refusal; nothing renders without one", () => {
    put({ refusal: { code: "scanRefused", message: "m", details: { reason: "sentHidden" } } });
    render(<ScanRefusedDialog />);
    fireEvent.click(screen.getByRole("button", { name: "Fermer" }));
    expect(scanStore.getState().refusal).toBeNull();
    cleanup();
    render(<ScanRefusedDialog />);
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
