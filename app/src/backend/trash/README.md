# app/src/backend/trash

## Purpose
The Trash move seam of step 7 (spec `docs/specs/07-trash.md` (working notes, not published) sections 9 and
11.1): what the UI can ask about moving mail to Gmail's Trash. Separate from `Backend`; desktop only
(`createTrashBackend()` is `null` in browser mode). The webview names only an account, a `Query`, a `PathStep`, a
batch id and a confirm code. Progress and stop reuse the scan seam (`scan_status`, `scan_cancel`).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `index.ts` | module | `TrashBackend` (plan, batches, apply) and `createTrashBackend()` by `__BACKEND__` |
| `trash.tauri.ts`, `trash.tauri.test.ts` | transport | `trash_plan { request }`, `trash_batches { accountId }`, `trash_apply { request }` |
| `trash.mock.ts`, `trash.mock.test.ts` | mock | deterministic fake on a clock; `?trash=plan\|planempty\|plantoolarge\|planexpired\|verifying\|verifygone\|mismatch\|confirm\|confirmlarge\|awaiting\|declined\|unprotected\|platform\|applying\|done\|partial\|stopped\|failed\|refused\|movesunsupported\|trashhidden\|busy\|desktoponly\|demo` (and `&reason=` for `refused`); nothing is ever moved |
| `mockSwitch.ts` | module | the URL switch, read by the mock data and accounts backends too (any scenario but `demo`/`desktoponly` presents a scanned account's database) |
| `mockSlot.ts` | module | the scan slot shared with the mock scan backend, so `scan_status` and `scan_cancel` answer for a Trash move run |

## Entry points
`import { createTrashBackend, type TrashBackend } from "@/backend/trash"`; `@/state/stores/trash` is the only caller.

## Dependencies
`@/backend/backend`, `@/backend/scan/scan.mock` (mock only), wire types from `@/backend/types`, `@tauri-apps/api` (Tauri build only).

## Tests / usage
```sh
npm test --prefix app -- src/backend/trash
npm run dev:mock --prefix app   # then ?trash=confirm, ?trash=confirmlarge ... on the URL
```
