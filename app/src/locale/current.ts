// The language the page shows now. A plain variable, with no import, so that `format/` and `t()` can read it without
// an import cycle. Only `setLanguage` (in `./index`) writes it; French until then, the language of the unit tests.
import type { UiLanguage } from "@/backend/types";

let language: UiLanguage = "fr";

/** The language every lookup and formatter uses. */
export function currentLanguage(): UiLanguage {
  return language;
}

/** Stores the language; use `setLanguage`, which also updates `<html lang dir>`. */
export function storeLanguage(next: UiLanguage): void {
  language = next;
}
