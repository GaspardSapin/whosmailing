// ESLint flat config (spec docs/specs/02-ui.md sections 4.2, 9 and 11).
//  - HTML injection, dynamic code and navigation are banned everywhere in src.
//  - The wasm worker and engine.ts may not name a network API ("the worker has no network").
import reactHooks from "eslint-plugin-react-hooks";
import { defineConfig } from "eslint/config";
import tseslint from "typescript-eslint";

const html = "HTML injection is banned: untrusted text goes through <Text> (spec section 9, 11).";

// Shared by the global block and the worker block (a later `no-restricted-syntax` replaces the
// earlier one, it does not merge).
const BASE_SYNTAX = [
  { selector: "JSXAttribute[name.name='dangerouslySetInnerHTML']", message: html },
  { selector: "MemberExpression[property.name='innerHTML']", message: html },
  { selector: "MemberExpression[property.name='outerHTML']", message: html },
  { selector: "CallExpression[callee.property.name='insertAdjacentHTML']", message: html },
  {
    selector: "CallExpression[callee.object.name='document'][callee.property.name='write']",
    message: html,
  },
  {
    selector: "CallExpression[callee.object.name='document'][callee.property.name='writeln']",
    message: html,
  },
  {
    selector: "CallExpression[callee.object.name='window'][callee.property.name='open']",
    message: "window.open is banned: the app opens no window and has no link (spec section 9).",
  },
  {
    selector: "JSXOpeningElement[name.name='a']",
    message: "<a> is banned: the app has no link and no navigation (spec section 9).",
  },
];

const NETWORK_GLOBALS = ["fetch", "XMLHttpRequest", "WebSocket", "EventSource", "importScripts"];
const networkMessage = "The wasm worker and engine.ts have no network access (spec section 4.2).";

export default defineConfig([
  {
    ignores: [
      "dist/**",
      "wasm-pkg/**",
      "node_modules/**",
      "src-tauri/**",
      "src/backend/generated/**",
    ],
  },
  tseslint.configs.recommended,
  { ...reactHooks.configs.flat.recommended, files: ["src/**/*.{ts,tsx}"] },
  {
    files: ["src/**/*.{ts,tsx}", "*.ts"],
    rules: {
      "no-eval": "error",
      "no-implied-eval": "error",
      "no-new-func": "error",
      "no-restricted-syntax": ["error", ...BASE_SYNTAX],
    },
  },
  {
    files: ["src/backend/worker/**/*.{ts,tsx}", "src/backend/engine.ts"],
    rules: {
      "no-restricted-globals": [
        "error",
        ...NETWORK_GLOBALS.map((name) => ({ name, message: networkMessage })),
      ],
      "no-restricted-syntax": [
        "error",
        ...BASE_SYNTAX,
        {
          selector: "MemberExpression[object.name='navigator'][property.name='sendBeacon']",
          message: networkMessage,
        },
      ],
    },
  },
]);
