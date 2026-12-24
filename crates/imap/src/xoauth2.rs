//! XOAUTH2 (spec 03 section 6.4): the SASL initial response and its `async-imap` authenticator.
//!
//! `user=<email>\x01auth=Bearer <access token>\x01\x01`, sent as the continuation of `AUTHENTICATE XOAUTH2`.
//! On failure Gmail sends a second continuation carrying base64 JSON; the protocol wants an empty line in answer,
//! and then the tagged `NO [AUTHENTICATIONFAILED]` is the verdict. The JSON is not parsed at all: nothing in it
//! changes what we do, and not parsing it keeps one more parser out of the hostile surface.
//!
//! This is one of the few files allowed to call `Secret::expose` (`make check-net`).

use async_imap::Authenticator;
use zeroize::Zeroizing;

use crate::error::ImapError;
use crate::options::Xoauth2;

/// Separator of the XOAUTH2 fields.
const SEP: u8 = 0x01;

/// Builds the initial response, in memory that is zeroized on drop.
///
/// Errors: `Refused` when the user or the token holds a character that could inject a field (anything but
/// printable ASCII without a space), or when either is empty.
pub(crate) fn initial_response(creds: &Xoauth2) -> Result<Zeroizing<Vec<u8>>, ImapError> {
    let token = creds.access_token.expose();
    let printable = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
    if !printable(&creds.user) || !printable(token) {
        return Err(ImapError::Refused(
            "XOAUTH2 credentials are not printable ASCII",
        ));
    }
    let mut out = Zeroizing::new(Vec::with_capacity(creds.user.len() + token.len() + 16));
    out.extend_from_slice(b"user=");
    out.extend_from_slice(creds.user.as_bytes());
    out.push(SEP);
    out.extend_from_slice(b"auth=Bearer ");
    out.extend_from_slice(token.as_bytes());
    out.push(SEP);
    out.push(SEP);
    Ok(out)
}

/// Answers the continuations of `AUTHENTICATE XOAUTH2`: the credentials first, then an empty line to anything
/// else (the error challenge).
pub(crate) struct XoauthAuthenticator {
    first: Option<Zeroizing<Vec<u8>>>,
}

impl XoauthAuthenticator {
    /// An authenticator that will send `initial` once.
    pub(crate) fn new(initial: Zeroizing<Vec<u8>>) -> XoauthAuthenticator {
        XoauthAuthenticator {
            first: Some(initial),
        }
    }
}

impl Authenticator for XoauthAuthenticator {
    type Response = Zeroizing<Vec<u8>>;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        self.first.take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_net::Secret;

    fn creds(user: &str, token: &str) -> Xoauth2 {
        Xoauth2 {
            user: user.to_owned(),
            access_token: Secret::new(token),
        }
    }

    #[test]
    fn the_initial_response_has_the_exact_bytes() {
        let r = initial_response(&creds("me@gmail.com", "TOKEN-VALUE")).unwrap();
        assert_eq!(
            r.as_slice(),
            b"user=me@gmail.com\x01auth=Bearer TOKEN-VALUE\x01\x01"
        );
    }

    #[test]
    fn fields_that_could_inject_a_parameter_are_refused() {
        for (user, token) in [
            ("me@gmail.com\x01auth=Bearer x", "t"),
            ("me@gmail.com", "t\x01x"),
            ("me@gmail.com", "two words"),
            ("me@gmail.com", ""),
            ("", "t"),
            ("me@gmail.com", "t\r\n"),
            ("m\u{e9}@gmail.com", "t"),
        ] {
            assert!(
                matches!(
                    initial_response(&creds(user, token)),
                    Err(ImapError::Refused(_))
                ),
                "{user:?} {token:?}"
            );
        }
    }

    #[test]
    fn the_credentials_go_out_once_and_the_error_challenge_gets_an_empty_line() {
        let initial = initial_response(&creds("a@b.co", "tok")).unwrap();
        let mut auth = XoauthAuthenticator::new(initial);
        assert_eq!(
            auth.process(b"").as_slice(),
            b"user=a@b.co\x01auth=Bearer tok\x01\x01"
        );
        let challenge =
            br#"{"status":"400","schemes":"Bearer","scope":"https://mail.google.com/"}"#;
        assert!(auth.process(challenge).is_empty());
        assert!(auth.process(b"again").is_empty());
    }
}
