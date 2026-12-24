// QA step 3, accounts store: races the unit tests do not script (double start, cancel and close while the start is
// in flight, a stale answer after a cancel, overlapping polls, a lost login, a polling failure, folder loads and
// disconnects that overlap). Written from spec docs/specs/03-auth-imap.md sections 10.1 and 10.2. Fake timers: no
// real wait, no flake.
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import { BackendFailure } from "@/backend/backend";
import type { ConnectedAccount, FolderList, LoginPhase, LoginStatus } from "@/backend/types";
import { createAccountsStore, IDLE_LOGIN, POLL_INTERVAL_MS } from "@/state/stores/accounts";
import { toastStore } from "@/state/stores/toasts";

const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};
const OTHER: ConnectedAccount = {
  id: 2,
  email: "other@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

function status(phase: LoginPhase, over: Partial<LoginStatus> = {}): LoginStatus {
  return { ...IDLE_LOGIN, phase, timeoutSecs: 300, ...over };
}

function failure(code: string) {
  return new BackendFailure({ code, message: `test ${code}`, details: null });
}

function folderList(name: string): FolderList {
  return {
    folders: [
      { name, wireName: name, delimiter: "/", specialUse: null, isInbox: false, selectable: true },
    ],
    missingSpecialUse: [],
    dropped: 0,
    capabilities: [],
  };
}

type Fake = { [K in keyof AccountsBackend]: Mock<AccountsBackend[K]> };

/** A promise the test settles by hand. */
function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function fake(): Fake {
  return {
    list: vi.fn<AccountsBackend["list"]>().mockResolvedValue([ME]),
    loginStart: vi
      .fn<AccountsBackend["loginStart"]>()
      .mockResolvedValue(status("waitingForBrowser")),
    loginStatus: vi
      .fn<AccountsBackend["loginStatus"]>()
      .mockResolvedValue(status("waitingForBrowser", { elapsedSecs: 1 })),
    loginCancel: vi.fn<AccountsBackend["loginCancel"]>().mockResolvedValue(status("cancelled")),
    folders: vi.fn<AccountsBackend["folders"]>().mockResolvedValue(folderList("x")),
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

async function flush(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0);
}

async function tick(ms: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms);
}

beforeEach(() => {
  vi.useFakeTimers();
  toastStore.setState({ toasts: [] });
});
afterEach(() => vi.useRealTimers());

describe("start races", () => {
  it("a double click on Continue shows the running login, never a failure", async () => {
    const { store, backend } = setup();
    backend.loginStart
      .mockResolvedValueOnce(status("waitingForBrowser"))
      .mockRejectedValueOnce(failure("authBusy"));
    void store.getState().startLogin("me@gmail.com");
    void store.getState().startLogin("me@gmail.com");
    await tick(POLL_INTERVAL_MS * 3);
    expect(store.getState().login.phase).toBe("waitingForBrowser");
    expect(store.getState().dialog).toBe("progress");
    expect(toastStore.getState().toasts).toHaveLength(0);
    store.getState().closeDialog();
    await flush();
  });

  it("Cancel pressed while the start is in flight reaches the engine AFTER the start", async () => {
    const { store, backend } = setup();
    const start = deferred<LoginStatus>();
    const order: string[] = [];
    backend.loginStart.mockImplementation(() => {
      order.push("start-called");
      return start.promise.then((s) => {
        order.push("start-done");
        return s;
      });
    });
    backend.loginCancel.mockImplementation(async () => {
      order.push("cancel-called");
      return status("cancelled");
    });
    void store.getState().startLogin("me@gmail.com");
    await flush();
    expect(store.getState().login.phase).toBe("starting");
    void store.getState().cancelLogin();
    await tick(2000);
    expect(order).toEqual(["start-called"]);
    start.resolve(status("waitingForBrowser"));
    await flush();
    expect(order).toEqual(["start-called", "start-done", "cancel-called"]);
    expect(store.getState().login.phase).toBe("cancelled");
    // The stale `waitingForBrowser` answer of the start never overwrote the cancel.
    await tick(POLL_INTERVAL_MS * 5);
    expect(store.getState().login.phase).toBe("cancelled");
    expect(backend.loginStatus).not.toHaveBeenCalled();
  });

  it("closing the dialog while the start is in flight still cancels the login afterwards", async () => {
    const { store, backend } = setup();
    const start = deferred<LoginStatus>();
    backend.loginStart.mockReturnValue(start.promise);
    void store.getState().startLogin("me@gmail.com");
    await flush();
    store.getState().closeDialog();
    expect(store.getState().dialog).toBe("closed");
    expect(backend.loginCancel).not.toHaveBeenCalled();
    start.resolve(status("waitingForBrowser"));
    await flush();
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
    expect(store.getState().dialog).toBe("closed");
    expect(backend.loginStatus).not.toHaveBeenCalled();
  });

  it("a start that FAILS while Cancel waits for it still ends as a cancelled dialog, once", async () => {
    const { store, backend } = setup();
    const start = deferred<LoginStatus>();
    backend.loginStart.mockReturnValue(start.promise);
    backend.loginCancel.mockResolvedValue(status("idle"));
    void store.getState().startLogin("me@gmail.com");
    await flush();
    void store.getState().cancelLogin();
    start.reject(failure("browserUnavailable"));
    await flush();
    expect(store.getState().login.phase).toBe("cancelled");
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
  });

  it("Retry after an error starts a fresh login with the same address and resets the clock of polls", async () => {
    const { store, backend } = setup();
    backend.loginStart.mockRejectedValueOnce(failure("authFailed"));
    await store.getState().startLogin("me@gmail.com");
    expect(store.getState().login).toMatchObject({
      phase: "failed",
      error: { code: "authFailed" },
    });
    await store.getState().retryLogin();
    expect(backend.loginStart).toHaveBeenNthCalledWith(2, "me@gmail.com");
    expect(store.getState().login.phase).toBe("waitingForBrowser");
    store.getState().closeDialog();
    await flush();
  });

  it("an invalid address goes back to the form with the field error and no login is polled", async () => {
    const { store, backend } = setup();
    backend.loginStart.mockRejectedValueOnce(failure("invalidEmail"));
    await store.getState().startLogin("nope");
    expect(store.getState()).toMatchObject({ dialog: "form", formError: { code: "invalidEmail" } });
    await tick(POLL_INTERVAL_MS * 4);
    expect(backend.loginStatus).not.toHaveBeenCalled();
  });

  it("hostile address text is passed to the backend untouched (the engine decides)", async () => {
    const { store, backend } = setup();
    const texts = [
      "",
      " ",
      "‮e@gmail.com",
      "a@gmail.com\r\nX: y",
      "<script>alert(1)</script>",
      "x".repeat(100_000),
    ];
    for (const text of texts) {
      backend.loginStart.mockRejectedValueOnce(failure("invalidEmail"));
      await store.getState().startLogin(text);
      expect(backend.loginStart).toHaveBeenLastCalledWith(text);
      expect(store.getState().email).toBe(text);
    }
  });
});

describe("polling", () => {
  it("never has two polls in flight even when an answer takes several intervals", async () => {
    const { store, backend } = setup();
    let inFlight = 0;
    let peak = 0;
    backend.loginStatus.mockImplementation(async () => {
      inFlight += 1;
      peak = Math.max(peak, inFlight);
      await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 3));
      inFlight -= 1;
      return status("waitingForBrowser");
    });
    await store.getState().startLogin("me@gmail.com");
    await tick(POLL_INTERVAL_MS * 30);
    expect(peak).toBe(1);
    store.getState().closeDialog();
    await tick(POLL_INTERVAL_MS * 10);
  });

  it("a stale answer that arrives after Cancel is dropped", async () => {
    const { store, backend } = setup();
    const slow = deferred<LoginStatus>();
    await store.getState().startLogin("me@gmail.com");
    backend.loginStatus.mockReturnValueOnce(slow.promise);
    await tick(POLL_INTERVAL_MS);
    const cancelling = store.getState().cancelLogin();
    await flush();
    slow.resolve(status("exchangingCode"));
    await cancelling;
    await flush();
    expect(store.getState().login.phase).toBe("cancelled");
    await tick(POLL_INTERVAL_MS * 5);
    expect(store.getState().login.phase).toBe("cancelled");
  });

  it("every terminal phase stops the polling for good", async () => {
    for (const phase of ["done", "failed", "cancelled"] as const) {
      const { store, backend } = setup();
      backend.loginStatus.mockResolvedValueOnce(
        status(phase, phase === "done" ? { account: ME } : {}),
      );
      await store.getState().startLogin("me@gmail.com");
      await tick(POLL_INTERVAL_MS);
      const calls = backend.loginStatus.mock.calls.length;
      expect(calls, phase).toBe(1);
      await tick(POLL_INTERVAL_MS * 20);
      expect(backend.loginStatus.mock.calls.length, phase).toBe(calls);
    }
  });

  it("done refreshes the accounts exactly once and a failing refresh is a toast, not a crash", async () => {
    const { store, backend } = setup();
    backend.loginStatus.mockResolvedValueOnce(status("done", { account: ME }));
    backend.list.mockRejectedValueOnce(failure("sqlite"));
    await store.getState().startLogin("me@gmail.com");
    await tick(POLL_INTERVAL_MS);
    await flush();
    expect(backend.list).toHaveBeenCalledTimes(1);
    expect(toastStore.getState().toasts).toHaveLength(1);
    expect(store.getState().login.phase).toBe("done");
  });

  it("the engine forgetting the login (idle after a start) is a failed login, not a spinner forever", async () => {
    const { store, backend } = setup();
    backend.loginStatus.mockResolvedValue(status("idle"));
    await store.getState().startLogin("me@gmail.com");
    await tick(POLL_INTERVAL_MS);
    expect(store.getState().login.phase).toBe("failed");
    const calls = backend.loginStatus.mock.calls.length;
    await tick(POLL_INTERVAL_MS * 10);
    expect(backend.loginStatus.mock.calls.length).toBe(calls);
  });

  it("an error of the poll itself ends the polling with its code, and Retry recovers through authBusy", async () => {
    const { store, backend } = setup();
    backend.loginStatus.mockRejectedValueOnce(failure("internal"));
    await store.getState().startLogin("me@gmail.com");
    await tick(POLL_INTERVAL_MS);
    expect(store.getState().login).toMatchObject({ phase: "failed", error: { code: "internal" } });
    // The engine still runs the login: starting again answers authBusy and shows it.
    backend.loginStart.mockRejectedValueOnce(failure("authBusy"));
    await store.getState().retryLogin();
    await tick(POLL_INTERVAL_MS * 2);
    expect(store.getState().login.phase).toBe("waitingForBrowser");
    store.getState().closeDialog();
    await flush();
  });

  it("garbage from the backend (unknown phase, negative or absurd times) never throws", async () => {
    const { store, backend } = setup();
    const hostile = [
      { phase: "weird" as LoginPhase },
      { phase: "waitingForBrowser" as LoginPhase, elapsedSecs: -5, timeoutSecs: 0 },
      { phase: "waitingForBrowser" as LoginPhase, elapsedSecs: 1e12, timeoutSecs: 300 },
      { phase: "exchangingCode" as LoginPhase, elapsedSecs: Number.NaN, timeoutSecs: Number.NaN },
    ];
    for (const over of hostile) {
      backend.loginStatus.mockResolvedValueOnce(status(over.phase, over));
    }
    await store.getState().startLogin("me@gmail.com");
    await tick(POLL_INTERVAL_MS * 6);
    expect(() => store.getState().closeDialog()).not.toThrow();
  });
});

