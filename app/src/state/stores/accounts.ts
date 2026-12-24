// The accounts store (spec docs/specs/03-auth-imap.md section 10.2): the connected accounts, the one login being
// polled, and which dialog is open. `backend` is `null` in browser mode (accounts are desktop only): every action
// then does nothing but report `desktopOnly`, and the UI never offers one.
//
// Polling, not events (spec 10.1): once a login starts, `account_login_status` is asked every `POLL_INTERVAL_MS`
// until a terminal phase or until the dialog closes. Polls never overlap (each one schedules the next when it
// answers) and a stale answer (after a cancel, a close or a new login) is dropped by an epoch counter.
// A failure of any call is turned into a `BackendError` by `toBackendError`; the UI shows the `error.<code>` text,
// never the English `message`. Nothing here ever holds a token, an authorization URL or a path.
import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { AccountsBackend } from "@/backend/accounts";
import { BackendFailure, toBackendError } from "@/backend/backend";
import type {
  AccountMethod,
  BackendError,
  ConnectedAccount,
  FolderList,
  LoginPhase,
  LoginStatus,
  LogoutResult,
} from "@/backend/types";
import { toastStore } from "./toasts";

/** Milliseconds between two `account_login_status` calls (spec 10.1). */
export const POLL_INTERVAL_MS = 500;

/** Which dialog is open. `progress` also shows the end states (added, failed, cancelled) of the login. */
export type DialogState = "closed" | "form" | "progress" | "folders";

/** The tab of the add-account form: the app-password way (first) or the Google consent flow. */
export type FormTab = "appPassword" | "google";

/** The folder list of one account, being loaded or loaded ("Voir les dossiers"). */
export interface FoldersView {
  account: ConnectedAccount;
  status: "loading" | "ready" | "error";
  list: FolderList | null;
  error: BackendError | null;
}

/** The disconnect confirmation of one account and what happened after the user said yes. */
export interface DisconnectState {
  account: ConnectedAccount;
  step: "confirm" | "working" | "done" | "failed";
  result: LogoutResult | null;
  error: BackendError | null;
}

export interface AccountsState {
  /** The desktop accounts backend, or `null` in browser mode. */
  backend: AccountsBackend | null;
  connected: ConnectedAccount[];
  login: LoginStatus;
  dialog: DialogState;
  /** The address typed, or prefilled by "Se reconnecter"; Retry starts the login again with it. */
  email: string;
  /** The field error of the form (`invalidEmail`, `appPasswordFormat`). */
  formError: BackendError | null;
  /** Which way the form offers: the app password first, Google one click away. */
  tab: FormTab;
  /** How the login in progress signs in (Retry goes back to the form for an app password: it is never kept). */
  loginMethod: AccountMethod;
  foldersView: FoldersView | null;
  disconnect: DisconnectState | null;

  /** Sets the backend once at boot (`null` = desktop only). */
  attach(backend: AccountsBackend | null): void;
  /** Reads the connected accounts (local only). A failure is a toast. */
  refresh(): Promise<void>;
  /** Opens the add-account form, optionally prefilled (reconnect) and on a given tab (default: app password). */
  openForm(email?: string, tab?: FormTab): void;
  /** Switches the tab of the form; the address typed is kept. */
  setTab(tab: FormTab): void;
  /**
   * Starts the login with an app password. The text is handed to the backend once and kept nowhere (the store has
   * no field for it); the page clears its input before this returns.
   */
  startAppPasswordLogin(email: string, password: string): Promise<void>;
  /** Opens Google's app-passwords page in the system browser (Rust owns the address). A failure is a toast. */
  openAppPasswordPage(): Promise<void>;
  /** Starts the login: the dialog goes to `progress`, then polls. */
  startLogin(email: string): Promise<void>;
  /** Starts the login again with the last address (the Retry button). */
  retryLogin(): Promise<void>;
  /** Cancels the running login; the dialog stays open on the "cancelled" state. */
  cancelLogin(): Promise<void>;
  /** Closes the dialog. While a login runs this cancels it. */
  closeDialog(): void;
  /** Opens the folder list of a connected account. */
  showFolders(accountId: number): Promise<void>;
  /** Revokes the access and deletes the local credentials, then refreshes. The UI asks first. */
  logout(accountId: number): Promise<LogoutResult>;
  askDisconnect(account: ConnectedAccount): void;
  confirmDisconnect(): Promise<void>;
  dismissDisconnect(): void;
}

