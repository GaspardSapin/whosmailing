# scripts/public

## Purpose
What is made public is prepared here (spec 10): the static site and the public source folder. Nothing is published,
uploaded or sent.

## Contents
| Entry | Type | Purpose |
|---|---|---|
| `build_site.py` | step 10, spec 10 D9: builds the French and English static site from `../site/` into `target/site-out/` (or `--out`, a new, empty or previously built folder); hashes and sizes from `dist/` after checking them, destinations from `endpoints.rs`; publication-time values from the environment only, a missing one shows a "to be set" mark; nothing is published |
| `check_site.py` | step 10: checks the site sources and output (languages and keys, honest statements, no script or external resource, links, destinations, guide paths, hashes, screenshots, contrast); `--release` refuses any value left to be set |
| `publish_source.py` | step 10, spec 10 D8: unpacks the release source archive (hash checked) into `target/public-source/` or an empty folder, with `SOURCE-OFFER.md`, and lists what to read before the first push; `--forbid WORD`; no git, no network, deletes nothing. It refuses an archive that holds a working note (the `export-ignore` of `.gitattributes`), refuses a tree without a root `README.md` or with a `.github/README*` (GitHub would show it first), reports a broken relative link of the Markdown files (exit 1), and without a contact address points `SOURCE-OFFER.md` to the repository's issues |
| `verify_repo.py` | script | audit S10-9: read-only checks of the public repository before it is sent (commit addresses, commit count, files equal to the source archive plus `SOURCE-OFFER.md`, remotes, tags); the one script here that runs `git` |

## Entry points
`python scripts/public/verify_repo.py DIR --author-email VALUE` after the commit of the public folder and before it is
sent. `make site` (build, then check) and `make source-publish`; `check_site.py --release` before publishing.

## Dependencies
Internal: `../locale_sheet.py` (typography rules), `../dist.py` (the address rule), `../../site/`; `git` for
`verify_repo.py`. External: none (Python 3 standard library).

## Tests / usage
`python -m unittest discover scripts/tests` (`publication/`).
