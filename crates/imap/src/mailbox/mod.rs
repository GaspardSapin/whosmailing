//! Mailbox names, SPECIAL-USE roles and the `LIST` result (spec 03 section 6.2).

use std::collections::HashSet;

use whosmailing_headers::is_invisible_or_control;

use crate::error::ImapError;

pub(crate) mod modutf7;

/// Longest wire name kept, in bytes (longer is dropped and counted).
const MAX_WIRE_BYTES: usize = 4096;
/// Longest display name kept, in characters (longer is dropped and counted).
const MAX_DISPLAY_CHARS: usize = 1024;
/// The name of the inbox, the one mailbox every IMAP server has.
const INBOX: &str = "INBOX";

/// A SPECIAL-USE role. The role comes from the `LIST` attribute, never from the (localized) name.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpecialUse {
    /// `\All`: every message (Gmail "All Mail").
    All,
    /// `\Archive`.
    Archive,
    /// `\Drafts`.
    Drafts,
    /// `\Flagged` (Gmail "Starred").
    Flagged,
    /// `\Important`.
    Important,
    /// `\Junk` (Spam).
    Junk,
    /// `\Sent`.
    Sent,
    /// `\Trash`.
    Trash,
}

/// The roles Gmail is expected to expose (`MailboxList::missing_expected`).
const EXPECTED: [SpecialUse; 5] = [
    SpecialUse::All,
    SpecialUse::Sent,
    SpecialUse::Trash,
    SpecialUse::Junk,
    SpecialUse::Drafts,
];

impl SpecialUse {
    /// Maps a `LIST` attribute (for example `\All`, ASCII case-insensitive) to a role.
    ///
    /// Input: the attribute with its backslash. Output: the role, or `None` for any other attribute.
    pub fn from_attribute(a: &str) -> Option<SpecialUse> {
        let name = a.strip_prefix('\\')?;
        [
            SpecialUse::All,
            SpecialUse::Archive,
            SpecialUse::Drafts,
            SpecialUse::Flagged,
            SpecialUse::Important,
            SpecialUse::Junk,
            SpecialUse::Sent,
            SpecialUse::Trash,
        ]
        .into_iter()
        .find(|role| role.as_str().eq_ignore_ascii_case(name))
    }

    /// The wire name of the role: `"all"`, `"archive"`, `"drafts"`, `"flagged"`, `"important"`, `"junk"`,
    /// `"sent"`, `"trash"`.
    pub fn as_str(self) -> &'static str {
        match self {
            SpecialUse::All => "all",
            SpecialUse::Archive => "archive",
            SpecialUse::Drafts => "drafts",
            SpecialUse::Flagged => "flagged",
            SpecialUse::Important => "important",
            SpecialUse::Junk => "junk",
            SpecialUse::Sent => "sent",
            SpecialUse::Trash => "trash",
        }
    }
}

/// A mailbox name: the ASCII modified UTF-7 form used on the wire and its UTF-8 display form.
///
/// Built only from a `LIST` response (the constructor is crate-private), so an arbitrary string cannot become a
/// name to `EXAMINE`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MailboxName {
    wire: String,
    display: String,
}

impl MailboxName {
    /// Builds a name from the text of a `LIST` response.
    ///
    /// Errors: `Protocol` when the text is empty, longer than 4,096 bytes, not printable ASCII, not valid modified
    /// UTF-7, longer than 1,024 characters once decoded, or when the decoded name holds a control or invisible
    /// character (`whosmailing_headers::is_invisible_or_control`).
    pub(crate) fn from_wire(wire: &str) -> Result<MailboxName, ImapError> {
        if wire.is_empty() || wire.len() > MAX_WIRE_BYTES {
            return Err(ImapError::Protocol("mailbox name length out of range"));
        }
        let display = modutf7::decode(wire).ok_or(ImapError::Protocol(
            "mailbox name is not valid modified UTF-7",
        ))?;
        if display.chars().count() > MAX_DISPLAY_CHARS {
            return Err(ImapError::Protocol("mailbox name is too long"));
        }
        if display.chars().any(is_invisible_or_control) {
            return Err(ImapError::Protocol(
                "mailbox name has a control or invisible character",
            ));
        }
        Ok(MailboxName {
            wire: wire.to_owned(),
            display,
        })
    }

    /// The wire name (ASCII, modified UTF-7).
    pub fn wire(&self) -> &str {
        &self.wire
    }

    /// The decoded name, for display (still untrusted text: sanitize before showing).
    pub fn display(&self) -> &str {
        &self.display
    }

    /// Whether this is `INBOX` (any case).
    pub fn is_inbox(&self) -> bool {
        self.wire.eq_ignore_ascii_case("INBOX")
    }
}

