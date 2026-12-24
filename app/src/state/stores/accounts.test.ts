// The accounts store: polling cadence, terminal phases, cancel and close, the failure paths (spec 03 section 14).
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import { BackendFailure } from "@/backend/backend";
import type { ConnectedAccount, LoginPhase, LoginStatus } from "@/backend/types";
import { createAccountsStore, IDLE_LOGIN, isRunningPhase, POLL_INTERVAL_MS } from "./accounts";
import { toastStore } from "./toasts";

const ACCOUNT: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

function status(phase: LoginPhase, over: Partial<LoginStatus> = {}): LoginStatus {
  return { ...IDLE_LOGIN, phase, timeoutSecs: 300, ...over };
}

function failure(code: string, details: Record<string, string | number> | null = null) {
  return new BackendFailure({ code, message: `test ${code}`, details });
}

type Fake = { [K in keyof AccountsBackend]: Mock<AccountsBackend[K]> };

function fake(): Fake {
  return {
    list: vi.fn<AccountsBackend["list"]>().mockResolvedValue([ACCOUNT]),
    loginStart: vi
      .fn<AccountsBackend["loginStart"]>()
      .mockResolvedValue(status("waitingForBrowser")),
    loginStatus: vi
      .fn<AccountsBackend["loginStatus"]>()
      .mockResolvedValue(status("waitingForBrowser", { elapsedSecs: 1 })),
    loginCancel: vi
      .fn<AccountsBackend["loginCancel"]>()
      .mockResolvedValue(status("cancelled", { error: null })),
    folders: vi.fn<AccountsBackend["folders"]>().mockResolvedValue({
      folders: [],
      missingSpecialUse: [],
      dropped: 0,
      capabilities: [],
    }),
    logout: vi
      .fn<AccountsBackend["logout"]>()
      .mockResolvedValue({ revoked: true, credentialsDeleted: true, method: "oauth" }),
    loginAppPassword: vi.fn<AccountsBackend["loginAppPassword"]>(),
    openAppPasswordPage: vi.fn<AccountsBackend["openAppPasswordPage"]>(),
  };
}

function setup(backend: Fake = fake()) {
  const store = createAccountsStore();
  store.getState().attach(backend);
  return { store, backend };
}

/** Lets pending promise callbacks run (fake timers do not flush microtasks by themselves). */
async function flush(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0);
}

beforeEach(() => {
  vi.useFakeTimers();
  toastStore.setState({ toasts: [] });
});
afterEach(() => vi.useRealTimers());

describe("isRunningPhase", () => {
  it("is true for the four phases that need the user or the network", () => {
    const running: LoginPhase[] = [
      "starting",
      "waitingForBrowser",
      "exchangingCode",
      "checkingMailbox",
    ];
    for (const p of running) expect(isRunningPhase(p), p).toBe(true);
    for (const p of ["idle", "done", "failed", "cancelled"] as const) {
      expect(isRunningPhase(p), p).toBe(false);
    }
  });
});

describe("startLogin and polling", () => {
  it("shows the progress at once, then polls every 500 ms with no overlap", async () => {
    const { store, backend } = setup();
    const started = store.getState().startLogin("me@gmail.com");
    expect(store.getState()).toMatchObject({ dialog: "progress", email: "me@gmail.com" });
    expect(store.getState().login.phase).toBe("starting");
    await started;
    expect(store.getState().login.phase).toBe("waitingForBrowser");
    expect(backend.loginStatus).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS - 1);
    expect(backend.loginStatus).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(backend.loginStatus).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 4);
    expect(backend.loginStatus).toHaveBeenCalledTimes(5);
    expect(store.getState().login.elapsedSecs).toBe(1);
  });

  it("does not poll while a poll is still in flight", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    let release: (s: LoginStatus) => void = () => {};
    backend.loginStatus.mockImplementationOnce(
      () => new Promise<LoginStatus>((resolve) => (release = resolve)),
    );
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 10);
    expect(backend.loginStatus).toHaveBeenCalledTimes(1);
    release(status("waitingForBrowser"));
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS);
    expect(backend.loginStatus).toHaveBeenCalledTimes(2);
  });

  it("stops at a terminal phase and refreshes the accounts after done", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    backend.loginStatus.mockResolvedValueOnce(status("exchangingCode"));
    backend.loginStatus.mockResolvedValueOnce(
      status("done", {
        account: ACCOUNT,
        folders: { folders: [], missingSpecialUse: [], dropped: 0, capabilities: [] },
      }),
    );
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 2);
    expect(store.getState().login.phase).toBe("done");
    expect(store.getState().connected).toEqual([ACCOUNT]);
    const calls = backend.loginStatus.mock.calls.length;
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 10);
    expect(backend.loginStatus.mock.calls.length).toBe(calls);
  });

  it.each(["failed", "cancelled"] as const)("stops at %s", async (phase) => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    backend.loginStatus.mockResolvedValueOnce(
      status(phase, { error: { code: "authDenied", message: "x", details: null } }),
    );
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS);
    expect(store.getState().login.phase).toBe(phase);
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 5);
    expect(backend.loginStatus).toHaveBeenCalledTimes(1);
  });

  it("a status call that fails ends the login with that error, never a raw message", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    backend.loginStatus.mockRejectedValueOnce(failure("internal"));
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS);
    expect(store.getState().login).toMatchObject({ phase: "failed", error: { code: "internal" } });
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 3);
    expect(backend.loginStatus).toHaveBeenCalledTimes(1);
  });

  it("an idle answer after the start means the login was lost: failed, polling stops", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    backend.loginStatus.mockResolvedValueOnce(status("idle"));
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS);
    expect(store.getState().login).toMatchObject({ phase: "failed", error: null });
  });
});

