//! SASL PLAIN for an app password (spec 09 D1, section 6): the response and its `async-imap` authenticator.
//!
//! The exchange is the continuation form: the client sends the line `<tag> AUTHENTICATE PLAIN` (nothing after the
//! mechanism, no SASL-IR), the server answers `+`, and the client sends one base64 line holding
//! `\0<user>\0<password>` (an empty authorization identity). This is **not** `LOGIN`: the password is never in a
//! command line, a quoted string or a literal. A tagged `NO` or `BAD` is the verdict; its text (Gmail adds an
//! `[ALERT]` for a password that is not an app password) is never read.
//!
//! This is the one place that turns an app password into bytes: the second file of `whosmailing-imap` allowed to call
//! `Secret::expose` (`make check-net`). The buffers are zeroized on drop; the base64 line `async-imap` builds from
//! them and the TLS record buffers are outside our control (the same residual risk as the XOAUTH2 line).

use async_imap::Authenticator;
use whosmailing_net::Secret;
use zeroize::Zeroizing;

use crate::error::ImapError;

/// Longest user accepted, in bytes (an e-mail address: RFC 5321 caps a path at 256, the local part and domain
/// leave 254).
pub(crate) const MAX_USER_BYTES: usize = 254;
/// Longest response, in bytes: `\0`, the user, `\0` and the password. An app password has 16 characters; the
/// bound keeps a caller's mistake or a hostile keyring value far from the 4,096-byte line cap of the guard.
pub(crate) const MAX_RESPONSE_BYTES: usize = 512;

/// Builds `\0<user>\0<password>` in memory that is zeroized on drop.
///
/// Errors: `Refused` when the user or the password is empty or holds anything but printable ASCII without a space
/// (a NUL, a control character, a non-ASCII byte), when the user is over 254 bytes, or when the whole response is
/// over 512 bytes. The error never carries the input.
pub(crate) fn response(user: &str, password: &Secret) -> Result<Zeroizing<Vec<u8>>, ImapError> {
    let password = password.expose();
    let printable = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
    if !printable(user) || !printable(password) {
        return Err(ImapError::Refused(
            "PLAIN credentials are not printable ASCII",
        ));
    }
    if user.len() > MAX_USER_BYTES {
        return Err(ImapError::Refused("PLAIN user is too long"));
    }
    let total = user.len().saturating_add(password.len()).saturating_add(2);
    if total > MAX_RESPONSE_BYTES {
        return Err(ImapError::Refused("PLAIN response is too long"));
    }
    let mut out = Zeroizing::new(Vec::with_capacity(total));
    out.push(0);
    out.extend_from_slice(user.as_bytes());
    out.push(0);
    out.extend_from_slice(password.as_bytes());
    Ok(out)
}

/// Answers the continuations of `AUTHENTICATE PLAIN`: the response to the first one, an empty line to any other
/// (a hostile or confused server asking again gets nothing more of the password).
pub(crate) struct PlainAuthenticator {
    first: Option<Zeroizing<Vec<u8>>>,
}

impl PlainAuthenticator {
    /// An authenticator that will send `response` once.
    pub(crate) fn new(response: Zeroizing<Vec<u8>>) -> PlainAuthenticator {
        PlainAuthenticator {
            first: Some(response),
        }
    }
}

impl Authenticator for PlainAuthenticator {
    type Response = Zeroizing<Vec<u8>>;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        self.first.take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const PASSWORD: &str = "abcdefghijklmnop";

    #[test]
    fn the_response_has_the_exact_bytes() {
        let r = response("me@gmail.com", &Secret::new(PASSWORD)).unwrap();
        assert_eq!(r.as_slice(), b"\0me@gmail.com\0abcdefghijklmnop");
    }

    #[test]
    fn nul_controls_spaces_and_non_ascii_are_refused_in_either_field() {
        for (user, password) in [
            ("me@gmail.com\0x", PASSWORD),
            ("me@gmail.com", "abcd\0efgh"),
            ("me@gmail.com", "abcd efgh"),
            ("me@gmail.com", "abcd\tefgh"),
            ("me@gmail.com", "abcd\r\nefgh"),
            ("me@gmail.com", "abcd\u{e9}fgh"),
            ("m\u{e9}@gmail.com", PASSWORD),
            ("me@gmail.com", ""),
            ("", PASSWORD),
            ("me @gmail.com", PASSWORD),
            ("me@gmail.com", "\u{a0}abcdefghijklmno"),
        ] {
            assert!(
                matches!(
                    response(user, &Secret::new(password)),
                    Err(ImapError::Refused(_))
                ),
                "{user:?} {password:?}"
            );
        }
    }

    #[test]
    fn the_bounds_are_exact() {
        let user = format!("{}@x.co", "a".repeat(MAX_USER_BYTES - 5));
        assert_eq!(user.len(), MAX_USER_BYTES);
        let password = "p".repeat(MAX_RESPONSE_BYTES - 2 - MAX_USER_BYTES);
        let ok = response(&user, &Secret::new(&password)).unwrap();
        assert_eq!(ok.len(), MAX_RESPONSE_BYTES);
        assert!(response(&user, &Secret::new(format!("{password}p"))).is_err());
        assert!(response(&format!("{user}a"), &Secret::new("p")).is_err());
    }

    #[test]
    fn the_error_text_holds_neither_field() {
        let e = response("me@gmail.com", &Secret::new("sentinel-pass\0")).unwrap_err();
        let text = format!("{e} {e:?}");
        assert!(
            !text.contains("sentinel") && !text.contains("me@gmail.com"),
            "{text}"
        );
    }

    #[test]
    fn the_response_goes_out_once_and_every_other_challenge_gets_an_empty_line() {
        let r = response("a@b.co", &Secret::new(PASSWORD)).unwrap();
        let mut auth = PlainAuthenticator::new(r);
        assert_eq!(auth.process(b"").as_slice(), b"\0a@b.co\0abcdefghijklmnop");
        assert!(auth.process(b"").is_empty());
        assert!(auth.process(b"again").is_empty());
    }

    proptest! {
        #[test]
        fn any_input_is_refused_or_gives_exactly_the_three_parts(
            user in ".{0,300}",
            password in ".{0,600}",
        ) {
            match response(&user, &Secret::new(&password)) {
                Ok(r) => {
                    let parts: Vec<&[u8]> = r.split(|&b| b == 0).collect();
                    prop_assert_eq!(parts.len(), 3);
                    prop_assert_eq!(parts.first().copied(), Some(&b""[..]));
                    prop_assert_eq!(parts.get(1).copied(), Some(user.as_bytes()));
                    prop_assert_eq!(parts.get(2).copied(), Some(password.as_bytes()));
                    prop_assert!(r.len() <= MAX_RESPONSE_BYTES);
                }
                Err(ImapError::Refused(_)) => {}
                Err(other) => prop_assert!(false, "unexpected error {other:?}"),
            }
        }
    }
}
