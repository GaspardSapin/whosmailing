//! The native confirmation window, from the outside (spec `docs/specs/07-trash.md` sections 11.5 and 16, decision
//! D20, invariant I44).
//!
//! The window itself is shown only by hand (`examples/confirm_window.rs`, spec section 18 step 0). These tests hold
//! what can be held without one: the shipped strings, the pure text, and source scans that pin the shape of the
//! wiring (no release path without the window, nothing from the page in the text, nothing blocking a main thread,
//! no plugin, no French in the Rust sources). The mapping of every dialog result and the single-window rule are unit
//! tests inside `src/confirm.rs`, the only file that may name `rfd`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use whosmailing_app::confirm::{NativeStrings, StringsError, nsis_name, plural_form, plural_forms};
use whosmailing_bridge::UiLanguage;
use whosmailing_engine::{ConfirmFacts, ConfirmSample, LeftOut};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(manifest_dir().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The Rust sources of the shell (`src/**/*.rs`) with their relative paths.
fn sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read_dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(&manifest_dir().join("src"), &mut files);
    walk(&manifest_dir().join("examples"), &mut files);
    files.sort();
    assert!(files.len() > 5, "the scan found only {} files", files.len());
    files
        .into_iter()
        .map(|p| {
            let rel = p
                .strip_prefix(manifest_dir())
                .expect("inside the manifest dir")
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(&p).expect("read");
            (rel, text)
        })
        .collect()
}

/// The source with line and block comments dropped (doc comments name what the code must never do).
fn code_only(text: &str) -> String {
    let mut out = String::new();
    let mut in_block = false;
    for line in text.lines() {
        let mut rest = line;
        let mut kept = String::new();
        while !rest.is_empty() {
            if in_block {
                match rest.find("*/") {
                    Some(at) => {
                        rest = &rest[at + 2..];
                        in_block = false;
                    }
                    None => rest = "",
                }
            } else if let Some(at) = rest.find("/*") {
                kept.push_str(&rest[..at]);
                rest = &rest[at + 2..];
                in_block = true;
            } else if let Some(at) = rest.find("//") {
                kept.push_str(&rest[..at]);
                rest = "";
            } else {
                kept.push_str(rest);
                rest = "";
            }
        }
        out.push_str(&kept);
        out.push('\n');
    }
    out
}

fn facts() -> ConfirmFacts {
    ConfirmFacts {
        batch_id: 7,
        account: "me@example.com".into(),
        sent: 0,
        count: 3_000,
        bytes: 958_201_344,
        first_day: 15_000,
        last_day: 20_000,
        label: "example.com".into(),
        sample: vec![ConfirmSample {
            size: 5_000_000,
            day: 19_000,
            party: "news@example.com".into(),
        }],
        left_out: LeftOut {
            starred: 4,
            drafts: 1,
            sent: 12,
        },
        gone: 2,
        protected: 1,
        resumed: true,
    }
}

// ----------------------------------------------------------------------------------------------
// The strings
// ----------------------------------------------------------------------------------------------

const KEYS: [&str; 24] = [
    "trash.native.title",
    "trash.native.summary.one",
    "trash.native.summary.other",
    "trash.native.account",
    "trash.native.sent.one",
    "trash.native.sent.other",
    "trash.native.selection",
    "trash.native.period",
    "trash.native.sampleLine",
    "trash.native.leftOut",
    "trash.native.vanished",
    "trash.native.where",
    "trash.native.resumed",
    "trash.native.cancel",
    "trash.native.go",
    "unit.o",
    "unit.ko",
    "unit.mo",
    "unit.go",
    "unit.to",
    "format.decimal",
    "format.thousands",
    "format.dateOrder",
    "format.dateSeparator",
];

#[test]
fn the_shipped_file_has_exactly_the_keys_of_the_spec_and_loads() {
    let file: BTreeMap<String, String> =
        serde_json::from_str(&read("locale/fr.json")).expect("a JSON object of strings");
    let keys: Vec<&str> = file.keys().map(String::as_str).collect();
    let mut want = KEYS.to_vec();
    want.sort_unstable();
    assert_eq!(keys, want, "the key set of locale/fr.json");
    NativeStrings::load(UiLanguage::Fr).expect("the embedded strings load");
    for (key, value) in &file {
        assert!(!value.is_empty(), "{key}");
    }
}

