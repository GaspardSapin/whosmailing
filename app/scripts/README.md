# app/scripts

## Purpose
Tooling of the UI workspace that is not part of the shipped application.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `check_npm_licenses.py` | script (Python 3, standard library) | reads `../package-lock.json` and fails when a package has a missing, unknown or non-allowed license (allow-list and rules in its docstring, spec `02-ui.md` section 12.2); prints production and development counts |
| `ensure-wasm.mjs` | script (Node) | `npm run dev` runs it as the `predev` hook: it exits 1 with "run `make wasm-pkg`" when `wasm-pkg/whosmailing_wasm.js` or `whosmailing_wasm_bg.wasm` is missing |
| `bench-wasm.mjs` | script (Node) | `make bench-wasm`: loads the wasm engine in Node, builds the 1M demo, times 10 query shapes (20 iterations after two warm-up runs, limit 200) and writes `docs/bench/<date>-wasm-node-<os>-<arch>.json`; needs `make wasm-pkg` |

## Entry points
- `python app/scripts/check_npm_licenses.py` (also run by `make ui-check`).
- `node app/scripts/ensure-wasm.mjs` (the `predev` hook of `npm run dev`), `node app/scripts/bench-wasm.mjs` (`make bench-wasm`).

## Dependencies
Python 3 standard library only for the license check, a lockfile of version 3 (`npm install` writes one). The two `.mjs` scripts use Node built-ins only and need `app/wasm-pkg` (`make wasm-pkg`).

## Tests / usage
```sh
python app/scripts/check_npm_licenses.py   # exit 0 = all licenses allowed, 1 = a package failed, 2 = no readable lockfile
node app/scripts/ensure-wasm.mjs           # exit 0 when app/wasm-pkg holds the engine, 1 otherwise
make bench-wasm                            # after make wasm-pkg: about a minute, writes the JSON of today
```
