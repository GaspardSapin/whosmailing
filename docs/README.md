# docs

## Purpose
Long-form documentation of WhosMailing: the product requirements, the numbered design specs and the
recorded benchmark results. Short, always-true facts live in the root `README.md` and `CLAUDE.md`;
this folder holds what is too long for them. Code documentation lives next to the code, in the
`README.md` of each crate folder.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `specs/` | folder | product requirements and numbered design specs, the source of truth for each step — see its README |
| `bench/` | folder | `whosmailing bench --json`, wasm, scan, sync and attachments benchmark results, one file per machine and day — see its README |
| `VERIFICATION.md` | doc | what was verified and where, with the technical details behind the short root READMEs |
| `images/` | folder | the pictures of the root READMEs, demonstration data only; see its README |
| `DEVELOPMENT.md` | doc | build, test, Makefile, status of steps 1 to 8, CLI, release tooling, accessibility checklist, repository layout |
| `BENCHMARKS.md` | doc | every benchmark table of steps 1 to 7 |
| `USER-GUIDE.md` | doc | where the files are, what each action does on Gmail, troubleshooting, moving mail to Trash, uninstall |
| `GOOGLE-SETUP.md` | doc | creating your own Google OAuth client |
| `USER-GUIDE.fr.md`, `GOOGLE-SETUP.fr.md` | doc | the French versions of the two guides above (spec 12 D11); change them together with the English ones |
| `PUBLISHING.fr.md`, `PUBLISHING.md` | doc | the publisher's step-by-step for the public release (spec 10): accounts, Sandbox test, sources, site, Store submission; the French one is the one followed; change them together |
| `RELEASE.md` | doc | the release checklist and what each script's failure means |

## Entry points
- `specs/00-requirements.md` (working notes, not published) — what WhosMailing must do, constraints and the 8-step roadmap.
- `specs/01-core-model.md` — the design of step 1 (model, headers, store, CLI).
- `specs/02-ui.md` — the design of step 2 (bridge, wasm, Tauri shell, React UI).
- `specs/03-auth-imap.md` — the design of step 3 (OAuth, read-only IMAP, fake Gmail, accounts).
- `specs/04-scan.md` — the design of step 4 (the read-only scan, resume, persistence, live treemap).
- `specs/05-sync.md` — the design of step 5 (the incremental sync: CHANGEDSINCE, windowed UID SEARCH, tombstones, model reuse).
- `DEVELOPMENT.md`, [`BENCHMARKS.md`](BENCHMARKS.md), [`USER-GUIDE.md`](USER-GUIDE.md), [`GOOGLE-SETUP.md`](GOOGLE-SETUP.md), [`RELEASE.md`](RELEASE.md) — the guides split out of the root `README.md` in step 8. The two user guides also exist in French: [`USER-GUIDE.fr.md`](USER-GUIDE.fr.md), [`GOOGLE-SETUP.fr.md`](GOOGLE-SETUP.fr.md).
- `specs/07-trash.md` and `specs/08-polish-packaging.md` — the designs of step 7 (moving mail to Trash) and step 8 (installer, notices, first run, CI, the web view rule).
- `specs/06-attachments.md` — the design of step 6 (the opt-in attachments pass: one read-only `BODYSTRUCTURE` line, bounded structure reader, bisection of oversized windows).

## Dependencies
- Internal: describes the crates in [`../crates/`](../crates/README.md).
- External: none.

## Tests / usage
```sh
make docs   # regenerates AGENCEMENT.md and runs the documentation checker
```
