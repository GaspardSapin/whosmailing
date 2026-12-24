# mailscan-dist

`make dist` records of the releases made under the former name, MailScan (sizes, targets, `--version` time, smoke result).
They are kept as written and are not updated; newer records are in the parent folder (see [`../README.md`](../README.md)).

| File | Type | Contents |
|---|---|---|
| `2026-12-22-dist-0.10.0-windows-x86_64.json` | data | `make dist` of version 0.10.0, built from `main` at `a2c0d90`: zip 13,174,549 B (12.6 MiB), installer 5,947,746 B (5.7 MiB), source tarball 4,632,478 B (4.4 MiB), `mailscan-app.exe` 19,161,088 B (18.3 MiB, the 14 MiB target is missed, the gate is 20 MiB), `mailscan --version` 12.3 ms, `smoke: passed` (the portable archive only; the installer round was not run) |
| `2026-12-22-dist-0.9.1-windows-x86_64.json` | data | `make dist` of version 0.9.1, built from `main` at `3f19ba5`: zip 12,994,118 B (12.4 MiB), installer 5,884,046 B (5.6 MiB), source tarball 4,442,977 B (4.2 MiB), `mailscan-app.exe` 18,847,232 B (18.0 MiB, the 14 MiB target is missed, the gate is 20 MiB), `mailscan --version` 18.2 ms, `smoke: passed` (the portable archive only; see `CLAUDE.md`). `2026-12-22-dist-windows-x86_64.json` is the 0.9.0 record and keeps its name (zip 12,971,840 B, installer 5,874,951 B, `smoke: not run` at the time) |

- **Entry points**: none, data only.
- **Dependencies**: written by `scripts/dist.py`.
- **How to test**: nothing to run.
