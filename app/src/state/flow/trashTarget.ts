// Where the Trash move can act (spec docs/specs/07-trash.md section 11.2, "desktop and account source only"): a pure
// function from what the UI knows to "this account" or the reason the button is disabled. The engine re-derives
// everything it relies on (invariant I43); this only decides what the page offers.
import type { BackendInfo, ConnectedAccount } from "@/backend/types";
import { useAccounts } from "../stores/accounts";
import { useBackend } from "../stores/backend";
import { useTrash } from "../stores/trash";
import { isRunningScan, useScan } from "../stores/scan";
import { useView } from "../stores/view";

/** Why the Trash move is unavailable (each has a French text, `trash.disabled.<reason>`). */
export type TrashDisabledReason = "browser" | "demo" | "noScan" | "severalAccounts" | "running";

/** An account the Trash move can act on, or the reason it cannot. */
export type TrashTarget =
  | { readonly ok: true; readonly accountId: number }
  | { readonly ok: false; readonly reason: Exclude<TrashDisabledReason, "running"> }
  /** A run works: nothing can be planned, but the batches of this account can still be read. */
  | { readonly ok: false; readonly reason: "running"; readonly accountId: number };

export interface TargetInput {
  /** The Trash move backend exists (desktop build). */
  readonly backendPresent: boolean;
  /** The data on screen; `null` before the first load. */
  readonly info: BackendInfo | null;
  /** The mailbox ids of the view (`null` = every account). */
  readonly sources: readonly number[] | null;
  /** The connected accounts, with the summary of their scan. */
  readonly connected: readonly ConnectedAccount[];
  /** A scan, a sync, an attachments pass or a Trash move run is working. */
  readonly runActive: boolean;
}

/** Resolves the account the Trash move would act on, in the order: browser, demo data, account, scan, a run. */
export function resolveTrashTarget(input: TargetInput): TrashTarget {
  if (!input.backendPresent) return { ok: false, reason: "browser" };
  const info = input.info;
  if (info === null || info.source.kind !== "database") return { ok: false, reason: "demo" };
  const wanted = input.sources;
  const viewed = info.accounts.filter(
    (a) => wanted === null || wanted.length === 0 || a.sources.some((s) => wanted.includes(s)),
  );
  if (viewed.length > 1) return { ok: false, reason: "severalAccounts" };
  const only = viewed[0];
  if (only === undefined) return { ok: false, reason: "noScan" };
  const connected = input.connected.find((c) => c.id === only.id);
  if (connected?.scan?.complete !== true) return { ok: false, reason: "noScan" };
  if (input.runActive) return { ok: false, reason: "running", accountId: only.id };
  return { ok: true, accountId: only.id };
}

/** The target of the current screen: the Trash move backend, the data on screen, the view and the runs, read live. */
export function useTrashTarget(): TrashTarget {
  const backendPresent = useTrash((s) => s.backend !== null);
  const info = useBackend((s) => s.info);
  const sources = useView((s) => s.sources);
  const connected = useAccounts((s) => s.connected);
  const scanRunning = useScan((s) => s.starting || isRunningScan(s.status.phase));
  const flowOpen = useTrash((s) => s.step !== "closed");
  return resolveTrashTarget({
    backendPresent,
    info,
    sources,
    connected,
    runActive: scanRunning || flowOpen,
  });
}
