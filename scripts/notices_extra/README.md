# scripts/notices_extra

## Purpose
License texts for the shipped crates whose package carries no license file, so that `THIRD-PARTY-NOTICES.md` still holds a
text for every package (spec 08 I48). Read by `scripts/gen_notices.py`; one file per crate, named after it.

## Contents
| Entry | Type | Purpose |
|---|---|---|
| `encodify.txt`, `hashify.txt`, `mail-parser.txt`, `stop-token.txt`, `webview2-com.txt`, `webview2-com-macros.txt`, `webview2-com-sys.txt` | text | the standard MIT text with the holder named by the crate's metadata |
| `selectors.txt` | text | the MPL-2.0 notice of the `selectors` crate; the full MPL-2.0 text is reproduced once, with the other texts, by the generator |

## Entry points
`python scripts/gen_notices.py --check` fails with the crate's name when a package has no text: add a file here after reading that
package's real license (never guess one).

## Dependencies
None (plain text).

## Tests / usage
`python -m unittest scripts.tests.test_notices` is not used; run `python -m unittest discover scripts/tests` from the root.
