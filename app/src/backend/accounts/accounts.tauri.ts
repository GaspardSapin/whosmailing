// Desktop accounts backend: the eight Tauri commands of `app/src-tauri` (spec docs/specs/03-auth-imap.md section 10.1,
// and spec 09 section 11 for the last two).
//
//   account_list  account_login_start { request }  account_login_status  account_login_cancel
//   account_folders { accountId }  account_logout { accountId }
//   account_login_app_password { email, password }  account_open_app_password_page (no argument)
//
// The argument keys are the camelCase names Tauri derives from the Rust parameters (`request`, `accountId`). A
// failing command rejects with the serialized `BackendError` (`{ code, message, details }`); a bare string
// rejection (Tauri refused the arguments, or the command is not allowed by the capability) becomes `internal`.
// Every rejection is rethrown as a `BackendFailure`. The webview never sends a path and never receives a token or
// an authorization URL: the system browser is opened from Rust.
import { BackendFailure, toBackendError } from "@/backend/backend";
import type {
  ConnectedAccount,
  FolderList,
  LoginRequest,
  LoginStatus,
  LogoutResult,
} from "@/backend/types";
import type { AccountsBackend } from "./index";

/** The shape of `invoke` from `@tauri-apps/api/core` that this module needs (injectable for tests). */
export type InvokeFn = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

/** The command names, in one place so a test can compare them with the Rust manifest. */
export const ACCOUNT_COMMANDS = {
  list: "account_list",
  loginStart: "account_login_start",
  loginStatus: "account_login_status",
  loginCancel: "account_login_cancel",
  folders: "account_folders",
  logout: "account_logout",
  loginAppPassword: "account_login_app_password",
  openAppPasswordPage: "account_open_app_password_page",
} as const;

class TauriAccountsBackend implements AccountsBackend {
  constructor(private readonly invokeFn: InvokeFn) {}

  list(): Promise<ConnectedAccount[]> {
    return this.call<ConnectedAccount[]>(ACCOUNT_COMMANDS.list);
  }

  loginStart(email: string): Promise<LoginStatus> {
    const request: LoginRequest = { email };
    return this.call<LoginStatus>(ACCOUNT_COMMANDS.loginStart, { request });
  }

  loginAppPassword(email: string, password: string): Promise<LoginStatus> {
    return this.call<LoginStatus>(ACCOUNT_COMMANDS.loginAppPassword, { email, password });
  }

  openAppPasswordPage(): Promise<void> {
    return this.call<void>(ACCOUNT_COMMANDS.openAppPasswordPage);
  }

  loginStatus(): Promise<LoginStatus> {
    return this.call<LoginStatus>(ACCOUNT_COMMANDS.loginStatus);
  }

  loginCancel(): Promise<LoginStatus> {
    return this.call<LoginStatus>(ACCOUNT_COMMANDS.loginCancel);
  }

  folders(accountId: number): Promise<FolderList> {
    return this.call<FolderList>(ACCOUNT_COMMANDS.folders, { accountId });
  }

  logout(accountId: number): Promise<LogoutResult> {
    return this.call<LogoutResult>(ACCOUNT_COMMANDS.logout, { accountId });
  }

  private async call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    try {
      return (await this.invokeFn(command, args)) as T;
    } catch (e) {
      throw new BackendFailure(toBackendError(e));
    }
  }
}

/**
 * Creates the Tauri accounts backend. `invokeFn` is for tests; by default `@tauri-apps/api/core` is imported here
 * (dynamically, so that only the `tauri` build pulls it in). A failed import is `backendUnavailable`.
 */
export async function createTauriAccountsBackend(invokeFn?: InvokeFn): Promise<AccountsBackend> {
  if (invokeFn) return new TauriAccountsBackend(invokeFn);
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return new TauriAccountsBackend((command, args) => invoke(command, args));
  } catch (e) {
    throw new BackendFailure({
      code: "backendUnavailable",
      message: e instanceof Error ? e.message : "the Tauri API is not available",
      details: null,
    });
  }
}
