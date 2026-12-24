// The mock accounts backend: the login timeline on a fake clock, every scenario of `?accounts=`, the errors.
import { afterEach, describe, expect, it } from "vitest";
import { BackendFailure } from "@/backend/backend";
import { createAccountsBackend } from "./index";
import { createMockAccountsBackend, type MockAccountsScenario } from "./accounts.mock";
import type { AccountsBackend } from "./index";

class Clock {
  ms = 1_000_000;
  now = (): number => this.ms;
  advance(secs: number): void {
    this.ms += secs * 1000;
  }
}

async function make(
  scenario: MockAccountsScenario = "normal",
  clock = new Clock(),
): Promise<{ backend: AccountsBackend; clock: Clock }> {
  const backend = await createMockAccountsBackend({ latencyMs: 0, now: clock.now, scenario });
  if (backend === null) throw new Error("the mock must exist when options are given");
  return { backend, clock };
}

async function codeOf(p: Promise<unknown>): Promise<string> {
  try {
    await p;
  } catch (e) {
    expect(e).toBeInstanceOf(BackendFailure);
    return (e as BackendFailure).error.code;
  }
  throw new Error("expected a rejection");
}

afterEach(() => history.replaceState(null, "", "/"));

describe("login timeline", () => {
  it("starts at waitingForBrowser and walks to done on the clock", async () => {
    const { backend, clock } = await make();
    expect((await backend.loginStatus()).phase).toBe("idle");
    const started = await backend.loginStart("Me@Gmail.com");
    expect(started).toMatchObject({ phase: "waitingForBrowser", elapsedSecs: 0, timeoutSecs: 300 });
    clock.advance(2);
    expect(await backend.loginStatus()).toMatchObject({
      phase: "waitingForBrowser",
      elapsedSecs: 2,
    });
    clock.advance(1.2); // consent at 3 s, exchange lasts 0.8 s
    expect((await backend.loginStatus()).phase).toBe("exchangingCode");
    clock.advance(0.8);
    expect((await backend.loginStatus()).phase).toBe("checkingMailbox");
    clock.advance(1);
    const done = await backend.loginStatus();
    expect(done.phase).toBe("done");
    expect(done.account).toEqual({
      id: 1,
      email: "me@gmail.com",
      method: "oauth",
      credentials: "present",
      scan: null,
    });
    expect(done.folders?.folders.length).toBeGreaterThan(5);
    expect(await backend.list()).toEqual([done.account]);
    // the end state is stable
    clock.advance(60);
    expect(await backend.loginStatus()).toEqual(done);
  });

  it("refuses a second login while one runs, and an invalid address", async () => {
    const { backend } = await make();
    expect(await codeOf(backend.loginStart("not an address"))).toBe("invalidEmail");
    expect(await codeOf(backend.loginStart(`${"a".repeat(320)}@gmail.com`))).toBe("invalidEmail");
    await backend.loginStart("me@gmail.com");
    expect(await codeOf(backend.loginStart("other@gmail.com"))).toBe("authBusy");
  });

  it("cancel gives a cancelled state with authCancelled; a new login may follow", async () => {
    const { backend } = await make();
    await backend.loginStart("me@gmail.com");
    const cancelled = await backend.loginCancel();
    expect(cancelled.phase).toBe("cancelled");
    expect(cancelled.error?.code).toBe("authCancelled");
    expect((await backend.loginCancel()).phase).toBe("cancelled");
    await expect(backend.loginStart("me@gmail.com")).resolves.toMatchObject({
      phase: "waitingForBrowser",
    });
  });

  it("a second login of the same address overwrites, never duplicates", async () => {
    const { backend, clock } = await make();
    await backend.loginStart("me@gmail.com");
    clock.advance(10);
    await backend.loginStatus();
    await backend.loginStart("ME@gmail.com");
    clock.advance(10);
    await backend.loginStatus();
    expect(await backend.list()).toHaveLength(1);
  });
});

