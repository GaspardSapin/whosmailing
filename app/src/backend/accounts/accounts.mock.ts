// Mock accounts backend for `vite --mode mock` and the component tests (spec docs/specs/03-auth-imap.md section
// 10.2). A deterministic fake of the six account commands: no network, no browser, no keyring. The login is a
// timeline computed from a clock (`now`), so a test with a fake clock sees every phase and the dev server shows
// them in real time. It follows the wire contract of section 8.1; it is NOT the reference of the contract.
// Deliberate non-ASCII and hostile test data (French folder names, an HTML-looking and a right-to-left label)
// lives here.
//
// Development switches, from the URL (`?accounts=`): `slow` (the consent takes 20 s, each later phase 4 s),
// `denied` (the consent is refused: `authDenied`), `timeout` (the browser never answers: `authTimedOut` after
// 6 s), `failed` (`authFailed` after the consent), `keyring` (`keyringUnavailable` after the consent),
// `revokedcard` (a card whose credentials are missing), `nofolderall` (a folder list without "All Mail"),
// `apppasswordbad` (the engine refuses every app password as malformed: `appPasswordFormat`),
// `apppasswordrejected` (Gmail refuses it during the check: `appPasswordRejected`, once), `rejectedcard` (a card
// of an app-password account whose stored password was refused), `switchnote` (an account connected with Google
// and one with an app password are already there: signing in the other way replaces the method and the finished
// login says what was replaced), `switchrevokefail` (same, but Google cannot be reached to revoke the old access), and without a switch the
// app-password login succeeds. The mock accepts only what the engine accepts (16 letters `a` to `z` once white space and invisible characters are removed) and never keeps the text it was given.
// `firstrun` (no OAuth client: the sign-in is refused with `authNotConfigured` and the dialog shows the numbered help,
// spec 08 section 7), `desktoponly` (no accounts backend at all: the state of the browser build). The `scan` summary of each account
// comes from the mock scan backend (`@/backend/scan/scan.mock`), which remembers the scans it ran.
import { BackendFailure } from "@/backend/backend";
import type {
  BackendError,
  ConnectedAccount,
  AccountMethod,
  FolderList,
  FolderView,
  LoginPhase,
  LoginStatus,
  LogoutResult,
  ReplacedAccess,
  SpecialUse,
} from "@/backend/types";
import {
  MOCK_TRASH_ACCOUNT_ID,
  MOCK_TRASH_EMAIL,
  trashScenarioFromUrl,
  trashWantsAccountData,
} from "@/backend/trash/mockSwitch";
import { mockScanSummary } from "@/backend/scan/scan.mock";
import type { AccountsBackend } from "./index";

/** A scenario of the mock, from `?accounts=`. */
export type MockAccountsScenario =
  | "normal"
  | "slow"
  | "denied"
  | "timeout"
  | "failed"
  | "keyring"
  | "revokedcard"
  | "nofolderall"
  | "firstrun"
  | "apppasswordbad"
  | "apppasswordrejected"
  | "rejectedcard"
  | "switchnote"
  | "switchrevokefail";

export interface MockAccountsOptions {
  /** Latency added to every call (default 40 ms; tests pass 0). */
  latencyMs?: number;
  /** The clock, in milliseconds (default `Date.now`; tests pass a fake). */
  now?: () => number;
  /** Which scenario to play (default `normal`). */
  scenario?: MockAccountsScenario;
  /** Make `logout` report that Google could not be reached (`revoked: false`). */
  revokeFails?: boolean;
  /** Start with the connected account of the Trash move scenarios (the mock Trash move seeds its complete scan). */
  trashAccount?: boolean;
}

const DEFAULT_LATENCY_MS = 40;
/** The wait for the browser the real engine allows (spec 03 section 5: 300 s by default). */
const LOGIN_TIMEOUT_SECS = 300;
/** The short timeout of the `timeout` scenario, so the state can be seen without waiting five minutes. */
const SHORT_TIMEOUT_SECS = 6;
/** Seconds before the simulated consent, and the length of each later phase, by scenario family. */
const NORMAL_CONSENT_MS = 3_000;
const NORMAL_PHASE_MS = 800;
const SLOW_CONSENT_MS = 20_000;
const SLOW_PHASE_MS = 4_000;
const MS_PER_SEC = 1_000;
/** Same bound as `AccountEmail` in the Rust engine: an address is at most 320 bytes. */
const MAX_EMAIL_CHARS = 320;
const EMAIL_SHAPE = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;
/** What the engine accepts as an app password once white space and invisible characters are removed (spec 09 D2, same set as the engine). */
const APP_PASSWORD_SHAPE = /^[a-z]{16}$/;
const APP_PASSWORD_IGNORED =
  /[\t-\r \u0085\u00a0\u00ad\u1680\u2000-\u200f\u2028-\u202f\u205f\u2060\u2066-\u2069\u3000\ufeff]/g;
