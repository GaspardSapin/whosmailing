// QA step 7, Trash move store (spec docs/specs/07-trash.md sections 2 (I37, I43) and 11.2): no move without the
// user's confirmation, whatever the order of events; the confirmation shows the VERIFIED numbers; the typed count
// above 1,000; hostile snapshots from the scan slot never open the confirmation of another batch. Written from the
// spec and the public store API, with a fake backend that records every call.
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StoreApi } from "zustand/vanilla";
import type { TrashBackend } from "@/backend/trash";
import type { PathStep, Query, ScanStatus } from "@/backend/types";
import {
  CODE,
  makeBatch,
  makePlan,
  makeReport,
  makeSummary,
  trashStatus,
} from "@/test/trashFixtures";
import {
  createTrashStore,
  typedCountMatches,
  type TrashDeps,
  type TrashState,
} from "@/state/stores/trash";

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
  generation: 3,
};
const NODE: PathStep = { axis: "domain", key: 12 };

interface Rig {
  store: StoreApi<TrashState>;
  apply: ReturnType<typeof vi.fn>;
  plan: ReturnType<typeof vi.fn>;
  push(s: ScanStatus): void;
}

function rig(planOver = {}): Rig {
  let listener: ((s: ScanStatus) => void) | null = null;
  const plan = vi.fn().mockResolvedValue(makePlan(planOver));
  const apply = vi.fn().mockResolvedValue(trashStatus("scanning"));
  const backend = { plan, apply, batches: vi.fn().mockResolvedValue([makeBatch()]) };
  const deps: TrashDeps = {
    now: () => 1_800_000_000_000,
    followScan: vi.fn(),
    cancelScan: vi.fn().mockResolvedValue(undefined),
    dismissScan: vi.fn(),
    watchScan: (l) => {
      listener = l;
      return () => {
        listener = null;
      };
    },
    refreshAccounts: vi.fn().mockResolvedValue(undefined),
  };
  const store = createTrashStore(deps);
  store.getState().attach(backend as unknown as TrashBackend);
  return { store, apply, plan, push: (s) => listener?.(s) };
}

const codes = (r: Rig): (string | null)[] =>
  r.apply.mock.calls.map((c) => (c[0] as { confirmCode: string | null }).confirmCode);

let r: Rig;
beforeEach(() => {
  r = rig();
});

describe("no move without the confirmation", () => {
  it("planning and verifying only ever send a dry run", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    expect(codes(r)).toEqual([null]);
    r.push(trashStatus("done", {}, {}, makeReport()));
    expect(r.store.getState().step).toBe("confirm");
    expect(codes(r)).toEqual([null]);
  });

  it("confirmMove, retryMove and stop are inert outside their steps", async () => {
    for (const act of ["confirmMove", "retryMove", "stop"] as const) {
      await r.store.getState()[act]();
    }
    expect(r.apply).not.toHaveBeenCalled();
    await r.store.getState().open(1, QUERY, NODE); // verifying
    await r.store.getState().confirmMove();
    await r.store.getState().retryMove();
    expect(codes(r)).toEqual([null]);
  });

  it("a double click on the button sends the move once", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    r.push(trashStatus("done", {}, {}, makeReport()));
    await Promise.all([r.store.getState().confirmMove(), r.store.getState().confirmMove()]);
    expect(codes(r).filter((c) => c !== null)).toEqual([CODE]);
  });

  it("random event orders never send a code before a confirmMove", async () => {
    let seed = 20_261_220;
    const next = (n: number): number => {
      seed = (Math.imul(seed, 1_103_515_245) + 12_345) >>> 0;
      return seed % n;
    };
    for (let round = 0; round < 150; round++) {
      const g = rig();
      let everConfirmed = false;
      for (let i = 0; i < 12; i++) {
        const s = g.store.getState();
        switch (next(9)) {
          case 0:
            await s.open(1, QUERY, NODE);
            break;
          case 1:
            g.push(trashStatus("done", {}, {}, makeReport()));
            break;
          case 2:
            g.push(trashStatus("scanning", { dryRun: false, stage: "moving" }));
            break;
          case 3:
            g.push(
              trashStatus("stopped", { dryRun: false }, {}, makeSummary({ state: "aborted" })),
            );
            break;
          case 4:
            g.push(
              trashStatus(
                "failed",
                {},
                { error: { code: "imapProtocol", message: "x", details: null } },
              ),
            );
            break;
          case 5:
            await s.stop();
            break;
          case 6:
            await s.close();
            break;
          case 7:
            everConfirmed = true;
            await s.confirmMove();
            break;
          default:
            await s.resume(1, makeBatch());
            break;
        }
        const sent = codes(g).filter((c) => c !== null);
        if (!everConfirmed) {
          expect(sent, `round ${round} step ${i}`).toEqual([]);
        }
      }
    }
  });

  it("a snapshot of another kind, another batch or no trash move block never opens a confirmation", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    const stray: ScanStatus[] = [
      trashStatus("done", {}, { kind: "scan" }, makeReport()),
      trashStatus("done", {}, { kind: "sync" }, makeReport()),
      trashStatus("done", { batchId: 999 }, {}, makeReport()),
      { ...trashStatus("done"), trash: null },
      trashStatus("done", { dryRun: false }, {}, makeSummary()),
    ];
    for (const s of stray) {
      r.push(s);
      expect(r.store.getState().step, JSON.stringify(s).slice(0, 80)).not.toBe("confirm");
    }
    expect(codes(r).every((c) => c === null)).toBe(true);
  });
});

