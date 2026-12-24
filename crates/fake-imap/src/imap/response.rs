//! Serializers of the responses the fake sends: CAPABILITY, LIST, EXAMINE, STATUS.

use crate::config::FakeMailbox;
use crate::mailstore::{DELIMITER, wire_name};

/// The capability list of the real Gmail (spec 03 section 11.2), before authentication.
const CAPABILITIES: &str = "IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 UIDPLUS COMPRESS=DEFLATE ENABLE MOVE CONDSTORE ESEARCH UTF8=ACCEPT LIST-EXTENDED LIST-STATUS LITERAL- SPECIAL-USE AUTH=XOAUTH2 AUTH=OAUTHBEARER";
/// Flags of a mailbox, as Gmail announces them.
const FLAGS: &str = "\\Answered \\Flagged \\Draft \\Deleted \\Seen $Phishing $NotPhishing";
/// The `STATUS` items the fake answers.
pub(crate) const STATUS_ITEMS: [&str; 6] = [
    "MESSAGES",
    "RECENT",
    "UIDNEXT",
    "UIDVALIDITY",
    "UNSEEN",
    "HIGHESTMODSEQ",
];

/// The untagged line of an `EXAMINE` of a mailbox that has no modification sequences (`Fault::NoCondstore`).
pub(crate) const NOMODSEQ_LINE: &str =
    "* OK [NOMODSEQ] Sorry, this mailbox does not support modsequences.\r\n";

/// The capability words after the `CAPABILITY` atom. After authentication the `AUTH=` mechanisms are gone,
/// as on Gmail, so a client that reads the second list sees a different one. `condstore: false` also drops
/// `CONDSTORE` (`Fault::NoCondstore`), `move_cap: false` drops `MOVE` (`TrashMoveMode::OnWithoutMove`).
pub(crate) fn capability_words(authenticated: bool, condstore: bool, move_cap: bool) -> String {
    capability_words_with(authenticated, condstore, move_cap, false)
}

/// The mechanisms and the capability real Gmail adds to the pre-authentication list for an app password
/// (observed 2026-12-22: `... SASL-IR AUTH=XOAUTH2 AUTH=PLAIN AUTH=PLAIN-CLIENTTOKEN AUTH=OAUTHBEARER`).
const PLAIN_WORDS: [&str; 2] = ["AUTH=PLAIN", "AUTH=PLAIN-CLIENTTOKEN"];

/// `capability_words` with `plain: true` announcing `SASL-IR`, `AUTH=PLAIN` and `AUTH=PLAIN-CLIENTTOKEN` before
/// authentication, in Gmail's order (`SASL-IR` before the first `AUTH=`, the two PLAIN words after `AUTH=XOAUTH2`).
pub(crate) fn capability_words_with(
    authenticated: bool,
    condstore: bool,
    move_cap: bool,
    plain: bool,
) -> String {
    let mut words: Vec<&str> = Vec::new();
    for word in CAPABILITIES.split(' ') {
        if authenticated && word.starts_with("AUTH=") {
            continue;
        }
        if (!condstore && word == "CONDSTORE") || (!move_cap && word == "MOVE") {
            continue;
        }
        if plain && !authenticated && word == "AUTH=XOAUTH2" {
            words.push("SASL-IR");
            words.push(word);
            words.extend(PLAIN_WORDS);
            continue;
        }
        words.push(word);
    }
    words.join(" ")
}

/// An IMAP string for `text`: a quoted string when every byte is printable ASCII, else a literal.
pub(crate) fn astring(text: &str, out: &mut Vec<u8>) {
    if text.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        out.push(b'"');
        for b in text.bytes() {
            if b == b'"' || b == b'\\' {
                out.push(b'\\');
            }
            out.push(b);
        }
        out.push(b'"');
    } else {
        out.extend_from_slice(format!("{{{}}}\r\n", text.len()).as_bytes());
        out.extend_from_slice(text.as_bytes());
    }
}

