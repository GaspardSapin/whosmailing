# scripts/tests/release

## Purpose
Tests of the release packaging.

## Contents
| Entry | Type | Purpose |
|---|---|---|
| `__init__.py` | package | makes `unittest discover` find this folder |
| `test_dist.py` | test | archive determinism, source text, repository address validation, size gates, installer command |
| `test_dist_paths.py` | test | path remapping flags, the home-folder and user-name scan of files and archive members (UTF-8, UTF-16, both slashes), the secret scan, no `--config` value printed |
| `test_dist_config.py` | test | the text files (the three fixed ones and a guide pair per language of the native window, a missing or untranslated guide refused), the `--config` override (one entry per listed file, root destinations, all in `dist/stage/`), `README.txt` only in the archives, the guides' links |
| `test_msix.py` | test | `msix.py` and its hook (step 10): version mapping, identity rules, the closed manifest, assets, layout and package with the SDK tools replaced, probe never in `dist/`, `smoke_dist.py --layout` helpers |
| `test_dist_tag.py` | test | `dist.py` refuses a tag `v<version>` that is not the current commit, on a scratch git repository |
| `test_dist_imports.py` | test | the DLL check of `dist.py` on PE files built in the test (closed list of Windows DLLs, delay imports, unreadable files fail) and the CLI's static C runtime flags |
| `test_dist_order.py` | test | `dist.py` order with the build commands mocked: one `tauri build` (bundling, or `--no-bundle` with `--no-installer`), the text files staged before it, the zip equals the build folder's executable, a failed check leaves only `<out>.partial` |

## Entry points
`python -m unittest discover scripts/tests` from the repository root (not this folder alone: `../_paths.py` is found
through the start folder).

## Dependencies
`scripts/dist.py`, `scripts/msix.py`; `../_paths.py`; Python 3 standard library.

## Tests / usage
Fake data in temporary folders only.
