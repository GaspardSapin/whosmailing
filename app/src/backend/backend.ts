// The one TypeScript seam between the UI and the data (spec docs/specs/02-ui.md section 4).
// Frozen by the spec: the UI imports `Backend`, `BackendFailure`,
// `toBackendError` and `ERROR_CODES` from here and the wire types from `@/backend/types`.
import type {
  BackendError,
  BackendInfo,
  InitConfig,
  LevelResult,
  NodeDetail,
  PathStep,
  Query,
} from "./types";

/** What the UI talks to. `tauri` = desktop shell, `wasm` = browser demo, `mock` = dev mock (S3). */
export interface Backend {
  readonly mode: "tauri" | "wasm" | "mock";
  /** Loads the data. Idempotent: a second call reloads. */
  init(config: InitConfig): Promise<BackendInfo>;
  /** One level of the drill-down. Rejects with a {@link BackendFailure}. */
  queryLevel(query: Query): Promise<LevelResult>;
  /** Detail of one node of the level described by `query`. Rejects with a {@link BackendFailure}. */
  nodeDetail(query: Query, node: PathStep): Promise<NodeDetail>;
  /** Releases the worker or the handles. Safe to call twice. */
  dispose(): void;
}

/** The error every backend call rejects with: `error.code` selects the French text (`error.<code>`). */
export class BackendFailure extends Error {
  readonly error: BackendError;
  constructor(error: BackendError) {
    super(error.message);
    this.name = "BackendFailure";
    this.error = error;
  }
}

/**
 * Every code a backend can produce (spec section 5.1), in the order of the spec table. It equals
 * `whosmailing_bridge::ERROR_CODES` (a Rust test compares them). `backendUnavailable` and `desktopOnly` are
 * raised by the frontend only; `busy` is the code of a database lock held by another run. The codes between
 * `internal` and `scanBusy` belong to the accounts of step 3 (spec 03 section 8.2), `scanBusy` and `scanRefused`
 * to the scan of step 4 (spec 04 section 8.2), `trashRefused` to the Trash move of step 7 (spec 07 section 9).
 */
export const ERROR_CODES = [
  "emptyGroupBy",
  "duplicateAxis",
  "messageNotLast",
  "pathTooDeep",
  "pathAxisMismatch",
  "missingGeneration",
  "unknownKey",
  "staleGeneration",
  "sqlite",
  "io",
  "outOfMemory",
  "timeout",
  "schemaTooNew",
  "corrupt",
  "invalidInput",
  "notFound",
  "store",
  "busy",
  "badRequest",
  "notInitialized",
  "unsupported",
  "internal",
  "authNotConfigured",
  "authBusy",
  "authCancelled",
  "authTimedOut",
  "authDenied",
  "authFailed",
  "authRevoked",
  "keyringUnavailable",
  "browserUnavailable",
  "imapAuthFailed",
  "networkUnavailable",
  "tlsFailed",
  "imapProtocol",
  "mailboxNotFound",
  "accountNotFound",
  "invalidEmail",
  "scanBusy",
  "scanRefused",
  "trashRefused",
  "appPasswordFormat",
  "appPasswordRejected",
  "backendUnavailable",
  "desktopOnly",
] as const satisfies readonly string[];

/** One of {@link ERROR_CODES}. `BackendError.code` is typed `string`: an unknown code maps to `error.unknown`. */
export type ErrorCode = (typeof ERROR_CODES)[number];

/** `true` when `code` is one of {@link ERROR_CODES}. */
export function isErrorCode(code: string): code is ErrorCode {
  return (ERROR_CODES as readonly string[]).includes(code);
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null;
}

function normalizeDetails(v: unknown): BackendError["details"] {
  if (!isRecord(v) || Array.isArray(v)) return null;
  const out: Record<string, string | number> = {};
  for (const [k, value] of Object.entries(v)) {
    if (typeof value === "string" || (typeof value === "number" && Number.isFinite(value))) {
      out[k] = value;
    }
  }
  return Object.keys(out).length > 0 ? out : null;
}

/**
 * Any thrown value to a {@link BackendError}. A {@link BackendFailure} gives its error; an object
 * with a string `code` and a string `message` (a serialized Tauri rejection) is kept; a string or an
 * `Error` becomes `internal` (the text goes to `message`, never to the UI); anything else is `internal`.
 */
export function toBackendError(e: unknown): BackendError {
  if (e instanceof BackendFailure) return e.error;
  if (isRecord(e) && typeof e["code"] === "string" && typeof e["message"] === "string") {
    return { code: e["code"], message: e["message"], details: normalizeDetails(e["details"]) };
  }
  if (typeof e === "string") return { code: "internal", message: e, details: null };
  if (e instanceof Error) return { code: "internal", message: e.message, details: null };
  return { code: "internal", message: "unknown error", details: null };
}