/// `* LIST (<attributes>) "/" <name>`.
pub(crate) fn list_line(mailbox: &FakeMailbox, out: &mut Vec<u8>) {
    out.extend_from_slice(
        format!("* LIST ({}) \"{DELIMITER}\" ", mailbox.attributes.join(" ")).as_bytes(),
    );
    astring(&wire_name(mailbox), out);
    out.extend_from_slice(b"\r\n");
}

/// The untagged lines of a successful `EXAMINE` (spec 03 section 11.2). `with_modseq` adds
/// `[HIGHESTMODSEQ n]` when the mailbox has one.
pub(crate) fn examine_lines(mailbox: &FakeMailbox, with_modseq: bool, out: &mut Vec<u8>) {
    counter_lines(
        mailbox,
        with_modseq,
        "* OK [PERMANENTFLAGS ()] No permanent flags permitted.",
        out,
    );
}

/// The untagged lines of a successful `SELECT` (spec 07 section 12): the same counters, and the flags a client
/// may change.
pub(crate) fn select_lines(mailbox: &FakeMailbox, with_modseq: bool, out: &mut Vec<u8>) {
    counter_lines(
        mailbox,
        with_modseq,
        &format!("* OK [PERMANENTFLAGS ({FLAGS} \\*)] Flags permitted."),
        out,
    );
}

/// `* FLAGS`, the given `PERMANENTFLAGS` line, `UIDVALIDITY`, `EXISTS`, `RECENT`, `UIDNEXT` and, when asked,
/// `HIGHESTMODSEQ`.
fn counter_lines(mailbox: &FakeMailbox, with_modseq: bool, permanent: &str, out: &mut Vec<u8>) {
    let mut line = |text: String| {
        out.extend_from_slice(text.as_bytes());
        out.extend_from_slice(b"\r\n");
    };
    line(format!("* FLAGS ({FLAGS})"));
    line(permanent.to_owned());
    line(format!(
        "* OK [UIDVALIDITY {}] UIDs valid.",
        mailbox.uid_validity
    ));
    line(format!("* {} EXISTS", mailbox.messages));
    line(format!("* {} RECENT", mailbox.recent));
    line(format!(
        "* OK [UIDNEXT {}] Predicted next UID.",
        mailbox.uid_next
    ));
    if let (true, Some(modseq)) = (with_modseq, mailbox.highest_modseq) {
        line(format!("* OK [HIGHESTMODSEQ {modseq}] Highest."));
    }
}

/// The value of one `STATUS` item, `None` when the mailbox has none (`HIGHESTMODSEQ`).
fn status_value(mailbox: &FakeMailbox, item: &str) -> Option<String> {
    match item {
        "MESSAGES" => Some(mailbox.messages.to_string()),
        "RECENT" => Some(mailbox.recent.to_string()),
        "UIDNEXT" => Some(mailbox.uid_next.to_string()),
        "UIDVALIDITY" => Some(mailbox.uid_validity.to_string()),
        // Deterministic: one message in ten is unseen.
        "UNSEEN" => Some((mailbox.messages / 10).to_string()),
        "HIGHESTMODSEQ" => mailbox.highest_modseq.map(|m| m.to_string()),
        _ => None,
    }
}

