//! `Secret`: a token or password that never prints and is zeroized when dropped.

use std::fmt;

use zeroize::Zeroizing;

/// A secret string (refresh token, access token, client secret, loopback `state`).
///
/// `Debug` prints `Secret(<redacted>)`. There is deliberately no `Display`, `Serialize`, `Deserialize`,
/// `PartialEq` or `Hash`: the value leaves only through [`Secret::expose`], whose call sites are allow-listed
/// by `make check-net`. `Clone` is an explicit copy that is zeroized on drop like the original.
///
/// None of these compile (the compiler is the guard against an accidental leak; `Serialize` is absent by
/// construction, the crate does not depend on `serde`):
///
/// ```compile_fail
/// let secret = whosmailing_net::Secret::new("x");
/// let _ = format!("{secret}");
/// ```
///
/// ```compile_fail
/// let (a, b) = (whosmailing_net::Secret::new("x"), whosmailing_net::Secret::new("x"));
/// let _ = a == b;
/// ```
///
/// ```compile_fail
/// let mut set = std::collections::HashSet::new();
/// set.insert(whosmailing_net::Secret::new("x"));
/// ```
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// Wraps a value. Input: any string. Output: the secret. Never fails.
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(Zeroizing::new(value.into()))
    }

    /// The only way out of the wrapper. Input: none. Output: the secret text.
    ///
    /// Call sites are allow-listed (`scripts/check_network_surface.py`).
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }

    /// Compares with `other` in constant time when both have the same length; different lengths give `false`.
    ///
    /// Input: the candidate text. Output: whether it equals the secret.
    pub fn ct_eq(&self, other: &str) -> bool {
        let (left, right) = (self.0.as_bytes(), other.as_bytes());
        if left.len() != right.len() {
            return false;
        }
        let difference = left
            .iter()
            .zip(right)
            .fold(0_u8, |acc, (a, b)| acc | (a ^ b));
        // `black_box` keeps the optimizer from turning the fold into an early exit.
        std::hint::black_box(difference) == 0
    }

    /// Whether the secret is the empty string.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let secret = Secret::new("SENTINEL_VALUE");
        assert_eq!(format!("{secret:?}"), "Secret(<redacted>)");
    }

    #[test]
    fn ct_eq_compares_content_and_length() {
        let secret = Secret::new("abc");
        assert!(secret.ct_eq("abc"));
        assert!(!secret.ct_eq("abd"));
        assert!(!secret.ct_eq("abcd"));
        assert!(!secret.ct_eq(""));
    }

    #[test]
    fn ct_eq_finds_a_difference_at_every_position() {
        let value = "0123456789abcdef";
        let secret = Secret::new(value);
        for position in 0..value.len() {
            let mut bytes = value.as_bytes().to_vec();
            bytes[position] ^= 0x01;
            let altered = String::from_utf8(bytes).expect("ASCII stays ASCII");
            assert!(!secret.ct_eq(&altered), "difference at {position}");
        }
        assert!(secret.ct_eq(value));
    }

    #[test]
    fn debug_of_a_container_never_shows_the_value() {
        let holder = (
            Secret::new("SENTINEL_VALUE"),
            Some(Secret::new("SENTINEL_TWO")),
        );
        let shown = format!("{holder:?}");
        assert!(!shown.contains("SENTINEL"));
    }

    #[test]
    fn clone_is_independent_and_expose_returns_the_value() {
        let secret = Secret::new("value");
        let copy = secret.clone();
        drop(secret);
        assert_eq!(copy.expose(), "value");
        assert!(!copy.is_empty());
        assert!(Secret::new("").is_empty());
    }
}