/// One mailbox of a `LIST` response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxInfo {
    /// The name.
    pub name: MailboxName,
    /// The hierarchy delimiter, when the server gives one.
    pub delimiter: Option<char>,
    /// The role, from the attribute.
    pub special_use: Option<SpecialUse>,
    /// `false` for `\Noselect` and `\NonExistent` (`[Gmail]` is one).
    pub selectable: bool,
    /// `\HasChildren` / `\HasNoChildren`, when present.
    pub has_children: Option<bool>,
}

/// One `LIST` entry as the session read it: the attributes with their backslash, the delimiter text and the raw
/// wire name. Untrusted until [`ListBuilder::push`] has checked it.
#[derive(Clone, Debug)]
pub(crate) struct RawEntry {
    /// Name attributes, for example `\HasNoChildren`, `\All`.
    pub attributes: Vec<String>,
    /// The hierarchy delimiter text (`None` for `NIL`).
    pub delimiter: Option<String>,
    /// The wire name.
    pub name: String,
}

/// Builds a [`MailboxList`] entry by entry, enforcing the bounds of spec 03 section 6.5 and 6.2.
#[derive(Debug)]
pub(crate) struct ListBuilder {
    list: MailboxList,
    seen: HashSet<String>,
    entries: usize,
    max_mailboxes: usize,
}

impl ListBuilder {
    /// A builder that accepts at most `max_mailboxes` entries (kept or dropped).
    pub(crate) fn new(max_mailboxes: usize) -> ListBuilder {
        ListBuilder {
            list: MailboxList::default(),
            seen: HashSet::new(),
            entries: 0,
            max_mailboxes,
        }
    }

    /// Adds one entry. A name that cannot be decoded, holds an invisible character, is over-long or repeats an
    /// earlier wire name is dropped and counted; `INBOX` is the same name in any case.
    ///
    /// Errors: `TooLarge` when the entry count exceeds the bound.
    pub(crate) fn push(&mut self, entry: RawEntry) -> Result<(), ImapError> {
        self.entries += 1;
        if self.entries > self.max_mailboxes {
            return Err(ImapError::TooLarge("too many mailboxes in LIST"));
        }
        let Ok(name) = MailboxName::from_wire(&entry.name) else {
            self.list.dropped = self.list.dropped.saturating_add(1);
            return Ok(());
        };
        let key = if name.is_inbox() {
            INBOX.to_owned()
        } else {
            name.wire().to_owned()
        };
        if !self.seen.insert(key) {
            self.list.dropped = self.list.dropped.saturating_add(1);
            return Ok(());
        }
        let (special_use, selectable, has_children) = interpret(&entry.attributes);
        self.list.mailboxes.push(MailboxInfo {
            name,
            delimiter: entry.delimiter.as_deref().and_then(single_char),
            special_use,
            selectable,
            has_children,
        });
        Ok(())
    }

    /// The finished list.
    pub(crate) fn finish(self) -> MailboxList {
        self.list
    }
}

/// Undoes the escapes of an IMAP quoted string: a backslash followed by a backslash or a double quote stands for
/// that second character; any other backslash stays.
///
/// `imap-proto` hands over the text between the quotes as it was sent, escapes included, and an atom can hold
/// neither character, so a name or delimiter that has a backslash was quoted. (A name sent as a literal is not
/// escaped, and one that holds an escape-looking pair would be read wrongly: Gmail quotes its names.) The name
/// is escaped again exactly once when `EXAMINE` quotes it.
pub(crate) fn unescape_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(&next @ ('\\' | '"'))) => {
                out.push(next);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// The delimiter as one visible character, or `None` for anything else.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    (chars.next().is_none() && !is_invisible_or_control(c)).then_some(c)
}

/// Reads the role, the selectability and the children flag out of the attributes. The first role attribute wins.
fn interpret(attributes: &[String]) -> (Option<SpecialUse>, bool, Option<bool>) {
    let mut role = None;
    let mut selectable = true;
    let mut children = None;
    for attribute in attributes {
        if role.is_none() {
            role = SpecialUse::from_attribute(attribute);
        }
        if attribute.eq_ignore_ascii_case("\\Noselect")
            || attribute.eq_ignore_ascii_case("\\NonExistent")
        {
            selectable = false;
        } else if attribute.eq_ignore_ascii_case("\\HasChildren") {
            children = Some(true);
        } else if attribute.eq_ignore_ascii_case("\\HasNoChildren")
            || attribute.eq_ignore_ascii_case("\\Noinferiors")
        {
            children = Some(false);
        }
    }
    (role, selectable, children)
}

