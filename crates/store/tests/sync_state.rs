//! Step 5 (spec `docs/specs/05-sync.md` sections 8.1 to 8.3): what the sync leaves in the database. No schema
//! migration: the sync base, `exists_count` and `last_sync_at` are existing columns, rows are updated in place
//! by `persist_updates` and removed by `delete_messages`.

mod common;

use whosmailing_model::{DemoConfig, Flags, Model, generate};
use whosmailing_store::{ChunkSummary, MailboxState, Store, StoreError};

/// The largest `HIGHESTMODSEQ` the IMAP layer accepts (`2^53 - 1`).
const MAX_MODSEQ: u64 = (1 << 53) - 1;

fn demo(count: u32) -> Model {
    generate(&DemoConfig {
        count,
        seed: 21,
        ..DemoConfig::default()
    })
}

fn saved(model: &Model) -> (tempfile::TempDir, std::path::PathBuf, Store) {
    let (dir, path) = common::temp_db("sync_state.db");
    let mut store = Store::open(&path).unwrap();
    store.save_model(model).unwrap();
    (dir, path, store)
}

#[test]
fn the_sync_columns_round_trip_and_a_reopen_keeps_them() {
    let (_dir, path) = common::temp_db("base.db");
    let mut store = Store::open(&path).unwrap();
    let account = store.ensure_account("me@gmail.com").unwrap();
    let mb = store
        .ensure_mailbox(account, "[Gmail]/All Mail", 11)
        .unwrap();

    // The end of a scan: the base was written at its start, the rest at its end.
    let mut state = store.mailbox_state(mb).unwrap();
    state.highest_modseq = Some(MAX_MODSEQ);
    state.last_full_scan_at = Some(1_700_000_000);
    state.uidnext = Some(5_001);
    state.exists_count = Some(4_990);
    state.max_uid = 5_000;
    store.set_mailbox_state(mb, &state).unwrap();

    // The commit of a sync: one read-modify-write that touches the four sync columns and nothing else.
    let before = store.mailbox_state(mb).unwrap();
    let mut after = before.clone();
    after.highest_modseq = Some(MAX_MODSEQ - 10);
    after.uidnext = Some(5_011);
    after.exists_count = Some(4_995);
    after.last_sync_at = Some(1_700_100_000);
    after.max_uid = 5_010;
    store.set_mailbox_state(mb, &after).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    let read = store.mailbox_state(mb).unwrap();
    assert_eq!(read, after);
    assert_eq!(
        read.last_full_scan_at, before.last_full_scan_at,
        "a sync never touches the scan time"
    );
    assert_eq!(read.uidvalidity, 11);
    let listed = store.list_mailboxes().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, after);
}

#[test]
fn an_absent_base_stays_absent() {
    let mut store = Store::open_in_memory().unwrap();
    let account = store.ensure_account("me@gmail.com").unwrap();
    let mb = store
        .ensure_mailbox(account, "[Gmail]/All Mail", 3)
        .unwrap();
    let state = store.mailbox_state(mb).unwrap();
    assert_eq!(
        (
            state.highest_modseq,
            state.uidnext,
            state.exists_count,
            state.last_sync_at
        ),
        (None, None, None, None)
    );
    store
        .set_mailbox_state(
            mb,
            &MailboxState {
                uidvalidity: 3,
                ..state
            },
        )
        .unwrap();
    assert_eq!(store.mailbox_state(mb).unwrap().highest_modseq, None);
}

#[test]
fn updates_persist_in_place_and_a_bad_row_writes_nothing() {
    let mut model = demo(500);
    let (_dir, path, mut store) = saved(&model);
    let original = store.load_model().unwrap();

    // The refused batch: one valid row and one outside the model. Nothing of it reaches the file.
    model.set_flags(3, Flags::SEEN, 0).unwrap();
    model.set_flags(4, 0, Flags::SEEN).unwrap();
    let err = store
        .persist_updates(&model, &[3, 4, model.len()])
        .unwrap_err();
    assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    drop(store);
    let mut store = Store::open(&path).unwrap();
    common::assert_same_data(&store.load_model().unwrap(), &original);

    // The accepted batch.
    model.set_label_set(5, &["Receipts", "\\Inbox"]).unwrap();
    store.persist_updates(&model, &[3, 4, 5]).unwrap();
    let reloaded = store.load_model().unwrap();
    assert_eq!(reloaded.columns().flags()[3], model.columns().flags()[3]);
    assert_eq!(reloaded.columns().flags()[4], model.columns().flags()[4]);
    assert_eq!(reloaded.columns().labels()[5], model.columns().labels()[5]);
    // Everything else is as it was: same uids, sizes, parties, other rows' flags.
    assert_eq!(reloaded.columns().uid(), original.columns().uid());
    assert_eq!(reloaded.columns().size(), original.columns().size());
    assert_eq!(reloaded.columns().sender(), original.columns().sender());
    for row in (0..500).filter(|r| ![3, 4, 5].contains(r)) {
        assert_eq!(
            reloaded.columns().flags()[row],
            original.columns().flags()[row],
            "row {row}"
        );
    }
}

