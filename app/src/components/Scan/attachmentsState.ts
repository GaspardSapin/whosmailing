// What the account card says about the attachments pass (spec docs/specs/06-attachments.md section 12.2 point 1),
// derived from the scan summary alone: the pass is opt-in, so "never" is a normal state, not a warning.
import type { ScanSummary } from "@/backend/types";

/** `never`: no pass yet; `current`: the last pass is as recent as the data; `stale`: mail arrived since. */
export type AttachmentsState = "never" | "current" | "stale";

/**
 * The state of the attachments pass of an account whose scan is complete. A pass is stale when it is older than the
 * later of the last full scan and the last sync (new messages have no attachment data).
 */
export function attachmentsState(summary: ScanSummary): AttachmentsState {
  const doneAt = summary.attachmentsDoneAt;
  if (doneAt === null) return "never";
  const dataAt = Math.max(summary.lastScanAt ?? 0, summary.lastSyncAt ?? 0);
  return doneAt < dataAt ? "stale" : "current";
}
