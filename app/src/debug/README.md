# app/src/debug

## Purpose
Development-only measurement tools (spec 02-ui section 13.4). Installed only when `import.meta.env.DEV`.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `hook.ts` | module | `window.__whosmailing`: `ready`, `mode`, `info`, `state()`, `layout()` (CSS rects via `data-testid`), `tiles()`, `timings`, `exportTimings()` |
| `DebugPanel.tsx` | component | `Ctrl+Shift+D` toggles an overlay with the last timings |

## Entry points
`installDebugHook` (called by `main.tsx`), `DebugPanel` (rendered by `App.tsx`).

## Dependencies
The stores in `@/state/stores`, `getCurrentTiles` from `@/treemap`.

## Tests / usage
In the browser console: `__whosmailing.layout()`, `__whosmailing.exportTimings()`.
