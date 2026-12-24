// Build-time constants injected by vite.config.ts (`define`). A new constant is declared here
// and in `define`.

/** Which backend module `createBackend` loads: set by the Vite mode (web = wasm, tauri, mock). */
declare const __BACKEND__: "tauri" | "wasm" | "mock";
