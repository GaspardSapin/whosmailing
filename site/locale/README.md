# site/locale

## Purpose
Every visible text of the site, one JSON file per language (`en.json`, `fr.json`), flat, keyed in English. All files have
the same keys; the languages are those of the app (`app/src-tauri/locale/`).

## Contents
A value is plain text with four marks only: `**bold**`, backticks for code, `[label](target)` (`page:name#anchor`,
`repository`, `store` or a name of `LINKS` in `scripts/public/build_site.py`) and `{variable}` (`contact`, `hostaddress`, `hostphone`, `number`,
`version`, `date`, `count`). Keys starting with `say.` are statements the site must show (I90).

## Entry points
To add a language: add `<code>.json`, its rules in `PASSWORD_WORD` and `ALLOWED_PASSWORD` of `scripts/public/check_site.py` (typography
rules come from `locale_sheet.py`), and `docs/USER-GUIDE.<code>.md`. `changelog.*` is rewritten at each release
(`changelog.version` must equal the tree's version).

## Dependencies
None.

## Tests
`python scripts/public/check_site.py`.