/** The address of the account the `switchnote` scenario starts with (connected with Google). */
export const MOCK_SWITCH_EMAIL = "switch@gmail.com";
/** The address of the account the `switchnote` scenario also starts with (connected with an app password). */
export const MOCK_SWITCH_PASSWORD_EMAIL = "pwswitch@gmail.com";
/** The address of the `rejectedcard` account of an app-password method. */
export const MOCK_REJECTED_EMAIL = "rejected@gmail.com";

const SCENARIOS: readonly MockAccountsScenario[] = [
  "normal",
  "slow",
  "denied",
  "timeout",
  "failed",
  "keyring",
  "revokedcard",
  "nofolderall",
  "firstrun",
  "apppasswordbad",
  "apppasswordrejected",
  "rejectedcard",
  "switchnote",
  "switchrevokefail",
];

/** The scenario named by `?accounts=`; unknown or absent gives `normal`. `desktoponly` is handled by the factory. */
function scenarioFromUrl(): MockAccountsScenario {
  if (typeof location === "undefined") return "normal";
  const name = new URLSearchParams(location.search).get("accounts");
  return SCENARIOS.find((s) => s === name) ?? "normal";
}

function desktopOnlyFromUrl(): boolean {
  return (
    typeof location !== "undefined" &&
    new URLSearchParams(location.search).get("accounts") === "desktoponly"
  );
}

function fail(code: string, details: BackendError["details"] = null): BackendFailure {
  return new BackendFailure({ code, message: `mock ${code}`, details });
}

const IDLE: LoginStatus = {
  phase: "idle",
  elapsedSecs: 0,
  timeoutSecs: LOGIN_TIMEOUT_SECS,
  account: null,
  folders: null,
  error: null,
  replaced: null,
};

// ---- Folders ------------------------------------------------------------------------------------------

function folder(name: string, over: Partial<FolderView> & { wireName?: string } = {}): FolderView {
  return {
    name,
    wireName: over.wireName ?? name,
    delimiter: "/",
    specialUse: null,
    isInbox: false,
    selectable: true,
    ...over,
  };
}

const ROLE_FOLDERS: readonly FolderView[] = [
  folder("[Gmail]/Tous les messages", { specialUse: "all" }),
  folder("[Gmail]/Messages envoy\u00e9s", {
    specialUse: "sent",
    wireName: "[Gmail]/Messages envoy&AOk-s",
  }),
  folder("[Gmail]/Corbeille", { specialUse: "trash" }),
  folder("[Gmail]/Spam", { specialUse: "junk" }),
  folder("[Gmail]/Brouillons", { specialUse: "drafts" }),
  folder("[Gmail]/Important", { specialUse: "important" }),
  folder("[Gmail]/Suivis", { specialUse: "flagged" }),
];

const LABEL_FOLDERS: readonly FolderView[] = [
  folder("Work/Projects"),
  folder("Factures/2026"),
  folder("<img src=x onerror=alert(1)>"),
  folder("\u05d0\u05d1\u05d2/\u05e8\u05d9\u05e7\u05d5\u05d3"),
];

/** The folders of the mock account; `nofolderall` hides "All Mail" as Gmail's IMAP settings can. */
function mockFolders(scenario: MockAccountsScenario): FolderList {
  const hideAll = scenario === "nofolderall";
  const missing: SpecialUse[] = hideAll ? ["all"] : [];
  return {
    folders: [
      folder("INBOX", { isInbox: true }),
      folder("[Gmail]", { selectable: false }),
      ...ROLE_FOLDERS.filter((f) => !(hideAll && f.specialUse === "all")),
      ...LABEL_FOLDERS,
    ],
    missingSpecialUse: missing,
    dropped: 0,
    capabilities: ["AUTH=XOAUTH2", "CONDSTORE", "IMAP4REV1", "MOVE", "SPECIAL-USE", "X-GM-EXT-1"],
  };
}

// ---- The login timeline -------------------------------------------------------------------------------

interface Login {
  readonly email: string;
  readonly method: AccountMethod;
  readonly startedAt: number;
  /** Set once the login is over; later polls return it unchanged. */
  terminal: LoginStatus | null;
}

interface Timeline {
  readonly timeoutSecs: number;
  readonly consentMs: number;
  readonly phaseMs: number;
}

function timelineOf(scenario: MockAccountsScenario): Timeline {
  const slow = scenario === "slow";
  return {
    timeoutSecs: scenario === "timeout" ? SHORT_TIMEOUT_SECS : LOGIN_TIMEOUT_SECS,
    consentMs: slow ? SLOW_CONSENT_MS : NORMAL_CONSENT_MS,
    phaseMs: slow ? SLOW_PHASE_MS : NORMAL_PHASE_MS,
  };
}

