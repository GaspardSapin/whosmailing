# app/src/components/LanguageMenu

## Purpose
The language button and its menu (spec 12 section 2): globe, the current language's own name, chevron. It is in the
header before the detail panel toggle and at the top right of the loading and failure screens. Disabled, with the
reason as its tooltip, while a move to Trash runs or its dialog is open.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `LanguageMenu.tsx` | component | one `menuitemradio` per entry of the registry, with its `lang`; a choice goes to `languageStore` |
| `LanguageMenu.module.css` | styles | icon and name at every width |
| `LanguageMenu.test.tsx` | test | names, roles, keyboard, 40 entries, remount and focus, Escape, the block, where it shows |
| `screens.test.tsx` | test | every view and dialog in English holds no French (shell, account, folders, disconnect, login progress, refused scan, welcome card, move steps, batch panel); a choice during a mock scan |

## Entry points
`LanguageMenu`.

## Dependencies
`@/components/Menu`, `@/components/icons`, `@/locale`, `@/state/stores/{language,scan,trash}`.

## Tests / usage
```sh
npm test --prefix app -- src/components/LanguageMenu
```
