# .cargo

## Purpose
Project-level configuration that Cargo tooling reads from this folder. Today it holds only the
policy of `cargo-deny`, the dependency checker run by `make security`. It does not hold build
configuration (`config.toml` is not used) and it does not install anything.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `deny.toml` | config | cargo-deny 0.20 policy: advisories (no ignore, yanked crates denied, unmaintained crates reported as warnings), license allow-list (MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-3-Clause, Zlib, MPL-2.0, Unicode-3.0), duplicate versions warned, wildcard requirements denied, crates.io as the only registry and no git source |

## Entry points
- `deny.toml` — the only file; cargo-deny finds it here without a flag.

## Dependencies
- Internal: run by the `security` target of the root [`Makefile`](../Makefile); the allow-list must match the licenses recorded in [`../DEPENDANCE.md`](../DEPENDANCE.md) (MPL-2.0 for `option-ext` and the Public Suffix List data, Unicode-3.0 for the ICU4X crates behind `idna`).
- External: the `cargo-deny` tool (`cargo install cargo-deny --locked`), not a crate dependency of the workspace. Without it `make security` prints `SKIPPED` and checks nothing.

## Tests / usage
```sh
make security                  # cargo deny check -W unmaintained
cargo deny list                # licenses present in the tree, to compare with the allow-list
```
A new license fails the check until it is reviewed, added to `deny.toml` and recorded in
`DEPENDANCE.md`. `cargo deny` sees the `psl` crate as MIT/Apache-2.0 only, so it cannot flag the MPL-2.0 list data inside it.
