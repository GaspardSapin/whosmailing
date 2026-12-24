# site

## Purpose
Sources of the public site of WhosMailing (spec 10 D9): static pages in French and English, no script, no cookie, no
external resource. `scripts/public/build_site.py` builds them locally, `scripts/public/check_site.py` checks them. Nothing here is
published by any script.

## Contents
| Entry | Purpose |
|---|---|
| `locale/` | every text, one file per language, identical keys (see its README) |
| `templates/` | one HTML fragment per page (see its README) |
| `assets/` | the style sheet and the screenshot slots (see its README) |

## Entry points
```sh
python scripts/public/build_site.py                # into target/site-out
python scripts/public/check_site.py                # add --release before publishing
```
The addresses come from the environment only (`scripts/public/build_site.py` lists the variables). Without them a "to be set" mark is
shown, which `--release` refuses. The legal notice is written for a non-professional, free publisher without ads or
donations; its wording is still to be confirmed against official pages.

## Before publication (by a person)
Copy the host's telephone number too (`none` if it publishes none), and set
`WHOSMAILING_SITE_HOST_KNOWS_PUBLISHER=yes` only once the host has the publisher's identity. Confirm on Legifrance that the rule on non-professional publishers is in article
1-1 of the LCEN (law 2024-449); this comes from secondary sources. Open every outgoing link of `LINKS` in `scripts/public/build_site.py` (the help and privacy pages of Google, Microsoft and GitHub were
written from memory); copy the host's address from its legal page; read every page in both languages; re-read
`say.status` on the home page, which says what had been tried on a real account on 2026-12-23.

## Dependencies
Python 3 standard library. The icon comes from `app/src-tauri/icons/`; facts come from `crates/net/src/endpoints.rs`,
`Cargo.toml`, `CHANGELOG.md`, `docs/USER-GUIDE*.md` and `dist/`.

## Tests
`python -m unittest discover scripts/tests` (`publication/test_site.py`).