/** The mock accounts backend. `options` are for tests; the dev server reads `?accounts=` from the URL. */
function buildMock(options: MockAccountsOptions): AccountsBackend {
  const latency = options.latencyMs ?? DEFAULT_LATENCY_MS;
  const now = options.now ?? Date.now;
  const scenario = options.scenario ?? "normal";
  const timeline = timelineOf(scenario);

  let nextId = 1;
  const accounts: ConnectedAccount[] = [];
  if (scenario === "revokedcard") {
    accounts.push({
      id: nextId++,
      email: "revoked@gmail.com",
      method: "oauth",
      credentials: "missing",
      scan: null,
    });
  }
  if (scenario === "rejectedcard") {
    accounts.push({
      id: nextId++,
      email: MOCK_REJECTED_EMAIL,
      method: "appPassword",
      credentials: "rejected",
      scan: null,
    });
  }
  if (scenario === "switchnote" || scenario === "switchrevokefail") {
    accounts.push({
      id: nextId++,
      email: MOCK_SWITCH_EMAIL,
      method: "oauth",
      credentials: "present",
      scan: null,
    });
    accounts.push({
      id: nextId++,
      email: MOCK_SWITCH_PASSWORD_EMAIL,
      method: "appPassword",
      credentials: "present",
      scan: null,
    });
  }
  if (options.trashAccount === true) {
    accounts.push({
      id: MOCK_TRASH_ACCOUNT_ID,
      email: MOCK_TRASH_EMAIL,
      method: "oauth",
      credentials: "present",
      scan: null,
    });
    nextId = Math.max(nextId, MOCK_TRASH_ACCOUNT_ID + 1);
  }
  let login: Login | null = null;

  const wait = (): Promise<void> =>
    latency > 0 ? new Promise((resolve) => setTimeout(resolve, latency)) : Promise.resolve();

  const status = (
    phase: LoginPhase,
    elapsedMs: number,
    extra: Partial<LoginStatus> = {},
  ): LoginStatus => ({
    phase,
    elapsedSecs: Math.floor(elapsedMs / MS_PER_SEC),
    timeoutSecs: timeline.timeoutSecs,
    account: null,
    folders: null,
    error: null,
    replaced: null,
    ...extra,
  });

  const failed = (
    elapsedMs: number,
    code: string,
    details: BackendError["details"] = null,
  ): LoginStatus =>
    status("failed", elapsedMs, { error: { code, message: `mock ${code}`, details } });

  /** Adds or updates the account; `replaced` is set when it changed method (the old access is gone from here). */
  const upsert = (
    email: string,
    method: AccountMethod,
  ): { account: ConnectedAccount; replaced: ReplacedAccess | null } => {
    const existing = accounts.find((a) => a.email === email);
    if (existing) {
      const old = existing.method;
      existing.credentials = "present";
      existing.method = method;
      const replaced: ReplacedAccess | null =
        old === method
          ? null
          : {
              method: old,
              removedHere: true,
              revokedAtGoogle:
                old === "oauth" && scenario !== "switchrevokefail" && options.revokeFails !== true,
            };
      return { account: existing, replaced };
    }
    const created: ConnectedAccount = {
      id: nextId++,
      email,
      method,
      credentials: "present",
      scan: null,
    };
    accounts.push(created);
    return { account: created, replaced: null };
  };

  /** A finished login status; `replaced` is set only after a switch of method. */
  const done = (
    elapsedMs: number,
    account: ConnectedAccount,
    replaced: ReplacedAccess | null,
  ): LoginStatus => {
    return status("done", elapsedMs, {
      account: { ...account },
      folders: mockFolders(scenario),
      replaced,
    });
  };

  /** The state of the login now, from the timeline. A terminal state is stored and its side effect done once. */
  const advance = (): LoginStatus => {
    if (login === null) return IDLE;
    if (login.terminal !== null) return login.terminal;
    const elapsed = now() - login.startedAt;
    const { consentMs, phaseMs } = timeline;
    const end = (s: LoginStatus): LoginStatus => {
      if (login) login.terminal = s;
      return s;
    };
    if (login.method === "appPassword") {
      // No browser step: the check of the mailbox starts at once and ends after one phase (spec 09 section 8.4).
      if (elapsed < phaseMs) return status("checkingMailbox", elapsed);
      if (scenario === "apppasswordrejected") return end(failed(phaseMs, "appPasswordRejected"));
      if (scenario === "keyring") return end(failed(phaseMs, "keyringUnavailable"));
      const { account, replaced } = upsert(login.email, "appPassword");
      return end(done(phaseMs, account, replaced));
    }
    if (scenario === "timeout") {
      return elapsed >= timeline.timeoutSecs * MS_PER_SEC
        ? end(
            failed(timeline.timeoutSecs * MS_PER_SEC, "authTimedOut", {
              secs: timeline.timeoutSecs,
            }),
          )
        : status("waitingForBrowser", elapsed);
    }
    if (elapsed < consentMs) return status("waitingForBrowser", elapsed);
    if (scenario === "denied") return end(failed(consentMs, "authDenied"));
    if (elapsed < consentMs + phaseMs) return status("exchangingCode", elapsed);
    if (scenario === "failed") return end(failed(consentMs + phaseMs, "authFailed"));
    if (scenario === "keyring") return end(failed(consentMs + phaseMs, "keyringUnavailable"));
    if (elapsed < consentMs + 2 * phaseMs) return status("checkingMailbox", elapsed);
    const { account, replaced } = upsert(login.email, "oauth");
    return end(done(consentMs + 2 * phaseMs, account, replaced));
  };

  return {
    async list(): Promise<ConnectedAccount[]> {
      await wait();
      advance();
      return accounts.map((a) => ({ ...a, scan: mockScanSummary(a.id) }));
    },
    async loginStart(email: string): Promise<LoginStatus> {
      await wait();
      const current = advance();
      const running = login !== null && login.terminal === null && current.phase !== "idle";
      if (running) throw fail("authBusy");
      if (scenario === "firstrun") throw fail("authNotConfigured");
      const address = email.trim().toLowerCase();
      if (
        address.length === 0 ||
        [...address].length > MAX_EMAIL_CHARS ||
        !EMAIL_SHAPE.test(address)
      ) {
        throw fail("invalidEmail");
      }
      login = { email: address, method: "oauth", startedAt: now(), terminal: null };
      return status("waitingForBrowser", 0);
    },
    async loginAppPassword(email: string, password: string): Promise<LoginStatus> {
      await wait();
      const current = advance();
      const running = login !== null && login.terminal === null && current.phase !== "idle";
      if (running) throw fail("authBusy");
      const address = email.trim().toLowerCase();
      if (
        address.length === 0 ||
        [...address].length > MAX_EMAIL_CHARS ||
        !EMAIL_SHAPE.test(address)
      ) {
        throw fail("invalidEmail");
      }
      // The engine judges the format before anything else; the mock does the same and keeps nothing of the text.
      if (
        scenario === "apppasswordbad" ||
        !APP_PASSWORD_SHAPE.test(password.replace(APP_PASSWORD_IGNORED, ""))
      ) {
        throw fail("appPasswordFormat");
      }
      login = { email: address, method: "appPassword", startedAt: now(), terminal: null };
      return status("checkingMailbox", 0);
    },
    async openAppPasswordPage(): Promise<void> {
      await wait();
    },
    async loginStatus(): Promise<LoginStatus> {
      await wait();
      return advance();
    },
    async loginCancel(): Promise<LoginStatus> {
      await wait();
      const current = advance();
      if (login === null || login.terminal !== null) return current;
      const cancelled = status("cancelled", now() - login.startedAt, {
        error: { code: "authCancelled", message: "mock authCancelled", details: null },
      });
      login.terminal = cancelled;
      return cancelled;
    },
    async folders(accountId: number): Promise<FolderList> {
      await wait();
      const account = accounts.find((a) => a.id === accountId);
      if (!account) throw fail("accountNotFound");
      if (account.credentials === "missing") throw fail("authRevoked");
      if (account.credentials === "rejected") throw fail("appPasswordRejected");
      return mockFolders(scenario);
    },
    async logout(accountId: number): Promise<LogoutResult> {
      await wait();
      const index = accounts.findIndex((a) => a.id === accountId);
      if (index < 0) throw fail("accountNotFound");
      const [removed] = accounts.splice(index, 1);
      const method = removed?.method ?? "oauth";
      return {
        revoked: method === "oauth" && options.revokeFails !== true,
        credentialsDeleted: true,
        method,
      };
    },
  };
}

/**
 * The mock accounts backend, or `null` for `?accounts=desktoponly` (the browser-build state). `options` are for
 * tests (they skip the URL); the dev server reads `?accounts=` from the URL.
 */
export async function createMockAccountsBackend(
  options?: MockAccountsOptions,
): Promise<AccountsBackend | null> {
  if (options === undefined && desktopOnlyFromUrl()) return null;
  return buildMock(
    options ?? {
      scenario: scenarioFromUrl(),
      trashAccount: trashWantsAccountData(trashScenarioFromUrl()),
    },
  );
}