#[test]
fn the_two_buttons_differ_and_the_first_is_the_cancel_label() {
    let file: BTreeMap<String, String> =
        serde_json::from_str(&read("locale/fr.json")).expect("json");
    let text = NativeStrings::load(UiLanguage::Fr)
        .expect("load")
        .render_text(&facts());
    assert_eq!(text.cancel, file["trash.native.cancel"]);
    assert_eq!(text.go, file["trash.native.go"]);
    assert_ne!(text.cancel, text.go);
    // The call site hands the cancel label as the FIRST custom button: where the platform makes the first button
    // the default one, the default is the safe one.
    let source = read("src/confirm.rs");
    assert!(
        source.contains("MessageButtons::OkCancelCustom(text.cancel, text.go)"),
        "the safe button must be first"
    );
}

#[test]
fn a_string_file_with_a_missing_key_or_placeholder_is_refused() {
    let good: BTreeMap<String, String> =
        serde_json::from_str(&read("locale/fr.json")).expect("json");
    for key in KEYS {
        let mut broken = good.clone();
        broken.remove(key);
        let json = serde_json::to_string(&broken).expect("json");
        assert!(
            matches!(NativeStrings::parse(UiLanguage::Fr, &json), Err(StringsError::MissingKey(k)) if k == key),
            "{key}"
        );
    }
    for (key, placeholder) in [
        ("trash.native.summary.one", "count"),
        ("trash.native.summary.one", "size"),
        ("trash.native.summary.other", "count"),
        ("trash.native.summary.other", "size"),
        ("trash.native.account", "account"),
        ("trash.native.sent.one", "sent"),
        ("trash.native.sent.other", "sent"),
        ("trash.native.selection", "label"),
        ("trash.native.period", "first"),
        ("trash.native.period", "last"),
        ("trash.native.sampleLine", "party"),
        ("trash.native.sampleLine", "size"),
        ("trash.native.sampleLine", "date"),
        ("trash.native.leftOut", "starred"),
        ("trash.native.leftOut", "drafts"),
        ("trash.native.leftOut", "sent"),
        ("trash.native.vanished", "gone"),
        ("trash.native.vanished", "protected"),
    ] {
        let mut broken = good.clone();
        let text = broken[key].replace(&format!("{{{placeholder}}}"), "");
        broken.insert(key.to_owned(), text);
        let json = serde_json::to_string(&broken).expect("json");
        assert!(
            matches!(
                NativeStrings::parse(UiLanguage::Fr, &json),
                Err(StringsError::MissingPlaceholder { .. })
            ),
            "{key} without {{{placeholder}}}"
        );
    }
    let mut same = good;
    same.insert("trash.native.go".into(), "x".into());
    same.insert("trash.native.cancel".into(), "x".into());
    assert_eq!(
        NativeStrings::parse(UiLanguage::Fr, &serde_json::to_string(&same).expect("json")).err(),
        Some(StringsError::ButtonLabels)
    );
}

#[test]
fn the_text_is_a_pure_function_of_the_facts_and_follows_the_lines_of_the_spec() {
    let strings = NativeStrings::load(UiLanguage::Fr).expect("load");
    let a = strings.render_text(&facts());
    assert_eq!(a, strings.render_text(&facts()));
    let lines: Vec<&str> = a.description.split('\n').collect();
    // summary, account, selection, period, one sample row, left out (with the vanished sentence), where, resumed.
    assert_eq!(lines.len(), 8, "{lines:?}");
    assert!(
        lines[1].contains("me@example.com"),
        "the account is named (S7-9)"
    );
    assert!(lines[2].contains("example.com"));
    assert!(lines[3].contains('/'));
    assert!(lines[5].contains('1') && lines[5].contains("12"));
    // A batch that holds sent mail says so right under the summary, in a sentence of its own.
    let mut with_sent = facts();
    with_sent.sent = 7;
    let b = strings.render_text(&with_sent);
    let blines: Vec<&str> = b.description.split('\n').collect();
    assert_eq!(blines.len(), lines.len() + 1);
    assert!(
        blines[1].contains('7') && !blines[1].contains("me@example.com"),
        "{}",
        blines[1]
    );
    assert!(
        !a.description.contains('{') && !a.description.contains('}'),
        "no placeholder is left"
    );
}

