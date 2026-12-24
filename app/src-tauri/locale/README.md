# locale (native strings of the shell)

One file per interface language, `<code>.json` (`fr.json`, `en.json`), with the text of the **native confirmation
window** (`src/confirm.rs`, spec `docs/specs/07-trash.md` section 11.5 and `docs/specs/12-languages.md`): keyed in
English, embedded with `include_str!`, parsed into `NativeStrings` for the language of the request. The French of
`fr.json` is the only French in the shell; no Rust source holds a French string (`tests/confirm.rs` scans for it).

- Placeholders are `{name}`. `NativeStrings::parse` refuses a file with a missing key or plural form, an empty value, a
  template without a placeholder it must hold, or two equal button labels; every move asked in that language is then
  declined. There is no fallback to another language.
- A text that depends on a number has one key per plural form of its language (`summary.one`, `summary.other`); the
  forms are those of `plural_forms` and the rule is pinned by `app/src/locale/plural-vectors.json`.
- Units follow `app/src/format/bytes.ts` (SI base 1000; `ko` in lower case in French, `kB` in English).
- A new language: the checklist of spec 12 section 6 (`bridge/src/language.rs` first); here, one `<code>.json` and one
  block in `native_language` of `src/confirm.rs`.
- Test: `cargo test -p whosmailing-app --test confirm` and the unit tests of `src/confirm.rs`.
