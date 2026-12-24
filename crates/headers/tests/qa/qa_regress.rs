//! QA regression suite for the header sanitization commit (`fcd18c4`).
//!
//! The documented policy (SECURITY.md G2/G3, `sanitize_cases.rs`) covers C0/C1
//! controls, DEL, bidi controls and the zero-width / soft-hyphen family. The CLI
//! (`output::sanitize`) treats a wider set as "invisible or direction-changing
//! characters used for spoofing". This file checks (a) that the policy is stable
//! (re-parsing an accepted address gives the same address, in any position of a
//! hostile mixture) and (b) the gap between the two sets.

use whosmailing_headers::{Address, parse_address_list};

/// Characters the CLI escapes on output but the header policy does not list:
/// line / paragraph separators, invisible math operators, deprecated format
/// characters, combining grapheme joiner, fillers, Mongolian / Khmer invisibles,
/// annotation anchors and tag characters.
fn cli_only_invisibles() -> Vec<char> {
    let mut v = vec!['\u{2028}', '\u{2029}', '\u{034F}', '\u{115F}', '\u{1160}'];
    v.extend(['\u{17B4}', '\u{17B5}', '\u{3164}', '\u{FFA0}']);
    v.extend('\u{180B}'..='\u{180E}');
    v.extend('\u{2061}'..='\u{2064}');
    v.extend('\u{206A}'..='\u{206F}');
    v.extend('\u{FFF9}'..='\u{FFFB}');
    v.extend(['\u{E0001}', '\u{E0020}', '\u{E0041}', '\u{E007F}']);
    v
}

fn leaks(a: &Address, c: char) -> Option<&'static str> {
    if a.name.contains(c) {
        Some("name")
    } else if a.local.contains(c) {
        Some("local")
    } else if a.domain.contains(c) {
        Some("domain")
    } else {
        None
    }
}

/// An invisible character must not survive in the name, local part or host of a
/// returned address (it would let two addresses look identical while differing, or
/// hide text from a human reviewer). Either the address is dropped or the character
/// is removed, as for the zero-width family.
///
/// Gap (low severity): the header layer only handles bidi controls, zero-width
/// characters, U+00AD and U+2060; the characters below pass through as is.
#[test]
fn invisible_characters_outside_the_policy_do_not_survive() {
    let mut failures = Vec::new();
    for c in cli_only_invisibles() {
        let inputs = [
            format!("\"Jo{c}hn\" <john@example.com>"),
            format!("<jo{c}hn@example.com>"),
            format!("<john@exa{c}mple.com>"),
            format!("Jo{c}hn <john@example.com>"),
            format!("john@exa{c}mple.com"),
        ];
        for input in inputs {
            for a in parse_address_list(input.as_bytes()) {
                if let Some(field) = leaks(&a, c) {
                    failures.push(format!("U+{:04X} in {field} of {input:?}", u32::from(c)));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} leaks, first: {:#?}",
        failures.len(),
        &failures[..failures.len().min(8)]
    );
}

/// Whatever the policy accepts is a fixed point: formatting an accepted address as
/// `name <addr>` and parsing it again returns the same name, local part and host,
/// wherever a hostile character sits.
#[test]
fn accepted_addresses_are_fixed_points_of_the_policy() {
    let hostile: Vec<char> = [
        '\u{1b}', '\u{7}', '\u{7f}', '\u{85}', '\u{9b}', '\u{200B}', '\u{200E}', '\u{202E}',
        '\u{2066}', '\u{00AD}', '\u{FEFF}', '\u{2060}', '\t', '\r', '\n', ' ',
    ]
    .into_iter()
    .chain(cli_only_invisibles())
    .collect();
    let mut checked = 0;
    for c in hostile {
        let inputs = [
            format!("\"Na{c}me\" <loc{c}al@ho{c}st.example>"),
            format!("{c}Name <local@host.example{c}>"),
            format!("Name <{c}local@host.example>"),
            format!("Na{c}me <local@{c}host.example>"),
            format!("local{c}@host.example"),
            format!("\"{c}\" <local@host.example>"),
        ];
        for input in inputs {
            for a in parse_address_list(input.as_bytes()) {
                let again_input = format!("\"{}\" <{}>", a.name.replace('"', ""), a.addr());
                let again = parse_address_list(again_input.as_bytes());
                assert_eq!(again.len(), 1, "{input:?} -> {again_input:?}");
                assert_eq!(again[0].local, a.local, "{input:?}");
                assert_eq!(again[0].domain, a.domain, "{input:?}");
                assert_eq!(again[0].name, a.name, "{input:?}");
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "nothing was accepted: the sweep is vacuous");
}

/// Hostile characters only ever drop an address or get removed: a long list of
/// alternating hostile / clean addresses never yields an address that was not in the
/// clean subset, and the clean ones keep their order.
#[test]
fn hostile_entries_do_not_disturb_their_clean_neighbours() {
    let list = "a@one.example, b\u{1b}x@two.example, c@thr\u{202e}ee.example, d@four.example, \
         \"e\u{200b}\" <e@five.example>, f\u{9b}@six.example, g@seven.example";
    let got: Vec<String> = parse_address_list(list.as_bytes())
        .iter()
        .map(Address::addr)
        .collect();
    assert_eq!(
        got,
        [
            "a@one.example",
            "d@four.example",
            "e@five.example",
            "g@seven.example"
        ]
    );
}
