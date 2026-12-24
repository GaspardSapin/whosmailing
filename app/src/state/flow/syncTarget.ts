// Which account the sidebar's sync button acts on: a pure function from what the UI knows to "this account" or the
// reason the button is disabled. Same guards as the button of the account card (`ScanButton`).
import type { BackendInfo, ConnectedAccount } from "@/backend/types";
import type { LocaleKey } from "@/locale/fr";
import { useAccounts } from "../stores/accounts";
import { useBackend } from "../stores/backend";
import { isRunningScan, useScan } from "../stores/scan";
import { useView } from "../stores/view";

/** The account to sync, or the locale key that says why none can be. */
export type SyncTarget =
  | { readonly ok: true; readonly accountId: number }
  | { readonly ok: false; readonly reason: LocaleKey };

export interface SyncTargetInput {
  /** The scan backend exists (desktop build). */
  readonly backendPresent: boolean;
  /** The data on screen; `null` before the first load. */
  readonly info: BackendInfo | null;
  /** The mailbox ids of the view (`null` = every account). */
  readonly sources: readonly number[] | null;
  /** The connected accounts, with the summary of their scan. */
  readonly connected: readonly ConnectedAccount[];
  /** A scan, a sync, an attachments pass or a Trash move run is starting or working. */
  readonly runActive: boolean;
}

/** Resolves the account a sync would act on: desktop, an account, only one on screen, its scan, its access, no run. */
export function resolveSyncTarget(input: SyncTargetInput): SyncTarget {
  const no = (reason: LocaleKey): SyncTarget => ({ ok: false, reason });
  if (!input.backendPresent) return no("accounts.desktopOnly");
  if (input.connected.length === 0) return no("sidebar.sync.noAccount");
  const info = input.info;
  // Demo data on screen belongs to no account.
  if (info === null || info.source.kind !== "database") return no("sidebar.sync.noScan");
  const wanted = input.sources;
  const viewed = info.accounts.filter(
    (a) => wanted === null || wanted.length === 0 || a.sources.some((s) => wanted.includes(s)),
  );
  if (viewed.length > 1) return no("sidebar.sync.severalAccounts");
  const only = viewed[0];
  if (only === undefined) return no("sidebar.sync.noScan");
  const account = input.connected.find((c) => c.id === only.id);
  if (account === undefined) return no("sidebar.sync.notConnected");
  if (account.scan?.complete !== true) return no("sidebar.sync.noScan");
  if (account.credentials === "missing") return no("sidebar.sync.reconnect");
  if (account.credentials === "rejected") return no("accounts.rejectedHint");
  if (input.runActive) return no("sidebar.sync.running");
  return { ok: true, accountId: account.id };
}

/** The target of the current screen, read live. */
export function useSyncTarget(): SyncTarget {
  const backendPresent = useScan((s) => s.backend !== null);
  const info = useBackend((s) => s.info);
  const sources = useView((s) => s.sources);
  const connected = useAccounts((s) => s.connected);
  const runActive = useScan((s) => s.starting || isRunningScan(s.status.phase));
  return resolveSyncTarget({ backendPresent, info, sources, connected, runActive });
}