describe("folders and disconnect overlap", () => {
  it("two quick folder requests: the last one wins, the first answer is dropped", async () => {
    const { store, backend } = setup();
    store.setState({ connected: [ME, OTHER] });
    const first = deferred<FolderList>();
    const second = deferred<FolderList>();
    backend.folders.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    void store.getState().showFolders(1);
    void store.getState().showFolders(2);
    second.resolve(folderList("second"));
    await flush();
    first.resolve(folderList("first"));
    await flush();
    const view = store.getState().foldersView;
    expect(view?.account.id).toBe(2);
    expect(view?.list?.folders[0]?.name).toBe("second");
  });

  it("closing the folders dialog while it loads drops the late answer", async () => {
    const { store, backend } = setup();
    store.setState({ connected: [ME] });
    const pending = deferred<FolderList>();
    backend.folders.mockReturnValueOnce(pending.promise);
    void store.getState().showFolders(1);
    store.getState().closeDialog();
    pending.resolve(folderList("late"));
    await flush();
    expect(store.getState().dialog).toBe("closed");
    expect(store.getState().foldersView).toBeNull();
  });

  it("folders of an account that is not connected does nothing and asks nothing", async () => {
    const { store, backend } = setup();
    store.setState({ connected: [ME] });
    await store.getState().showFolders(99);
    expect(backend.folders).not.toHaveBeenCalled();
    expect(store.getState().dialog).toBe("closed");
  });

  it("a folder failure shows the code and closes cleanly", async () => {
    const { store, backend } = setup();
    store.setState({ connected: [ME] });
    backend.folders.mockRejectedValueOnce(failure("authRevoked"));
    await store.getState().showFolders(1);
    expect(store.getState().foldersView).toMatchObject({
      status: "error",
      error: { code: "authRevoked" },
    });
    store.getState().closeDialog();
    expect(store.getState().foldersView).toBeNull();
  });

  it("a disconnect dismissed while it runs completes but never reopens the dialog", async () => {
    const { store, backend } = setup();
    const pending = deferred<{ revoked: boolean; credentialsDeleted: boolean; method: "oauth" }>();
    backend.logout.mockReturnValueOnce(pending.promise);
    store.getState().askDisconnect(ME);
    void store.getState().confirmDisconnect();
    await flush();
    expect(store.getState().disconnect?.step).toBe("working");
    store.getState().dismissDisconnect();
    pending.resolve({ revoked: false, credentialsDeleted: true, method: "oauth" });
    await flush();
    expect(store.getState().disconnect).toBeNull();
    expect(backend.logout).toHaveBeenCalledTimes(1);
    expect(backend.list).toHaveBeenCalled();
  });

  it("a double confirm sends one logout", async () => {
    const { store, backend } = setup();
    const pending = deferred<{ revoked: boolean; credentialsDeleted: boolean; method: "oauth" }>();
    backend.logout.mockReturnValueOnce(pending.promise);
    store.getState().askDisconnect(ME);
    void store.getState().confirmDisconnect();
    void store.getState().confirmDisconnect();
    void store.getState().confirmDisconnect();
    pending.resolve({ revoked: true, credentialsDeleted: true, method: "oauth" });
    await flush();
    expect(backend.logout).toHaveBeenCalledTimes(1);
    expect(store.getState().disconnect).toMatchObject({ step: "done", result: { revoked: true } });
  });

  it("a failed disconnect keeps the account and shows the code", async () => {
    const { store, backend } = setup();
    backend.logout.mockRejectedValueOnce(failure("keyringUnavailable"));
    store.getState().askDisconnect(ME);
    await store.getState().confirmDisconnect();
    expect(store.getState().disconnect).toMatchObject({
      step: "failed",
      error: { code: "keyringUnavailable" },
    });
  });
});

describe("browser mode (no backend)", () => {
  it("every action is a desktop-only no-op", async () => {
    const store = createAccountsStore();
    store.getState().attach(null);
    await store.getState().startLogin("me@gmail.com");
    expect(toastStore.getState().toasts.at(-1)?.code).toBe("desktopOnly");
    expect(store.getState().dialog).toBe("closed");
    await store.getState().refresh();
    await store.getState().cancelLogin();
    await store.getState().showFolders(1);
    store.getState().closeDialog();
    await expect(store.getState().logout(1)).rejects.toMatchObject({
      error: { code: "desktopOnly" },
    });
  });
});
