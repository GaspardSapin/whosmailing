//! The token book: authorization codes, refresh tokens, access tokens (all deterministic).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

/// Prefix of the fake access tokens (Google's start with `ya29.`).
const ACCESS_PREFIX: &str = "ya29.fake.";
/// Prefix of the fake refresh tokens (Google's start with `1//`).
const REFRESH_PREFIX: &str = "1//fake.";
/// Prefix of the fake authorization codes.
const CODE_PREFIX: &str = "4/fake.";
/// Hex characters kept from the digest (24 bytes).
const HEX_BYTES: usize = 24;
/// Most pending authorization codes (an unauthenticated endpoint must not grow without bound).
const MAX_CODES: usize = 1024;
/// How long an authorization code stays valid.
const CODE_LIFETIME: Duration = Duration::from_secs(600);

/// Which kind of secret is being minted (keeps the three sequences apart).
#[derive(Clone, Copy)]
enum Kind {
    Access,
    Refresh,
    Code,
}

impl Kind {
    fn tag(self) -> &'static [u8] {
        match self {
            Kind::Access => b"access",
            Kind::Refresh => b"refresh",
            Kind::Code => b"code",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Kind::Access => ACCESS_PREFIX,
            Kind::Refresh => REFRESH_PREFIX,
            Kind::Code => CODE_PREFIX,
        }
    }
}

/// An access token the fake issued.
#[derive(Debug)]
struct AccessEntry {
    email: String,
    expires_at: Instant,
    /// The refresh token it came from, so a revocation takes it down too.
    refresh: Option<String>,
}

/// A refresh token the fake issued.
#[derive(Debug)]
struct RefreshEntry {
    email: String,
    revoked: bool,
}

/// A pending authorization code.
#[derive(Debug)]
pub(crate) struct CodeEntry {
    pub email: String,
    pub challenge: String,
    pub redirect_uri: String,
    pub used: bool,
    created: Instant,
}

/// Why a code was refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CodeError {
    /// Unknown, expired or already used.
    Invalid,
    /// The code is fine but `redirect_uri` or the PKCE verifier does not match.
    Mismatch,
}

/// Every secret the fake knows.
#[derive(Debug)]
pub(crate) struct TokenBook {
    seed: u64,
    counter: u64,
    fixed_access: Option<String>,
    fixed_refresh: Option<String>,
    access: HashMap<String, AccessEntry>,
    refresh: HashMap<String, RefreshEntry>,
    codes: HashMap<String, CodeEntry>,
}

impl TokenBook {
    /// An empty book. Inputs: the seed of the deterministic tokens and the optional fixed (sentinel) tokens.
    pub(crate) fn new(
        seed: u64,
        fixed_access: Option<String>,
        fixed_refresh: Option<String>,
    ) -> TokenBook {
        TokenBook {
            seed,
            counter: 0,
            fixed_access,
            fixed_refresh,
            access: HashMap::new(),
            refresh: HashMap::new(),
            codes: HashMap::new(),
        }
    }

