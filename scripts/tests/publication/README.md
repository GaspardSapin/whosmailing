# scripts/tests/publication

## Purpose
Tests of the public site and the public source folder.

## Contents
| Entry | Type | Purpose |
|---|---|---|
| `__init__.py` | package | makes `unittest discover` find this folder |
| `test_site.py` | test | the site built from a fake `dist/`: values, refusals, each check of `check_site.py` on a planted fault |
| `test_publish_source.py` | test | archive hash, hostile entries write nothing, where the folder may be written, forbidden words |
| `test_verify_repo.py` | test | `verify_repo.py` on throwaway repositories: each check fails on its planted fault |

## Entry points
`python -m unittest discover scripts/tests` from the repository root (not this folder alone: `../_paths.py` is found
through the start folder).

## Dependencies
`scripts/public/`; `../_paths.py`; Python 3 standard library; `git`.

## Tests / usage
Fake data in temporary folders only.
