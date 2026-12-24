// Loads the real wasm engine in Node (tests and tools; never part of a browser bundle).
// Needs `make wasm-pkg` first.
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createEngine, type Engine, type WasmExports } from "../engine";

const PKG_DIR = fileURLToPath(new URL("../../../wasm-pkg/", import.meta.url));

interface Glue extends WasmExports {
  initSync(module: { module: BufferSource | WebAssembly.Module }): unknown;
}

/** `true` when `app/wasm-pkg` has been built. */
export function wasmPackageExists(): boolean {
  return (
    existsSync(`${PKG_DIR}whosmailing_wasm.js`) && existsSync(`${PKG_DIR}whosmailing_wasm_bg.wasm`)
  );
}

/**
 * Instantiates the engine synchronously from `app/wasm-pkg` (one instance per module registry:
 * its state is the loaded session). Throws "run `make wasm-pkg`" when the package is missing.
 */
export async function loadNodeEngine(): Promise<Engine> {
  if (!wasmPackageExists()) {
    throw new Error("app/wasm-pkg is missing: run `make wasm-pkg`");
  }
  const glue = (await import(
    /* @vite-ignore */ pathToFileURL(`${PKG_DIR}whosmailing_wasm.js`).href
  )) as Glue;
  glue.initSync({ module: readFileSync(`${PKG_DIR}whosmailing_wasm_bg.wasm`) });
  return createEngine(glue);
}
