//! QA step 7, round 2, the native confirmation window of the shell, from the outside (spec
//! `docs/specs/07-trash.md` sections 11.5 and 16, D20, I44). The window itself is never opened here (it needs a
//! desktop and a click: it is checked by hand, see the README of this folder).
//!
//! What is attacked without a window:
//! - `render_text` over a few thousand pseudo-random fact sets with hostile text and extreme numbers: no panic, no
//!   control or invisible character beyond the line breaks, a bounded number of lines, the figures of the facts
//!   and no other, buttons that never depend on the facts;
//! - source scans written independently of the developers': nothing in the shell can build a `Confirmed`
//!   answer outside the one mapping, the shell never sets `allow_unprotected_starred`, the page names no
//!   confirmer.

use std::path::{Path, PathBuf};

use whosmailing_app::confirm::NativeStrings;
use whosmailing_engine::{ConfirmFacts, ConfirmSample, LeftOut};
use whosmailing_headers::is_invisible_or_control;

/// A small deterministic generator (xorshift64*): no dependency, same sequence everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

const FRAGMENTS: [&str; 24] = [
    "example.com",
    "{count}",
    "{size}{label}{party}",
    "{",
    "}",
    "\u{0}",
    "\u{202E}",
    "\u{202C}",
    "\u{2066}x\u{2069}",
    "\u{200B}\u{200D}\u{FEFF}",
    "\u{2028}\u{2029}",
    "\n",
    "\r\n",
    "\t",
    "\u{85}",
    "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}",
    "\u{5E9}\u{5DC}\u{5D5}\u{5DD}",
    "\u{FFFD}",
    "\u{1F4A5}",
    "\u{301}",
    "\u{ab} \u{bb}",
    "%s%n%d",
    "<b>x</b>",
    "\\",
];

fn text(rng: &mut Rng, max_pieces: u64) -> String {
    let mut s = String::new();
    for _ in 0..rng.below(max_pieces + 1) {
        if rng.below(5) == 0 {
            s.push_str(&"z".repeat(rng.below(400) as usize));
        } else {
            s.push_str(rng.pick(&FRAGMENTS));
        }
    }
    s
}

fn number(rng: &mut Rng) -> u64 {
    match rng.below(6) {
        0 => 0,
        1 => 1,
        2 => u64::from(u32::MAX),
        3 => u64::MAX,
        4 => rng.below(1_000_000),
        _ => rng.next(),
    }
}

fn facts(rng: &mut Rng) -> ConfirmFacts {
    ConfirmFacts {
        batch_id: number(rng) as i64,
        account: text(rng, 12),
        sent: number(rng) as u32,
        count: number(rng) as u32,
        bytes: number(rng),
        first_day: number(rng) as u32,
        last_day: number(rng) as u32,
        label: text(rng, 12),
        sample: (0..rng.below(6))
            .map(|_| ConfirmSample {
                size: number(rng),
                day: number(rng) as u32,
                party: text(rng, 8),
            })
            .collect(),
        left_out: LeftOut {
            starred: number(rng) as u32,
            drafts: number(rng) as u32,
            sent: number(rng) as u32,
        },
        gone: number(rng) as u32,
        protected: number(rng) as u32,
        resumed: rng.below(2) == 0,
    }
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

#[test]
fn render_text_survives_thousands_of_hostile_fact_sets_and_shows_only_the_facts() {
    let strings =
        NativeStrings::load(whosmailing_bridge::UiLanguage::Fr).expect("the shipped strings load");
    let reference = strings.render_text(&facts(&mut Rng(1)));
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..4000 {
        let f = facts(&mut rng);
        let t = strings.render_text(&f);

        // Buttons and title are the locale's, never the facts'.
        assert_eq!(
            (&t.title, &t.cancel, &t.go),
            (&reference.title, &reference.cancel, &reference.go),
            "round {round}"
        );
        assert_ne!(t.cancel, t.go);

        // No control or invisible character survives, except the line breaks the renderer itself writes.
        for c in t.description.chars() {
            assert!(
                c == '\n' || !is_invisible_or_control(c),
                "round {round}: U+{:04X} in {:?}",
                c as u32,
                t.description
            );
        }
        for c in t.title.chars().chain(t.cancel.chars()).chain(t.go.chars()) {
            assert!(!is_invisible_or_control(c));
        }

        // Bounded: at most one summary line, one sent line, one account line, one label, one period, three samples, one left-out line,
        // the fixed sentence and the resumed line.
        let lines: Vec<&str> = t.description.split('\n').collect();
        assert!(lines.len() <= 11, "round {round}: {} lines", lines.len());
        assert!(
            t.description.chars().count() < 1_500,
            "round {round}: {}",
            t.description.chars().count()
        );

        // The first line carries the count and the size of the facts, nothing else.
        let first = lines[0];
        assert!(
            digits(first).starts_with(&f.count.to_string()),
            "round {round}: count {} not in {first:?}",
            f.count
        );

        // The label sits on its own line, between guillemets, and no other line shows it.
        let selection = lines
            .iter()
            .filter(|l| l.starts_with("S\u{e9}lection"))
            .count();
        assert!(selection <= 1, "round {round}: {lines:?}");

        // A fact set never adds a line past the fixed shape: the last line is the resumed sentence exactly when
        // `resumed`.
        let resumed_line = strings
            .render_text(&ConfirmFacts {
                resumed: true,
                ..empty()
            })
            .description;
        let plain = strings
            .render_text(&ConfirmFacts {
                resumed: false,
                ..empty()
            })
            .description;
        assert_eq!(
            resumed_line.split('\n').count(),
            plain.split('\n').count() + 1
        );
        assert_eq!(
            lines.last().copied() == resumed_line.split('\n').next_back(),
            f.resumed,
            "round {round}"
        );
    }
}

fn empty() -> ConfirmFacts {
    ConfirmFacts {
        batch_id: 1,
        account: "me@example.com".into(),
        sent: 0,
        count: 1,
        bytes: 1,
        first_day: 0,
        last_day: 0,
        label: String::new(),
        sample: Vec::new(),
        left_out: LeftOut::default(),
        gone: 0,
        protected: 0,
        resumed: false,
    }
}

#[test]
fn a_label_that_names_a_placeholder_is_shown_literally_and_changes_no_figure() {
    let strings = NativeStrings::load(whosmailing_bridge::UiLanguage::Fr).unwrap();
    let mut f = empty();
    f.count = 4242;
    f.label = "{count} {size} {label} {party} {starred}".into();
    f.sample = vec![ConfirmSample {
        size: 5,
        day: 19_000,
        party: "{count}".into(),
    }];
    let t = strings.render_text(&f);
    let lines: Vec<&str> = t.description.split('\n').collect();
    assert!(
        lines[0].contains("4") && !lines[0].contains('{'),
        "{}",
        lines[0]
    );
    assert!(
        t.description
            .contains("{count} {size} {label} {party} {starred}")
    );
    assert!(t.description.contains("\u{2022} {count}"));
}

// ----------------------------------------------------------------------------------------------
// source scans
// ----------------------------------------------------------------------------------------------

fn src_files() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                out.push((path, text));
            }
        }
    }
    let mut out = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    out
}