#[test]
fn a_hostile_label_changes_no_line_and_leaves_no_control_character() {
    let strings = NativeStrings::load(UiLanguage::Fr).expect("load");
    let baseline = strings
        .render_text(&facts())
        .description
        .split('\n')
        .count();
    let mut f = facts();
    for label in [
        "x\u{0}y".to_owned(),
        "\u{202E}abc\u{202C}".to_owned(),
        "line1\nline2\r\nline3".to_owned(),
        "{count}{size}{label}".to_owned(),
        "z".repeat(10_000),
        "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}".to_owned(),
    ] {
        f.label = label.clone();
        f.sample[0].party = label.clone();
        let text = strings.render_text(&f);
        assert_eq!(text.description.split('\n').count(), baseline, "{label:?}");
        assert!(!text.description.contains('\u{0}'));
        assert!(!text.description.contains('\r'));
        assert!(text.description.len() < 2_000, "clipped");
        assert!(
            !text.title.contains('\u{0}')
                && !text.cancel.contains('\u{0}')
                && !text.go.contains('\u{0}')
        );
    }
}

// ----------------------------------------------------------------------------------------------
// The languages (spec 12, I102, I106, I109, I112)
// ----------------------------------------------------------------------------------------------

fn placeholders(text: &str) -> Vec<String> {
    let mut names: Vec<String> = text
        .split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_owned()))
        .collect();
    names.sort();
    names
}

fn strings_file(language: UiLanguage) -> BTreeMap<String, String> {
    serde_json::from_str(&read(&format!("locale/{}.json", language.code())))
        .expect("a JSON object of strings")
}

