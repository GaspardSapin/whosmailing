// The Web Worker that owns the wasm engine (spec docs/specs/02-ui.md section 4.2).
// It receives a compiled `WebAssembly.Module` (never a URL) and, once the engine is instantiated,
// removes every network API from its scope: the worker cannot reach the network. ESLint bans those
// identifiers in this folder; the web build's CSP (`connect-src 'self'`) is the second layer.
import initWasm, * as wasm from "../../../wasm-pkg/whosmailing_wasm.js";
import { BackendFailure, toBackendError } from "../backend";
import { createEngine, type Engine } from "../engine";
import type { FromWorker, ToWorker } from "./protocol";

interface WorkerScope {
  onmessage: ((ev: MessageEvent<ToWorker>) => void) | null;
  postMessage(message: FromWorker): void;
  navigator?: object;
}
const scope = self as unknown as WorkerScope & Record<string, unknown>;

/** Names redefined as `undefined` once the engine is loaded. */
const NETWORK_NAMES = ["fetch", "XMLHttpRequest", "WebSocket", "EventSource", "importScripts"];

function removeNetwork(): void {
  for (const name of NETWORK_NAMES) {
    try {
      Object.defineProperty(scope, name, {
        value: undefined,
        writable: false,
        configurable: false,
      });
    } catch {
      // Already non-configurable: nothing more to do.
    }
  }
  if (scope.navigator) {
    try {
      Object.defineProperty(scope.navigator, "sendBeacon", {
        value: undefined,
        writable: false,
        configurable: false,
      });
    } catch {
      // WorkerNavigator has no sendBeacon: the property is only a belt for exotic runtimes.
    }
  }
}

let engine: Engine | null = null;

async function handle(m: ToWorker): Promise<string> {
  if (m.op === "init") {
    if (!engine) {
      await initWasm({ module_or_path: m.module });
      engine = createEngine(wasm);
      removeNetwork();
    }
    return engine.initText(JSON.stringify(m.config));
  }
  if (!engine) {
    throw new BackendFailure({
      code: "notInitialized",
      message: "the engine is not loaded yet",
      details: null,
    });
  }
  return engine.callText(m.op, m.payload);
}

scope.onmessage = (ev) => {
  const m = ev.data;
  handle(m).then(
    (ok) => scope.postMessage({ id: m.id, ok }),
    (e: unknown) => scope.postMessage({ id: m.id, err: toBackendError(e) }),
  );
};