describe("scenarios", () => {
  async function endOf(scenario: MockAccountsScenario) {
    const { backend, clock } = await make(scenario);
    await backend.loginStart("me@gmail.com");
    clock.advance(400);
    return backend.loginStatus();
  }

  it("denied, failed, keyring and timeout end in failed with the right code", async () => {
    expect((await endOf("denied")).error?.code).toBe("authDenied");
    expect((await endOf("failed")).error?.code).toBe("authFailed");
    expect((await endOf("keyring")).error?.code).toBe("keyringUnavailable");
    const timeout = await endOf("timeout");
    expect(timeout).toMatchObject({ phase: "failed", timeoutSecs: 6, elapsedSecs: 6 });
    expect(timeout.error).toMatchObject({ code: "authTimedOut", details: { secs: 6 } });
  });

  it("a failed login saves no account", async () => {
    const { backend, clock } = await make("denied");
    await backend.loginStart("me@gmail.com");
    clock.advance(30);
    await backend.loginStatus();
    expect(await backend.list()).toEqual([]);
  });

  it("slow lengthens every phase", async () => {
    const { backend, clock } = await make("slow");
    await backend.loginStart("me@gmail.com");
    clock.advance(19);
    expect((await backend.loginStatus()).phase).toBe("waitingForBrowser");
    clock.advance(2);
    expect((await backend.loginStatus()).phase).toBe("exchangingCode");
  });

  it("revokedcard starts with an account whose credentials are missing", async () => {
    const { backend } = await make("revokedcard");
    const [card] = await backend.list();
    expect(card).toMatchObject({ credentials: "missing" });
    expect(await codeOf(backend.folders(card?.id ?? 0))).toBe("authRevoked");
  });

  it("nofolderall hides All Mail and says so", async () => {
    const { backend, clock } = await make("nofolderall");
    await backend.loginStart("me@gmail.com");
    clock.advance(10);
    const { folders } = await backend.loginStatus();
    expect(folders?.missingSpecialUse).toEqual(["all"]);
    expect(folders?.folders.some((f) => f.specialUse === "all")).toBe(false);
  });
});

describe("folders and logout", () => {
  async function withAccount() {
    const { backend, clock } = await make();
    await backend.loginStart("me@gmail.com");
    clock.advance(10);
    const { account } = await backend.loginStatus();
    return { backend, id: account?.id ?? -1 };
  }

  it("lists the folders of a known account and refuses an unknown id", async () => {
    const { backend, id } = await withAccount();
    const list = await backend.folders(id);
    expect(list.folders.find((f) => f.isInbox)?.name).toBe("INBOX");
    expect(list.missingSpecialUse).toEqual([]);
    expect(await codeOf(backend.folders(99))).toBe("accountNotFound");
  });

  it("logout removes the account; an unknown id is accountNotFound", async () => {
    const { backend, id } = await withAccount();
    await expect(backend.logout(id)).resolves.toEqual({
      revoked: true,
      credentialsDeleted: true,
      method: "oauth",
    });
    expect(await backend.list()).toEqual([]);
    expect(await codeOf(backend.logout(id))).toBe("accountNotFound");
  });

  it("can report that Google could not be reached", async () => {
    const clock = new Clock();
    const timed = await createMockAccountsBackend({
      latencyMs: 0,
      now: clock.now,
      revokeFails: true,
    });
    if (timed === null) throw new Error("mock expected");
    await timed.loginStart("me@gmail.com");
    clock.advance(10);
    const { account } = await timed.loginStatus();
    await expect(timed.logout(account?.id ?? -1)).resolves.toEqual({
      revoked: false,
      credentialsDeleted: true,
      method: "oauth",
    });
  });
});

describe("the URL and the factory", () => {
  it("?accounts=desktoponly gives no backend; the mock factory is used in the mock build only", async () => {
    history.replaceState(null, "", "/?accounts=desktoponly");
    await expect(createMockAccountsBackend()).resolves.toBeNull();
    history.replaceState(null, "", "/?accounts=revokedcard");
    const backend = await createMockAccountsBackend();
    expect((await backend?.list())?.[0]?.credentials).toBe("missing");
  });

  it("the test build is the browser build: no accounts backend", async () => {
    expect(__BACKEND__).toBe("wasm");
    await expect(createAccountsBackend()).resolves.toBeNull();
  });
});

describe("?accounts=firstrun", () => {
  it("has no account and refuses the sign-in with authNotConfigured (no OAuth client)", async () => {
    const { backend } = await make("firstrun");
    expect(await backend.list()).toEqual([]);
    expect(await codeOf(backend.loginStart("me@gmail.com"))).toBe("authNotConfigured");
    expect((await backend.loginStatus()).phase).toBe("idle");
  });
});

