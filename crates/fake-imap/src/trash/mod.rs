//! The state and the oracle of the Trash move's writes (spec 07 section 12): the Trash of a fake account and the
//! snapshot-based conservation checks. The IMAP handlers are in `imap/trash_move.rs` and `imap/ids.rs`.

pub(crate) mod mailbox;
pub(crate) mod oracle;
