// `resolveTrashTarget`: where the Trash move can act, and the reason when it cannot (spec 07 section 11.2).
import { describe, expect, it } from "vitest";
import type { ConnectedAccount } from "@/backend/types";
import { makeInfo } from "@/test/fixtures";
import { resolveTrashTarget, type TargetInput } from "./trashTarget";

const SCANNED: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: {
    messages: 10,
    complete: true,
    lastScanAt: 1,
    lastSyncAt: null,
    attachmentsDoneAt: null,
    chunksPending: 0,
    chunksFailed: 0,
    trash: null,
  },
};

function input(over: Partial<TargetInput> = {}): TargetInput {
  return {
    backendPresent: true,
    info: makeInfo({
      source: { kind: "database", file: "whosmailing.db", schemaVersion: 1 },
      accounts: [{ id: 1, email: "me@gmail.com", sources: [4] }],
    }),
    sources: null,
    connected: [SCANNED],
    runActive: false,
    ...over,
  };
}

describe("resolveTrashTarget", () => {
  it("is the account of a database with a complete scan", () => {
    expect(resolveTrashTarget(input())).toEqual({ ok: true, accountId: 1 });
    expect(resolveTrashTarget(input({ sources: [4] }))).toEqual({ ok: true, accountId: 1 });
  });

  it("browser mode first: no backend", () => {
    expect(resolveTrashTarget(input({ backendPresent: false, info: null }))).toEqual({
      ok: false,
      reason: "browser",
    });
  });

  it("demo and contract data, and no data yet, are demo", () => {
    for (const source of [
      { kind: "demo", count: 10, seed: "1" } as const,
      { kind: "contract" } as const,
    ]) {
      expect(resolveTrashTarget(input({ info: makeInfo({ source }) }))).toEqual({
        ok: false,
        reason: "demo",
      });
    }
    expect(resolveTrashTarget(input({ info: null }))).toEqual({ ok: false, reason: "demo" });
  });

  it("no complete scan: never scanned, incomplete, not connected, or no account in the view", () => {
    const incomplete = { ...SCANNED, scan: { ...SCANNED.scan!, complete: false } };
    for (const connected of [[], [incomplete], [{ ...SCANNED, scan: null }]]) {
      expect(resolveTrashTarget(input({ connected }))).toEqual({ ok: false, reason: "noScan" });
    }
    expect(resolveTrashTarget(input({ sources: [9] }))).toEqual({
      ok: false,
      reason: "noScan",
    });
  });

  it("several accounts in the view are ambiguous", () => {
    const info = makeInfo({
      source: { kind: "database", file: "whosmailing.db", schemaVersion: 1 },
      accounts: [
        { id: 1, email: "a@gmail.com", sources: [4] },
        { id: 2, email: "b@gmail.com", sources: [5] },
      ],
    });
    expect(resolveTrashTarget(input({ info }))).toEqual({
      ok: false,
      reason: "severalAccounts",
    });
    expect(resolveTrashTarget(input({ info, sources: [5], connected: [] }))).toEqual({
      ok: false,
      reason: "noScan",
    });
  });

  it("a run in progress disables planning but keeps the account for the batch list", () => {
    expect(resolveTrashTarget(input({ runActive: true }))).toEqual({
      ok: false,
      reason: "running",
      accountId: 1,
    });
  });
});