describe("the confirmation shows verified numbers", () => {
  it("uses the report, not the plan", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    r.push(
      trashStatus(
        "done",
        {},
        {},
        makeReport({ verified: 3, verifiedBytes: 1234, gone: 400, protected: 9 }),
      ),
    );
    const c = r.store.getState().confirm!;
    expect([c.count, c.bytes, c.gone, c.protectedCount]).toEqual([3, 1234, 400, 9]);
    expect(c.confirmCode).toBe(CODE);
  });

  it("asks for the typed count exactly above 1,000 verified messages", async () => {
    // Above 1,000 verified messages the count must be typed, whatever the plan said.
    for (const verified of [1001, 5000, 100_000]) {
      const g = rig({ count: 100_000, needsTypedCount: true });
      await g.store.getState().open(1, QUERY, NODE);
      g.push(trashStatus("done", {}, {}, makeReport({ verified, checked: 100_000 })));
      expect(g.store.getState().confirm?.needsTypedCount, `${verified}`).toBe(true);
    }
    // A plan of at most 1,000 never asks for it.
    for (const verified of [1000, 1]) {
      const g = rig({ count: 1000, needsTypedCount: false });
      await g.store.getState().open(1, QUERY, NODE);
      g.push(trashStatus("done", {}, {}, makeReport({ verified, checked: 1000 })));
      expect(g.store.getState().confirm?.needsTypedCount, `${verified}`).toBe(false);
    }
  });

  it("an empty verification shows zero, not the plan", async () => {
    await r.store.getState().open(1, QUERY, NODE);
    r.push(
      trashStatus(
        "done",
        {},
        {},
        makeReport({ verified: 0, verifiedBytes: 0, gone: 412, protected: 0 }),
      ),
    );
    const c = r.store.getState().confirm;
    expect(c === null || c.count === 0).toBe(true);
  });
});

describe("typedCountMatches under hostile text", () => {
  it("accepts only the digits of the count", () => {
    const bad = [
      "1001e0",
      "1001.0",
      "+1001",
      "1001\u0000",
      "١٠٠١",
      "１００１",
      "1_001",
      "1,001",
      "0x3e9",
      "10011001",
      "9".repeat(400),
      "\u202e1001",
    ];
    for (const text of bad) expect(typedCountMatches(text, 1001), text.slice(0, 20)).toBe(false);
    for (const ok of ["1001", " 1001", "1 001", "1\u00a0001", "1\u202f001", "01001"]) {
      expect(typedCountMatches(ok, 1001), ok).toBe(true);
    }
    expect(typedCountMatches("0", 0)).toBe(true);
    expect(typedCountMatches("", 0)).toBe(false);
  });
});
