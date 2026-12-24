# whosmailing-cli / tests / attachments_cli

QA step 6, one test binary (`cargo test -p whosmailing-cli --features fake-endpoints --test attachments_cli`, `make qa-step6`).
`main.rs` holds the black-box attacks on `whosmailing attachments` and `whosmailing attachments status` against the fake Gmail
(spec `docs/specs/06-attachments.md` (working notes, not published) sections 2, 8.2, 11 and 17); the harness is
the shared [`../support/`](../support/README.md). The file is empty without the cargo feature `fake-endpoints`, so a plain
`cargo test -p whosmailing-cli` compiles and skips it. See the row of [`../README.md`](../README.md) for the list of attacks.