#[test]
fn the_locale_folder_holds_one_file_per_language_and_nothing_else() {
    let mut found: Vec<String> = std::fs::read_dir(manifest_dir().join("locale"))
        .expect("read_dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "README.md")
        .collect();
    found.sort();
    let mut want: Vec<String> = UiLanguage::ALL
        .iter()
        .map(|l| format!("{}.json", l.code()))
        .collect();
    want.sort();
    assert_eq!(found, want);
}

#[test]
fn every_language_has_exactly_the_keys_forms_and_placeholders_it_needs_and_no_empty_value() {
    // The keys that do not depend on a number are those of the French file (checked against `KEYS` above).
    let french = strings_file(UiLanguage::Fr);
    const PLURALS: [&str; 2] = ["trash.native.summary", "trash.native.sent"];
    let is_plural = |key: &str| {
        PLURALS
            .iter()
            .any(|base| key.starts_with(&format!("{base}.")))
    };
    for &language in UiLanguage::ALL {
        let file = strings_file(language);
        let strings = NativeStrings::load(language).expect("load");
        assert_eq!(strings.language(), language);
        let mut want: Vec<String> = french.keys().filter(|k| !is_plural(k)).cloned().collect();
        for base in PLURALS {
            for form in plural_forms(language) {
                want.push(format!("{base}.{}", form.suffix()));
            }
        }
        want.sort();
        let keys: Vec<String> = file.keys().cloned().collect();
        assert_eq!(keys, want, "{language:?}");
        for (key, value) in &file {
            assert!(!value.is_empty(), "{language:?} {key}");
            let reference = if is_plural(key) {
                let base = key.rsplit_once('.').expect("a form").0;
                &french[&format!("{base}.other")]
            } else {
                &french[key]
            };
            assert_eq!(
                placeholders(value),
                placeholders(reference),
                "{language:?} {key}"
            );
        }
    }
}

#[test]
fn every_language_renders_a_window_with_its_own_buttons_and_no_placeholder_left() {
    let mut titles = Vec::new();
    for &language in UiLanguage::ALL {
        let file = strings_file(language);
        let mut f = facts();
        f.sent = 2;
        let text = NativeStrings::load(language).expect("load").render_text(&f);
        assert_eq!(text.cancel, file["trash.native.cancel"]);
        assert_eq!(text.go, file["trash.native.go"]);
        assert_ne!(text.cancel, text.go);
        assert!(!text.description.contains('{'), "{language:?}");
        assert_eq!(text.description.split('\n').count(), 9, "{language:?}");
        titles.push((text.title, text.description, text.cancel, text.go));
    }
    titles.sort();
    titles.dedup();
    assert_eq!(
        titles.len(),
        UiLanguage::ALL.len(),
        "no language shows another's text"
    );
}

#[test]
fn the_window_picks_the_plural_category_of_the_shared_vectors() {
    let vectors: Vec<serde_json::Value> =
        serde_json::from_str(&read("../src/locale/plural-vectors.json")).expect("vectors");
    for &language in UiLanguage::ALL {
        let mut rows = 0;
        for row in vectors.iter().filter(|r| r["language"] == language.code()) {
            let n = row["n"].as_u64().expect("n");
            assert_eq!(
                plural_form(language, n).suffix(),
                row["category"].as_str().expect("category"),
                "{language:?} {n}"
            );
            rows += 1;
        }
        assert!(rows >= 4, "{language:?} needs rows in plural-vectors.json");
    }
    for row in &vectors {
        assert!(
            UiLanguage::ALL.iter().any(|l| row["language"] == l.code()),
            "a row of an unknown language: {row}"
        );
    }
}

#[test]
fn the_installer_speaks_every_language_of_the_app_and_shows_no_selector() {
    let conf: serde_json::Value =
        serde_json::from_str(&read("tauri.conf.json")).expect("tauri.conf.json");
    let nsis = &conf["bundle"]["windows"]["nsis"];
    let mut listed: Vec<&str> = nsis["languages"]
        .as_array()
        .expect("languages")
        .iter()
        .map(|v| v.as_str().expect("a name"))
        .collect();
    // English first: NSIS takes the first language when Windows has none of them.
    assert_eq!(listed.first(), Some(&"English"));
    listed.sort_unstable();
    let mut want: Vec<&str> = UiLanguage::ALL.iter().map(|&l| nsis_name(l)).collect();
    want.sort_unstable();
    assert_eq!(listed, want);
    assert_eq!(nsis["displayLanguageSelector"], false);
}

// ----------------------------------------------------------------------------------------------
// Source scans: the shape of the wiring
// ----------------------------------------------------------------------------------------------

#[test]
fn no_rust_source_of_the_shell_holds_an_accented_latin_letter() {
    // CLAUDE.md: no French in the Rust core. Every French string lives in `locale/fr.json`.
    for (rel, text) in sources() {
        for (number, line) in text.lines().enumerate() {
            let hit = line.chars().find(|c| {
                matches!(
                    *c,
                    '\u{c0}'..='\u{ff}' | '\u{152}' | '\u{153}' | '\u{2019}' | '\u{ab}' | '\u{bb}'
                ) && *c != '\u{d7}'
                    && *c != '\u{f7}'
            });
            assert!(
                hit.is_none(),
                "{rel}:{}: a French character in a Rust source",
                number + 1
            );
        }
    }
}

#[test]
fn the_move_confirmer_is_implemented_only_in_the_native_window_file() {
    for (rel, text) in sources() {
        if rel.starts_with("examples/") {
            continue; // the by-hand example maps a click with `answer_from`; it starts no run
        }
        let code = code_only(&text);
        if rel != "src/confirm.rs" {
            // A test double may live in `tests/`, never in the sources.
            assert!(
                !code.contains("MoveConfirmer for"),
                "{rel} implements MoveConfirmer"
            );
        }
        if rel != "src/confirm.rs" {
            assert!(
                !code.contains("ConfirmAnswer::Confirmed"),
                "{rel} can answer yes"
            );
            assert!(
                !code.contains("CliConfirm"),
                "{rel} names the CLI's confirmer"
            );
            assert!(
                !code.contains("ScriptedConfirmer"),
                "{rel} names the test confirmer"
            );
        }
    }
}

#[test]
fn no_release_path_skips_the_window() {
    // 1. The engine's argument is required: every call site passes the managed confirmer.
    let trash = code_only(&read("src/trash.rs"));
    assert!(trash.contains("confirmer: Arc<dyn MoveConfirmer>"));
    assert!(trash.contains("ApplyOptions::default()"));
    assert!(
        !trash.contains("allow_unprotected_starred"),
        "the shell never sets the CLI-only option"
    );
    assert!(
        !trash.contains("confirm_timeout"),
        "the shell keeps the engine's timeout"
    );
    // 2. The command takes the one process-wide `NativeConfirmer` from managed state, built in `run()`.
    let commands = code_only(&read("src/commands.rs"));
    let at = commands
        .find("pub async fn trash_apply(")
        .expect("the command");
    let body = &commands[at..];
    assert!(body.contains("confirmer: State<'_, Arc<NativeConfirmer>>"));
    assert!(body.contains("trash::apply_on("));
    assert!(body.contains("CURRENT_PLATFORM,"));
    let squeezed: String = body.split_whitespace().collect();
    assert!(squeezed.contains("state.scan(),request,confirmer"));
    let lib = code_only(&read("src/lib.rs"));
    assert_eq!(
        lib.matches("NativeConfirmer::new(").count(),
        1,
        "one confirmer, built once"
    );
    assert!(lib.contains("app.manage(confirmer)"));
    // 3. No switch in the shell turns the window off: no feature, environment variable, argument or build-mode branch.
    for (rel, text) in sources() {
        let code = code_only(&text);
        for forbidden in [
            "debug_assertions",
            "option_env!",
            "env::var",
            "std::env",
            "cfg(feature",
            "cfg!(feature",
            "env!(\"WHOSMAILING",
        ] {
            // Positive control (spec 11 I98): the token matches a planted use of the variable form.
            assert!(
                !forbidden.starts_with("env!")
                    || code_only("const A: &str = env!(\"WHOSMAILING_DB\");").contains(forbidden)
            );
            if [
                "src/core.rs",
                "src/accounts.rs",
                "src/lockdown.rs",
                "src/main.rs",
            ]
            .contains(&rel.as_str())
                || rel.starts_with("examples/")
            {
                continue; // data source, lock-down and the Windows subsystem attribute: none reaches a confirmer
            }
            assert!(!code.contains(forbidden), "{rel} contains `{forbidden}`");
        }
    }
}

#[test]
fn nothing_the_page_sends_reaches_the_text_of_the_window() {
    let confirm = code_only(&read("src/confirm.rs"));
    // The one thing confirm.rs takes from the wire is the closed list of languages (spec 12 D7): no request, no text.
    let import = "use whosmailing_bridge::UiLanguage;";
    assert!(confirm.contains(import));
    let confirm = confirm.replacen(import, "", 1);
    for forbidden in [
        "TrashApplyRequest",
        "TrashPlanRequest",
        "whosmailing_bridge",
        "BackendError",
    ] {
        assert!(
            !confirm.contains(forbidden),
            "src/confirm.rs names {forbidden}"
        );
    }
    // Positive control (spec 11 I98): the bridge name looked for above is the one the shell really uses.
    assert!(code_only(&read("src/trash.rs")).contains("whosmailing_bridge"));
    // The language of the request picks the strings of the one run, in the command.
    let commands = code_only(&read("src/commands.rs"));
    assert!(commands.contains("confirmer.in_language(request.language)"));
    assert_eq!(commands.matches("in_language(").count(), 1);
    // The text is built from the facts only.
    assert!(confirm.contains("pub fn render_text(&self, facts: &ConfirmFacts) -> WindowText"));
}

#[test]
fn the_dialog_is_built_on_the_main_thread_and_awaited_off_it() {
    let confirm = code_only(&read("src/confirm.rs"));
    // The test module (after `#[cfg(test)]`) may block on its own; the production half may not.
    let production = confirm
        .split("#[cfg(test)]")
        .next()
        .expect("production half");
    assert!(production.contains("run_on_main_thread"));
    assert_eq!(
        production.matches("block_on(").count(),
        1,
        "one block_on, in the dialog thread"
    );
    assert!(production.contains("std::thread::Builder::new()"));
    assert!(production.contains("AsyncMessageDialog"));
    assert!(
        !production.contains("MessageDialog::new()")
            || production.contains("AsyncMessageDialog::new()")
    );
    assert!(
        !production.contains(".blocking_recv("),
        "the engine's task never blocks on the channel"
    );
    assert!(!production.contains("recv_timeout") && !production.contains("thread::sleep"));
}

#[test]
fn the_shell_registers_no_plugin_and_names_no_dialog_plugin() {
    for (rel, text) in sources() {
        let code = code_only(&text);
        assert!(!code.contains(".plugin("), "{rel} registers a plugin");
        assert!(!code.contains("tauri_plugin_"), "{rel} names a plugin");
    }
    let cargo = read("Cargo.toml");
    assert!(!cargo.contains("tauri-plugin"), "no Tauri plugin crate");
    assert!(
        cargo.contains("rfd = { workspace = true }"),
        "rfd comes from the workspace pin"
    );
    let root =
        std::fs::read_to_string(manifest_dir().join("../../Cargo.toml")).expect("root manifest");
    assert!(
        root.contains(r#"rfd          = { version = "=0.18.0", default-features = false, features = ["common-controls-v6", "gtk3"] }"#),
        "rfd is pinned exactly, without its default features (no xdg-portal, no wayland)"
    );
}

#[test]
fn the_confirmer_is_the_only_new_thing_in_the_command_list() {
    // The window adds no command and no permission: the same seventeen names (the full cross-check is in
    // `tests/capabilities.rs`).
    let lib = code_only(&read("src/lib.rs"));
    let handler = &lib[lib.find("generate_handler![").expect("handler list")..];
    let handler = &handler[..handler.find(']').expect("end of the list")];
    assert_eq!(handler.matches("commands::").count(), 17);
    assert!(
        !handler.contains("confirm"),
        "no command can reach the confirmer"
    );
}
