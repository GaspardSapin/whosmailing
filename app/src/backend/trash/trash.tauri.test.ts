// Unit tests of the Tauri Trash move transport: command names, argument keys, error mapping (spec 07 section 11.1).
import { describe, expect, it, vi } from "vitest";
import { BackendFailure } from "@/backend/backend";
import type { TrashApplyRequest, TrashPlanRequest, Query } from "@/backend/types";
import { createTauriTrashBackend, TRASH_MOVE_COMMANDS, type InvokeFn } from "./trash.tauri";

const QUERY: Query = {
  surface: "size",
  box: "all",
  read: "all",
  sources: [],
  groupBy: ["domain", "message"],
  path: [],
  search: null,
  limit: 200,
  sort: "surface",
  descending: true,
  generation: 4,
};

async function failureOf(p: Promise<unknown>): Promise<BackendFailure> {
  try {
    await p;
  } catch (e) {
    expect(e).toBeInstanceOf(BackendFailure);
    return e as BackendFailure;
  }
  throw new Error("expected a rejection");
}

describe("createTauriTrashBackend", () => {
  it("calls the three commands with the argument keys of the spec", async () => {
    const invoke = vi.fn<InvokeFn>().mockResolvedValue([]);
    const backend = await createTauriTrashBackend(invoke);
    const plan: TrashPlanRequest = {
      accountId: 7,
      query: QUERY,
      node: { axis: "domain", key: 12 },
    };
    const apply: TrashApplyRequest = {
      accountId: 7,
      batchId: 3,
      confirmCode: null,
      language: "fr",
    };
    await backend.plan(plan);
    await backend.batches(7);
    await backend.apply(apply);
    expect(invoke.mock.calls).toEqual([
      ["trash_plan", { request: plan }],
      ["trash_batches", { accountId: 7 }],
      ["trash_apply", { request: apply }],
    ]);
  });

  it("names the three commands of the capability manifest", () => {
    expect(Object.values(TRASH_MOVE_COMMANDS).sort()).toEqual([
      "trash_apply",
      "trash_batches",
      "trash_plan",
    ]);
  });

  it("sends nothing but the request fields (no path, mailbox, UID, limit or includeStarred)", async () => {
    const invoke = vi.fn<InvokeFn>().mockResolvedValue(null);
    const backend = await createTauriTrashBackend(invoke);
    await backend.apply({ accountId: 1, batchId: 2, confirmCode: "3f9a1c07d2be", language: "fr" });
    const sent = JSON.stringify(invoke.mock.calls);
    for (const forbidden of ["includeStarred", "uid", "mailbox", 'path":"', 'limit":']) {
      expect(sent.toLowerCase()).not.toContain(forbidden.toLowerCase());
    }
  });

  it("rethrows a serialized error as a BackendFailure with its code and details", async () => {
    const error = {
      code: "trashRefused",
      message: "refused",
      details: { reason: "planExpired" },
    };
    const backend = await createTauriTrashBackend(vi.fn<InvokeFn>().mockRejectedValue(error));
    const failure = await failureOf(
      backend.apply({ accountId: 1, batchId: 2, confirmCode: null, language: "fr" }),
    );
    expect(failure.error.code).toBe("trashRefused");
    expect(failure.error.details).toEqual({ reason: "planExpired" });
  });

  it("turns a bare string rejection (a command Tauri refused) into internal", async () => {
    const backend = await createTauriTrashBackend(
      vi.fn<InvokeFn>().mockRejectedValue("command trash_apply not allowed"),
    );
    const failure = await failureOf(backend.batches(1));
    expect(failure.error.code).toBe("internal");
  });
});
