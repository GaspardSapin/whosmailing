//! One round trip in the real OS keyring (Windows Credential Manager, macOS Keychain, Linux Secret Service).
//!
//! Never part of `make ci` and never run by a plain `cargo test`: it is `#[ignore]` and, even when ignored
//! tests are requested, does nothing unless `WHOSMAILING_TEST_REAL_KEYRING=1`. It uses a throwaway service name,
//! `WhosMailing.test.<pid>`, never the real `WhosMailing` service, and deletes its entries at the end, even when an
//! assertion fails.
//!
//! Run it with `make test-keyring`.

use whosmailing_auth::{AccountEmail, AuthError, CredentialStore, KeyringProblem, KeyringStore};
use whosmailing_net::Secret;

const OPT_IN: &str = "WHOSMAILING_TEST_REAL_KEYRING";

/// Deletes the test entries when dropped, so a failing assertion leaves nothing behind.
struct Cleanup<'a> {
    store: &'a KeyringStore,
    accounts: Vec<AccountEmail>,
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        for account in &self.accounts {
            let _ = self.store.delete(account);
        }
    }
}

#[test]
#[ignore = "touches the real OS keyring: run `make test-keyring`"]
fn a_refresh_token_round_trips_in_the_real_keyring() {
    if std::env::var(OPT_IN).as_deref() != Ok("1") {
        eprintln!("skipped: set {OPT_IN}=1 to use the real keyring");
        return;
    }
    let service = format!("WhosMailing.test.{}", std::process::id());
    assert_ne!(
        service,
        whosmailing_auth::KEYRING_SERVICE,
        "never the real service"
    );
    let store = KeyringStore::with_service(&service);
    let one = AccountEmail::parse("keyring-test-one@example.org").expect("address");
    let two = AccountEmail::parse("keyring-test-two@example.org").expect("address");
    let _cleanup = Cleanup {
        store: &store,
        accounts: vec![one.clone(), two.clone()],
    };
    assert_eq!(store.kind(), "keyring");

    // No entry yet.
    assert!(store.get(&one).expect("get before set").is_none());
    assert!(!store.delete(&one).expect("delete before set"));

    // Set, get, overwrite.
    let first = Secret::new("1//test-refresh-token-first_value-AbC123");
    store.set(&one, &first).expect("set");
    let read = store.get(&one).expect("get").expect("the entry exists");
    assert!(read.ct_eq(first.expose()));
    let second = Secret::new("1//test-refresh-token-second_value-XyZ789");
    store.set(&one, &second).expect("overwrite");
    assert!(
        store
            .get(&one)
            .expect("get")
            .expect("entry")
            .ct_eq(second.expose())
    );

    // Accounts are separate entries.
    assert!(store.get(&two).expect("get other").is_none());
    store.set(&two, &first).expect("set other");
    assert!(
        store
            .get(&one)
            .expect("get")
            .expect("entry")
            .ct_eq(second.expose())
    );
    assert!(
        store
            .get(&two)
            .expect("get")
            .expect("entry")
            .ct_eq(first.expose())
    );

    // A token a keyring could not hand back is refused before it is written.
    let bad = Secret::new("has a space");
    assert!(matches!(
        store.set(&one, &bad),
        Err(AuthError::Keyring(KeyringProblem::BadValue))
    ));
    assert!(
        store
            .get(&one)
            .expect("get")
            .expect("entry")
            .ct_eq(second.expose())
    );

    // Delete.
    assert!(store.delete(&one).expect("delete"));
    assert!(!store.delete(&one).expect("second delete"));
    assert!(store.get(&one).expect("get after delete").is_none());
    assert!(store.delete(&two).expect("delete other"));
}
