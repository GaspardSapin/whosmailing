// Types of the wasm-bindgen output (`make wasm-pkg` writes app/wasm-pkg, which is git-ignored), so that
// `tsc` passes on a fresh checkout before the package is built. The real `whosmailing_wasm.d.ts` has the
// same shape.
declare module "*/wasm-pkg/whosmailing_wasm.js" {
  export function init(config_json: string): string;
  export function call(op: string, payload_json: string): string;
  export function version(): string;
  export function initSync(module: { module: BufferSource | WebAssembly.Module }): unknown;
  export default function init_wasm(module: {
    module_or_path: BufferSource | WebAssembly.Module;
  }): Promise<unknown>;
}
