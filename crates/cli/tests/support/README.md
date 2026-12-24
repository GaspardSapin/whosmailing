# whosmailing-cli / tests / support

Harness shared by `auth_imap.rs`, `auth_leaks.rs`, `qa_step3.rs`, `attachments_cli/` and `bench_attachments/` (included with `mod support;`, not a test target).

| File | Contents |
|---|---|
| `mod.rs` | `Harness`: a fake Gmail (`whosmailing-fake-imap`) running in the test process on its own runtime, a temporary directory whose name contains a space, the connection file, the database path; `command` / `run` build `whosmailing` invocations with `--db` and the hidden `--fake-gmail`; `spawn_login`, `Running::wait_url` (reads the authorization URL from the child's stderr while it waits), `consent` (the simulated browser, `whosmailing_auth::testing::simulate_consent`), `login` (all three), output helpers (`code`, `ok_json`, `err_code`, `files_under`) |

No test using it reaches the Internet, opens a browser or touches the real keyring: the credential store of the
`fake-endpoints` build is a plaintext file in `<connection file>.credentials/`.
