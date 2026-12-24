# whosmailing-cli / tests / qa_step8

QA step 8 of the CLI, black box, written from `docs/specs/08-polish-packaging.md` (P1, P8, D6, D10, I55). One test
binary, `qa_step8` (`main.rs`, found by cargo from the folder name): no fake Gmail, no network, no keyring, no
`fake-endpoints` feature.

| Area | What it tries |
|---|---|
| `auth client --import` | about 40 hostile files (BOM, UTF-16, duplicate keys, `installed` and `web` together, flat shape, wrong types, control and bidi characters, deep and huge JSON, exactly 64 KiB and one byte more), a directory, a device or a missing source; a read-only destination, a destination held open (Windows), a directory or a file where the folder goes, accents and NFD paths, eight imports at once. After every refusal: exit 2 or 3, empty stdout, no secret anywhere, the old file byte-identical, no temporary file left |
| `--version`, `-V` | the four lines of D10 on stdout only, the short form, no URL in a plain build, no file created |
| `build.rs` | compiled with `rustc` and run as a program: the neutral text, a valid URL trimmed and printed once, 25 invalid values refused without echoing them |
| setup hints | a missing or malformed OAuth client points to `GOOGLE-SETUP.md` and `whosmailing auth client`, no secret, nothing created |

Run: `cargo test -p whosmailing-cli --test qa_step8`. Every path has a space and is a separate argument. The user's own
`oauth-client.json` is never read: `--config-dir` is always a temporary folder.
