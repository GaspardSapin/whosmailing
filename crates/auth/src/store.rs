//! `CredentialStore`: where the refresh token lives. `MemoryStore` is for tests and is never persisted.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use whosmailing_net::Secret;

use crate::email::AccountEmail;
use crate::error::{AuthError, KeyringProblem};

/// Longest refresh token accepted by any store, in bytes (Google's is about 100; the Windows blob limit is
/// 2,560 bytes).
pub(crate) const MAX_TOKEN_BYTES: usize = 2048;

/// Storage of one refresh token per account.
pub trait CredentialStore: Send + Sync {
    /// A fixed label: `"keyring"`, `"memory"` or `"plaintext-test-file"`.
    fn kind(&self) -> &'static str;

    /// Reads the refresh token. `Ok(None)` means no entry. Errors: `AuthError::Keyring(..)`
    /// (`BadValue` when the stored value is not a printable-ASCII token of 1 to 2,048 bytes).
    fn get(&self, account: &AccountEmail) -> Result<Option<Secret>, AuthError>;

    /// Stores (overwrites) the refresh token. Errors: `AuthError::Keyring(..)`.
    fn set(&self, account: &AccountEmail, refresh_token: &Secret) -> Result<(), AuthError>;

    /// Deletes the entry. Output: `true` if something was removed. Errors: `AuthError::Keyring(..)`.
    fn delete(&self, account: &AccountEmail) -> Result<bool, AuthError>;
}

/// Whether `text` is an acceptable stored token: 1 to 2,048 bytes of visible ASCII, no white space.
///
/// A value another program could have written into the keyring is validated with this before it is used
/// (invariant I8), and a token is validated with it before it is stored, so what is written can be read back.
pub(crate) fn is_valid_token_text(text: &str) -> bool {
    (1..=MAX_TOKEN_BYTES).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic())
}

/// Validates a token about to be stored. Errors: `Keyring(BadValue)`.
pub(crate) fn check_storable(token: &Secret) -> Result<(), AuthError> {
    if is_valid_token_text(token.expose()) {
        Ok(())
    } else {
        Err(AuthError::Keyring(KeyringProblem::BadValue))
    }
}

/// An in-memory store, for tests. Nothing is persisted.
#[derive(Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<String, Secret>>,
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore")
            .field("entries", &self.lock().len())
            .finish()
    }
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }

    /// The entries, tolerating a poisoned lock (the data is a plain map, always consistent).
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Secret>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CredentialStore for MemoryStore {
    fn kind(&self) -> &'static str {
        "memory"
    }

    fn get(&self, account: &AccountEmail) -> Result<Option<Secret>, AuthError> {
        Ok(self.lock().get(account.as_str()).cloned())
    }

    fn set(&self, account: &AccountEmail, refresh_token: &Secret) -> Result<(), AuthError> {
        check_storable(refresh_token)?;
        self.lock()
            .insert(account.as_str().to_owned(), refresh_token.clone());
        Ok(())
    }

    fn delete(&self, account: &AccountEmail) -> Result<bool, AuthError> {
        Ok(self.lock().remove(account.as_str()).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(address: &str) -> AccountEmail {
        AccountEmail::parse(address).expect("valid address")
    }

    #[test]
    fn token_text_rules() {
        assert!(is_valid_token_text("1//gAbC-d_e"));
        assert!(is_valid_token_text(&"a".repeat(2048)));
        assert!(!is_valid_token_text(""));
        assert!(!is_valid_token_text(&"a".repeat(2049)));
        assert!(!is_valid_token_text("with space"));
        assert!(!is_valid_token_text("new\nline"));
        assert!(!is_valid_token_text("\u{e9}"));
        assert!(!is_valid_token_text("nul\0"));
    }

    #[test]
    fn memory_store_round_trip() {
        let store = MemoryStore::new();
        let me = account("me@gmail.com");
        assert_eq!(store.kind(), "memory");
        assert!(store.get(&me).expect("get").is_none());
        store.set(&me, &Secret::new("first")).expect("set");
        assert!(
            store
                .get(&me)
                .expect("get")
                .is_some_and(|s| s.ct_eq("first"))
        );
        store.set(&me, &Secret::new("second")).expect("overwrite");
        assert!(
            store
                .get(&me)
                .expect("get")
                .is_some_and(|s| s.ct_eq("second"))
        );
        assert!(store.delete(&me).expect("delete"));
        assert!(!store.delete(&me).expect("second delete"));
        assert!(store.get(&me).expect("get").is_none());
    }

    #[test]
    fn memory_store_keeps_accounts_apart() {
        let store = MemoryStore::new();
        let (a, b) = (account("a@gmail.com"), account("b@gmail.com"));
        store.set(&a, &Secret::new("token-a")).expect("set a");
        assert!(store.get(&b).expect("get").is_none());
        assert!(store.delete(&b).is_ok_and(|removed| !removed));
        assert!(store.get(&a).expect("get").is_some());
    }

    #[test]
    fn memory_store_refuses_what_a_keyring_could_not_read_back() {
        let store = MemoryStore::new();
        let me = account("me@gmail.com");
        for bad in ["", "has space", &"x".repeat(3000)] {
            assert!(matches!(
                store.set(&me, &Secret::new(bad)),
                Err(AuthError::Keyring(KeyringProblem::BadValue))
            ));
        }
        assert!(store.get(&me).expect("get").is_none());
    }

    #[test]
    fn debug_shows_a_count_and_no_token() {
        let store = MemoryStore::new();
        store
            .set(&account("me@gmail.com"), &Secret::new("SENTINEL_REFRESH"))
            .expect("set");
        let shown = format!("{store:?}");
        assert!(!shown.contains("SENTINEL") && !shown.contains("me@gmail.com"));
    }
}