/// The result of `LIST "" "*"`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailboxList {
    /// The kept mailboxes, in server order.
    pub mailboxes: Vec<MailboxInfo>,
    /// How many were dropped (undecodable, invisible character, over-long, duplicate wire name).
    pub dropped: u32,
}

impl MailboxList {
    /// The mailbox with the given role, if listed.
    pub fn find_special(&self, u: SpecialUse) -> Option<&MailboxInfo> {
        self.mailboxes.iter().find(|m| m.special_use == Some(u))
    }

    /// Resolves user input against the listed names: display name exact (`INBOX` in any case), selectable
    /// mailboxes only. An arbitrary string is never examined.
    pub fn resolve(&self, user_input: &str) -> Option<&MailboxInfo> {
        self.mailboxes.iter().find(|m| {
            m.selectable
                && (m.name.display() == user_input
                    || (m.name.is_inbox() && user_input.eq_ignore_ascii_case("INBOX")))
        })
    }

    /// The roles among `All`, `Sent`, `Trash`, `Junk`, `Drafts` that no listed mailbox carries (Gmail "Show in
    /// IMAP" switched off), in that order.
    pub fn missing_expected(&self) -> Vec<SpecialUse> {
        EXPECTED
            .into_iter()
            .filter(|role| self.find_special(*role).is_none())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(wire: &str, role: Option<SpecialUse>, selectable: bool) -> MailboxInfo {
        MailboxInfo {
            name: MailboxName {
                wire: wire.to_owned(),
                display: wire.to_owned(),
            },
            delimiter: Some('/'),
            special_use: role,
            selectable,
            has_children: None,
        }
    }

    #[test]
    fn attribute_mapping_is_case_insensitive_and_needs_the_backslash() {
        assert_eq!(SpecialUse::from_attribute("\\All"), Some(SpecialUse::All));
        assert_eq!(
            SpecialUse::from_attribute("\\TRASH"),
            Some(SpecialUse::Trash)
        );
        assert_eq!(SpecialUse::from_attribute("All"), None);
        assert_eq!(SpecialUse::from_attribute("\\HasChildren"), None);
        assert_eq!(SpecialUse::Flagged.as_str(), "flagged");
    }

    #[test]
    fn resolve_requires_a_listed_selectable_name() {
        let list = MailboxList {
            mailboxes: vec![
                info("INBOX", None, true),
                info("[Gmail]", None, false),
                info("[Gmail]/Corbeille", Some(SpecialUse::Trash), true),
            ],
            dropped: 0,
        };
        assert!(list.resolve("inbox").is_some());
        assert!(list.resolve("[Gmail]/Corbeille").is_some());
        assert!(list.resolve("[Gmail]").is_none());
        assert!(list.resolve("Unlisted").is_none());
    }

    #[test]
    fn missing_expected_reports_absent_roles_in_order() {
        let list = MailboxList {
            mailboxes: vec![info("a", Some(SpecialUse::All), true)],
            dropped: 0,
        };
        assert_eq!(
            list.missing_expected(),
            vec![
                SpecialUse::Sent,
                SpecialUse::Trash,
                SpecialUse::Junk,
                SpecialUse::Drafts
            ]
        );
    }

    fn raw(name: &str, attrs: &[&str]) -> RawEntry {
        RawEntry {
            attributes: attrs.iter().map(|a| (*a).to_owned()).collect(),
            delimiter: Some("/".to_owned()),
            name: name.to_owned(),
        }
    }

    #[test]
    fn roles_come_from_attributes_and_the_localized_name_is_decoded() {
        let mut b = ListBuilder::new(100);
        b.push(raw("INBOX", &["\\HasNoChildren"])).unwrap();
        b.push(raw("[Gmail]", &["\\HasChildren", "\\Noselect"]))
            .unwrap();
        b.push(raw(
            "[Gmail]/Messages envoy&AOk-s",
            &["\\HasNoChildren", "\\Sent"],
        ))
        .unwrap();
        b.push(raw(
            "[Gmail]/Tous les messages",
            &["\\All", "\\HasNoChildren"],
        ))
        .unwrap();
        b.push(raw("[Gmail]/Important", &["\\Important"])).unwrap();
        let list = b.finish();
        assert_eq!(list.dropped, 0);
        assert!(list.mailboxes[0].name.is_inbox());
        assert_eq!(list.mailboxes[0].special_use, None);
        assert!(!list.mailboxes[1].selectable);
        assert_eq!(list.mailboxes[1].has_children, Some(true));
        let sent = list.find_special(SpecialUse::Sent).unwrap();
        assert_eq!(sent.name.display(), "[Gmail]/Messages envoy\u{e9}s");
        assert_eq!(sent.name.wire(), "[Gmail]/Messages envoy&AOk-s");
        assert_eq!(sent.delimiter, Some('/'));
        assert!(list.find_special(SpecialUse::Important).is_some());
        assert!(list.resolve("[Gmail]/Messages envoy\u{e9}s").is_some());
        assert_eq!(
            list.missing_expected(),
            vec![SpecialUse::Trash, SpecialUse::Junk, SpecialUse::Drafts]
        );
    }

    #[test]
    fn hostile_names_are_dropped_and_counted() {
        let mut b = ListBuilder::new(100);
        for name in [
            "",                // empty
            "&AOk",            // undecodable
            "caf\u{e9}",       // raw non-ASCII
            "a&ICs-b",         // U+202B right-to-left embedding: invisible
            "a&AAA-b",         // U+0000: control
            &"x".repeat(4097), // over-long wire name
        ] {
            b.push(raw(name, &[])).unwrap();
        }
        let long_display = format!("&{}-", "AGEAYQBh".repeat(300)); // 900 chars: fine
        b.push(raw(&long_display, &[])).unwrap();
        let too_long_display = format!("&{}-", "AGEAYQBh".repeat(600)); // 1,800 chars
        b.push(raw(&too_long_display, &[])).unwrap();
        let list = b.finish();
        assert_eq!(list.mailboxes.len(), 1, "only the 900-char name is kept");
        assert_eq!(list.dropped, 7);
    }

    #[test]
    fn duplicates_keep_the_first_and_inbox_is_one_name() {
        let mut b = ListBuilder::new(100);
        b.push(raw("Work", &["\\Drafts"])).unwrap();
        b.push(raw("Work", &["\\Sent"])).unwrap();
        b.push(raw("INBOX", &[])).unwrap();
        b.push(raw("Inbox", &[])).unwrap();
        let list = b.finish();
        assert_eq!(list.mailboxes.len(), 2);
        assert_eq!(list.dropped, 2);
        assert_eq!(list.mailboxes[0].special_use, Some(SpecialUse::Drafts));
    }

    #[test]
    fn the_entry_bound_is_too_large_not_silent() {
        let mut b = ListBuilder::new(3);
        for i in 0..3 {
            b.push(raw(&format!("m{i}"), &[])).unwrap();
        }
        assert!(matches!(
            b.push(raw("m3", &[])),
            Err(ImapError::TooLarge(_))
        ));
        // Dropped entries count toward the bound too.
        let mut b = ListBuilder::new(2);
        b.push(raw("&AOk", &[])).unwrap();
        b.push(raw("&AOk", &[])).unwrap();
        assert!(matches!(b.push(raw("x", &[])), Err(ImapError::TooLarge(_))));
    }

    #[test]
    fn delimiters_are_one_visible_character_or_none() {
        let mut b = ListBuilder::new(10);
        for (i, d) in [Some("/"), Some("//"), Some("\u{200B}"), None, Some(".")]
            .into_iter()
            .enumerate()
        {
            let mut e = raw(&format!("m{i}"), &[]);
            e.delimiter = d.map(str::to_owned);
            b.push(e).unwrap();
        }
        let got: Vec<Option<char>> = b.finish().mailboxes.iter().map(|m| m.delimiter).collect();
        assert_eq!(got, vec![Some('/'), None, None, None, Some('.')]);
    }

    #[test]
    fn quoted_string_escapes_are_undone_once() {
        // Sent as quote\"in, back\\slash and both\\\\\"x (three escaped backslashes, an escaped quote).
        assert_eq!(unescape_quoted(r#"quote\"in"#), r#"quote"in"#);
        assert_eq!(unescape_quoted(r"back\\slash"), r"back\slash");
        assert_eq!(unescape_quoted(r#"both\\\\\\\"x"#), r#"both\\\"x"#);
        // A lone backslash, a trailing one and an unknown escape are left alone.
        assert_eq!(unescape_quoted(r"a\b"), r"a\b");
        assert_eq!(unescape_quoted(r"end\"), r"end\");
        assert_eq!(unescape_quoted("plain"), "plain");
        assert_eq!(unescape_quoted(""), "");
    }

    #[test]
    fn non_existent_mailboxes_are_not_selectable() {
        let mut b = ListBuilder::new(10);
        b.push(raw("Ghost", &["\\NonExistent"])).unwrap();
        b.push(raw("Real", &["\\noinferiors"])).unwrap();
        let list = b.finish();
        assert!(!list.mailboxes[0].selectable);
        assert!(list.mailboxes[1].selectable);
        assert_eq!(list.mailboxes[1].has_children, Some(false));
        assert!(list.resolve("Ghost").is_none());
    }
}
