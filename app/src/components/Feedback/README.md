# app/src/components/Feedback

## Purpose
What tells the user something went on: the hover tooltip, error toasts, the boot loading and error screens, and
the last-resort error boundary. Every message is the locale text of a key; a backend `message` is never shown.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Tooltip.tsx` | component | follows the pointer (`hoverStore`): a node (label, sublabel, size, count, share, warnings), the `others` bucket, or one full untrusted string (`hoverText`, used for truncated addresses); `<Text>` for every untrusted string; a suspicious host is shown in ASCII |
| `hoverText.ts` | module | `hoverTextProps(text, dir)`: the event props (hover, focus, blur) that show a truncated string in the Tooltip, used by the top senders, the detail title and the breadcrumb |
| `Toasts.tsx` | component | error toasts, auto-dismiss after 6 s, at most three |
| `BootGate.tsx` | component | loading state, error screen with Retry (a timeout is a slow disk, never corruption), then the app; both screens carry the language button |
| `ErrorBoundary.tsx` | component | a render error shows a message and a reload button |
| `*.module.css`, `*.test.tsx` | styles, tests | |

## Entry points
Rendered by `../../App.tsx`.

## Dependencies
`@/state/stores/{hover,level,view,toasts,backend}`, `@/locale`, `@/format`, `@/components/Text`.

## Tests / usage
```sh
npm test --prefix app -- src/components/Feedback
```