/** The state of no login. */
export const IDLE_LOGIN: LoginStatus = {
  phase: "idle",
  elapsedSecs: 0,
  timeoutSecs: 0,
  account: null,
  folders: null,
  error: null,
  replaced: null,
};

const RUNNING: readonly LoginPhase[] = [
  "starting",
  "waitingForBrowser",
  "exchangingCode",
  "checkingMailbox",
];

/** `true` while the login still needs the user or the network (it can be cancelled). */
export function isRunningPhase(phase: LoginPhase): boolean {
  return RUNNING.includes(phase);
}

function desktopOnly(): BackendError {
  return { code: "desktopOnly", message: "accounts are desktop only", details: null };
}

function failedLogin(error: BackendError | null): LoginStatus {
  return { ...IDLE_LOGIN, phase: "failed", error };
}

export function createAccountsStore(): StoreApi<AccountsState> {
  let timer: ReturnType<typeof setTimeout> | null = null;
  /** Bumped by everything that invalidates the polls and answers in flight. */
  let epoch = 0;
  let foldersToken = 0;
  /** The `loginStart` call in flight: a cancel waits for it, or it would reach the engine first. */
  let pendingStart: Promise<unknown> | null = null;

  return createStore<AccountsState>()((set, get) => {
    const stopPolling = (): number => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      epoch += 1;
      return epoch;
    };

    const schedule = (backend: AccountsBackend, mine: number): void => {
      timer = setTimeout(() => void poll(backend, mine), POLL_INTERVAL_MS);
    };

    /** Takes a status from the engine: shows it, then polls on while it is running. */
    const apply = (backend: AccountsBackend, mine: number, raw: LoginStatus): void => {
      // `idle` after a login was started means the engine lost it: an ended login, not a running one.
      const status = raw.phase === "idle" ? failedLogin(null) : raw;
      set({ login: status });
      if (isRunningPhase(status.phase)) {
        schedule(backend, mine);
        return;
      }
      if (status.phase === "done") void get().refresh();
    };

    const poll = async (backend: AccountsBackend, mine: number): Promise<void> => {
      timer = null;
      let status: LoginStatus;
      try {
        status = await backend.loginStatus();
      } catch (e) {
        if (mine === epoch) set({ login: failedLogin(toBackendError(e)) });
        return;
      }
      if (mine === epoch) apply(backend, mine, status);
    };

    const toast = (error: BackendError): void => toastStore.getState().push(error);

    /** Starts a login of either way: the dialog goes to `progress`, then polls (shared by both starters). */
    const begin = async (
      email: string,
      method: AccountMethod,
      start: (backend: AccountsBackend) => Promise<LoginStatus>,
    ): Promise<void> => {
      const { backend } = get();
      if (backend === null) {
        toast(desktopOnly());
        return;
      }
      const mine = stopPolling();
      set({
        email,
        formError: null,
        dialog: "progress",
        loginMethod: method,
        login: { ...IDLE_LOGIN, phase: "starting" },
      });
      const started = start(backend);
      pendingStart = started;
      let status: LoginStatus;
      try {
        status = await started;
      } catch (e) {
        if (mine !== epoch) return;
        const error = toBackendError(e);
        if (error.code === "invalidEmail" || error.code === "appPasswordFormat") {
          set({ dialog: "form", formError: error, login: IDLE_LOGIN });
        } else if (error.code === "authBusy") {
          // Another login is running: show it, not an error.
          void poll(backend, mine);
        } else {
          set({ login: failedLogin(error) });
        }
        return;
      } finally {
        if (pendingStart === started) pendingStart = null;
      }
      if (mine === epoch) apply(backend, mine, status);
    };

    return {
      backend: null,
      connected: [],
      login: IDLE_LOGIN,
      dialog: "closed",
      email: "",
      formError: null,
      tab: "appPassword",
      loginMethod: "oauth",
      foldersView: null,
      disconnect: null,

      attach: (backend) => set({ backend }),

      refresh: async () => {
        const { backend } = get();
        if (backend === null) return;
        try {
          set({ connected: await backend.list() });
        } catch (e) {
          toast(toBackendError(e));
        }
      },

      openForm: (email = "", tab = "appPassword") => {
        stopPolling();
        set({
          dialog: "form",
          email,
          tab,
          formError: null,
          login: IDLE_LOGIN,
          foldersView: null,
        });
      },

      setTab: (tab) => set({ tab, formError: null }),

      openAppPasswordPage: async () => {
        const { backend } = get();
        if (backend === null) {
          toast(desktopOnly());
          return;
        }
        try {
          await backend.openAppPasswordPage();
        } catch (e) {
          toast(toBackendError(e));
        }
      },

      startLogin: (email) => begin(email, "oauth", (backend) => backend.loginStart(email)),

      startAppPasswordLogin: (email, password) =>
        begin(email, "appPassword", (backend) => backend.loginAppPassword(email, password)),

      retryLogin: async () => {
        const { email, loginMethod } = get();
        // An app password is never kept, so there is nothing to send again: back to the form, address filled in.
        if (loginMethod === "appPassword") get().openForm(email, "appPassword");
        else await get().startLogin(email);
      },

      cancelLogin: async () => {
        const { backend, login } = get();
        if (backend === null || !isRunningPhase(login.phase)) return;
        const mine = stopPolling();
        try {
          await pendingStart;
        } catch {
          // The failure of the start is shown by `startLogin`; the cancel below tells the engine to stop anyway.
        }
        try {
          const status = await backend.loginCancel();
          // A cancel that finds no login (the start failed first) is still a cancelled dialog.
          const shown: LoginStatus =
            status.phase === "idle" ? { ...IDLE_LOGIN, phase: "cancelled" } : status;
          if (mine === epoch) apply(backend, mine, shown);
        } catch (e) {
          if (mine === epoch) set({ login: failedLogin(toBackendError(e)) });
        }
      },

      closeDialog: () => {
        const { backend, login, dialog } = get();
        const cancelling = backend !== null && dialog === "progress" && isRunningPhase(login.phase);
        stopPolling();
        foldersToken += 1;
        set({ dialog: "closed", formError: null, foldersView: null });
        if (!cancelling) return;
        void (async () => {
          try {
            await pendingStart;
          } catch {
            // Reported by `startLogin`; keep going so the engine is told to stop.
          }
          try {
            await backend.loginCancel();
          } catch (e) {
            toast(toBackendError(e));
          }
          void get().refresh();
        })();
      },

      showFolders: async (accountId) => {
        const { backend, connected } = get();
        const account = connected.find((a) => a.id === accountId);
        if (backend === null || account === undefined) return;
        foldersToken += 1;
        const mine = foldersToken;
        set({
          dialog: "folders",
          foldersView: { account, status: "loading", list: null, error: null },
        });
        try {
          const list = await backend.folders(accountId);
          if (mine === foldersToken) {
            set({ foldersView: { account, status: "ready", list, error: null } });
          }
        } catch (e) {
          if (mine === foldersToken) {
            set({
              foldersView: { account, status: "error", list: null, error: toBackendError(e) },
            });
          }
        }
      },

      logout: async (accountId) => {
        const { backend } = get();
        if (backend === null) throw new BackendFailure(desktopOnly());
        const result = await backend.logout(accountId);
        await get().refresh();
        return result;
      },

      askDisconnect: (account) =>
        set({ disconnect: { account, step: "confirm", result: null, error: null } }),

      confirmDisconnect: async () => {
        const current = get().disconnect;
        if (current === null || current.step !== "confirm") return;
        const { account } = current;
        set({ disconnect: { ...current, step: "working" } });
        // The dialog may be dismissed while the call runs: the call still completes, but must not reopen it.
        const stillShown = (): boolean => get().disconnect?.account.id === account.id;
        try {
          const result = await get().logout(account.id);
          if (stillShown()) set({ disconnect: { account, step: "done", result, error: null } });
        } catch (e) {
          if (stillShown()) {
            set({
              disconnect: { account, step: "failed", result: null, error: toBackendError(e) },
            });
          }
        }
      },

      dismissDisconnect: () => set({ disconnect: null }),
    };
  });
}

export const accountsStore = createAccountsStore();

/** The sign-in method of a connected account, `null` when the id is unknown (read live, for error texts). */
export function useAccountMethod(accountId: number | null): AccountMethod | null {
  return useAccounts((s) => s.connected.find((a) => a.id === accountId)?.method ?? null);
}

export function useAccounts<T>(selector: (s: AccountsState) => T): T {
  return useStore(accountsStore, selector);
}