describe("startLogin failures", () => {
  it("invalidEmail goes back to the form with a field error", async () => {
    const { store, backend } = setup();
    backend.loginStart.mockRejectedValueOnce(failure("invalidEmail"));
    await store.getState().startLogin("nope");
    expect(store.getState()).toMatchObject({
      dialog: "form",
      email: "nope",
      formError: { code: "invalidEmail" },
    });
    expect(store.getState().login.phase).toBe("idle");
  });

  it.each(["authNotConfigured", "keyringUnavailable", "browserUnavailable"])(
    "%s is a failed login in the dialog",
    async (code) => {
      const { store, backend } = setup();
      backend.loginStart.mockRejectedValueOnce(failure(code));
      await store.getState().startLogin("me@gmail.com");
      expect(store.getState().dialog).toBe("progress");
      expect(store.getState().login).toMatchObject({ phase: "failed", error: { code } });
    },
  );

  it("authBusy shows the login that is already running", async () => {
    const { store, backend } = setup();
    backend.loginStart.mockRejectedValueOnce(failure("authBusy"));
    backend.loginStatus.mockResolvedValueOnce(status("exchangingCode"));
    await store.getState().startLogin("me@gmail.com");
    await flush();
    expect(store.getState().login.phase).toBe("exchangingCode");
    expect(store.getState().dialog).toBe("progress");
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS);
    expect(backend.loginStatus).toHaveBeenCalledTimes(2); // polling goes on
  });

  it("Retry starts again with the last address", async () => {
    const { store, backend } = setup();
    backend.loginStart.mockRejectedValueOnce(failure("networkUnavailable"));
    await store.getState().startLogin("me@gmail.com");
    await store.getState().retryLogin();
    expect(backend.loginStart).toHaveBeenCalledTimes(2);
    expect(backend.loginStart).toHaveBeenLastCalledWith("me@gmail.com");
    expect(store.getState().login.phase).toBe("waitingForBrowser");
  });

  it("without a backend (browser mode) it only reports desktopOnly", async () => {
    const store = createAccountsStore(); // never attached: browser mode
    await store.getState().startLogin("me@gmail.com");
    expect(store.getState().dialog).toBe("closed");
    expect(toastStore.getState().toasts.map((x) => x.code)).toEqual(["desktopOnly"]);
    await expect(store.getState().logout(1)).rejects.toMatchObject({
      error: { code: "desktopOnly" },
    });
  });
});

