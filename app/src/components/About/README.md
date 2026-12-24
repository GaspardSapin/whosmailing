# app/src/components/About

## Purpose
The "À propos" panel of spec `docs/specs/08-polish-packaging.md` P2 and D10: version, license, the source offer (`SOURCE.txt`) and the name of the notices file.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `AboutPanel.tsx` | component | the button of the sidebar footer and its modal dialog; the version comes from `BackendInfo.version` (no new command); closing returns the focus to the button |
| `About.module.css` | style | the footer button and the URL line |
| `About.test.tsx` | test | the content, SOURCE.txt and no URL or link, Escape and focus |

The panel never shows a URL (spec 08 D10, I55): only `dist.py` (`SOURCE.txt`) and the CLI's `--version` read
`WHOSMAILING_REPOSITORY_URL`.

## Entry points
`AboutPanel` (mounted by `Sidebar`).

## Dependencies
`@/state/stores/backend`, `@/components/Accounts/ModalDialog`, `@/locale` (`about.*`).

## Tests / usage
```sh
npm test --prefix app -- src/components/About
```
