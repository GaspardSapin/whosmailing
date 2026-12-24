//! `AccountEmail`: the address the user types, validated and lowercased.
//!
//! The address ends up in three places: the `login_hint` of the authorization URL, the `user=` of the XOAUTH2
//! initial response and the keyring entry name. It is therefore restricted to a conservative ASCII subset of
//! RFC 5322: nothing that could break a URL, a SASL string (`\x01` separators) or a credential name.

use std::fmt;

/// Longest address accepted (RFC 5321 path limit, without the angle brackets).
const MAX_ADDRESS_BYTES: usize = 254;
/// Longest local part accepted.
const MAX_LOCAL_BYTES: usize = 64;
/// Longest domain label accepted.
const MAX_LABEL_BYTES: usize = 63;
/// The characters allowed in the local part besides ASCII letters and digits (RFC 5322 `atext` and the dot).
const LOCAL_SPECIALS: &str = ".!#$%&'*+/=?^_`{|}~-";

/// Why an address was refused. The text never repeats the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EmailError {
    /// Nothing but white space.
    #[error("the address is empty")]
    Empty,
    /// More than 254 bytes.
    #[error("the address is too long")]
    TooLong,
    /// A byte outside printable ASCII, or a character the address format does not allow.
    #[error("the address holds a character that is not allowed")]
    BadCharacter,
    /// There is not exactly one `@`.
    #[error("the address needs exactly one @")]
    BadAtSign,
    /// The part before the `@` is empty, longer than 64 bytes or badly dotted.
    #[error("the part before the @ is not valid")]
    BadLocalPart,
    /// The part after the `@` is not a host name with at least one dot.
    #[error("the part after the @ is not a valid host name")]
    BadDomain,
}

/// A validated, lowercased, ASCII e-mail address (at most 254 bytes, one `@`, bounded local part and labels).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AccountEmail(String);

impl AccountEmail {
    /// Parses and canonicalizes an address typed by the user.
    ///
    /// Rules: surrounding white space is trimmed; ASCII only; lowercased; at most 254 bytes; exactly one `@`;
    /// local part 1 to 64 characters of ``[a-z0-9.!#$%&'*+/=?^_`{|}~-]`` with no leading, trailing or doubled
    /// dot; domain of letter-digit-hyphen labels (1 to 63 bytes, no leading or trailing hyphen), at least two
    /// labels, the last one not purely numeric.
    ///
    /// Input: the raw text. Output: the canonical address. Errors: [`EmailError`]. Never panics.
    pub fn parse(s: &str) -> Result<AccountEmail, EmailError> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(EmailError::Empty);
        }
        if trimmed.len() > MAX_ADDRESS_BYTES {
            return Err(EmailError::TooLong);
        }
        if !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(EmailError::BadCharacter);
        }
        let lowered = trimmed.to_ascii_lowercase();
        let mut parts = lowered.split('@');
        let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(EmailError::BadAtSign);
        };
        check_local(local)?;
        check_domain(domain)?;
        Ok(AccountEmail(lowered))
    }

    /// The canonical (lowercase) address.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AccountEmail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn check_local(local: &str) -> Result<(), EmailError> {
    if local.is_empty() || local.len() > MAX_LOCAL_BYTES {
        return Err(EmailError::BadLocalPart);
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return Err(EmailError::BadLocalPart);
    }
    let allowed =
        |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || LOCAL_SPECIALS.contains(c);
    if local.chars().all(allowed) {
        Ok(())
    } else {
        Err(EmailError::BadCharacter)
    }
}

