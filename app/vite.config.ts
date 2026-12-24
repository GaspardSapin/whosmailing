// Vite configuration (spec docs/specs/02-ui.md section 12.3).
// Modes: `web` (default; wasm backend), `tauri` (no wasm, no @tauri-apps/api in the web build),
// `mock` (the TypeScript mock backend). The CSP <meta> is injected into every
// `vite build` except the tauri one, where the desktop shell sets the CSP (tauri.conf.json).
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { defineConfig, type Plugin } from "vite";

type Backend = "tauri" | "wasm" | "mock";

function backendOf(mode: string): Backend {
  if (mode === "tauri") return "tauri";
  if (mode === "mock") return "mock";
  return "wasm"; // `web`, and Vite's own `development` / `production` / `test` modes
}

// 'wasm-unsafe-eval' is needed to compile the wasm engine; connect-src 'self' lets the page fetch
// the .wasm file (the worker itself has no network, spec section 4.2).
const WEB_CSP = [
  "default-src 'none'",
  "script-src 'self' 'wasm-unsafe-eval'",
  "worker-src 'self'",
  "connect-src 'self'",
  "style-src 'self'",
  "font-src 'self'",
  "img-src 'self'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
].join("; ");

function cspMeta(): Plugin {
  return {
    name: "whosmailing-csp-meta",
    apply: "build",
    transformIndexHtml: {
      order: "post",
      handler() {
        return [
          {
            tag: "meta",
            attrs: { "http-equiv": "Content-Security-Policy", content: WEB_CSP },
            injectTo: "head-prepend",
          },
        ];
      },
    },
  };
}

export default defineConfig(({ mode }) => {
  const backend = backendOf(mode);
  return {
    plugins: [react(), ...(backend === "tauri" ? [] : [cspMeta()])],
    define: { __BACKEND__: JSON.stringify(backend) },
    resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
    server: { host: "127.0.0.1", port: 5173, strictPort: true },
    worker: { format: "es" },
    build: { assetsInlineLimit: 0 }, // no data: URIs, so the CSP needs no `data:`
  };
});
