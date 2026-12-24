// Unit tests of the Tauri accounts transport: command names, argument keys, error mapping (spec 03 section 10.1).
import { describe, expect, it, vi } from "vitest";
import { BackendFailure } from "@/backend/backend";
import { ACCOUNT_COMMANDS, createTauriAccountsBackend, type InvokeFn } from "./accounts.tauri";

async function failureOf(p: Promise<unknown>): Promise<BackendFailure> {
  try {
    await p;
  } catch (e) {
    expect(e).toBeInstanceOf(BackendFailure);
    return e as BackendFailure;
  }
  throw new Error("expected a rejection");
}

describe("createTauriAccountsBackend", () => {
  it("calls the eight commands with the argument keys of the specs", async () => {
    const invoke = vi.fn<InvokeFn>().mockResolvedValue({});
    const backend = await createTauriAccountsBackend(invoke);
    await backend.list();
    await backend.loginStart("me@gmail.com");
    await backend.loginStatus();
    await backend.loginCancel();
    await backend.folders(7);
    await backend.logout(7);
    await backend.loginAppPassword("me@gmail.com", "abcdefghijklmnop");
    await backend.openAppPasswordPage();
    expect(invoke.mock.calls).toEqual([
      ["account_list", undefined],
      ["account_login_start", { request: { email: "me@gmail.com" } }],
      ["account_login_status", undefined],
      ["account_login_cancel", undefined],
      ["account_folders", { accountId: 7 }],
      ["account_logout", { accountId: 7 }],
      ["account_login_app_password", { email: "me@gmail.com", password: "abcdefghijklmnop" }],
      ["account_open_app_password_page", undefined],
    ]);
  });

  it("names the eight commands of the capability manifest", () => {
    expect(Object.values(ACCOUNT_COMMANDS).sort()).toEqual([
      "account_folders",
      "account_list",
      "account_login_app_password",
      "account_login_cancel",
      "account_login_start",
      "account_login_status",
      "account_logout",
      "account_open_app_password_page",
    ]);
  });

  it("returns what the command resolves with, untouched", async () => {
    const status = { phase: "idle" };
    const backend = await createTauriAccountsBackend(vi.fn<InvokeFn>().mockResolvedValue(status));
    await expect(backend.loginStatus()).resolves.toBe(status);
  });

  it("maps a serialized BackendError rejection to BackendFailure, details kept", async () => {
    const wire = { code: "authTimedOut", message: "no redirect", details: { secs: 300 } };
    const backend = await createTauriAccountsBackend(vi.fn<InvokeFn>().mockRejectedValue(wire));
    const failure = await failureOf(backend.loginStart("me@gmail.com"));
    expect(failure.error).toEqual(wire);
  });

  it("maps a bare string rejection (command refused by Tauri) to internal", async () => {
    const backend = await createTauriAccountsBackend(
      vi.fn<InvokeFn>().mockRejectedValue("account_list not allowed"),
    );
    const failure = await failureOf(backend.list());
    expect(failure.error.code).toBe("internal");
  });
});
