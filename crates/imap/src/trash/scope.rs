//! The armed scope of a Trash move connection (spec `docs/specs/07-trash.md` D16 and section 6.2).
//!
//! A session writes between two mailboxes only: the `\All` it selects and the `\Trash` it moves to. Their wire
//! names come from the SPECIAL-USE attributes of one `LIST`, never from a caller and never from a localized name,
//! and are installed **once** into the write guard through a `OnceLock`; until then the guard refuses both write
//! lines. The names are compared as decoded quoted strings, byte for byte.

use std::sync::{Arc, OnceLock};

use crate::error::ImapError;
use crate::mailbox::{MailboxList, SpecialUse};

/// The cell the guard reads and the session fills, once.
pub(crate) type ScopeCell = Arc<OnceLock<TrashMoveScope>>;

/// The roles an armed session writes between. The names are not exposed: a display name comes from a separate
/// read-only `LIST`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrashTargets {
    /// The role of the mailbox that is selected (`\All`).
    pub all_role: SpecialUse,
    /// The role of the mailbox that receives the moved mail (`\Trash`).
    pub trash_role: SpecialUse,
}

/// The two wire names a Trash move guard lets through: the selectable mailbox with the role `\All` and the one with
/// the role `\Trash`, distinct, printable ASCII.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrashMoveScope {
    all: String,
    trash: String,
}

impl TrashMoveScope {
    /// The scope of two wire names.
    ///
    /// Errors: `Protocol` when a name is empty, longer than 4,096 bytes, holds a byte outside printable ASCII
    /// (a control byte, CR, LF, NUL, a non-ASCII byte), or when the two names are equal.
    pub(crate) fn new(all: &str, trash: &str) -> Result<TrashMoveScope, ImapError> {
        for name in [all, trash] {
            if name.is_empty() || name.len() > MAX_NAME_BYTES {
                return Err(ImapError::Protocol("armed mailbox name length"));
            }
            if !name.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
                return Err(ImapError::Protocol(
                    "armed mailbox name is not printable ASCII",
                ));
            }
        }
        if all == trash {
            return Err(ImapError::Protocol("All Mail and Trash share one name"));
        }
        Ok(TrashMoveScope {
            all: all.to_owned(),
            trash: trash.to_owned(),
        })
    }

    /// The scope of a `LIST` result: exactly one selectable `\All` and exactly one selectable `\Trash`.
    ///
    /// Errors: `MissingMailbox(role)` when none is selectable, `AmbiguousMailbox(role)` when several are,
    /// `Protocol` as [`TrashMoveScope::new`].
    pub(crate) fn from_list(list: &MailboxList) -> Result<TrashMoveScope, ImapError> {
        let all = unique(list, SpecialUse::All)?;
        let trash = unique(list, SpecialUse::Trash)?;
        TrashMoveScope::new(all, trash)
    }

    /// The wire name of the mailbox that may be selected.
    pub(crate) fn all(&self) -> &str {
        &self.all
    }

    /// The wire name of the only destination of a move.
    pub(crate) fn trash(&self) -> &str {
        &self.trash
    }
}

/// Longest armed wire name, in bytes (the bound of `MailboxName`).
const MAX_NAME_BYTES: usize = 4096;

/// The wire name of the one selectable mailbox with `role`.
fn unique(list: &MailboxList, role: SpecialUse) -> Result<&str, ImapError> {
    let mut found = list
        .mailboxes
        .iter()
        .filter(|m| m.special_use == Some(role) && m.selectable);
    let first = found.next().ok_or(ImapError::MissingMailbox(role))?;
    if found.next().is_some() {
        return Err(ImapError::AmbiguousMailbox(role));
    }
    Ok(first.name.wire())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailbox::{ListBuilder, RawEntry};

    fn list(entries: &[(&str, &[&str])]) -> MailboxList {
        let mut builder = ListBuilder::new(100);
        for (name, attributes) in entries {
            builder
                .push(RawEntry {
                    attributes: attributes.iter().map(|a| (*a).to_owned()).collect(),
                    delimiter: Some("/".to_owned()),
                    name: (*name).to_owned(),
                })
                .unwrap();
        }
        builder.finish()
    }

    #[test]
    fn the_roles_come_from_the_attributes_not_the_names() {
        let scope = TrashMoveScope::from_list(&list(&[
            ("INBOX", &[]),
            ("[Gmail]/Tous les messages", &["\\All", "\\HasNoChildren"]),
            ("[Gmail]/Corbeille", &["\\Trash"]),
            // Names that look right but carry no role are not selected.
            ("All Mail", &[]),
            ("[Gmail]/Trash", &[]),
        ]))
        .unwrap();
        assert_eq!(scope.all(), "[Gmail]/Tous les messages");
        assert_eq!(scope.trash(), "[Gmail]/Corbeille");
    }

    #[test]
    fn a_missing_or_doubled_role_refuses_the_arming() {
        let missing_trash = list(&[("a", &["\\All"])]);
        assert!(matches!(
            TrashMoveScope::from_list(&missing_trash),
            Err(ImapError::MissingMailbox(SpecialUse::Trash))
        ));
        let missing_all = list(&[("t", &["\\Trash"])]);
        assert!(matches!(
            TrashMoveScope::from_list(&missing_all),
            Err(ImapError::MissingMailbox(SpecialUse::All))
        ));
        let two_trash = list(&[
            ("a", &["\\All"]),
            ("t1", &["\\Trash"]),
            ("t2", &["\\Trash"]),
        ]);
        assert!(matches!(
            TrashMoveScope::from_list(&two_trash),
            Err(ImapError::AmbiguousMailbox(SpecialUse::Trash))
        ));
        let two_all = list(&[("a1", &["\\All"]), ("a2", &["\\All"]), ("t", &["\\Trash"])]);
        assert!(matches!(
            TrashMoveScope::from_list(&two_all),
            Err(ImapError::AmbiguousMailbox(SpecialUse::All))
        ));
        // A role on a non-selectable mailbox does not count, nor does it make the pair ambiguous.
        let hidden = list(&[
            ("a", &["\\All"]),
            ("t", &["\\Trash"]),
            ("g", &["\\Trash", "\\Noselect"]),
        ]);
        assert_eq!(TrashMoveScope::from_list(&hidden).unwrap().trash(), "t");
        let only_hidden = list(&[("a", &["\\All"]), ("g", &["\\Trash", "\\Noselect"])]);
        assert!(matches!(
            TrashMoveScope::from_list(&only_hidden),
            Err(ImapError::MissingMailbox(SpecialUse::Trash))
        ));
    }

    #[test]
    fn names_are_printable_ascii_distinct_and_bounded() {
        assert!(TrashMoveScope::new("a", "b").is_ok());
        assert!(TrashMoveScope::new("a b", "[Gmail]/Corbeille").is_ok());
        assert!(TrashMoveScope::new("a\"b\\c", "t").is_ok());
        for (all, trash) in [
            ("", "t"),
            ("a", ""),
            ("a", "a"),
            ("a\r\nb", "t"),
            ("a", "t\nu"),
            ("a\0", "t"),
            ("a\u{7f}", "t"),
            ("\u{e9}", "t"),
            ("a", "t\t"),
        ] {
            assert!(
                TrashMoveScope::new(all, trash).is_err(),
                "{all:?} {trash:?}"
            );
        }
        let long = "x".repeat(MAX_NAME_BYTES + 1);
        assert!(TrashMoveScope::new(&long, "t").is_err());
        assert!(TrashMoveScope::new(&long[1..], "t").is_ok());
    }
}