/// `* STATUS <name> (<item> <value> ...)` for the requested items (uppercase), in order.
pub(crate) fn status_line(mailbox: &FakeMailbox, items: &[String], out: &mut Vec<u8>) {
    out.extend_from_slice(b"* STATUS ");
    astring(&wire_name(mailbox), out);
    let pairs: Vec<String> = items
        .iter()
        .filter_map(|item| status_value(mailbox, item).map(|v| format!("{item} {v}")))
        .collect();
    out.extend_from_slice(format!(" ({})\r\n", pairs.join(" ")).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(f: impl FnOnce(&mut Vec<u8>)) -> String {
        let mut out = Vec::new();
        f(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn capability_loses_auth_mechanisms_after_login() {
        let before = capability_words(false, true, true);
        let after = capability_words(true, true, true);
        assert!(before.starts_with("IMAP4rev1 "));
        assert!(before.contains("AUTH=XOAUTH2") && before.contains("SPECIAL-USE"));
        assert!(!after.contains("AUTH="));
        assert!(after.contains("CONDSTORE") && after.contains("SPECIAL-USE"));
        let without = capability_words(true, false, true);
        assert!(!without.contains("CONDSTORE") && without.contains("ESEARCH"));
        let no_move = capability_words(true, true, false);
        assert!(!no_move.split(' ').any(|w| w == "MOVE") && no_move.contains("UIDPLUS"));
        assert!(after.split(' ').any(|w| w == "MOVE"));
    }

    #[test]
    fn plain_words_are_announced_before_authentication_only_when_asked() {
        let off = capability_words_with(false, true, true, false);
        assert_eq!(off, capability_words(false, true, true));
        assert!(!off.contains("PLAIN") && !off.contains("SASL-IR"));
        let on = capability_words_with(false, true, true, true);
        assert!(
            on.contains("SASL-IR AUTH=XOAUTH2 AUTH=PLAIN AUTH=PLAIN-CLIENTTOKEN AUTH=OAUTHBEARER")
        );
        let after = capability_words_with(true, true, true, true);
        assert_eq!(after, capability_words(true, true, true));
    }

    #[test]
    fn list_line_encodes_the_name_in_utf7() {
        let m = FakeMailbox::new("[Gmail]/Messages envoy\u{e9}s")
            .with_attributes(&["\\HasNoChildren", "\\Sent"]);
        assert_eq!(
            text(|o| list_line(&m, o)),
            "* LIST (\\HasNoChildren \\Sent) \"/\" \"[Gmail]/Messages envoy&AOk-s\"\r\n"
        );
    }

    #[test]
    fn hostile_wire_names_become_literals_and_quotes_are_escaped() {
        let raw = FakeMailbox::new("x").with_wire_name("a\r\nb\u{e9}");
        assert!(text(|o| list_line(&raw, o)).contains("{6}\r\na\r\nb\u{e9}"));
        let quoted = FakeMailbox::new("a\"b\\c").with_wire_name("a\"b\\c");
        assert!(text(|o| list_line(&quoted, o)).contains(r#""a\"b\\c""#));
    }

    #[test]
    fn examine_reports_the_counters() {
        let m = FakeMailbox::new("INBOX")
            .with_messages(3)
            .with_uid_validity(77);
        let out = text(|o| examine_lines(&m, true, o));
        for expected in [
            "* FLAGS (",
            "[PERMANENTFLAGS ()]",
            "[UIDVALIDITY 77]",
            "* 3 EXISTS\r\n",
            "* 0 RECENT\r\n",
            "[UIDNEXT 4]",
            "[HIGHESTMODSEQ 31]",
        ] {
            assert!(out.contains(expected), "{expected} in {out}");
        }
        assert!(!text(|o| examine_lines(&m, false, o)).contains("HIGHESTMODSEQ"));
        let none = m.with_highest_modseq(None);
        assert!(!text(|o| examine_lines(&none, true, o)).contains("HIGHESTMODSEQ"));
    }

    #[test]
    fn select_differs_from_examine_only_by_the_permanent_flags() {
        let m = FakeMailbox::new("INBOX")
            .with_messages(3)
            .with_uid_validity(77);
        let examine = text(|o| examine_lines(&m, true, o));
        let select = text(|o| select_lines(&m, true, o));
        assert!(select.contains("[PERMANENTFLAGS (\\Answered") && select.contains("\\*)]"));
        let strip = |t: &str| {
            t.lines()
                .filter(|l| !l.contains("PERMANENTFLAGS"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(strip(&examine), strip(&select));
    }

    #[test]
    fn status_answers_in_the_order_asked_and_skips_missing_items() {
        let m = FakeMailbox::new("INBOX").with_messages(25);
        let items: Vec<String> = ["UIDNEXT", "MESSAGES", "UNSEEN"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(
            text(|o| status_line(&m, &items, o)),
            "* STATUS \"INBOX\" (UIDNEXT 26 MESSAGES 25 UNSEEN 2)\r\n"
        );
        let none = m.with_highest_modseq(None);
        let items = vec!["HIGHESTMODSEQ".to_owned()];
        assert_eq!(
            text(|o| status_line(&none, &items, o)),
            "* STATUS \"INBOX\" ()\r\n"
        );
    }
}