describe("the app-password scenarios (spec 09)", () => {
  const GOOD = "abcd efgh ijkl mnop";

  it("normal: checks the mailbox at once, then the account exists with the method appPassword", async () => {
    const { backend, clock } = await make();
    const started = await backend.loginAppPassword("Me@Gmail.com", GOOD);
    expect(started.phase).toBe("checkingMailbox");
    clock.advance(0.4);
    expect((await backend.loginStatus()).phase).toBe("checkingMailbox");
    clock.advance(1);
    const done = await backend.loginStatus();
    expect(done.phase).toBe("done");
    expect(done.account).toMatchObject({
      email: "me@gmail.com",
      method: "appPassword",
      credentials: "present",
    });
    expect(JSON.stringify(done)).not.toContain("abcdefghijklmnop");
  });

  it("judges the format like the engine: 16 letters a to z after removing spaces, tabs and no-break spaces", async () => {
    const { backend } = await make();
    for (const bad of ["", "short", "ABCDEFGHIJKLMNOP", "abcdefghijklmno1", "abcdefghijklmnopq"]) {
      expect(await codeOf(backend.loginAppPassword("me@gmail.com", bad)), bad).toBe(
        "appPasswordFormat",
      );
    }
    expect(await codeOf(backend.loginAppPassword("nope", GOOD))).toBe("invalidEmail");
    await expect(
      backend.loginAppPassword("me@gmail.com", "abcd\tefgh\u00a0ijklmnop"),
    ).resolves.toMatchObject({
      phase: "checkingMailbox",
    });
  });

  it("refuses a second login while one runs", async () => {
    const { backend } = await make();
    await backend.loginAppPassword("me@gmail.com", GOOD);
    expect(await codeOf(backend.loginAppPassword("you@gmail.com", GOOD))).toBe("authBusy");
  });

  it("?accounts=apppasswordbad: Rust refuses every value as malformed", async () => {
    const { backend } = await make("apppasswordbad");
    expect(await codeOf(backend.loginAppPassword("me@gmail.com", GOOD))).toBe("appPasswordFormat");
  });

  it("?accounts=apppasswordrejected: Gmail refuses it during the check, once, and no account is added", async () => {
    const { backend, clock } = await make("apppasswordrejected");
    await backend.loginAppPassword("me@gmail.com", GOOD);
    clock.advance(2);
    const failed = await backend.loginStatus();
    expect(failed).toMatchObject({ phase: "failed", error: { code: "appPasswordRejected" } });
    expect(await backend.list()).toEqual([]);
  });

  it("?accounts=rejectedcard: a card of an app-password account whose password was refused; its folders fail the same way", async () => {
    const { backend } = await make("rejectedcard");
    const [card] = await backend.list();
    expect(card).toMatchObject({ method: "appPassword", credentials: "rejected" });
    expect(await codeOf(backend.folders(card?.id ?? -1))).toBe("appPasswordRejected");
  });

  it("?accounts=switchnote: an account connected with Google is there; signing in with a password replaces its method", async () => {
    const { backend, clock } = await make("switchnote");
    const [card] = await backend.list();
    expect(card).toMatchObject({ email: "switch@gmail.com", method: "oauth" });
    await backend.loginAppPassword("switch@gmail.com", GOOD);
    clock.advance(2);
    await backend.loginStatus();
    expect(await backend.list()).toMatchObject([
      { email: "switch@gmail.com", method: "appPassword" },
      { email: "pwswitch@gmail.com", method: "appPassword" },
    ]);
  });

  it("a switch tells what was replaced: Google revoked, or not when Google cannot be reached", async () => {
    const first = await make("switchnote");
    await first.backend.loginAppPassword("switch@gmail.com", GOOD);
    first.clock.advance(2);
    expect((await first.backend.loginStatus()).replaced).toEqual({
      method: "oauth",
      removedHere: true,
      revokedAtGoogle: true,
    });
    const second = await make("switchrevokefail");
    await second.backend.loginAppPassword("switch@gmail.com", GOOD);
    second.clock.advance(2);
    expect((await second.backend.loginStatus()).replaced).toMatchObject({
      method: "oauth",
      revokedAtGoogle: false,
    });
  });

  it("app password to Google: the old app password is reported as replaced, still valid at Google", async () => {
    const { backend, clock } = await make("switchnote");
    await backend.loginStart("pwswitch@gmail.com");
    clock.advance(10);
    expect((await backend.loginStatus()).replaced).toEqual({
      method: "appPassword",
      removedHere: true,
      revokedAtGoogle: false,
    });
  });

  it("no switch, no `replaced`: a new account and a same-method login", async () => {
    const { backend, clock } = await make("normal");
    await backend.loginAppPassword("me@gmail.com", GOOD);
    clock.advance(2);
    expect((await backend.loginStatus()).replaced).toBeNull();
    await backend.loginAppPassword("me@gmail.com", GOOD);
    clock.advance(2);
    expect((await backend.loginStatus()).replaced).toBeNull();
  });

  it("logout of an app-password account never claims a revocation; the page opens without error", async () => {
    const { backend, clock } = await make();
    await backend.loginAppPassword("me@gmail.com", GOOD);
    clock.advance(2);
    const { account } = await backend.loginStatus();
    await expect(backend.openAppPasswordPage()).resolves.toBeUndefined();
    await expect(backend.logout(account?.id ?? -1)).resolves.toEqual({
      revoked: false,
      credentialsDeleted: true,
      method: "appPassword",
    });
  });
});
