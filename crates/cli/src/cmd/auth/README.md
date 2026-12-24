# whosmailing-cli / src / cmd / auth

The `auth` sub-command (`auth client`, `login`, `status`, `logout`), a folder since step 9 because the app-password input is
its own file.

| File | Role |
|---|---|
| `mod.rs` | `auth client [--import FILE]`, `login` (Google in the browser, or an app password with `--app-password-stdin` / `--app-password-prompt`), `status [--check]`, `logout`, over `whosmailing-engine`; one of the callers of `EngineConfig::production` (invariant I5); prints what a login replaced (`LoginStatus.replaced`) |
| `password_input.rs` | where an app password enters the CLI: one bounded stdin line (256 bytes, a terminal on stdin is refused) or the hidden prompt (`rpassword`, the only file that names it), and the guard that refuses a code written as an argument before clap can echo it |

Entry point: `mod.rs` is dispatched by `crates/cli/src/cmd/mod.rs`. Dependencies: `whosmailing-engine`, `whosmailing-auth`
(`AppPassword`), `whosmailing-bridge` (the DTOs printed by `--json`), `rpassword` (the prompt only). A password is never an
argument and never an environment variable; against Google's servers no agent ever types a real one (spec 09 I78).

How to test: `cargo test -p whosmailing-cli --features fake-endpoints --test app_password_cli --test qa_step9` (the fake Gmail,
a fake 16-letter code through a pipe); the unit tests of `password_input.rs` run with `cargo test -p whosmailing-cli`. The hidden
prompt was never tried by hand.
