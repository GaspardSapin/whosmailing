# .githooks

## Purpose
Git hooks versioned with the repository. They enforce the commit rules mechanically. They run only
after `make hooks`, which sets `git config core.hooksPath .githooks` for the local clone.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `commit-msg` | shell hook | rejects a commit message that carries an AI co-author mention (`Co-Authored-By:` naming Claude, Anthropic, Copilot, Cursor or GPT, a "Generated with ... Claude" notice, or the robot emoji); exit 1 with an explanation |

## Entry points
- `commit-msg` — called by git with the path of the message file as `$1`.

## Dependencies
- Internal: installed by the `hooks` target of the root `Makefile`.
- External: POSIX `sh` and `grep` (Git for Windows provides both).

## Tests / usage
```sh
make hooks
printf 'feat: x\n\nCo-Authored-By: Claude <noreply@anthropic.com>\n' > target/msg.txt && .githooks/commit-msg target/msg.txt; echo "exit=$?"   # exit=1
```
