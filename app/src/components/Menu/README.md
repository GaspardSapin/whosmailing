# app/src/components/Menu

## Purpose
The open list of a menu button, used by the account card and the language button (spec 12 section 2).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Menu.tsx` | component | `role="menu"`: focuses the first, last or checked entry; Up and Down wrap, Home and End; Escape (consumed, so the global key does not also go up a level), Tab and an outside pointer press ask to close |
| `Menu.test.tsx` | test | focus, keys over 40 entries, closing |

The button keeps its own state and ARIA attributes; entries are the caller's buttons with a `menuitem*` role.

## Entry points
`Menu`.

## Dependencies
React only.

## Tests / usage
```sh
npm test --prefix app -- src/components/Menu
```
