import type { TrashSummary } from "@/backend/types";

/**
 * Messages of the batch that no run recorded as moved, gone, protected or failed: the batch total minus those four.
 * They are still to move, or were sent and not yet observed (a run stopped during the observation leaves such
 * items; the page cannot tell the two apart), so the text says "to move or to check", never "not attempted". `null` when the total is unknown (no run status, a hostile or incoherent number), and
 * for 0: the page says nothing rather than guess.
 *
 * @param total Items in the WHOLE batch (`itemsTotal` of the run status, every run since the plan, not the items still
 *   open at the last verification), because the summary counts the whole batch; `null` or not a non-negative integer
 *   is unknown.
 * @param summary How the run ended.
 * @returns The number of messages still to move or to check, or `null` when there is nothing to say.
 */
export function untreated(total: number | null, summary: TrashSummary | null): number | null {
  if (total === null || summary === null || !Number.isSafeInteger(total) || total < 0) return null;
  const parts = [summary.moved, summary.gone, summary.protected, summary.failed];
  if (!parts.every((v) => Number.isSafeInteger(v) && v >= 0)) return null;
  const rest = total - summary.moved - summary.gone - summary.protected - summary.failed;
  return rest > 0 && rest <= total ? rest : null;
}