fn check_domain(domain: &str) -> Result<(), EmailError> {
    let mut labels = 0_usize;
    let mut last_is_numeric = false;
    for label in domain.split('.') {
        let well_formed = !label.is_empty()
            && label.len() <= MAX_LABEL_BYTES
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !well_formed {
            return Err(EmailError::BadDomain);
        }
        labels += 1;
        last_is_numeric = label.bytes().all(|b| b.is_ascii_digit());
    }
    if labels < 2 || last_is_numeric {
        return Err(EmailError::BadDomain);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn ok(s: &str) -> String {
        AccountEmail::parse(s)
            .unwrap_or_else(|e| panic!("{s:?} should parse: {e}"))
            .as_str()
            .to_owned()
    }

    #[test]
    fn typical_addresses_are_canonicalized() {
        assert_eq!(ok("Me@Gmail.COM"), "me@gmail.com");
        assert_eq!(ok("  prenom.nom@gmail.com \n"), "prenom.nom@gmail.com");
        assert_eq!(ok("a+tag@sub.example.co.uk"), "a+tag@sub.example.co.uk");
        assert_eq!(ok("o'brien@example.org"), "o'brien@example.org");
        assert_eq!(ok("x_y-z@a-b.example"), "x_y-z@a-b.example");
    }

    #[test]
    fn bounds_are_enforced() {
        let local64 = "a".repeat(64);
        assert!(AccountEmail::parse(&format!("{local64}@example.org")).is_ok());
        assert_eq!(
            AccountEmail::parse(&format!("{}@example.org", "a".repeat(65))),
            Err(EmailError::BadLocalPart)
        );
        let label63 = "b".repeat(63);
        assert!(AccountEmail::parse(&format!("a@{label63}.com")).is_ok());
        assert_eq!(
            AccountEmail::parse(&format!("a@{}.com", "b".repeat(64))),
            Err(EmailError::BadDomain)
        );
        assert_eq!(
            AccountEmail::parse(&format!("a@{}.com", "b.".repeat(130))),
            Err(EmailError::TooLong)
        );
    }

    #[test]
    fn malformed_addresses_are_refused_with_a_reason() {
        let cases = [
            ("", EmailError::Empty),
            ("   ", EmailError::Empty),
            ("no-at-sign.example", EmailError::BadAtSign),
            ("a@b@example.org", EmailError::BadAtSign),
            ("@example.org", EmailError::BadLocalPart),
            (".a@example.org", EmailError::BadLocalPart),
            ("a.@example.org", EmailError::BadLocalPart),
            ("a..b@example.org", EmailError::BadLocalPart),
            ("a@example", EmailError::BadDomain),
            ("a@", EmailError::BadDomain),
            ("a@.example.org", EmailError::BadDomain),
            ("a@example..org", EmailError::BadDomain),
            ("a@-example.org", EmailError::BadDomain),
            ("a@example-.org", EmailError::BadDomain),
            ("a@exa_mple.org", EmailError::BadDomain),
            ("a@1.2.3.4", EmailError::BadDomain),
            ("a@[127.0.0.1]", EmailError::BadDomain),
            ("a b@example.org", EmailError::BadCharacter),
            ("a\u{1}b@example.org", EmailError::BadCharacter),
            ("a\tb@example.org", EmailError::BadCharacter),
            ("é@example.org", EmailError::BadCharacter),
            ("a@exämple.org", EmailError::BadCharacter),
            ("a\"b@example.org", EmailError::BadCharacter),
            ("a,b@example.org", EmailError::BadCharacter),
            ("a<b>@example.org", EmailError::BadCharacter),
            ("a\\b@example.org", EmailError::BadCharacter),
            ("a:b@example.org", EmailError::BadCharacter),
            ("a;b@example.org", EmailError::BadCharacter),
        ];
        for (input, expected) in cases {
            assert_eq!(AccountEmail::parse(input), Err(expected), "{input:?}");
        }
    }

    #[test]
    fn a_character_that_would_break_a_url_or_a_sasl_string_never_passes() {
        for forbidden in [
            '\u{1}', ' ', '"', '\\', '<', '>', '(', ')', ',', ';', ':', '[', ']',
        ] {
            let address = format!("a{forbidden}b@example.org");
            assert!(AccountEmail::parse(&address).is_err(), "{forbidden:?}");
        }
    }

    #[test]
    fn display_and_as_str_agree() {
        let email = AccountEmail::parse("Me@Gmail.com").expect("valid");
        assert_eq!(email.to_string(), email.as_str());
    }

    proptest! {
        #[test]
        fn parse_never_panics(s in ".{0,400}") {
            let _ = AccountEmail::parse(&s);
        }

        #[test]
        fn canonical_form_is_idempotent(s in "[ -~]{0,120}") {
            if let Ok(first) = AccountEmail::parse(&s) {
                let second = AccountEmail::parse(first.as_str());
                prop_assert_eq!(second.as_ref().ok(), Some(&first));
                prop_assert!(first.as_str().len() <= MAX_ADDRESS_BYTES);
                prop_assert!(first.as_str().bytes().all(|b| b.is_ascii_graphic()));
                prop_assert_eq!(first.as_str().matches('@').count(), 1);
            }
        }

        #[test]
        fn plausible_addresses_parse(local in "[a-z0-9]{1,20}", host in "[a-z][a-z0-9]{0,10}", tld in "[a-z]{2,6}") {
            let address = format!("{local}@{host}.{tld}");
            prop_assert!(AccountEmail::parse(&address).is_ok());
        }
    }
}
