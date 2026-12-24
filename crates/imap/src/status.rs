//! The counters returned by `EXAMINE`, with the clamps of spec 03 section 6.5 (SECURITY.md G6-EXISTS).

use async_imap::types::Mailbox;

use crate::error::ImapError;

/// Largest `EXISTS` accepted: the row cap of the CLI (50,000,000 messages).
pub const MAX_EXISTS: u32 = 50_000_000;
/// Largest `HIGHESTMODSEQ` accepted: `2^53 - 1`, so that it survives a JSON number and the store's `i64` bit-cast.
pub const MAX_HIGHEST_MODSEQ: u64 = (1 << 53) - 1;

/// Counters of an examined mailbox.
///
/// Bounds enforced by the parser: `exists` and `recent` at most [`MAX_EXISTS`]; `uid_validity` and `uid_next` at
/// least 1; `highest_modseq` at most [`MAX_HIGHEST_MODSEQ`] (spec 03 section 6.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MailboxStatus {
    /// `EXISTS`: number of messages.
    pub exists: u32,
    /// `RECENT`.
    pub recent: u32,
    /// `UIDVALIDITY`.
    pub uid_validity: u32,
    /// `UIDNEXT`.
    pub uid_next: u32,
    /// `HIGHESTMODSEQ`, when the server reports it.
    pub highest_modseq: Option<u64>,
    /// Whether the server answered `[READ-ONLY]` (always expected after `EXAMINE`).
    pub read_only: bool,
}

impl MailboxStatus {
    /// Validates the counters read from an `EXAMINE` (or `STATUS`) answer.
    ///
    /// Input: the parsed mailbox and whether `[READ-ONLY]` was seen. Errors: `Protocol` when `EXISTS` or `RECENT`
    /// is above 50,000,000, when `UIDVALIDITY` or `UIDNEXT` is absent or zero, or when `HIGHESTMODSEQ` is above
    /// `2^53 - 1`.
    pub(crate) fn from_mailbox(
        mailbox: &Mailbox,
        read_only: bool,
    ) -> Result<MailboxStatus, ImapError> {
        if mailbox.exists > MAX_EXISTS {
            return Err(ImapError::Protocol("EXISTS out of range"));
        }
        if mailbox.recent > MAX_EXISTS {
            return Err(ImapError::Protocol("RECENT out of range"));
        }
        let uid_validity = mailbox
            .uid_validity
            .filter(|v| *v >= 1)
            .ok_or(ImapError::Protocol("UIDVALIDITY missing or zero"))?;
        let uid_next = mailbox
            .uid_next
            .filter(|v| *v >= 1)
            .ok_or(ImapError::Protocol("UIDNEXT missing or zero"))?;
        if mailbox
            .highest_modseq
            .is_some_and(|m| m > MAX_HIGHEST_MODSEQ)
        {
            return Err(ImapError::Protocol("HIGHESTMODSEQ out of range"));
        }
        Ok(MailboxStatus {
            exists: mailbox.exists,
            recent: mailbox.recent,
            uid_validity,
            uid_next,
            highest_modseq: mailbox.highest_modseq,
            read_only,
        })
    }
}

/// Checks a `HIGHESTMODSEQ` obtained from a `STATUS` fallback against the same bound.
///
/// Errors: `Protocol` above `2^53 - 1`.
pub(crate) fn check_modseq(modseq: u64) -> Result<u64, ImapError> {
    if modseq > MAX_HIGHEST_MODSEQ {
        Err(ImapError::Protocol("HIGHESTMODSEQ out of range"))
    } else {
        Ok(modseq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mailbox() -> Mailbox {
        Mailbox {
            exists: 12,
            recent: 1,
            uid_validity: Some(7),
            uid_next: Some(13),
            highest_modseq: Some(900),
            ..Mailbox::default()
        }
    }

    fn protocol(m: &Mailbox) -> &'static str {
        match MailboxStatus::from_mailbox(m, true) {
            Err(ImapError::Protocol(why)) => why,
            other => panic!("expected Protocol, got {other:?}"),
        }
    }

    #[test]
    fn a_valid_answer_passes_through() {
        let s = MailboxStatus::from_mailbox(&mailbox(), true).unwrap();
        assert_eq!(
            s,
            MailboxStatus {
                exists: 12,
                recent: 1,
                uid_validity: 7,
                uid_next: 13,
                highest_modseq: Some(900),
                read_only: true,
            }
        );
    }

    #[test]
    fn highest_modseq_is_optional() {
        let m = Mailbox {
            highest_modseq: None,
            ..mailbox()
        };
        assert_eq!(
            MailboxStatus::from_mailbox(&m, false)
                .unwrap()
                .highest_modseq,
            None
        );
    }

    #[test]
    fn exists_is_clamped_at_fifty_million() {
        let at = Mailbox {
            exists: MAX_EXISTS,
            ..mailbox()
        };
        assert!(MailboxStatus::from_mailbox(&at, true).is_ok());
        let over = Mailbox {
            exists: MAX_EXISTS + 1,
            ..mailbox()
        };
        assert_eq!(protocol(&over), "EXISTS out of range");
        let max = Mailbox {
            exists: u32::MAX,
            ..mailbox()
        };
        assert_eq!(protocol(&max), "EXISTS out of range");
        let recent = Mailbox {
            recent: MAX_EXISTS + 1,
            ..mailbox()
        };
        assert_eq!(protocol(&recent), "RECENT out of range");
    }

    #[test]
    fn uid_counters_need_a_value_of_at_least_one() {
        for (validity, next, expect) in [
            (None, Some(1), "UIDVALIDITY missing or zero"),
            (Some(0), Some(1), "UIDVALIDITY missing or zero"),
            (Some(1), None, "UIDNEXT missing or zero"),
            (Some(1), Some(0), "UIDNEXT missing or zero"),
        ] {
            let m = Mailbox {
                uid_validity: validity,
                uid_next: next,
                ..mailbox()
            };
            assert_eq!(protocol(&m), expect);
        }
        let ok = Mailbox {
            uid_validity: Some(u32::MAX),
            uid_next: Some(u32::MAX),
            ..mailbox()
        };
        assert!(MailboxStatus::from_mailbox(&ok, true).is_ok());
    }

    #[test]
    fn highest_modseq_is_clamped_below_two_to_the_53() {
        let at = Mailbox {
            highest_modseq: Some(MAX_HIGHEST_MODSEQ),
            ..mailbox()
        };
        assert!(MailboxStatus::from_mailbox(&at, true).is_ok());
        let over = Mailbox {
            highest_modseq: Some(MAX_HIGHEST_MODSEQ + 1),
            ..mailbox()
        };
        assert_eq!(protocol(&over), "HIGHESTMODSEQ out of range");
        assert!(check_modseq(MAX_HIGHEST_MODSEQ).is_ok());
        assert!(matches!(
            check_modseq(u64::MAX),
            Err(ImapError::Protocol(_))
        ));
    }
}
