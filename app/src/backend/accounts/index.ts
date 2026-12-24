// The accounts seam (spec docs/specs/03-auth-imap.md section 10.2): what the UI can ask about Gmail accounts.
// Desktop only. `Backend` (spec 02 section 4) is deliberately not extended: the wasm and mock backends would need
// stubs, and the golden contract would change, for an action the browser can never do. A separate object that is
// `null` in browser mode makes "desktop only" a state of the UI, not an error path.
//
// Module contract (each module exports one async factory):
//   ./accounts.tauri.ts  createTauriAccountsBackend(invokeFn?): Promise<AccountsBackend>
//   ./accounts.mock.ts   createMockAccountsBackend(options?): Promise<AccountsBackend | null>
//
// Nothing here ever carries a token, an authorization URL, a client secret or a path: the webview only sees an
// account id (spec 03 invariant I9). The one value that crosses from the page is an app password, once, in
// `loginAppPassword` (spec 09 I70).
import type { ConnectedAccount, FolderList, LoginStatus, LogoutResult } from "@/backend/types";

/** What the UI can do with accounts. Every method rejects with a `BackendFailure`. */
export interface AccountsBackend {
  /** The accounts known to the store and whether their credentials are present. Local only, no network. */
  list(): Promise<ConnectedAccount[]>;
  /** Starts the one login: validates `email`, opens the system browser, returns at `waitingForBrowser`. */
  loginStart(email: string): Promise<LoginStatus>;
  /** A snapshot of the one login (`idle` when none). The UI polls it. */
  loginStatus(): Promise<LoginStatus>;
  /**
   * Starts the login with an app password: the text goes over the bridge once, as typed, and is neither kept nor
   * logged. Returns at `checkingMailbox`; the UI then polls `loginStatus`. A local refusal is `appPasswordFormat`.
   */
  loginAppPassword(email: string, password: string): Promise<LoginStatus>;
  /** Opens Google's app-passwords page in the system browser. Rust owns the address; the page names none. */
  openAppPasswordPage(): Promise<void>;
  /** Cancels the running login and returns its new state. */
  loginCancel(): Promise<LoginStatus>;
  /** Connects to IMAP, lists the folders, disconnects. */
  folders(accountId: number): Promise<FolderList>;
  /** Revokes the access and deletes the local credentials (the UI asks for confirmation first). */
  logout(accountId: number): Promise<LogoutResult>;
}

/**
 * The accounts backend of this build, or `null` when accounts are unavailable (browser mode). By the build
 * constant `__BACKEND__`: `tauri` gives the Tauri commands, `mock` the deterministic fake (which may also answer
 * `null`, `?accounts=desktoponly`), `wasm` always `null`. The branches are dynamic imports so that the wasm build
 * contains no Tauri code.
 */
export async function createAccountsBackend(): Promise<AccountsBackend | null> {
  switch (__BACKEND__) {
    case "tauri":
      return (await import("./accounts.tauri")).createTauriAccountsBackend();
    case "mock":
      return (await import("./accounts.mock")).createMockAccountsBackend();
    case "wasm":
      return null;
  }
}
