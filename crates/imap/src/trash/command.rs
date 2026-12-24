//! `TrashMoveCommand`: the data of the two write lines and of the shared read lines, and the one producer and the
//! one parser of their text (spec `docs/specs/07-trash.md` sections 5.1 and 6.1, invariant I34).
//!
//! The grammar of a Trash move connection is closed. After the tag, a line is exactly one of:
//!
//! | Line | Variant |
//! |---|---|
//! | `CAPABILITY`, `NOOP`, `LOGOUT`, `AUTHENTICATE XOAUTH2` or `AUTHENTICATE PLAIN`, `LIST "" "*"` | [`TrashMoveCommand::Shared`] |
//! | `SELECT "<name>"` | [`TrashMoveCommand::SelectAll`] |
//! | `UID MOVE <set> "<name>"`, `<set>` a canonical `UidSet` of at most 500 UIDs | [`TrashMoveCommand::UidMove`] |
//!
//! Parsing is purely syntactic: which `<name>` is allowed, and when, is the job of the guard (`wire.rs`), which
//! compares it with the armed scope and keeps the `SELECT` state. Everything else is refused with a static reason,
//! the read lines of the other policy (`EXAMINE`, `STATUS`, every `UID FETCH` and `UID SEARCH`) and `ENABLE`
//! included: reads happen on the read-only connection. `SELECT` and `UID MOVE` must be spelled in capitals with the
//! name as one quoted string and nothing after it.

use crate::command::{ReadOnlyCommand, ends_with_literal, parse_quoted, quote};
use crate::fetch::UidSet;

/// Why `SELECT` with anything but one quoted name is refused.
const SELECT_ARGUMENTS: &str = "SELECT takes one quoted mailbox name";
/// Why a `UID MOVE` that is not `<set> "<name>"` is refused.
const MOVE_ARGUMENTS: &str = "UID MOVE takes a UID set and one quoted mailbox name";

/// A line a Trash move connection may send. Data only: nothing here reaches the socket except through the guard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrashMoveCommand {
    /// `CAPABILITY`, `NOOP`, `LOGOUT`, `AUTHENTICATE XOAUTH2`, `AUTHENTICATE PLAIN` or `LIST "" "*"`: the same values as the read-only
    /// policy, and no other.
    Shared(ReadOnlyCommand),
    /// `SELECT "<name>"`: the one mailbox a session may open read-write (the guard checks the name).
    SelectAll {
        /// The decoded (unescaped) wire name.
        mailbox: String,
    },
    /// `UID MOVE <set> "<name>"`: the one write of the step (the guard checks the name and the `SELECT`).
    UidMove {
        /// The canonical set, at most 500 UIDs.
        set: UidSet,
        /// The decoded (unescaped) wire name.
        mailbox: String,
    },
}

impl TrashMoveCommand {
    /// The line without its CRLF: `<tag> <command>`.
    ///
    /// Input: a tag the caller has validated with `valid_tag`.
    pub(crate) fn encode(&self, tag: &str) -> String {
        match self {
            TrashMoveCommand::Shared(command) => command.encode(tag),
            TrashMoveCommand::SelectAll { mailbox } => {
                format!("{tag} SELECT {}", quote(mailbox))
            }
            TrashMoveCommand::UidMove { set, mailbox } => {
                format!("{tag} UID MOVE {} {}", set.to_text(), quote(mailbox))
            }
        }
    }

    /// Recognizes a command line (without tag and CRLF). This is the allow-list of the Trash move guard.
    ///
    /// Errors: a static reason when the line is not exactly one of the allowed commands: a byte outside printable
    /// ASCII, a literal, a lower-case `SELECT` or `UID MOVE`, arguments that do not fit the grammar, a set that is
    /// not canonical or holds more than 500 UIDs, or any other verb (every write that is not the move, every read).
    pub(crate) fn parse(line: &[u8]) -> Result<TrashMoveCommand, &'static str> {
        if !line.iter().all(|b| (0x20..=0x7E).contains(b)) {
            return Err("control or non-ASCII byte");
        }
        if ends_with_literal(line) {
            return Err("literal");
        }
        let text = std::str::from_utf8(line).map_err(|_| "control or non-ASCII byte")?;
        let (verb, args) = match text.split_once(' ') {
            Some((verb, args)) => (verb, Some(args)),
            None => (text, None),
        };
        match (verb, args) {
            ("SELECT", args) => return parse_select(args),
            ("UID", Some(args)) => {
                if let Some(rest) = args.strip_prefix("MOVE ") {
                    return parse_move(rest);
                }
            }
            _ => {}
        }
        // Everything else is the shared subset or a refusal. The read-only grammar names the reason of a refused
        // verb; a read it accepts is still refused here, because a Trash move connection never reads mail.
        match ReadOnlyCommand::parse(line)? {
            command @ (ReadOnlyCommand::Capability
            | ReadOnlyCommand::Noop
            | ReadOnlyCommand::Logout
            | ReadOnlyCommand::AuthenticateXoauth2
            | ReadOnlyCommand::AuthenticatePlain
            | ReadOnlyCommand::List) => Ok(TrashMoveCommand::Shared(command)),
            _ => Err("not a command of the Trash move connection"),
        }
    }
}