    fn mint(&mut self, kind: Kind) -> String {
        self.counter += 1;
        let mut hasher = Sha256::new();
        hasher.update(self.seed.to_le_bytes());
        hasher.update(self.counter.to_le_bytes());
        hasher.update(kind.tag());
        let digest = hasher.finalize();
        let mut out = String::from(kind.prefix());
        for byte in digest.iter().take(HEX_BYTES) {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    /// Issues an access token for `email` that expires after `ttl`; `refresh` is the grant it belongs to.
    pub(crate) fn issue_access(
        &mut self,
        email: &str,
        ttl: Duration,
        refresh: Option<&str>,
    ) -> String {
        let token = match &self.fixed_access {
            Some(fixed) => fixed.clone(),
            None => self.mint(Kind::Access),
        };
        self.access.insert(
            token.clone(),
            AccessEntry {
                email: email.to_owned(),
                expires_at: Instant::now() + ttl,
                refresh: refresh.map(str::to_owned),
            },
        );
        token
    }

    /// Issues a refresh token for `email`.
    pub(crate) fn issue_refresh(&mut self, email: &str) -> String {
        let token = match &self.fixed_refresh {
            Some(fixed) => fixed.clone(),
            None => self.mint(Kind::Refresh),
        };
        self.refresh.insert(
            token.clone(),
            RefreshEntry {
                email: email.to_owned(),
                revoked: false,
            },
        );
        token
    }

    /// Issues an authorization code bound to a PKCE challenge and a redirect URI. `None` when too many codes
    /// are pending.
    pub(crate) fn issue_code(
        &mut self,
        email: &str,
        challenge: &str,
        redirect_uri: &str,
    ) -> Option<String> {
        if self.codes.len() >= MAX_CODES {
            let now = Instant::now();
            self.codes
                .retain(|_, c| !c.used && now.duration_since(c.created) < CODE_LIFETIME);
        }
        if self.codes.len() >= MAX_CODES {
            return None;
        }
        let code = self.mint(Kind::Code);
        self.codes.insert(
            code.clone(),
            CodeEntry {
                email: email.to_owned(),
                challenge: challenge.to_owned(),
                redirect_uri: redirect_uri.to_owned(),
                used: false,
                created: Instant::now(),
            },
        );
        Some(code)
    }

    /// Redeems a code: single use (it is consumed even when the checks after it fail), `redirect_uri` must
    /// equal the one of the authorization request, and `verifier` must hash to the stored challenge.
    /// Output: the account address.
    pub(crate) fn redeem_code(
        &mut self,
        code: &str,
        redirect_uri: &str,
        verifier: &str,
    ) -> Result<String, CodeError> {
        let entry = self.codes.get_mut(code).ok_or(CodeError::Invalid)?;
        if entry.used || entry.created.elapsed() >= CODE_LIFETIME {
            return Err(CodeError::Invalid);
        }
        entry.used = true;
        if entry.redirect_uri != redirect_uri || !pkce_matches(verifier, &entry.challenge) {
            return Err(CodeError::Mismatch);
        }
        Ok(entry.email.clone())
    }

    /// The account of a live (known, not revoked) refresh token.
    pub(crate) fn refresh_owner(&self, token: &str) -> Option<String> {
        self.refresh
            .get(token)
            .filter(|e| !e.revoked)
            .map(|e| e.email.clone())
    }

    /// Whether `token` is an unexpired access token of `email` (ASCII case-insensitive).
    pub(crate) fn access_is_valid(&self, token: &str, email: &str) -> bool {
        self.access
            .get(token)
            .is_some_and(|e| e.email.eq_ignore_ascii_case(email) && Instant::now() < e.expires_at)
    }

    /// Revokes a token the way Google's endpoint does: a refresh token dies with its access tokens; an access
    /// token dies alone. Output: whether the token was live (a second call returns `false`).
    pub(crate) fn revoke(&mut self, token: &str) -> bool {
        if let Some(entry) = self.refresh.get_mut(token) {
            if entry.revoked {
                return false;
            }
            entry.revoked = true;
            self.access
                .retain(|_, a| a.refresh.as_deref() != Some(token));
            return true;
        }
        self.access.remove(token).is_some()
    }

    /// Revokes every refresh and access token of an account (the user removed the grant at Google).
    pub(crate) fn revoke_account(&mut self, email: &str) {
        for entry in self.refresh.values_mut() {
            if entry.email.eq_ignore_ascii_case(email) {
                entry.revoked = true;
            }
        }
        self.access
            .retain(|_, a| !a.email.eq_ignore_ascii_case(email));
    }

    /// Expires every access token of an account at once.
    pub(crate) fn expire_account_access(&mut self, email: &str) {
        self.access
            .retain(|_, a| !a.email.eq_ignore_ascii_case(email));
    }
}

/// RFC 7636 S256: `base64url(sha256(verifier))` without padding equals the challenge. Also enforces the
/// verifier alphabet and length (43 to 128 characters of `[A-Za-z0-9-._~]`).
pub(crate) fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let valid_alphabet = verifier
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'));
    if !(43..=128).contains(&verifier.len()) || !valid_alphabet {
        return false;
    }
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest) == challenge
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL: Duration = Duration::from_secs(60);

    /// RFC 7636 appendix B.
    const RFC_VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const RFC_CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    #[test]
    fn pkce_follows_the_rfc_example() {
        assert!(pkce_matches(RFC_VERIFIER, RFC_CHALLENGE));
        assert!(!pkce_matches("x".repeat(43).as_str(), RFC_CHALLENGE));
        assert!(!pkce_matches("short", RFC_CHALLENGE));
        assert!(!pkce_matches(&format!("{RFC_VERIFIER}!"), RFC_CHALLENGE));
    }

