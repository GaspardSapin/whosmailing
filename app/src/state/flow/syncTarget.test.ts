import { describe, expect, it } from "vitest";
import type { ConnectedAccount } from "@/backend/types";
import { makeInfo } from "@/test/fixtures";
import { resolveSyncTarget, type SyncTargetInput } from "./syncTarget";

const account = (over: Partial<ConnectedAccount> = {}): ConnectedAccount => ({
  id: 1,
  email: "me@example.com",
  method: "oauth",
  credentials: "present",
  scan: {
    complete: true,
    messages: 10,
    lastScanAt: 1,
    lastSyncAt: null,
    attachmentsDoneAt: null,
    chunksPending: 0,
    chunksFailed: 0,
    trash: null,
  },
  ...over,
});

const database = makeInfo({
  source: { kind: "database", file: "mail.db", schemaVersion: 1 },
  accounts: [{ id: 1, email: "me@example.com", sources: [1] }],
});

const input = (over: Partial<SyncTargetInput> = {}): SyncTargetInput => ({
  backendPresent: true,
  info: database,
  sources: null,
  connected: [account()],
  runActive: false,
  ...over,
});

const reason = (over: Partial<SyncTargetInput>): string => {
  const target = resolveSyncTarget(input(over));
  return target.ok ? "ok" : target.reason;
};

describe("resolveSyncTarget", () => {
  it("is the one account on screen when its scan is complete and nothing runs", () => {
    expect(resolveSyncTarget(input())).toEqual({ ok: true, accountId: 1 });
  });

  it("gives the true reason otherwise", () => {
    const incomplete = account({ scan: null });
    const two = makeInfo({
      source: database.source,
      accounts: [
        { id: 1, email: "me@example.com", sources: [1] },
        { id: 2, email: "you@example.com", sources: [2] },
      ],
    });
    expect(reason({ backendPresent: false })).toBe("accounts.desktopOnly");
    expect(reason({ connected: [] })).toBe("sidebar.sync.noAccount");
    expect(reason({ info: makeInfo() })).toBe("sidebar.sync.noScan");
    expect(reason({ info: two })).toBe("sidebar.sync.severalAccounts");
    expect(reason({ info: two, sources: [1] })).toBe("ok");
    expect(reason({ info: two, sources: [2] })).toBe("sidebar.sync.notConnected");
    expect(reason({ connected: [incomplete] })).toBe("sidebar.sync.noScan");
    expect(reason({ connected: [account({ credentials: "missing" })] })).toBe(
      "sidebar.sync.reconnect",
    );
    expect(reason({ connected: [account({ credentials: "rejected" })] })).toBe(
      "accounts.rejectedHint",
    );
    expect(reason({ runActive: true })).toBe("sidebar.sync.running");
  });
});