describe("cancel and close", () => {
  it("cancel keeps the dialog open on the cancelled state and stops the polls", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    await store.getState().cancelLogin();
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
    expect(store.getState()).toMatchObject({ dialog: "progress" });
    expect(store.getState().login.phase).toBe("cancelled");
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 5);
    expect(backend.loginStatus).not.toHaveBeenCalled();
  });

  it("cancel does nothing when no login runs", async () => {
    const { store, backend } = setup();
    await store.getState().cancelLogin();
    expect(backend.loginCancel).not.toHaveBeenCalled();
  });

  it("closing during waitingForBrowser cancels the login and closes", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    store.getState().closeDialog();
    expect(store.getState().dialog).toBe("closed");
    await flush();
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 5);
    expect(backend.loginStatus).not.toHaveBeenCalled();
  });

  it("closing a finished login or the form cancels nothing", async () => {
    const { store, backend } = setup();
    store.getState().openForm();
    store.getState().closeDialog();
    await store.getState().startLogin("me@gmail.com");
    backend.loginStatus.mockResolvedValueOnce(status("failed"));
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS);
    store.getState().closeDialog();
    await flush();
    expect(backend.loginCancel).not.toHaveBeenCalled();
  });

  it("a cancel during the start waits for the start, then reaches the engine, and the start result is dropped", async () => {
    const { store, backend } = setup();
    const order: string[] = [];
    let finish: (s: LoginStatus) => void = () => {};
    backend.loginStart.mockImplementationOnce(
      () =>
        new Promise<LoginStatus>((resolve) => {
          finish = (s) => {
            order.push("start");
            resolve(s);
          };
        }),
    );
    backend.loginCancel.mockImplementationOnce(() => {
      order.push("cancel");
      return Promise.resolve(status("cancelled"));
    });
    void store.getState().startLogin("me@gmail.com");
    store.getState().closeDialog();
    await flush();
    expect(backend.loginCancel).not.toHaveBeenCalled();
    finish(status("waitingForBrowser"));
    await flush();
    expect(order).toEqual(["start", "cancel"]);
    expect(store.getState().dialog).toBe("closed");
    expect(store.getState().login.phase).not.toBe("waitingForBrowser");
  });

  it("a stale poll answer after a new login is dropped", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    let release: (s: LoginStatus) => void = () => {};
    backend.loginStatus.mockImplementationOnce(
      () => new Promise<LoginStatus>((resolve) => (release = resolve)),
    );
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS);
    await store.getState().cancelLogin();
    release(status("done", { account: ACCOUNT }));
    await flush();
    expect(store.getState().login.phase).toBe("cancelled");
  });

  it("a cancel that fails ends the login with that error", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    backend.loginCancel.mockRejectedValueOnce(failure("internal"));
    await store.getState().cancelLogin();
    expect(store.getState().login).toMatchObject({ phase: "failed", error: { code: "internal" } });
  });

  it("a cancel that finds no login still shows a cancelled dialog", async () => {
    const { store, backend } = setup();
    await store.getState().startLogin("me@gmail.com");
    backend.loginCancel.mockResolvedValueOnce(status("idle"));
    await store.getState().cancelLogin();
    expect(store.getState().login.phase).toBe("cancelled");
  });
});

describe("refresh, folders, disconnect", () => {
  it("refresh reads the accounts; a failure is a toast and keeps the old list", async () => {
    const { store, backend } = setup();
    await store.getState().refresh();
    expect(store.getState().connected).toEqual([ACCOUNT]);
    backend.list.mockRejectedValueOnce(failure("sqlite"));
    await store.getState().refresh();
    expect(store.getState().connected).toEqual([ACCOUNT]);
    expect(toastStore.getState().toasts.map((x) => x.code)).toEqual(["sqlite"]);
  });

  it("showFolders loads, or reports the error in the dialog", async () => {
    const { store, backend } = setup();
    await store.getState().refresh();
    const loading = store.getState().showFolders(1);
    expect(store.getState().dialog).toBe("folders");
    expect(store.getState().foldersView?.status).toBe("loading");
    await loading;
    expect(store.getState().foldersView).toMatchObject({ status: "ready", account: ACCOUNT });
    backend.folders.mockRejectedValueOnce(failure("networkUnavailable"));
    await store.getState().showFolders(1);
    expect(store.getState().foldersView).toMatchObject({
      status: "error",
      error: { code: "networkUnavailable" },
    });
    await store.getState().showFolders(99); // unknown id: nothing happens
    expect(backend.folders).toHaveBeenCalledTimes(2);
  });

  it("closing while the folders load drops the answer", async () => {
    const { store, backend } = setup();
    await store.getState().refresh();
    let release: (v: Awaited<ReturnType<AccountsBackend["folders"]>>) => void = () => {};
    backend.folders.mockImplementationOnce(() => new Promise((resolve) => (release = resolve)));
    const pending = store.getState().showFolders(1);
    store.getState().closeDialog();
    release({ folders: [], missingSpecialUse: [], dropped: 0, capabilities: [] });
    await pending;
    expect(store.getState().foldersView).toBeNull();
    expect(store.getState().dialog).toBe("closed");
  });

  it("disconnect: confirm, working, done with the result, accounts refreshed", async () => {
    const { store, backend } = setup();
    await store.getState().refresh();
    backend.list.mockResolvedValueOnce([]);
    store.getState().askDisconnect(ACCOUNT);
    expect(store.getState().disconnect?.step).toBe("confirm");
    const pending = store.getState().confirmDisconnect();
    expect(store.getState().disconnect?.step).toBe("working");
    await pending;
    expect(backend.logout).toHaveBeenCalledWith(1);
    expect(store.getState().disconnect).toMatchObject({
      step: "done",
      result: { revoked: true, credentialsDeleted: true, method: "oauth" },
    });
    expect(store.getState().connected).toEqual([]);
  });

  it("disconnect: a failure is shown in the dialog; a dismissed dialog is not reopened", async () => {
    const { store, backend } = setup();
    store.getState().askDisconnect(ACCOUNT);
    backend.logout.mockRejectedValueOnce(failure("keyringUnavailable"));
    await store.getState().confirmDisconnect();
    expect(store.getState().disconnect).toMatchObject({
      step: "failed",
      error: { code: "keyringUnavailable" },
    });

    let release: () => void = () => {};
    backend.logout.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          release = () => resolve({ revoked: false, credentialsDeleted: true, method: "oauth" });
        }),
    );
    store.getState().askDisconnect(ACCOUNT);
    const pending = store.getState().confirmDisconnect();
    store.getState().dismissDisconnect();
    release();
    await pending;
    expect(store.getState().disconnect).toBeNull();
  });

  it("openForm prefills the address and resets the login", () => {
    const { store } = setup();
    store.getState().openForm("me@gmail.com");
    expect(store.getState()).toMatchObject({
      dialog: "form",
      email: "me@gmail.com",
      formError: null,
    });
    expect(store.getState().login).toEqual(IDLE_LOGIN);
  });
});