    #[test]
    fn tokens_are_deterministic_and_distinct() {
        let mut a = TokenBook::new(1, None, None);
        let mut b = TokenBook::new(1, None, None);
        let ta = a.issue_access("x@gmail.com", TTL, None);
        assert_eq!(ta, b.issue_access("x@gmail.com", TTL, None));
        assert_ne!(ta, a.issue_access("x@gmail.com", TTL, None));
        assert!(ta.starts_with("ya29.fake."));
        assert_eq!(ta.len(), ACCESS_PREFIX.len() + 48);
        assert!(a.issue_refresh("x@gmail.com").starts_with("1//fake."));
        let mut other_seed = TokenBook::new(2, None, None);
        assert_ne!(ta, other_seed.issue_access("x@gmail.com", TTL, None));
    }

    #[test]
    fn fixed_tokens_are_used_verbatim() {
        let mut book = TokenBook::new(
            0,
            Some("ya29.SENTINEL_ACCESS".into()),
            Some("1//SENTINEL_REFRESH".into()),
        );
        assert_eq!(
            book.issue_access("x@gmail.com", TTL, None),
            "ya29.SENTINEL_ACCESS"
        );
        assert_eq!(book.issue_refresh("x@gmail.com"), "1//SENTINEL_REFRESH");
        assert!(book.access_is_valid("ya29.SENTINEL_ACCESS", "X@gmail.com"));
    }

    #[test]
    fn access_validity_checks_owner_and_expiry() {
        let mut book = TokenBook::new(0, None, None);
        let live = book.issue_access("x@gmail.com", TTL, None);
        let dead = book.issue_access("x@gmail.com", Duration::ZERO, None);
        assert!(book.access_is_valid(&live, "x@gmail.com"));
        assert!(!book.access_is_valid(&live, "y@gmail.com"));
        assert!(!book.access_is_valid(&dead, "x@gmail.com"));
        assert!(!book.access_is_valid("nope", "x@gmail.com"));
    }

    #[test]
    fn code_is_single_use_and_checks_redirect_and_verifier() {
        let mut book = TokenBook::new(0, None, None);
        let uri = "http://127.0.0.1:5000/callback";
        let code = book.issue_code("x@gmail.com", RFC_CHALLENGE, uri);
        let code = code.unwrap_or_default();
        assert_eq!(
            book.redeem_code(&code, uri, RFC_VERIFIER),
            Ok("x@gmail.com".to_owned())
        );
        assert_eq!(
            book.redeem_code(&code, uri, RFC_VERIFIER),
            Err(CodeError::Invalid)
        );

        let code = book
            .issue_code("x@gmail.com", RFC_CHALLENGE, uri)
            .unwrap_or_default();
        assert_eq!(
            book.redeem_code(&code, "http://127.0.0.1:1/callback", RFC_VERIFIER),
            Err(CodeError::Mismatch)
        );
        // A failed attempt burns the code.
        assert_eq!(
            book.redeem_code(&code, uri, RFC_VERIFIER),
            Err(CodeError::Invalid)
        );
        assert_eq!(
            book.redeem_code("unknown", uri, RFC_VERIFIER),
            Err(CodeError::Invalid)
        );
    }

    #[test]
    fn revoking_a_refresh_token_takes_its_access_tokens_down() {
        let mut book = TokenBook::new(0, None, None);
        let refresh = book.issue_refresh("x@gmail.com");
        let access = book.issue_access("x@gmail.com", TTL, Some(&refresh));
        let loose = book.issue_access("x@gmail.com", TTL, None);
        assert_eq!(book.refresh_owner(&refresh), Some("x@gmail.com".to_owned()));
        assert!(book.revoke(&refresh));
        assert!(!book.revoke(&refresh));
        assert_eq!(book.refresh_owner(&refresh), None);
        assert!(!book.access_is_valid(&access, "x@gmail.com"));
        assert!(book.access_is_valid(&loose, "x@gmail.com"));
        assert!(book.revoke(&loose));
        assert!(!book.revoke("never-issued"));
    }

    #[test]
    fn code_table_is_bounded() {
        let mut book = TokenBook::new(0, None, None);
        for _ in 0..MAX_CODES {
            assert!(book.issue_code("x@gmail.com", "c", "u").is_some());
        }
        assert!(book.issue_code("x@gmail.com", "c", "u").is_none());
    }
}
