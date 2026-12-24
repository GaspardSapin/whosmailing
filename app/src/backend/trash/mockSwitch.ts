// The URL switch of the mock Trash move (`?trash=`, spec docs/specs/07-trash.md section 11.4), kept apart from
// the mock backend so that the mock data backend can read it without importing the scan mock.

/** A scenario of the mock, from `?trash=`. */
export type MockTrashScenario =
  | "plan"
  | "planempty"
  | "plantoolarge"
  | "planexpired"
  | "verifying"
  | "verifygone"
  | "mismatch"
  | "confirm"
  | "confirmlarge"
  | "awaiting"
  | "declined"
  | "unprotected"
  | "platform"
  | "applying"
  | "done"
  | "partial"
  | "stopped"
  | "failed"
  | "refused"
  | "movesunsupported"
  | "trashhidden"
  | "busy"
  | "desktoponly"
  | "demo";

/** The account the mock connects (the id of `info.accounts[0]` of the mock data backend). */
export const MOCK_TRASH_ACCOUNT_ID = 1;
/** The address of that account. */
export const MOCK_TRASH_EMAIL = "me@gmail.com";

export const MOCK_TRASH_SCENARIOS: readonly MockTrashScenario[] = [
  "plan",
  "planempty",
  "plantoolarge",
  "planexpired",
  "verifying",
  "verifygone",
  "mismatch",
  "confirm",
  "confirmlarge",
  "awaiting",
  "declined",
  "unprotected",
  "platform",
  "applying",
  "done",
  "partial",
  "stopped",
  "failed",
  "refused",
  "movesunsupported",
  "trashhidden",
  "busy",
  "desktoponly",
  "demo",
];

/** The scenario named by `?trash=`; `null` when the switch is absent or unknown. */
export function trashScenarioFromUrl(): MockTrashScenario | null {
  if (typeof location === "undefined") return null;
  const name = new URLSearchParams(location.search).get("trash");
  return MOCK_TRASH_SCENARIOS.find((s) => s === name) ?? null;
}

/**
 * `true` when the mock data backend should present a database of a scanned account (every scenario but `demo`,
 * `desktoponly` and an absent switch).
 */
export function trashWantsAccountData(scenario: MockTrashScenario | null): boolean {
  return scenario !== null && scenario !== "demo" && scenario !== "desktoponly";
}