#[test]
fn an_update_that_changes_nothing_is_harmless() {
    let model = demo(100);
    let (_dir, _path, mut store) = saved(&model);
    store.persist_updates(&model, &[1, 2, 3]).unwrap();
    store.persist_updates(&model, &[]).unwrap();
    common::assert_same_data(&store.load_model().unwrap(), &model);
}

#[test]
fn tombstoned_rows_are_not_rewritten_and_deletes_remove_them() {
    let mut model = demo(300);
    let (_dir, _path, mut store) = saved(&model);
    let victims: Vec<u32> = vec![10, 20, 30];
    let keys: Vec<(u16, u32)> = victims
        .iter()
        .map(|&row| {
            (
                model.columns().src()[row as usize],
                model.columns().uid()[row as usize],
            )
        })
        .collect();
    for &row in &victims {
        model.tombstone(row).unwrap();
    }
    // The sync's order: tombstone in memory, then delete the keys. persist_updates would skip a tombstone.
    store.persist_updates(&model, &victims).unwrap();
    assert_eq!(
        store.load_model().unwrap().len(),
        300,
        "a tombstone is not a deletion"
    );
    assert_eq!(store.delete_messages(&keys).unwrap(), 3);
    let reloaded = store.load_model().unwrap();
    assert_eq!(reloaded.len(), 297);
    for &(src, uid) in &keys {
        assert_eq!(reloaded.find_row(src, uid), None);
    }
    // The same call again deletes nothing and fails nothing.
    assert_eq!(store.delete_messages(&keys).unwrap(), 0);
    assert_eq!(store.delete_messages(&[]).unwrap(), 0);
    // A key of another mailbox or an unknown UID is not a row.
    assert_eq!(store.delete_messages(&[(9, 1), (0, u32::MAX)]).unwrap(), 0);
    assert_eq!(store.load_model().unwrap().len(), 297);
}

#[test]
fn deleting_more_than_one_batch_removes_exactly_the_keys() {
    // More than the 10,000 keys of one transaction.
    let model = demo(25_000);
    let (_dir, _path, mut store) = saved(&model);
    let cols = model.columns();
    let keys: Vec<(u16, u32)> = (0..25_000usize)
        .filter(|row| row % 5 != 0)
        .map(|row| (cols.src()[row], cols.uid()[row]))
        .collect();
    assert!(keys.len() > 10_000);
    assert_eq!(store.delete_messages(&keys).unwrap() as usize, keys.len());
    let reloaded = store.load_model().unwrap();
    assert_eq!(reloaded.len(), 5_000);
    for row in (0..25_000usize).step_by(5) {
        assert!(
            reloaded
                .find_row(cols.src()[row], cols.uid()[row])
                .is_some(),
            "row {row} must stay"
        );
    }
}

#[test]
fn deletions_touch_messages_and_nothing_else() {
    let model = demo(200);
    let (_dir, _path, mut store) = saved(&model);
    let account = store.ensure_account("me@gmail.com").unwrap();
    let mb = store
        .ensure_mailbox(account, "[Gmail]/All Mail", 5)
        .unwrap();
    store.plan_chunks(mb, 5, &[(1, 100), (101, 200)]).unwrap();
    store.set_meta("probe", "kept").unwrap();
    let chunks_before: ChunkSummary = store.chunk_summary(mb).unwrap();
    let state_before = store.mailbox_state(mb).unwrap();

    let cols = model.columns();
    let keys: Vec<(u16, u32)> = (0..50usize)
        .map(|r| (cols.src()[r], cols.uid()[r]))
        .collect();
    assert_eq!(store.delete_messages(&keys).unwrap(), 50);

    assert_eq!(
        store.chunk_summary(mb).unwrap(),
        chunks_before,
        "scan_chunks is untouched (I20)"
    );
    assert_eq!(store.mailbox_state(mb).unwrap(), state_before);
    assert_eq!(store.meta("probe").unwrap().as_deref(), Some("kept"));
    assert_eq!(store.list_accounts().unwrap().len(), 1);
}

#[test]
fn a_forged_exists_count_is_still_corrupt() {
    let (_dir, path) = common::temp_db("forged.db");
    let mut store = Store::open(&path).unwrap();
    let account = store.ensure_account("me@gmail.com").unwrap();
    let mb = store
        .ensure_mailbox(account, "[Gmail]/All Mail", 5)
        .unwrap();
    drop(store);
    // The new meaning of the column (live rows) does not widen what a file may hold.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute("UPDATE mailboxes SET exists_count = -1 WHERE id = ?1", [mb])
        .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert!(matches!(
        store.mailbox_state(mb),
        Err(StoreError::Corrupt(_))
    ));
    assert!(matches!(
        store.list_mailboxes(),
        Err(StoreError::Corrupt(_))
    ));
}
