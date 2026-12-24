// `make bench-wasm`: the wasm engine in Node on the 1,000,000-message demo, the query shapes of
// spec 01 section 8 at the UI's limit (200). Writes docs/bench/<date>-wasm-node-<os>-<arch>.json.
// Needs `make wasm-pkg`. Times are milliseconds; `p50` is the lower median of the iterations.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { arch, cpus, platform } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";

const COUNT = 1_000_000;
const ITERATIONS = 20;
const LIMIT = 200;
const pkg = fileURLToPath(new URL("../wasm-pkg/", import.meta.url));
const root = fileURLToPath(new URL("../../", import.meta.url));

if (!existsSync(`${pkg}whosmailing_wasm.js`) || !existsSync(`${pkg}whosmailing_wasm_bg.wasm`)) {
  console.error("app/wasm-pkg is missing: run `make wasm-pkg`");
  process.exit(1);
}

const glue = await import(pathToFileURL(`${pkg}whosmailing_wasm.js`).href);
const wasmBytes = readFileSync(`${pkg}whosmailing_wasm_bg.wasm`);
const exports_ = glue.initSync({ module: wasmBytes });

function unwrap(text) {
  if (text.startsWith('{"ok":')) return text.slice(6, -1);
  throw new Error(`engine error: ${text.slice(0, 300)}`);
}

const query = (groupBy, extra = {}) => ({
  surface: "size",
  box: "all",
  read: "all",
  sources: [],
  groupBy,
  path: [],
  search: null,
  limit: LIMIT,
  sort: "surface",
  descending: true,
  generation: null,
  ...extra,
});

const lowerMedian = (xs) => [...xs].sort((a, b) => a - b)[Math.floor((xs.length - 1) / 2)];
const round = (x) => Math.round(x * 1000) / 1000;

// init: three reloads, the last one is what the queries run on.
const initRuns = [];
const config = JSON.stringify({ source: "demo", demoCount: COUNT, demoSeed: null });
for (let i = 0; i < 3; i++) {
  const t0 = performance.now();
  const reply = glue.init(config);
  initRuns.push(performance.now() - t0);
  unwrap(reply);
}

const call = (op, payload) => unwrap(glue.call(op, JSON.stringify(payload)));
const root_ = JSON.parse(call("queryLevel", query(["domain", "sender", "message"])));
const top = { axis: "domain", key: root_.nodes[0].key };

const shapes = [
  ["level/domain", "queryLevel", query(["domain", "message"])],
  ["level/sender", "queryLevel", query(["sender", "message"])],
  ["level/subdomain", "queryLevel", query(["subdomain", "message"])],
  ["level/year", "queryLevel", query(["year", "message"])],
  ["level/label", "queryLevel", query(["label", "message"])],
  [
    "level/message_top_domain",
    "queryLevel",
    query(["domain", "message"], { path: [top], generation: root_.generation }),
  ],
  ["drill/domain_sender", "queryLevel", query(["domain", "sender", "message"], { path: [top] })],
  [
    "filter/unread_sent_domain",
    "queryLevel",
    query(["domain", "message"], { box: "sent", read: "unread" }),
  ],
  ["search/sender_gmail", "queryLevel", query(["sender", "message"], { search: "gmail" })],
  ["detail/top_domain", "nodeDetail", { query: query(["domain", "sender", "message"]), node: top }],
];

const queries = [];
for (const [name, op, payload] of shapes) {
  const text = JSON.stringify(payload);
  const times = [];
  const parses = [];
  let bytes = 0;
  for (let i = 0; i < ITERATIONS + 2; i++) {
    const t0 = performance.now();
    const out = unwrap(glue.call(op, text));
    const t1 = performance.now();
    JSON.parse(out);
    const t2 = performance.now();
    if (i >= 2) {
      // two warm-up runs
      times.push(t1 - t0);
      parses.push(t2 - t1);
    }
    bytes = out.length;
  }
  queries.push({
    name,
    p50_ms: round(lowerMedian(times)),
    max_ms: round(Math.max(...times)),
    parse_p50_ms: round(lowerMedian(parses)),
    json_bytes: bytes,
  });
  console.log(
    `${name.padEnd(28)} p50 ${round(lowerMedian(times)).toString().padStart(8)} ms  max ${round(
      Math.max(...times),
    )
      .toString()
      .padStart(8)} ms  ${bytes} B`,
  );
}

const os = platform() === "win32" ? "windows" : platform() === "darwin" ? "macos" : "linux";
const cpu = arch() === "x64" ? "x86_64" : arch() === "arm64" ? "aarch64" : arch();
const date = new Date();
const stamp = `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
const slowest = Math.max(...queries.map((q) => q.max_ms));
const result = {
  count: COUNT,
  limit: LIMIT,
  iterations: ITERATIONS,
  runtime: `node ${process.version}`,
  engine_version: glue.version(),
  // Never the processor model, the memory size or the system build: results are published with the source.
  machine: `${os} ${cpu}, ${cpus().length} threads`,
  wasm_bytes: wasmBytes.length,
  wasm_memory_mb: round(exports_.memory.buffer.byteLength / 1e6),
  init_ms: round(initRuns[initRuns.length - 1]),
  init_runs_ms: initRuns.map(round),
  queries,
  targets: {
    query_lt_120ms: slowest < 120,
    level_json_lt_80kb: queries
      .filter((q) => q.name.startsWith("level/"))
      .every((q) => q.json_bytes < 80_000),
    wasm_lt_4mb: wasmBytes.length < 4_000_000,
  },
};

const dir = `${root}docs/bench/`;
mkdirSync(dir, { recursive: true });
const file = `${dir}${stamp}-wasm-node-${os}-${cpu}.json`;
writeFileSync(file, `${JSON.stringify(result, null, 2)}\n`);
console.log(
  `init ${result.init_ms} ms, wasm ${wasmBytes.length} B, memory ${result.wasm_memory_mb} MB`,
);
console.log(`recorded ${file}`);
if (!Object.values(result.targets).every(Boolean)) {
  console.error("a target was missed", result.targets);
  process.exitCode = 1;
}
