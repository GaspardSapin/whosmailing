// The engine: plain TypeScript around the three wasm exports (spec docs/specs/02-ui.md section 4.2).
// It parses the envelopes (`{"ok": ...}` / `{"error": ...}`) and throws `BackendFailure`. It has no
// DOM and no network (ESLint bans the network globals here), so it runs unchanged in the Web Worker,
// in Node (tests, bench) and behind `createEngineBackend`.
import { BackendFailure, toBackendError, type Backend } from "./backend";
import type { BackendInfo, InitConfig, LevelResult, NodeDetail, PathStep, Query } from "./types";

/** The three `wasm-bindgen` exports of `crates/wasm` (what `app/wasm-pkg/whosmailing_wasm.js` exports). */
export interface WasmExports {
  init(configJson: string): string;
  call(op: string, payloadJson: string): string;
  version(): string;
}

/** The operations a `call` accepts. */
export type CallOp = "queryLevel" | "nodeDetail";

export interface Engine {
  /** Version of the engine (the bridge crate). */
  version(): string;
  /** `init`, envelope unwrapped, JSON text of the `BackendInfo`. Throws a `BackendFailure`. */
  initText(configJson: string): string;
  /** `call`, envelope unwrapped, JSON text of the result. Throws a `BackendFailure`. */
  callText(op: CallOp, payloadJson: string): string;
  /** `init` without unwrapping: the whole envelope text (contract tests). */
  initEnvelope(configJson: string): string;
  /** `call` without unwrapping, for any `op` (contract tests of the unknown-op error). */
  callEnvelope(op: string, payloadJson: string): string;
  init(config: InitConfig): BackendInfo;
  queryLevel(query: Query): LevelResult;
  nodeDetail(query: Query, node: PathStep): NodeDetail;
}

const OK_PREFIX = '{"ok":';
const ERR_PREFIX = '{"error":';

/**
 * Unwraps an envelope without parsing the result: the bridge writes exactly `{"ok":` + value + `}`,
 * so the inner JSON text of a level (up to about 80 KB) is sliced, not re-serialized. An error
 * envelope is parsed (it is small) and thrown as a `BackendFailure`.
 */
export function unwrapEnvelope(text: string): string {
  if (text.startsWith(OK_PREFIX) && text.endsWith("}")) {
    return text.slice(OK_PREFIX.length, -1);
  }
  if (text.startsWith(ERR_PREFIX) && text.endsWith("}")) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text.slice(ERR_PREFIX.length, -1));
    } catch {
      throw unavailable("unreadable error envelope");
    }
    throw new BackendFailure(toBackendError(parsed));
  }
  throw unavailable("unknown envelope shape");
}

function unavailable(message: string): BackendFailure {
  return new BackendFailure({ code: "backendUnavailable", message, details: null });
}

/** A JS exception out of wasm (a trap after a Rust panic, an out-of-memory) is `backendUnavailable`. */
function guard<T>(run: () => T): T {
  try {
    return run();
  } catch (e) {
    if (e instanceof BackendFailure) throw e;
    throw unavailable(e instanceof Error ? e.message : "wasm call failed");
  }
}

export function createEngine(wasm: WasmExports): Engine {
  const initText = (configJson: string): string =>
    guard(() => unwrapEnvelope(wasm.init(configJson)));
  const callText = (op: CallOp, payloadJson: string): string =>
    guard(() => unwrapEnvelope(wasm.call(op, payloadJson)));
  return {
    version: () => guard(() => wasm.version()),
    initText,
    callText,
    initEnvelope: (configJson) => guard(() => wasm.init(configJson)),
    callEnvelope: (op, payloadJson) => guard(() => wasm.call(op, payloadJson)),
    init: (config) => JSON.parse(initText(JSON.stringify(config))) as BackendInfo,
    queryLevel: (query) => JSON.parse(callText("queryLevel", JSON.stringify(query))) as LevelResult,
    nodeDetail: (query, node) =>
      JSON.parse(callText("nodeDetail", JSON.stringify({ query, node }))) as NodeDetail,
  };
}

/**
 * A `Backend` over an in-thread engine (Node tests, the headless session). The browser build uses
 * `demo.ts`, which runs the same engine in a Web Worker. `loadMs` is measured here (the wasm side
 * reports 0).
 */
export function createEngineBackend(engine: Engine): Backend {
  return {
    mode: "wasm",
    init: async (config) => {
      const started = performance.now();
      const info = engine.init(config);
      return { ...info, loadMs: Math.round(performance.now() - started) };
    },
    queryLevel: async (query) => engine.queryLevel(query),
    nodeDetail: async (query, node) => engine.nodeDetail(query, node),
    dispose: () => {},
  };
}
