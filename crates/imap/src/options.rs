//! Credentials, time budgets and bounds of a session.

use std::time::Duration;

use whosmailing_net::Secret;

/// Default budget for the TCP connect, the TLS handshake and the greeting.
const DEFAULT_SETUP_TIMEOUT: Duration = Duration::from_secs(15);
/// Default silence budget per command.
const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// Default bound of one response line.
const DEFAULT_MAX_LINE: usize = 256 * 1024;
/// Default bound of one literal in step 3.
const DEFAULT_MAX_LITERAL: usize = 1024 * 1024;
/// Default bound of one whole response: its lines and its literals together.
const DEFAULT_MAX_RESPONSE: usize = DEFAULT_MAX_LINE + DEFAULT_MAX_LITERAL;
/// Default bound of mailboxes in one `LIST` (Gmail's label cap).
const DEFAULT_MAX_MAILBOXES: usize = 10_000;

/// XOAUTH2 credentials: the account address and a bearer access token.
#[derive(Clone, Debug)]
pub struct Xoauth2 {
    /// The account address (the `user=` of the initial response).
    pub user: String,
    /// The access token; exposed only in `xoauth2.rs`.
    pub access_token: Secret,
}

/// How a connection authenticates. The guard of a connection is bound to one mechanism (spec 09 I61): an OAuth
/// connection refuses `AUTHENTICATE PLAIN`, an app-password connection refuses `AUTHENTICATE XOAUTH2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthMechanism {
    /// `AUTHENTICATE XOAUTH2` with a bearer access token.
    Xoauth2,
    /// `AUTHENTICATE PLAIN` in the continuation form, with an app password.
    Plain,
}

/// What a connection signs in with: a bearer token (XOAUTH2) or an app password (PLAIN). `Debug` is redacted
/// because both secrets are [`Secret`]s; the text of the password is exposed only in `plain.rs`.
#[derive(Clone, Debug)]
pub enum ImapCredentials {
    /// An OAuth access token, sent through `AUTHENTICATE XOAUTH2`.
    Xoauth2(Xoauth2),
    /// An app password, sent through `AUTHENTICATE PLAIN` (never `LOGIN`).
    AppPassword {
        /// The account address: lowercase, printable ASCII, at most 254 bytes.
        user: String,
        /// The app password; exposed only in `plain.rs`.
        password: Secret,
    },
}

impl ImapCredentials {
    /// The mechanism these credentials need, which is the one the connection's write guard is bound to.
    pub fn mechanism(&self) -> AuthMechanism {
        match self {
            ImapCredentials::Xoauth2(_) => AuthMechanism::Xoauth2,
            ImapCredentials::AppPassword { .. } => AuthMechanism::Plain,
        }
    }
}

impl From<Xoauth2> for ImapCredentials {
    fn from(creds: Xoauth2) -> ImapCredentials {
        ImapCredentials::Xoauth2(creds)
    }
}

/// Time budgets of one session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// DNS lookup and TCP connect.
    pub connect: Duration,
    /// TLS handshake.
    pub tls: Duration,
    /// Server greeting.
    pub greeting: Duration,
    /// Silence allowed per command.
    pub command: Duration,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            connect: DEFAULT_SETUP_TIMEOUT,
            tls: DEFAULT_SETUP_TIMEOUT,
            greeting: DEFAULT_SETUP_TIMEOUT,
            command: DEFAULT_COMMAND_TIMEOUT,
        }
    }
}

/// Bounds on what a hostile server can make us read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Largest response line, in bytes.
    pub max_line: usize,
    /// Largest literal, in bytes.
    pub max_literal: usize,
    /// Largest response, in bytes: all its lines and literals together (`async-imap` buffers a whole response,
    /// so a chain of literals must not grow without bound). About `max_line + max_literal`.
    pub max_response: usize,
    /// Largest number of mailboxes in one `LIST`.
    pub max_mailboxes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_line: DEFAULT_MAX_LINE,
            max_literal: DEFAULT_MAX_LITERAL,
            max_response: DEFAULT_MAX_RESPONSE,
            max_mailboxes: DEFAULT_MAX_MAILBOXES,
        }
    }
}

/// Options of `ReadOnlySession::connect`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnectOptions {
    /// Time budgets.
    pub timeouts: Timeouts,
    /// Size bounds.
    pub limits: Limits,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_spec() {
        let opts = ConnectOptions::default();
        assert_eq!(opts.timeouts.connect, Duration::from_secs(15));
        assert_eq!(opts.timeouts.tls, Duration::from_secs(15));
        assert_eq!(opts.timeouts.greeting, Duration::from_secs(15));
        assert_eq!(opts.timeouts.command, Duration::from_secs(60));
        assert_eq!(opts.limits.max_line, 256 * 1024);
        assert_eq!(opts.limits.max_literal, 1024 * 1024);
        assert_eq!(opts.limits.max_response, 256 * 1024 + 1024 * 1024);
        assert_eq!(opts.limits.max_mailboxes, 10_000);
    }
}
