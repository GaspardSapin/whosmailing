// QA step 5, sync components and mock: every state of spec docs/specs/05-sync.md section 11.2 point 4 against the
// spec's French text, the buttons of an account in each summary state ("Synchroniser" replaces "Analyser à
// nouveau"), hostile counters and addresses, impossible combinations of the wire values, and the mock scenarios
// `?scan=sync|syncchanges|syncdeletions|syncuptodate|syncincomplete|syncreset|syncrefused`.
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BackendFailure } from "@/backend/backend";
import type { ScanBackend } from "@/backend/scan";
import {
  buildMockScan,
  resetMockScanSummaries,
  type MockRefusalReason,
  type MockScanScenario,
} from "@/backend/scan/scan.mock";
import type {
  ConnectedAccount,
  ScanPhase,
  ScanStatus,
  ScanStopReason,
  ScanSummary,
  SyncStage,
  SyncStatus,
} from "@/backend/types";
import { ScanButton } from "@/components/Scan/ScanButton";
import { ScanProgress } from "@/components/Scan/ScanProgress";
import { ConnectedAccountCard } from "@/components/Accounts/ConnectedAccountCard";
import { accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";

const NBSP = /[\u00a0\u202f]/g;

function plain(node: HTMLElement): string {
  return (node.textContent ?? "").replace(NBSP, " ").replace(/’/g, "'");
}

const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

const COMPLETE: ScanSummary = {
  messages: 12_000,
  complete: true,
  lastScanAt: 1_796_461_800,
  lastSyncAt: null,
  attachmentsDoneAt: null,
  trash: null,
  chunksPending: 0,
  chunksFailed: 0,
};

function sync(over: Partial<SyncStatus> = {}): SyncStatus {
  return {
    stage: "changes",
    newMessages: 0,
    updated: 0,
    removed: 0,
    recovered: 0,
    changesSkipped: 0,
    upToDate: false,
    modseqReset: false,
    complete: false,
    ...over,
  };
}

function status(phase: ScanPhase, s: Partial<SyncStatus> | null, over: Partial<ScanStatus> = {}) {
  return {
    ...IDLE_SCAN,
    phase,
    kind: "sync",
    accountId: 1,
    sync: s === null ? null : sync(s),
    ...over,
  } as ScanStatus;
}

function fakeBackend() {
  return {
    start: vi.fn().mockResolvedValue(status("scanning", {})),
    status: vi.fn().mockResolvedValue(status("scanning", {})),
    cancel: vi.fn().mockResolvedValue(status("stopped", {}, { stopReason: "cancelled" })),
  };
}

function put(over: Partial<ReturnType<typeof scanStore.getState>>, backend = fakeBackend()) {
  act(() =>
    scanStore.setState({
      backend: backend as unknown as ScanBackend,
      status: IDLE_SCAN,
      starting: false,
      startingAccountId: null,
      refusal: null,
      pollFailures: 0,
      ...over,
    }),
  );
  return backend;
}

beforeEach(() => {
  accountsStore.setState({ connected: [{ ...ME, scan: COMPLETE }], disconnect: null });
  resetMockScanSummaries();
});
afterEach(() => {
  cleanup();
  scanStore.getState().dismissRefusal();
  history.replaceState(null, "", "/");
});

const BAD_TOKENS = /NaN|Infinity|undefined|null|\[object|\{\w+\}|-\d/;

describe("the running sync panel", () => {
  it("has the sync title with the address isolated, and the stage line of each stage", () => {
    const lines: Record<SyncStage, string> = {
      newMessages: "Recherche des nouveaux messages…",
      changes: "Mise à jour des messages lus et des libellés…",
      deletions: "Recherche des messages supprimés…",
    };
    for (const stage of ["newMessages", "changes", "deletions"] as const) {
      put({ status: status("scanning", { stage, newMessages: 12 }, { percent: 40 }) });
      const { unmount } = render(<ScanProgress />);
      const panel = screen.getByTestId("scan-progress");
      expect(plain(panel), stage).toContain("Synchronisation de me@gmail.com");
      expect(plain(panel), stage).toContain(lines[stage]);
      expect(plain(panel), stage).not.toContain("Analyse de");
      expect(plain(panel), stage).not.toContain("Analyse en cours");
      // The address is its own isolated, left-to-right element.
      const isolated = panel.querySelector('[dir="ltr"]');
      expect(isolated?.textContent, stage).toBe("me@gmail.com");
      expect(screen.getByRole("button", { name: "Arrêter" }), stage).toBeTruthy();
      expect(plain(panel), stage).not.toMatch(BAD_TOKENS);
      unmount();
    }
  });

  it("shows the three counters with the right plural, 'récupéré' only when there are some, never 'X sur Y'", () => {
    put({
      status: status(
        "scanning",
        { newMessages: 1, updated: 2, removed: 0, recovered: 0 },
        { percent: 10 },
      ),
    });
    const a = render(<ScanProgress />);
    const text = plain(screen.getByTestId("sync-counters"));
    expect(text).toContain("1 nouveau message");
    expect(text).not.toContain("1 nouveaux messages");
    expect(text).toContain("2 messages modifiés");
    expect(text).toMatch(/0 message supprimé/);
    expect(text).not.toContain("récupéré");
    expect(plain(screen.getByTestId("scan-progress"))).not.toMatch(/ sur /);
    a.unmount();
    put({
      status: status(
        "scanning",
        { newMessages: 0, updated: 1, removed: 3, recovered: 5 },
        { percent: 10 },
      ),
    });
    render(<ScanProgress />);
    const t2 = plain(screen.getByTestId("sync-counters"));
    expect(t2).toContain("5 messages récupérés");
    expect(t2).toContain("3 messages supprimés");
  });

  it("the percent is worded as an estimate while it runs, and is clamped in the bar", () => {
    for (const [percent, shown] of [
      [250, 100],
      [-4, 0],
      [42, 42],
    ] as const) {
      put({ status: status("scanning", {}, { percent }) });
      const { unmount } = render(<ScanProgress />);
      expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe(String(shown));
      unmount();
    }
    put({ status: status("scanning", {}, { percent: 42 }) });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("42 % analysé (estimation)");
  });

  it("while scan_start is still in flight on a complete account the panel already says Synchronisation", () => {
    put({ status: IDLE_SCAN, starting: true, startingAccountId: 1 });
    render(<ScanProgress />);
    const panel = screen.getByTestId("scan-progress");
    expect(plain(panel)).toContain("Synchronisation de me@gmail.com");
    expect(plain(panel)).not.toContain("Analyse de");
  });

  it("while scan_start is in flight on an account that was never scanned it says Analyse", () => {
    accountsStore.setState({ connected: [ME] });
    put({ status: IDLE_SCAN, starting: true, startingAccountId: 1 });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("Analyse de me@gmail.com");
  });

  it("hostile counters (NaN, infinite, negative, 10^15, fractions) never print a bad token or throw", () => {
    for (const n of [
      Number.NaN,
      Number.POSITIVE_INFINITY,
      -5,
      1e15,
      2.5,
      Number.MAX_SAFE_INTEGER,
    ]) {
      put({
        status: status(
          "scanning",
          { newMessages: n, updated: n, removed: n, recovered: n, changesSkipped: n },
          { percent: n, revision: n, messagesDone: n },
        ),
      });
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress"));
      expect(text, String(n)).not.toMatch(/NaN|Infinity|undefined|\[object|\{\w+\}/);
      unmount();
    }
  });

  it("a hostile address is text, bidi-isolated, never markup", () => {
    for (const email of [
      "<img src=x onerror=alert(1)>@x.y",
      "\u202eevil@x.y",
      "a@\u05d0\u05d1.com",
    ]) {
      accountsStore.setState({ connected: [{ ...ME, email, scan: COMPLETE }] });
      put({ status: status("scanning", {}, { percent: 5 }) });
      const { container, unmount } = render(<ScanProgress />);
      expect(container.querySelector("img")).toBeNull();
      const ltr = container.querySelector('[dir="ltr"]');
      expect(ltr?.textContent).toBe(email);
      unmount();
    }
  });
});

describe("the end states of a sync (section 11.2 point 4)", () => {
  it("up to date: the exact sentence, no counters, only Fermer", () => {
    put({
      status: status("done", { upToDate: true, complete: true }, { percent: 100 }),
    });
    render(<ScanProgress />);
    const panel = screen.getByTestId("scan-progress");
    expect(plain(panel)).toContain(
      "Déjà à jour : rien n'a changé depuis la dernière synchronisation.",
    );
    expect(screen.queryByTestId("sync-counters")).toBeNull();
    expect(screen.queryByRole("button", { name: "Synchroniser" })).toBeNull();
    expect(screen.getByRole("button", { name: "Fermer" })).toBeTruthy();
  });

  it("complete: 'Synchronisation terminée.' and the three counters", () => {
    put({
      status: status(
        "done",
        { complete: true, newMessages: 120, updated: 312, removed: 1 },
        { percent: 100 },
      ),
    });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("Synchronisation terminée.");
    expect(text).toContain("120 nouveaux messages");
    expect(text).toContain("312 messages modifiés");
    expect(text).toContain("1 message supprimé");
    expect(text).not.toContain("n'a pas pu");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("gaps: the singular and the plural of 'modification', a warning and a Synchroniser button", () => {
    for (const [n, want] of [
      [1, "mais 1 modification n'a pas pu être lue. Relancez la synchronisation."],
      [2, "mais 2 modifications n'ont pas pu être lues. Relancez la synchronisation."],
      [40_000, "mais 40000 modifications n'ont pas pu être lues."],
    ] as const) {
      put({ status: status("done", { complete: false, changesSkipped: n }, { percent: 100 }) });
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress")).replace(/(\d)\s(?=\d{3})/g, "$1");
      expect(text, String(n)).toContain(want);
      expect(screen.getByRole("button", { name: "Synchroniser" })).toBeTruthy();
      unmount();
    }
  });

  it("gaps with no counted change (a window given up, or failed chunks) still says at least one", () => {
    put({ status: status("done", { complete: false, changesSkipped: 0 }, { chunksFailed: 2 }) });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("Synchronisation terminée, mais");
    expect(text).not.toMatch(/\b0 modification/);
    expect(screen.getByRole("button", { name: /Synchroniser|Analyser à nouveau/ })).toBeTruthy();
  });

  it("a modseq reset adds its own line, on a complete sync and on a gapped one", () => {
    const line =
      "Gmail a repris à zéro son suivi des changements : tous les états de lecture et libellés ont été relus.";
    for (const complete of [true, false]) {
      put({
        status: status("done", { modseqReset: true, complete, updated: 9 }, { percent: 100 }),
      });
      const { unmount } = render(<ScanProgress />);
      expect(plain(screen.getByTestId("scan-progress")), String(complete)).toContain(line);
      unmount();
    }
    put({ status: status("done", { modseqReset: false, complete: true }, { percent: 100 }) });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).not.toContain("suivi des changements");
  });

  it("a renewed folder id keeps its own note on a finished sync", () => {
    put({ status: status("done", { complete: true }, { restarted: true, percent: 100 }) });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain(
      "Gmail a renouvelé l'identifiant de ce dossier",
    );
  });

  it("each stop reason has its own sync text, a Synchroniser button and no alert", () => {
    const want: Record<ScanStopReason, string> = {
      cancelled: "Synchronisation arrêtée. Relancez-la pour la terminer.",
      dailyBudget:
        "Limite quotidienne de téléchargement de Gmail presque atteinte. Relancez la synchronisation demain.",
      throttled:
        "Gmail limite les requêtes de ce compte depuis trop longtemps. Réessayez plus tard.",
    };
    for (const reason of ["cancelled", "dailyBudget", "throttled"] as const) {
      put({ status: status("stopped", { updated: 3 }, { stopReason: reason, percent: 40 }) });
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress"));
      expect(text, reason).toContain(want[reason]);
      expect(text, reason).not.toContain("La progression est enregistrée");
      expect(screen.getByRole("button", { name: "Synchroniser" }), reason).toBeTruthy();
      expect(screen.queryByRole("alert"), reason).toBeNull();
      unmount();
    }
  });

  it("failed shows the error text of its code, never the English message, with Réessayer", () => {
    put({
      status: status(
        "failed",
        { stage: "deletions" },
        {
          error: {
            code: "imapProtocol",
            message: "SECRET ENGLISH <b>x</b> " + "ya" + "29.TOKEN",
            details: null,
          },
        },
      ),
    });
    render(<ScanProgress />);
    const text = plain(screen.getByTestId("scan-progress"));
    expect(text).toContain("La synchronisation a échoué.");
    expect(text).not.toContain("SECRET ENGLISH");
    expect(text).not.toContain("ya" + "29");
    expect(screen.getByRole("alert").textContent ?? "").not.toBe("");
    expect(screen.getByRole("button", { name: "Réessayer" })).toBeTruthy();
  });

  it("impossible combinations never crash: kind sync with sync null, upToDate with complete false, a stop without a reason", () => {
    for (const s of [
      status("done", null),
      status("stopped", null, { stopReason: null }),
      status("failed", null, { error: null }),
      status("done", { upToDate: true, complete: false, changesSkipped: 9 }),
      status("done", { upToDate: true, modseqReset: true, complete: true }),
    ]) {
      put({ status: s });
      const { unmount } = render(<ScanProgress />);
      const text = plain(screen.getByTestId("scan-progress"));
      expect(text).not.toMatch(/NaN|undefined|\[object|\{\w+\}/);
      unmount();
    }
    // upToDate wins over a stale `complete: false`: the spec lists it first.
    put({ status: status("done", { upToDate: true, complete: false, changesSkipped: 9 }) });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("Déjà à jour");
  });

  it("a scan (kind scan) never uses a sync text, and a sync never uses an analysis text", () => {
    put({ status: { ...IDLE_SCAN, phase: "done", accountId: 1, percent: 100 } });
    const a = render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).toContain("Analyse terminée.");
    expect(plain(screen.getByTestId("scan-progress"))).not.toContain("Synchronis");
    a.unmount();
    put({ status: status("done", { complete: true }, { percent: 100 }) });
    render(<ScanProgress />);
    expect(plain(screen.getByTestId("scan-progress"))).not.toContain("Analyse terminée");
  });
});

describe("the buttons and the card", () => {
  it("a complete account offers Voir les résultats and Synchroniser, never Analyser à nouveau", () => {
    render(<ScanButton account={{ ...ME, scan: COMPLETE }} />);
    expect(screen.getByRole("button", { name: "Voir les résultats" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Synchroniser" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Analyser à nouveau" })).toBeNull();
  });

  it("an incomplete account says Reprendre, a never-scanned one Analyser, neither says Synchroniser", () => {
    const a = render(<ScanButton account={{ ...ME, scan: { ...COMPLETE, complete: false } }} />);
    expect(screen.getByRole("button", { name: "Reprendre l’analyse" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Synchroniser" })).toBeNull();
    a.unmount();
    render(<ScanButton account={{ ...ME, scan: null }} />);
    expect(screen.getByRole("button", { name: "Analyser" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Synchroniser" })).toBeNull();
  });

  it("Synchroniser calls start with the account id and is disabled while any run works and in browser mode", () => {
    const backend = put({});
    const { unmount } = render(<ScanButton account={{ ...ME, scan: COMPLETE }} />);
    const button = screen.getByRole("button", { name: "Synchroniser" });
    act(() => button.click());
    expect(backend.start).toHaveBeenCalledWith(1, "auto");
    unmount();
    for (const busy of [{ starting: true }, { status: status("scanning", {}) }]) {
      put(busy);
      const r = render(<ScanButton account={{ ...ME, scan: COMPLETE }} />);
      expect(
        (screen.getByRole("button", { name: "Synchroniser" }) as HTMLButtonElement).disabled,
      ).toBe(true);
      r.unmount();
    }
    act(() => scanStore.setState({ backend: null, status: IDLE_SCAN, starting: false }));
    render(<ScanButton account={{ ...ME, scan: COMPLETE }} />);
    const disabled = screen.getByRole("button", { name: "Synchroniser" }) as HTMLButtonElement;
    expect(disabled.disabled).toBe(true);
    expect(disabled.title).not.toBe("");
  });

  it("the card shows the later of the scan and the sync date, and a sync older than the scan never wins", () => {
    const base = { ...COMPLETE, lastScanAt: 1_797_100_000 }; // 2026-12-12
    const { rerender } = render(
      <ConnectedAccountCard account={{ ...ME, scan: { ...base, lastSyncAt: 1_796_461_800 } }} />,
    );
    expect(screen.getByText(/Synchronisé le 12 déc\. 2026/)).toBeTruthy();
    rerender(
      <ConnectedAccountCard
        account={{ ...ME, scan: { ...base, lastScanAt: 1_796_461_800, lastSyncAt: 1_797_100_000 } }}
      />,
    );
    expect(screen.getByText(/Synchronisé le 12 déc\. 2026/)).toBeTruthy();
    // Hostile dates: zero, negative, a day far in the future: no crash and no "Invalid Date".
    for (const [scanAt, syncAt] of [
      [0, 0],
      [-5, -9],
      [null, null],
      [1e15, null],
      [null, 8.64e15],
    ] as const) {
      rerender(
        <ConnectedAccountCard
          account={{ ...ME, scan: { ...base, lastScanAt: scanAt, lastSyncAt: syncAt } }}
        />,
      );
      expect(document.body.textContent ?? "").not.toMatch(/Invalid|NaN|undefined/);
    }
  });
});

// ---------------------------------------------------------------------------------------------------------------
// The mock backend: every switch of the spec
// ---------------------------------------------------------------------------------------------------------------

function make(scenario: MockScanScenario, refusalReason?: MockRefusalReason) {
  let ms = 1_000_000;
  const backend = buildMockScan({
    latencyMs: 0,
    startMs: 0,
    now: () => ms,
    scenario,
    ...(refusalReason === undefined ? {} : { refusalReason }),
  });
  return {
    backend,
    advance: async (secs: number): Promise<ScanStatus> => {
      ms += secs * 1000;
      return backend.status();
    },
  };
}

async function scanned(scenario: MockScanScenario, refusalReason?: MockRefusalReason) {
  const m = make(scenario, refusalReason);
  // Any scenario but the sync ones plays the first scan of a never-scanned account: run it to the end.
  const first = buildMockScan({
    latencyMs: 0,
    startMs: 0,
    now: () => 1_000_000,
    scenario: "normal",
  });
  await first.start(1);
  let ms = 1_000_000;
  const clocked = buildMockScan({
    latencyMs: 0,
    startMs: 0,
    now: () => ms,
    scenario,
    ...(refusalReason === undefined ? {} : { refusalReason }),
  });
  await clocked.start(1);
  ms += 60_000;
  await clocked.status();
  void m;
  return {
    backend: clocked,
    advance: async (secs: number): Promise<ScanStatus> => {
      ms += secs * 1000;
      return clocked.status();
    },
  };
}

describe("the mock scenarios of the sync", () => {
  it("syncuptodate ends at once with upToDate and no counters", async () => {
    const m = await scanned("syncuptodate");
    const started = await m.backend.start(1);
    expect(started.kind).toBe("sync");
    const end = await m.advance(30);
    expect(end.phase).toBe("done");
    expect(end.sync).toMatchObject({
      upToDate: true,
      complete: true,
      newMessages: 0,
      updated: 0,
      removed: 0,
    });
  });

  it("syncchanges moves the revision and updated but not the message count", async () => {
    const m = await scanned("syncchanges");
    await m.backend.start(1);
    const seen: ScanStatus[] = [];
    for (let i = 0; i < 40; i += 1) seen.push(await m.advance(0.5));
    const mid = seen.find((s) => s.phase === "scanning" && (s.sync?.updated ?? 0) > 0);
    expect(mid, "a running status with updated > 0").toBeDefined();
    expect(mid?.sync?.newMessages).toBe(0);
    const revisions = seen.map((s) => s.revision);
    expect(
      revisions.every((r, i) => i === 0 || r >= (revisions[i - 1] ?? 0)),
      "revision never decreases",
    ).toBe(true);
    expect(new Set(revisions).size).toBeGreaterThan(3);
    const last = seen.at(-1);
    expect(last?.phase).toBe("done");
    expect(last?.sync?.complete).toBe(true);
  });

  it("syncdeletions ends with removed and recovered counters", async () => {
    const m = await scanned("syncdeletions");
    await m.backend.start(1);
    const end = await m.advance(60);
    expect(end.phase).toBe("done");
    expect(end.sync?.removed).toBeGreaterThan(0);
    expect(end.sync?.recovered).toBeGreaterThan(0);
  });

  it("syncincomplete ends done with two changes that could not be read", async () => {
    const m = await scanned("syncincomplete");
    await m.backend.start(1);
    const end = await m.advance(60);
    expect(end.phase).toBe("done");
    expect(end.sync).toMatchObject({ complete: false, changesSkipped: 2 });
  });

  it("syncreset ends with modseqReset", async () => {
    const m = await scanned("syncreset");
    await m.backend.start(1);
    const end = await m.advance(60);
    expect(end.sync?.modseqReset).toBe(true);
  });

  it("the default sync percent never decreases, stays at 99 or less while running and is 100 at done", async () => {
    const m = await scanned("sync");
    await m.backend.start(1);
    let last = 0;
    for (let i = 0; i < 60; i += 1) {
      const s = await m.advance(0.4);
      expect(s.percent).toBeGreaterThanOrEqual(last);
      last = s.percent;
      if (s.phase === "scanning") expect(s.percent).toBeLessThanOrEqual(99);
      if (s.phase === "done") {
        expect(s.percent).toBe(100);
        break;
      }
    }
    expect(last).toBe(100);
  });

  it("syncrefused rejects a sync with scanRefused, fullScanNeeded by default and noCompleteScan on request, every time", async () => {
    for (const [reason, want] of [
      [undefined, "fullScanNeeded"],
      ["noCompleteScan", "noCompleteScan"],
    ] as const) {
      resetMockScanSummaries();
      const m = await scanned("syncrefused", reason);
      for (let i = 0; i < 3; i += 1) {
        const error = await m.backend.start(1).then(
          () => null,
          (e: unknown) => e,
        );
        expect(error).toBeInstanceOf(BackendFailure);
        const failure = error as BackendFailure;
        expect(failure.error.code).toBe("scanRefused");
        expect(failure.error.details?.["reason"]).toBe(want);
      }
    }
  });

  it("syncrefused does not refuse the first scan of an account", async () => {
    const m = make("syncrefused");
    const started = await m.backend.start(1);
    expect(started.kind).toBe("scan");
  });

  it("an unknown or differently cased scan switch plays the normal scenario, never throws", async () => {
    vi.useFakeTimers();
    try {
      for (const q of [
        "?scan=SYNC",
        "?scan=sync2",
        "?scan=",
        "?scan=sync&scan=syncreset",
        "?scan=%00",
      ]) {
        history.replaceState(null, "", `/${q}`);
        const { createMockScanBackend } = await import("@/backend/scan/scan.mock");
        const backend = await createMockScanBackend();
        expect(backend, q).not.toBeNull();
        const pending = backend?.start(7);
        await vi.advanceTimersByTimeAsync(5_000);
        const started = await pending;
        expect(started?.kind, q).toBe("scan");
        expect(started?.sync, q).toBeNull();
        resetMockScanSummaries();
      }
    } finally {
      vi.useRealTimers();
    }
  });

  // QA5-1 (reproduced, skipped until the mock follows the wire contract): spec 05 section 9 says a sync status has
  // `messagesTotal` null, `etaSecs` null and `messagesDone` equal to `sync.newMessages`. The mock's sync
  // scenarios send the pretend mailbox size in `messagesTotal` and `messagesDone` (240,000), so a component test
  // built on the mock cannot catch a panel that prints "X sur Y messages" for a sync.
  it("QA5-1: every sync scenario sends messagesTotal null and messagesDone equal to sync.newMessages", async () => {
    for (const scenario of [
      "sync",
      "syncchanges",
      "syncdeletions",
      "syncuptodate",
      "syncincomplete",
      "syncreset",
    ] as const) {
      resetMockScanSummaries();
      const m = await scanned(scenario);
      const rows: ScanStatus[] = [await m.backend.start(1)];
      for (let i = 0; i < 40; i += 1) rows.push(await m.advance(0.5));
      for (const r of rows) {
        expect(r.messagesTotal, scenario).toBeNull();
        expect(r.etaSecs, scenario).toBeNull();
        expect(r.messagesDone, scenario).toBe(r.sync?.newMessages);
      }
    }
  });
});