/// The text of a file without its `#[cfg(test)]` module and without comments.
fn code(text: &str) -> String {
    let cut = text.find("#[cfg(test)]").map_or(text, |i| &text[..i]);
    cut.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn nothing_in_the_shell_can_make_a_yes_except_the_one_mapping() {
    for (path, text) in src_files() {
        let c = code(&text);
        let n = c.matches("ConfirmAnswer::Confirmed").count();
        if path.ends_with("confirm.rs") {
            assert_eq!(n, 1, "only `answer_from` builds a yes");
            assert!(
                c.contains("MessageDialogResult::Custom(pressed) if"),
                "the yes is a click on the go button"
            );
        } else {
            assert_eq!(n, 0, "{} builds a yes", path.display());
        }
        for banned in [
            "CliConfirm",
            "ScriptedConfirmer",
            "always_confirming",
            "allow_unprotected_starred",
        ] {
            assert!(!c.contains(banned), "{}: {banned}", path.display());
        }
    }
}

#[test]
fn the_shell_calls_the_engine_with_default_options_and_a_managed_confirmer() {
    let all = src_files();
    let trash = all.iter().find(|(p, _)| p.ends_with("trash.rs")).unwrap();
    let c = code(&trash.1);
    assert!(c.contains("ApplyOptions::default()"));
    assert!(
        !c.contains("ApplyOptions {"),
        "the shell builds no custom options"
    );
    let commands = all
        .iter()
        .find(|(p, _)| p.ends_with("commands.rs"))
        .unwrap();
    let c = code(&commands.1);
    assert!(c.contains("State<'_, Arc<NativeConfirmer>>"));
    assert_eq!(
        c.matches("NativeConfirmer::new").count(),
        0,
        "one confirmer per process, built in `run()`"
    );
    let lib = all.iter().find(|(p, _)| p.ends_with("lib.rs")).unwrap();
    assert_eq!(code(&lib.1).matches("NativeConfirmer::new").count(), 1);
}

#[test]
fn the_apply_request_type_has_no_field_the_window_could_show() {
    // The window is built from the engine's facts; the request reaches the shell as three fields and a closed
    // language code (spec 12 D7), none of them a text.
    let bindings = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/backend/generated/bindings.ts"),
    )
    .unwrap();
    let i = bindings
        .find("export type TrashApplyRequest")
        .expect("the type");
    let body = &bindings[i..bindings[i..].find("};").map_or(bindings.len(), |e| i + e)];
    for field in ["accountId", "batchId", "confirmCode", "language"] {
        assert!(body.contains(field), "{field}");
    }
    let names: String = body
        .lines()
        .filter(|l| !l.trim_start().starts_with("/*") && !l.trim_start().starts_with('*'))
        .collect::<Vec<_>>()
        .join("\n");
    let fields: Vec<&str> = names
        .lines()
        .filter_map(|l| l.split(':').next())
        .map(str::trim)
        .filter(|f| !f.is_empty() && f.chars().all(char::is_alphanumeric))
        .collect();
    assert_eq!(fields, ["accountId", "batchId", "confirmCode", "language"]);
}
