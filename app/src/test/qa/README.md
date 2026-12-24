# app/src/test/qa

## Purpose
Adversarial QA suites of step 2, written from the specs (`docs/specs/02-ui.md`, `docs/specs/00-requirements.md`)
and the public API of the stores, the layout code and the wasm engine. A defect found stays here as a test named
after it (`S2-Q2`, `S2-Q3`); every defect of step 2 is fixed, so no test is skipped.

## Contents
| File | Covers |
|---|---|
| `state.test.ts` | latest-wins scheduler under 200 random schedules; view store under random actions (axes, path, search debounce, hostile indices); the data loop against a backend that validates paths like the model: late answers, `stop()` in flight, errors in the middle of a drill, boot retry after a timeout; regressions S2-Q2 (double drill) and S2-Q3 (raw `{secs}` placeholder) |
| `geometry.test.ts` | treemap layout on random and degenerate inputs, hit-testing at borders, label fitting on NFC/NFD, ZWJ, RTL, Hangul and 1 MiB text, arrow navigation, the French size, number and date formats, locale typography |
| `components.test.tsx` | the keyboard path (list view, Enter twice) that used to reach defect S2-Q2 |
| `fixes.test.tsx` | verification of the fixes: bidi isolation of addresses (S2-1), the drill guard (S2-Q2), no raw placeholder in any error text (S2-Q3), the 256-character search cap (S2-3), with attacks beyond the tests that landed with the fixes |
| `cross.headless.test.ts` | project `headless`: the real wasm engine reproduces the digest of 120 generated queries pinned by `crates/bridge/tests/qa_step2.rs` and `app/src-tauri/tests/qa_shell.rs`; hostile payloads across the wasm boundary; one-million-message timings (printed, asserted under 250 ms) |
| `accounts.state.test.ts` | QA step 3, accounts store: double start, cancel or close while the start is in flight, stale answers after a cancel, no overlapping polls, terminal phases stop the polling, a lost login, a failing poll, overlapping folder loads and disconnects, desktop-only mode |
| `accounts.static.test.ts` | QA step 3: the French strings of spec 03 section 8.3 compared with `fr.ts` row by row, the 17 error codes in spec order in the TypeScript and Rust lists, every code has a text, a source scan of the account UI (no anchor, `window.open`, URL, `fetch`, raw HTML) |
| `accounts.components.test.tsx` | QA step 3: every error code in the dialog, Escape during a login, hostile address and folder names as text, the elapsed bar on odd numbers, the disconnect confirmation |
| `scan.state.test.ts` | QA step 4, scan store: the 500 ms cadence and no overlapping poll, no timer left after done, stopped, failed, an unknown phase or an immediate terminal start, the refresh throttle at exactly 2,000 ms (not 1,500) and only when the count grew, the terminal reload ignoring the throttle, a failing reload as one toast, a stale poll answer after Stop, a dismissal or a new start, every refusal and failure path of `start`, adopt, hostile numbers; `QA4-4` (skipped) one failed poll ends the following of a running scan |
| `scan.static.test.ts` | QA step 4: the French strings of spec 04 section 11.3 compared with `fr.ts` row by row (plural forms checked against the spec's wording), placeholders, typography, unknown refusal reasons, the error codes in spec order and in the Rust list, the argument names of the three Tauri commands and every rejection shape, the capability file, a source scan of the scan UI (no anchor, URL, fetch, raw HTML, French or `generated/` import); `QA4-5` (skipped) the wording of `scan.skipped` |
| `scan.components.test.tsx` | QA step 4: every phase and stop reason against the spec's text, the percent worded as an estimate only while running, hostile numbers (NaN, infinite, 10^15, zero totals) never printed, the clamped bar, hostile addresses as isolated text, the buttons of an account in each summary state and while any scan runs, browser mode, the notes, the refusal dialog with unknown and hostile reasons |
| `sync.static.test.ts` | QA step 5: the French strings of spec 05 section 11.3 compared with `fr.ts` row by row (plural pairs through `tp()`, placeholders, typography), the sync types of `bindings.ts` (`ScanKind`, `SyncStage`, the nine `SyncStatus` fields, `ScanRequest` still one field), twelve permissions and no sync command, a source scan of the sync UI (no French, URL, anchor or raw HTML; the card button row no longer uses `scan.rescan`) |
| `sync.state.test.ts` | QA step 5, scan store: the refresh follows `revision` at most once per 2 s (5 reloads in 10 s of 20 new revisions), never `messagesDone` alone, immediately after a long quiet time, one final reload at a terminal phase even with the same revision, hostile revisions (NaN, backwards, infinite) never flood or throw, one toast for a run of failing reloads, a new run starts from "never refreshed", and a superseded `backendStore.reload` never overwrites a newer one |
| `sync.components.test.tsx` | QA step 5: the running sync panel (title with the isolated address, the three stage lines, counters with their plurals, no "X sur Y"), every end state of spec 11.2 point 4 (up to date, done, gaps singular and plural, modseq reset, restarted note, three stop reasons, failed with `error.<code>` and never the English text), impossible wire combinations, hostile numbers and addresses, the buttons of a complete / incomplete / never-scanned account, the date of the card, every mock switch of `?scan=` (`QA5-1` skipped: the mock's sync scenarios send `messagesTotal` and `messagesDone` of 240,000 instead of `null` and `sync.newMessages`) |
| `step8/firstrun.test.tsx` | QA step 8 (spec 08 P2, P3, D10, I55): the welcome card shows exactly for (demo, no account, desktop) and follows the account list, the OAuth help shows for `authNotConfigured` only and never a backend text or path, the About panel shows every version string as text and names the files and the license |
| `step8/gate.test.tsx` | QA step 8 (spec 08 D5, I44): the platform gate seen from the page: off a verified platform the confirmation dialog never calls `onConfirm`, a fresh plan and a resumed batch both keep `nativeConfirm: false`, and after `unsupportedPlatform` the page offers no retry |
| `step8/locale.test.ts` | QA step 8 (spec 08 P2, P3, P7): every visible string of the new components is a locale key, French typography, no URL or path in a string, the files the text names are the five the installer carries, every error text names an action |
| `attachments/static.test.ts` | QA step 6: the French strings of spec 06 section 12.3 compared with `fr.ts` row by row (placeholders, plural pairs through `tp()`, typography), the `AttachmentsStatus` field list and types in `bindings.ts`, twelve permissions and no command for the pass, a source scan of the attachments UI (no French, URL, anchor, raw HTML or file-name field, no `rescan` sent) |
| `attachments/state.test.ts` | QA step 6, scan store during a pass: 20 revisions in 10 s refresh the detail 5 times and the treemap never, `messagesDone` alone never refreshes, one refresh at each terminal phase, hostile revisions, an impossible status, one request per start |
| `attachments/components.test.tsx` | QA step 6: the detail block under hostile numbers, the pass panel under hostile and impossible values, the card in every summary state (stale only when strictly older), the four mock scenarios against the wire contract of section 8.6 |

## Entry points
```sh
cd app && npx vitest run src/test/qa                       # unit project (jsdom)
cd app && npx vitest run --project headless src/test/qa    # wasm engine (needs `make wasm-pkg`)
```

## Dependencies
vitest, `@testing-library/react`, `@/state/*`, `@/treemap/*`, `@/format/*`, `@/locale`, `@/backend/worker/nodeEngine`.

`languages/` holds the QA suite of spec 12 (its own README).

Entry: `npm test --prefix app` (or `make test-ui`) runs all of it.

## Tests / usage
The cross-layer digest is the same constant (`0xfbbb73b93168a8d8`, 222 responses) in three languages: when the
contract fixture changes on purpose, re-run `cargo test -p whosmailing-bridge --test qa_step2 cross_layer -- --nocapture`
and update the three constants together.

`trash/state.test.ts` (QA step 7): no move without `confirmMove` in 150 random event orders, a double click sends once, stray snapshots never open a confirmation, the verified numbers, the typed count above 1,000, `typedCountMatches` under hostile text. `trash/static.test.ts`: spec 07 section 11.3 strings row by row, a source scan (no network API, anchor, raw HTML, French, `includeStarred`), the request fields in `bindings.ts`, fifteen permissions.

`trash/awaiting.test.tsx` (QA step 7 round 2): the awaiting stage keeps the flow in `moving` and sends nothing, a declined window is neither a result nor an error (no account refresh), `backToConfirm` sends nothing and a second confirmation sends once, stray and stale declined snapshots, 150 random event orders, the dialog and the scan panel after a decline (no alert, no success or undo text), the new `Continuer` wording and the system-window note.
`appPassword/form.test.tsx` (QA step 9, spec 09 sections 9, 11, I63, I70): the typed value is in no DOM, store, storage or console call after a submit, on success and on 13 failures at the start and 13 at the polled end; a failed login retries into an empty field; a double submit sends once; every shape of pasted text (19 refused, 5 accepted, a trailing line break stripped by the input itself); the Google-only promise is not on the app-password tab; a rejected or missing password on a card offers the form on the right tab; app-password error texts do not carry the OAuth 7-day sentence. Exact sentences are not pinned
