# `crates/engine/tests/common`

Shared rig of the engine integration tests (`mod.rs`): `Env` (a fake Gmail, an `Engine` configured through
`EngineConfig::fake`, a temporary database and a plaintext credential directory), `start_and_consent` and `login`
(the test plays the browser with `simulate_consent`), `FailingStore` (a credential store whose `set` fails),
`code` and `posts` helpers. Nothing here touches the Internet or the real keyring.

Step 4 adds the scan rig: `scan_config` / `scan_env` (a fake whose All Mail holds generated messages, signed in), `opts()` (small chunks, millisecond waits, a fixed shuffle), `scan`, `reload` (the database as a model), `assert_rows_match` (a model against the fake's ground truth, row by row: size, message id, UTC day, flags, party, label set).
