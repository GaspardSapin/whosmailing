// The French text of a reason the Trash move is unavailable (`trash.disabled.<reason>`), shared by the detail
// button and the header card.
import { t } from "@/locale";
import type { LocaleKey } from "@/locale/fr";
import type { TrashDisabledReason } from "@/state/flow/trashTarget";

const REASON_KEYS: Record<TrashDisabledReason, LocaleKey> = {
  browser: "trash.disabled.browser",
  demo: "trash.disabled.demo",
  noScan: "trash.disabled.noScan",
  severalAccounts: "trash.disabled.severalAccounts",
  running: "trash.disabled.running",
};

/** The French text of a disabled reason. */
export function disabledReasonText(reason: TrashDisabledReason): string {
  return t(REASON_KEYS[reason]);
}
