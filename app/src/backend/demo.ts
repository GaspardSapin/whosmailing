// Browser backend: the wasm engine in a Web Worker (spec docs/specs/02-ui.md section 4.2).
//
// The main thread compiles the wasm file (it is the only side with network access: the page's CSP
// `connect-src 'self'`), posts the compiled `WebAssembly.Module` to the worker and exchanges JSON
// text with it. Every reply is correlated by `id`; a worker crash rejects every pending call with
// `backendUnavailable`. The worker is created once per backend and terminated by `dispose()`
// (also on Vite HMR), so no orphan survives a hot reload.
import wasmUrl from "../../wasm-pkg/whosmailing_wasm_bg.wasm?url";
import { BackendFailure, toBackendError, type Backend } from "./backend";
import type { FromWorker, ToWorker } from "./worker/protocol";
import type { BackendInfo, InitConfig, LevelResult, NodeDetail, PathStep, Query } from "./types";

const DIGITS = /^\d{1,10}$/;

/**
 * Applies the URL options of the browser demo to an `init` request: `?count=N`, `?seed=N` (decimal)
 * and, in development builds only, `?source=contract`. Options never override a value the caller set
 * explicitly, and anything unreadable is ignored (the bridge rejects out-of-range values itself).
 */
export function resolveInitConfig(config: InitConfig, search: string, dev: boolean): InitConfig {
  if (config.source !== "auto") return config;
  const params = new URLSearchParams(search);
  const next: InitConfig = { ...config };
  if (dev && params.get("source") === "contract") next.source = "contract";
  const count = params.get("count");
  if (next.demoCount === null && count !== null && DIGITS.test(count)) {
    next.demoCount = Number(count);
  }
  const seed = params.get("seed");
  if (next.demoSeed === null && seed !== null && DIGITS.test(seed)) next.demoSeed = seed;
  return next;
}

function unavailable(message: string): BackendFailure {
  return new BackendFailure({ code: "backendUnavailable", message, details: null });
}

type Pending = { resolve: (text: string) => void; reject: (e: unknown) => void };
type Request =
  | { op: "init"; module: WebAssembly.Module; config: InitConfig }
  | {
      op: "queryLevel" | "nodeDetail";
      payload: string;
    };

async function compileWasm(): Promise<WebAssembly.Module> {
  try {
    return await WebAssembly.compileStreaming(fetch(wasmUrl));
  } catch {
    // A server that does not send `application/wasm` refuses the streaming path.
    const response = await fetch(wasmUrl);
    if (!response.ok) throw new Error(`wasm download failed (${response.status})`);
    return WebAssembly.compile(await response.arrayBuffer());
  }
}

class DemoBackend implements Backend {
  readonly mode = "wasm" as const;
  private worker: Worker | null = null;
  private modulePromise: Promise<WebAssembly.Module> | null = null;
  private readonly pending = new Map<number, Pending>();
  private nextId = 1;

  private ensureWorker(): Worker {
    if (this.worker) return this.worker;
    const worker = new Worker(new URL("./worker/worker.ts", import.meta.url), { type: "module" });
    worker.onmessage = (ev: MessageEvent<FromWorker>) => this.onReply(ev.data);
    worker.onerror = () => this.crash("the worker failed");
    worker.onmessageerror = () => this.crash("the worker sent an unreadable message");
    this.worker = worker;
    return worker;
  }

  private onReply(reply: FromWorker): void {
    const entry = this.pending.get(reply.id);
    if (!entry) return;
    this.pending.delete(reply.id);
    if ("err" in reply) entry.reject(new BackendFailure(reply.err));
    else entry.resolve(reply.ok);
  }

  /** Terminates the worker and rejects every pending call; the next `init` starts a new worker. */
  private crash(message: string): void {
    this.worker?.terminate();
    this.worker = null;
    const failure = unavailable(message);
    for (const entry of this.pending.values()) entry.reject(failure);
    this.pending.clear();
  }

  private post(request: Request): Promise<string> {
    const worker = this.worker;
    if (!worker) return Promise.reject(unavailable("the engine is not running"));
    const id = this.nextId++;
    return new Promise<string>((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      try {
        worker.postMessage({ id, ...request } satisfies ToWorker);
      } catch (e) {
        this.pending.delete(id);
        reject(unavailable(e instanceof Error ? e.message : "postMessage failed"));
      }
    });
  }

  async init(config: InitConfig): Promise<BackendInfo> {
    try {
      this.ensureWorker();
      this.modulePromise ??= compileWasm();
      const module = await this.modulePromise;
      const resolved = resolveInitConfig(
        config,
        globalThis.location?.search ?? "",
        import.meta.env.DEV,
      );
      const started = performance.now();
      const text = await this.post({ op: "init", module, config: resolved });
      const info = JSON.parse(text) as BackendInfo;
      return { ...info, loadMs: Math.round(performance.now() - started) };
    } catch (e) {
      if (e instanceof BackendFailure) throw e;
      this.modulePromise = null; // retry downloads again
      throw unavailable(toBackendError(e).message);
    }
  }

  async queryLevel(query: Query): Promise<LevelResult> {
    return JSON.parse(await this.post({ op: "queryLevel", payload: JSON.stringify(query) }));
  }

  async nodeDetail(query: Query, node: PathStep): Promise<NodeDetail> {
    return JSON.parse(
      await this.post({ op: "nodeDetail", payload: JSON.stringify({ query, node }) }),
    );
  }

  dispose(): void {
    this.crash("the backend was disposed");
  }
}

const created = new Set<DemoBackend>();

export async function createDemoBackend(): Promise<Backend> {
  const backend = new DemoBackend();
  created.add(backend);
  return backend;
}

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    for (const backend of created) backend.dispose();
    created.clear();
  });
}
