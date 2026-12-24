# scripts/tests

## Purpose
Offline tests of the step-8 scripts (standard-library `unittest`, no network, no build, no real data). Whole folder: about a minute.

## Contents
| Entry | Type | Purpose |
|---|---|---|
| `publication/` | folder | tests of `scripts/public/` (see its README) |
| `_paths.py` | helper | puts `scripts/` and `scripts/public/` on `sys.path`, exposes `ROOT` and `SCRIPTS`; also the languages (files of the native window) and the install list, written independently of `dist.py` |
| `test_set_version.py` | test | reading, editing and checking the version in each file, the changelog rule, atomic edits |
| `test_notices.py` | test | license collection, deduplication, required notices, the real tree passes `--check` |
| `release/` | folder | tests of `dist.py` and `msix.py` (see its README) |
| `test_repo_url.py` | test | repository address validation |
| `test_qa_step10.py` | test | QA step 10: hostile identity values and archives for `msix.py`, each missing or hostile site value, links, contrast, a third language in a throwaway copy, hostile archive members and forbidden words of `publish_source.py`, delay imports and damaged PE files; cases marked `defect` are skipped unless `WHOSMAILING_QA_DEFECTS=1` |
| `test_qa_store_marker.py` | test | opt-in (`WHOSMAILING_QA_APP_EXE`, optionally `WHOSMAILING_QA_CLI_EXE`): the Store marker and the names of each version against a real built shell executable, per-user folders redirected; a window appears for about a minute in all |
| `test_smoke_helpers.py` | test | netstat / ss parsing, loopback rule, process tree, sums and layout checks, isolation, no real path named |
| `test_qa_step8.py` | test | QA second pass: `clean` / `clean-bench` guards in a temporary Makefile copy, check 9 (e) and (f) variants, `set_version.py` on a temporary copy, notices on synthetic graphs, the source-archive leak scan, `describe`, the net-log reader; `test_defect_*` cases are skipped unless `QA_DEFECTS=1` and each states its reproduction |
| `test_locale_sheet.py` | test | the TypeScript string reader, each typography rule of each language, missing keys, error-code coverage, the real files |
| `test_icon_palette.py` | test | the icon SVG follows the 11-color palette and nothing in it can load or run; the files of `bundle.icon` exist at their size |
| `test_clean_guard.py` | test | `make clean` refuses while a `target/real*` sentinel exists (on a temporary copy of the Makefile, `CARGO_CLEAN` replaced by `echo`; cargo never runs) |

## Entry points
`python -m unittest discover scripts/tests` from the repository root, or `make qa-step8`.

## Dependencies
Python 3 standard library; `make` and `sh` for `test_clean_guard.py` (skipped without them).

## Tests / usage
The tests never read, move or delete `target/real*.db*`; they build their own temporary trees.