/// `SELECT <quoted>` and nothing after the closing quote.
fn parse_select(args: Option<&str>) -> Result<TrashMoveCommand, &'static str> {
    let args = args.ok_or(SELECT_ARGUMENTS)?;
    let (mailbox, rest) = parse_quoted(args)?;
    if !rest.is_empty() {
        return Err(SELECT_ARGUMENTS);
    }
    Ok(TrashMoveCommand::SelectAll { mailbox })
}

/// `<set> <quoted>` after `UID MOVE `: a canonical set (no space inside), one space, one quoted name, nothing else.
fn parse_move(rest: &str) -> Result<TrashMoveCommand, &'static str> {
    let (set_text, name) = rest.split_once(' ').ok_or(MOVE_ARGUMENTS)?;
    let set = UidSet::parse(set_text).map_err(|_| "UID MOVE set is not a canonical UID set")?;
    let (mailbox, after) = parse_quoted(name)?;
    if !after.is_empty() {
        return Err(MOVE_ARGUMENTS);
    }
    Ok(TrashMoveCommand::UidMove { set, mailbox })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn parse(line: &str) -> Result<TrashMoveCommand, &'static str> {
        TrashMoveCommand::parse(line.as_bytes())
    }

    fn set(uids: &[u32]) -> UidSet {
        UidSet::from_sorted(uids).unwrap()
    }

    fn every_command() -> Vec<TrashMoveCommand> {
        vec![
            TrashMoveCommand::Shared(ReadOnlyCommand::Capability),
            TrashMoveCommand::Shared(ReadOnlyCommand::Noop),
            TrashMoveCommand::Shared(ReadOnlyCommand::Logout),
            TrashMoveCommand::Shared(ReadOnlyCommand::AuthenticateXoauth2),
            TrashMoveCommand::Shared(ReadOnlyCommand::AuthenticatePlain),
            TrashMoveCommand::Shared(ReadOnlyCommand::List),
            TrashMoveCommand::SelectAll {
                mailbox: "[Gmail]/All Mail".to_owned(),
            },
            TrashMoveCommand::SelectAll {
                mailbox: "a \"quoted\" \\ name".to_owned(),
            },
            TrashMoveCommand::UidMove {
                set: set(&[5]),
                mailbox: "[Gmail]/Trash".to_owned(),
            },
            TrashMoveCommand::UidMove {
                set: set(&[5, 9, 10, 11, 12, 40]),
                mailbox: "[Gmail]/Corbeille".to_owned(),
            },
            TrashMoveCommand::UidMove {
                set: set(&(u32::MAX - 499..=u32::MAX).collect::<Vec<_>>()),
                mailbox: "t \"x\"".to_owned(),
            },
        ]
    }

    #[test]
    fn every_variant_round_trips_through_the_grammar() {
        for command in every_command() {
            let line = command.encode("A0001");
            let (tag, rest) = line.split_once(' ').unwrap();
            assert!(crate::command::valid_tag(tag.as_bytes()));
            assert_eq!(
                TrashMoveCommand::parse(rest.as_bytes()),
                Ok(command),
                "{line}"
            );
        }
    }

    #[test]
    fn the_two_write_lines_have_exactly_one_spelling() {
        assert_eq!(
            parse("SELECT \"[Gmail]/All Mail\""),
            Ok(TrashMoveCommand::SelectAll {
                mailbox: "[Gmail]/All Mail".to_owned()
            })
        );
        assert_eq!(
            parse("UID MOVE 5,9:12 \"[Gmail]/Trash\""),
            Ok(TrashMoveCommand::UidMove {
                set: set(&[5, 9, 10, 11, 12]),
                mailbox: "[Gmail]/Trash".to_owned()
            })
        );
        assert_eq!(
            TrashMoveCommand::UidMove {
                set: set(&[5, 9, 10]),
                mailbox: "T".to_owned()
            }
            .encode("A1"),
            "A1 UID MOVE 5,9:10 \"T\""
        );
    }

    #[test]
    fn the_shared_lines_are_exactly_those_of_the_read_only_policy() {
        for (line, expected) in [
            ("CAPABILITY", ReadOnlyCommand::Capability),
            ("NOOP", ReadOnlyCommand::Noop),
            ("LOGOUT", ReadOnlyCommand::Logout),
            ("AUTHENTICATE XOAUTH2", ReadOnlyCommand::AuthenticateXoauth2),
            ("AUTHENTICATE PLAIN", ReadOnlyCommand::AuthenticatePlain),
            ("LIST \"\" \"*\"", ReadOnlyCommand::List),
        ] {
            assert_eq!(
                parse(line),
                Ok(TrashMoveCommand::Shared(expected)),
                "{line}"
            );
        }
    }

    #[test]
    fn every_other_line_is_refused() {
        let refused = [
            // Reads of the other policy: a Trash move connection never reads mail.
            "EXAMINE \"[Gmail]/All Mail\"",
            "EXAMINE \"[Gmail]/All Mail\" (CONDSTORE)",
            "STATUS \"INBOX\" (MESSAGES)",
            "ENABLE CONDSTORE",
            "UID FETCH 1:5 (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])",
            "UID FETCH 5 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 1:5 (UID BODYSTRUCTURE)",
            "UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 7)",
            "UID SEARCH UID 1:5",
            "SEARCH ALL",
            "FETCH 1 (FLAGS)",
            // Every write that is not the move.
            "STORE 1 +FLAGS (\\Deleted)",
            "UID STORE 5 +FLAGS (\\Deleted)",
            "UID STORE 5 +X-GM-LABELS (\\Trash)",
            "COPY 1 \"[Gmail]/Trash\"",
            "UID COPY 5 \"[Gmail]/Trash\"",
            "EXPUNGE",
            "UID EXPUNGE 5",
            "UID EXPUNGE 1:*",
            "CLOSE",
            "UNSELECT",
            "CREATE \"x\"",
            "DELETE \"[Gmail]/Trash\"",
            "RENAME \"a\" \"b\"",
            "APPEND \"x\" {5}",
            "SUBSCRIBE \"x\"",
            "UNSUBSCRIBE \"x\"",
            "SETMETADATA \"x\" (/private/comment \"y\")",
            "SETQUOTA \"\" (STORAGE 0)",
            "SETACL \"x\" a lr",
            "IDLE",
            "COMPRESS DEFLATE",
            "LOGIN a b",
            "STARTTLS",
            // The move without UID, in any case.
            "MOVE 5 \"[Gmail]/Trash\"",
            "move 5 \"[Gmail]/Trash\"",
            "UID MOVE",
            "UID MOVE ",
            "UID MOVE 5",
            "UID MOVE 5 ",
            "UID MOVE  5 \"x\"",
            "UID MOVE 5  \"x\"",
            "UID MOVE 5 x",
            "UID MOVE 5 \"x\" ",
            "UID MOVE 5 \"x\" \"y\"",
            "UID MOVE 5 \"\"",
            "UID MOVE 5 \"x",
            "UID MOVE 5 \"x\\\"",
            "UID MOVE 5 \"x\\n\"",
            "uid move 5 \"x\"",
            "UID move 5 \"x\"",
            "Uid MOVE 5 \"x\"",
            "UID  MOVE 5 \"x\"",
            "UID MOVE 5 \"x\" {5}",
            "UID MOVE 5 {5}",
            "UID MOVE 5 \"x\"{3+}",
            // The set: every refused shape of spec 5.1.
            "UID MOVE * \"x\"",
            "UID MOVE 1:* \"x\"",
            "UID MOVE 0 \"x\"",
            "UID MOVE 01 \"x\"",
            "UID MOVE 9,5 \"x\"",
            "UID MOVE 5,5 \"x\"",
            "UID MOVE 1:5,3:8 \"x\"",
            "UID MOVE 1,2 \"x\"",
            "UID MOVE 5:5 \"x\"",
            "UID MOVE 1:501 \"x\"",
            "UID MOVE 1:4294967295 \"x\"",
            "UID MOVE 5, \"x\"",
            "UID MOVE ,5 \"x\"",
            "UID MOVE +5 \"x\"",
            "UID MOVE 5\t\"x\"",
            // SELECT.
            "SELECT",
            "SELECT ",
            "SELECT x",
            "SELECT \"x\" ",
            "SELECT \"x\" (CONDSTORE)",
            "SELECT \"x\" \"y\"",
            "SELECT \"\"",
            "SELECT \"x",
            "SELECT {5}",
            "SELECT \"x\" {5}",
            "select \"x\"",
            "Select \"x\"",
            "SELECT  \"x\"",
            "SELECT\t\"x\"",
            // Controls, NUL, bare CR and LF, non-ASCII, empty.
            "",
            " ",
            "SELECT \"x\"\r",
            "SELECT \"x\"\n",
            "SELECT \"x\r\ny\"",
            "SELECT \"x\0\"",
            "SELECT \"x\u{e9}\"",
            "UID MOVE 5 \"x\"\r\nA2 UID EXPUNGE 5",
            "NOOP\r\nA2 EXPUNGE",
            "NOOP ",
            "NOOP x",
            "LIST \"\" \"INBOX\"",
            "LIST \"\" \"%\"",
            "LIST \"\"",
        ];
        for line in refused {
            assert!(parse(line).is_err(), "{line:?} must be refused");
        }
    }

    #[test]
    fn the_write_lines_name_no_set_but_a_canonical_one_of_at_most_500_uids() {
        assert!(parse("UID MOVE 1:500 \"x\"").is_ok());
        assert!(parse("UID MOVE 1:499,501 \"x\"").is_ok());
        assert!(parse("UID MOVE 1:501 \"x\"").is_err());
        assert!(parse("UID MOVE 1:499,501,503 \"x\"").is_err());
        let long = (1..=501)
            .map(|n| (n * 2).to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse(&format!("UID MOVE {long} \"x\"")).is_err());
    }

    proptest! {
        #[test]
        fn move_lines_round_trip_for_any_canonical_set_and_name(
            uids in prop::collection::btree_set(1_u32..=u32::MAX, 1..=500),
            name in "[ -~]{1,40}",
        ) {
            let uids: Vec<u32> = uids.into_iter().collect();
            let command = TrashMoveCommand::UidMove { set: UidSet::from_sorted(&uids).unwrap(), mailbox: name };
            let line = command.encode("A0009");
            let (_, rest) = line.split_once(' ').unwrap();
            prop_assert_eq!(TrashMoveCommand::parse(rest.as_bytes()), Ok(command));
        }

        #[test]
        fn whatever_parses_re_encodes_to_the_same_line(line in "[ -~]{0,80}") {
            if let Ok(command) = TrashMoveCommand::parse(line.as_bytes()) {
                let again = command.encode("A1");
                let (_, rest) = again.split_once(' ').unwrap();
                // Case-insensitive shared verbs may differ in case; the two write lines are exact.
                match command {
                    TrashMoveCommand::Shared(_) => {
                        prop_assert_eq!(TrashMoveCommand::parse(rest.as_bytes()), Ok(command));
                    }
                    _ => prop_assert_eq!(rest, line.as_str()),
                }
            }
        }

        #[test]
        fn a_single_byte_mutation_of_a_move_line_is_refused_or_is_another_move(
            at in any::<prop::sample::Index>(),
            byte in 0x20_u8..0x7f,
        ) {
            let good = "UID MOVE 5,9:12,40 \"[Gmail]/Trash\"";
            let mut bytes = good.as_bytes().to_vec();
            let i = at.index(bytes.len());
            bytes[i] = byte;
            if let Ok(command) = TrashMoveCommand::parse(&bytes) {
                match command {
                    TrashMoveCommand::UidMove { .. } => {
                        let again = command.encode("A1");
                        prop_assert_eq!(again.split_once(' ').unwrap().1.as_bytes(), &bytes[..]);
                    }
                    other => prop_assert!(false, "a move line mutated into {:?}", other),
                }
            }
        }
    }
}
