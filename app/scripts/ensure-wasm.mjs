// `npm run dev` runs this as the `predev` hook (spec docs/specs/02-ui.md section 12.3): the browser
// demo needs the wasm engine built by `make wasm-pkg` into app/wasm-pkg (git-ignored).
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

const dir = fileURLToPath(new URL("../wasm-pkg/", import.meta.url));
const missing = ["whosmailing_wasm.js", "whosmailing_wasm_bg.wasm"].filter(
  (f) => !existsSync(dir + f),
);

if (missing.length > 0) {
  console.error(
    `app/wasm-pkg is missing ${missing.join(", ")}: run \`make wasm-pkg\` (or \`make dev\`, which builds it).`,
  );
  process.exit(1);
}
