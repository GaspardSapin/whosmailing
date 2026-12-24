//! `ImapError`: every failure of the IMAP layer. The text of a server response is never copied into an error.

use whosmailing_net::NetError;

use crate::mailbox::SpecialUse;
use crate::wire::WireFault;

/// A failure of the IMAP layer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImapError {
    /// DNS, connect, timeout or TLS failure.
    #[error("network failure: {0}")]
    Network(#[from] NetError),
    /// A time budget elapsed; `op` names the operation (`connect`, `tls`, `greeting`, `command`).
    #[error("timeout during {op}")]
    Timeout {
        /// The operation that timed out.
        op: &'static str,
    },
    /// The server refused the XOAUTH2 credentials (`NO [AUTHENTICATIONFAILED]`).
    #[error("authentication rejected by the server")]
    AuthRejected,
    /// The server does not advertise a required capability.
    #[error("missing capability {0}")]
    MissingCapability(&'static str),
    /// An unexpected or out-of-range response.
    #[error("protocol error: {0}")]
    Protocol(&'static str),
    /// A line, literal or list exceeds its bound.
    #[error("response too large: {0}")]
    TooLarge(&'static str),
    /// The server sent `* BYE`.
    #[error("server closed the connection")]
    ServerBye,
    /// A tagged `NO [THROTTLED]`, `NO [UNAVAILABLE]` or `NO [OVERQUOTA]` to a `UID FETCH`: Gmail asks to slow
    /// down. The caller backs off and retries; it is not a failure of the chunk (spec 04 section 5.2).
    #[error("the server asked to slow down")]
    Throttled,
    /// A tagged `NO` to `EXAMINE` (the name vanished).
    #[error("server answered NO")]
    No,
    /// The write guard refused an outgoing line. This is a bug of ours, never a server condition.
    #[error("internal: command refused by the write guard ({0})")]
    Refused(&'static str),
    /// A tagged `NO` or `BAD` to a `UID MOVE` of the Trash move (spec 07 section 6.2).
    #[error("the server refused the move")]
    MoveRefused,
    /// The `UIDVALIDITY` of the `SELECT` answer is not the one the move was authorized for: the UIDs of the plan
    /// no longer name the same messages, so nothing is sent (spec 07 section 6.2, I36).
    #[error("the mailbox UIDVALIDITY changed since the plan")]
    UidValidityChanged,
    /// The account has no selectable mailbox with this SPECIAL-USE role (`\All` or `\Trash`), so a Trash move
    /// session cannot be armed (spec 07 D16).
    #[error("no mailbox with the role {0:?}")]
    MissingMailbox(SpecialUse),
    /// The account has more than one selectable mailbox with this SPECIAL-USE role, so a Trash move session cannot
    /// be armed (spec 07 D16).
    #[error("more than one mailbox with the role {0:?}")]
    AmbiguousMailbox(SpecialUse),
}

/// What a failed `async-imap` call was doing, to read a tagged `NO` correctly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Context {
    /// `AUTHENTICATE XOAUTH2`: a `NO` is a rejection of the credentials.
    Authenticate,
    /// `EXAMINE`: a `NO` means the mailbox vanished.
    Examine,
    /// Anything else: a `NO` is unexpected.
    Other,
}

impl ImapError {
    /// The stable wire code of the error (spec 03 section 8.2). `Refused` maps to `internal`.
    pub fn code(&self) -> &'static str {
        match self {
            ImapError::Network(NetError::Tls(_)) => "tlsFailed",
            ImapError::Network(_) | ImapError::Timeout { .. } | ImapError::Throttled => {
                "networkUnavailable"
            }
            ImapError::AuthRejected => "imapAuthFailed",
            ImapError::MissingCapability(_)
            | ImapError::Protocol(_)
            | ImapError::TooLarge(_)
            | ImapError::ServerBye
            | ImapError::MoveRefused
            | ImapError::UidValidityChanged
            | ImapError::MissingMailbox(_)
            | ImapError::AmbiguousMailbox(_) => "imapProtocol",
            ImapError::No => "mailboxNotFound",
            ImapError::Refused(_) => "internal",
        }
    }

    /// Maps an `async-imap` failure to a typed error. The text of the failure is dropped: it can carry what the
    /// server sent (`async-imap` formats whole responses into some of its errors).
    pub(crate) fn from_async(error: async_imap::error::Error, context: Context) -> ImapError {
        use async_imap::error::Error;
        match error {
            Error::Io(io) => ImapError::from_io(&io),
            Error::Bad(_) => ImapError::Protocol("the server answered BAD"),
            Error::No(_) => match context {
                Context::Authenticate => ImapError::AuthRejected,
                Context::Examine => ImapError::No,
                Context::Other => ImapError::Protocol("the server answered NO"),
            },
            Error::ConnectionLost => ImapError::Network(NetError::Closed),
            Error::Parse(_) => ImapError::Protocol("unparsable response"),
            _ => ImapError::Protocol("unexpected client error"),
        }
    }

    /// Maps an I/O failure of the stream: a wire fault keeps its meaning, a rustls error becomes a TLS kind, the
    /// rest is a closed or broken connection.
    pub(crate) fn from_io(error: &std::io::Error) -> ImapError {
        use std::io::ErrorKind;
        if let Some(fault) = WireFault::from_io(error) {
            return match fault {
                WireFault::Refused(why) => ImapError::Refused(why),
                WireFault::TooLarge(what) => ImapError::TooLarge(what),
            };
        }
        match NetError::from_io(error) {
            NetError::Tls(kind) => ImapError::Network(NetError::Tls(kind)),
            NetError::Timeout => ImapError::Timeout { op: "command" },
            // `async-imap` reports a response it cannot parse as an `io::Error` of kind `Other`.
            _ if matches!(error.kind(), ErrorKind::Other | ErrorKind::InvalidData) => {
                ImapError::Protocol("unparsable response")
            }
            other => ImapError::Network(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_net::TlsKind;

    #[test]
    fn codes_follow_the_spec_table() {
        assert_eq!(ImapError::AuthRejected.code(), "imapAuthFailed");
        assert_eq!(
            ImapError::Timeout { op: "greeting" }.code(),
            "networkUnavailable"
        );
        assert_eq!(
            ImapError::Network(NetError::Tls(TlsKind::Expired)).code(),
            "tlsFailed"
        );
        assert_eq!(ImapError::TooLarge("line").code(), "imapProtocol");
        assert_eq!(ImapError::No.code(), "mailboxNotFound");
        assert_eq!(ImapError::Refused("x").code(), "internal");
    }
}
