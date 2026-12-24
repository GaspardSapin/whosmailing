// Vitest configuration (spec docs/specs/02-ui.md sections 13 and 15): two projects over the shared
// Vite config (alias, define, plugins).
//   unit     src/**/*.test.{ts,tsx} except *.headless.test.ts, jsdom
//   headless src/**/*.headless.test.ts, Node (the real wasm engine, no DOM)
// `vitest run` exits 1 when a project finds no test file: an empty suite never passes silently.
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config.ts";

// Setup file of the `unit` project: jest-dom matchers, cleanup, jsdom stubs.
const setupFile = fileURLToPath(new URL("./src/test/setup.ts", import.meta.url));

export default defineConfig((env) =>
  mergeConfig(viteConfig(env), {
    test: {
      projects: [
        {
          extends: true,
          test: {
            name: "unit",
            environment: "jsdom",
            include: ["src/**/*.test.{ts,tsx}"],
            exclude: ["src/**/*.headless.test.ts", "node_modules/**"],
            setupFiles: existsSync(setupFile) ? [setupFile] : [],
          },
        },
        {
          extends: true,
          test: {
            name: "headless",
            environment: "node",
            include: ["src/**/*.headless.test.ts"],
            exclude: ["node_modules/**"],
          },
        },
      ],
    },
  }),
);