describe("the app-password login (spec 09)", () => {
  const VALUE = "abcdefghijklmnop";

  it("hands the value to the backend once and keeps it nowhere: no field, no poll argument", async () => {
    const { store, backend } = setup();
    backend.loginAppPassword.mockResolvedValue(status("checkingMailbox"));
    backend.loginStatus.mockResolvedValue(status("checkingMailbox"));
    await store.getState().startAppPasswordLogin("me@gmail.com", VALUE);
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
    expect(backend.loginAppPassword).toHaveBeenCalledWith("me@gmail.com", VALUE);
    expect(store.getState()).toMatchObject({ dialog: "progress", loginMethod: "appPassword" });
    await vi.advanceTimersByTimeAsync(POLL_INTERVAL_MS * 3);
    expect(JSON.stringify(store.getState())).not.toContain(VALUE);
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
    store.getState().closeDialog();
  });

  it("a format refusal and an invalid address go back to the form with their error", async () => {
    const { store, backend } = setup();
    backend.loginAppPassword.mockRejectedValueOnce(failure("appPasswordFormat"));
    await store.getState().startAppPasswordLogin("me@gmail.com", VALUE);
    expect(store.getState()).toMatchObject({
      dialog: "form",
      email: "me@gmail.com",
      formError: { code: "appPasswordFormat" },
    });
    backend.loginAppPassword.mockRejectedValueOnce(failure("invalidEmail"));
    await store.getState().startAppPasswordLogin("nope", VALUE);
    expect(store.getState().formError?.code).toBe("invalidEmail");
  });

  it("Retry after a failed password login reopens the form on its tab and sends nothing again", async () => {
    const { store, backend } = setup();
    backend.loginAppPassword.mockRejectedValueOnce(failure("keyringUnavailable"));
    await store.getState().startAppPasswordLogin("me@gmail.com", VALUE);
    expect(store.getState().login.phase).toBe("failed");
    await store.getState().retryLogin();
    expect(backend.loginAppPassword).toHaveBeenCalledTimes(1);
    expect(backend.loginStart).not.toHaveBeenCalled();
    expect(store.getState()).toMatchObject({
      dialog: "form",
      tab: "appPassword",
      email: "me@gmail.com",
    });
  });

  it("Retry of a Google login still starts the Google login", async () => {
    const { store, backend } = setup();
    backend.loginStart.mockRejectedValueOnce(failure("authFailed"));
    await store.getState().startLogin("me@gmail.com");
    await store.getState().retryLogin();
    expect(backend.loginStart).toHaveBeenCalledTimes(2);
  });

  it("the form opens on the app-password tab, on the other one on request, and setTab clears the error", () => {
    const { store } = setup();
    store.getState().openForm();
    expect(store.getState().tab).toBe("appPassword");
    store.getState().openForm("a@gmail.com", "google");
    expect(store.getState()).toMatchObject({ tab: "google", email: "a@gmail.com" });
    store.setState({ formError: { code: "invalidEmail", message: "x", details: null } });
    store.getState().setTab("appPassword");
    expect(store.getState()).toMatchObject({ tab: "appPassword", formError: null });
  });

  it("opening Google's page goes through the backend; a failure is a toast, and without a backend it is desktopOnly", async () => {
    const { store, backend } = setup();
    await store.getState().openAppPasswordPage();
    expect(backend.openAppPasswordPage).toHaveBeenCalledWith();
    backend.openAppPasswordPage.mockRejectedValueOnce(failure("browserUnavailable"));
    await store.getState().openAppPasswordPage();
    expect(toastStore.getState().toasts.at(-1)?.code).toBe("browserUnavailable");
    const bare = createAccountsStore();
    await bare.getState().openAppPasswordPage();
    expect(toastStore.getState().toasts.at(-1)?.code).toBe("desktopOnly");
  });
});
