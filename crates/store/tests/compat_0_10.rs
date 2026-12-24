//! A database written by MailScan 0.10.0 opens in WhosMailing with no write and no migration, and the confirm code of
//! its stored trash batch is recomputed identically (spec 11 invariants I97 and I101, decision D4: the digest tag, the
//! table names and the `application_id` did not change with the product's name). The fixture and how it was made are
//! described in `fixtures/README.md`; the values below are the ones it was written with.

use std::fs;
use std::path::PathBuf;

use whosmailing_store::{
    APPLICATION_ID, BatchState, DigestRecord, DigestSample, SCHEMA_VERSION, Store, confirm_code,
    digest_to_hex,
};

/// The confirm code `trash plan` printed when the fixture was made.
const CONFIRM_CODE: &str = "cd662a16d0da";
/// The full digest, as stored in the batch's `rule_json`.
const DIGEST_HEX: &str = "cd662a16d0dab2f2e186103f505caf2159a65229a6348033df988f7871cb678c";

/// A private copy of the fixture: the tracked file is never opened in place.
fn copy_of_fixture() -> (tempfile::TempDir, PathBuf) {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/db_0_10_0.db");
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("db_0_10_0.db");
    fs::copy(&source, &path).expect("copy the fixture");
    (dir, path)
}

/// The rule record of the stored batch (the fields the digest covers).
fn record() -> DigestRecord {
    let row = |size, day, party: &str| DigestSample {
        size,
        day,
        suspicious: false,
        party: party.to_owned(),
    };
    DigestRecord {
        account_id: 1,
        mailbox: 0,
        uidvalidity: 1002,
        count: 6,
        bytes: 6_321_808,
        first_day: 18_588,
        last_day: 20_443,
        last_sync_at: Some(1_797_988_406),
        axis: 0, // domain
        protect_starred: true,
        protect_drafts: true,
        starred: 0,
        drafts: 0,
        sent: 0,
        label: "dom15.test".to_owned(),
        sample: vec![
            row(1_655_327, 20_216, "sender967@dom15.test"),
            row(1_643_591, 18_588, "sender460@news.dom15.test"),
            row(1_412_428, 19_120, "sender1175@dom15.test"),
            row(850_944, 18_888, "sender923@news.dom15.test"),
            row(580_529, 19_861, "sender479@dom15.test"),
            row(178_989, 20_443, "sender940@news.dom15.test"),
        ],
    }
}

/// Reads the account, the batch and its recomputed confirm code.
fn check(store: &Store) {
    assert_eq!(store.schema_version(), SCHEMA_VERSION);
    assert_eq!(APPLICATION_ID, 0x4D53_434E);
    assert_eq!(
        store.meta("app_version").expect("meta").as_deref(),
        Some("0.10.0")
    );
    assert_eq!(
        store.meta("account.1.auth").expect("meta").as_deref(),
        Some("apppassword")
    );
    let accounts = store.list_accounts().expect("accounts");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].email, "user@example.com");
    assert_eq!(store.message_count().expect("count"), 120);

    let batches = store.list_trash_move_batches(1, 10).expect("batches");
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].state, BatchState::Draft);
    assert!(
        batches[0]
            .rule_json
            .contains(&format!("\"digest\":\"{DIGEST_HEX}\""))
    );
    let digest = store
        .trash_move_digest(batches[0].id, &record())
        .expect("digest");
    assert_eq!(digest_to_hex(&digest), DIGEST_HEX);
    assert_eq!(confirm_code(&digest), CONFIRM_CODE);
}

#[test]
fn a_read_only_open_reads_the_account_and_the_batch_and_leaves_the_bytes_identical() {
    let (_dir, path) = copy_of_fixture();
    let before = fs::read(&path).expect("read");
    {
        let store = Store::open_read_only(&path).expect("read-only open");
        check(&store);
    }
    assert_eq!(fs::read(&path).expect("read"), before);
}

#[test]
fn a_read_write_open_succeeds_with_no_migration_and_no_write() {
    let (_dir, path) = copy_of_fixture();
    let before = fs::read(&path).expect("read");
    {
        let store = Store::open_existing(&path).expect("read-write open");
        check(&store);
    }
    assert_eq!(fs::read(&path).expect("read"), before);
}
