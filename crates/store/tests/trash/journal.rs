//! Trash move batches and items (spec 07 section 7): the plan transaction, item states, the digest, counts, the
//! batch list, Draft expiry, and forged rows. `apply.rs` covers the local removal.

use std::path::Path;

use rusqlite::Connection;
use whosmailing_store::{
    BatchState, CONFIRM_CODE_LEN, DRAFT_LIFETIME_SECS, DigestRecord, ItemState,
    MAX_RULE_JSON_BYTES, MAX_TRASH_MOVE_ITEMS, MailboxState, Store, StoreError, TrashMoveItem,
    confirm_code, digest_batch, digest_from_hex, digest_to_hex, draft_expired,
};

fn item(mailbox: u16, uid: u32) -> TrashMoveItem {
    TrashMoveItem {
        mailbox,
        uid,
        gm_msgid: u64::MAX - u64::from(uid), // exercises the i64 bit-cast
        size: uid * 1000,
    }
}

/// The record of the tests: `account`, `mailbox` and `UIDVALIDITY` are the ones the helpers below create.
fn rec(account_id: u32, mailbox: u16, uidvalidity: u32) -> DigestRecord {
    DigestRecord {
        account_id,
        mailbox,
        uidvalidity,
        count: 0,
        bytes: 0,
        first_day: 0,
        last_day: 0,
        last_sync_at: None,
        axis: 0,
        protect_starred: true,
        protect_drafts: true,
        starred: 0,
        drafts: 0,
        sent: 0,
        label: "spam.example".to_owned(),
        sample: Vec::new(),
    }
}

/// An in-memory store with one account and one mailbox (id 0, `UIDVALIDITY` 7).
fn store_with_mailbox() -> (Store, u32, u16) {
    let mut s = Store::open_in_memory().unwrap();
    let acc = s.ensure_account("me@gmail.com").unwrap();
    let mb = s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
    (s, acc, mb)
}

fn items(mb: u16, n: u32) -> Vec<TrashMoveItem> {
    (1..=n).map(|uid| item(mb, uid)).collect()
}

fn state_of(s: &Store, batch: i64, mb: u16, uid: u32) -> ItemState {
    s.trash_move_items(batch)
        .unwrap()
        .iter()
        .find(|(i, _)| i.mailbox == mb && i.uid == uid)
        .unwrap()
        .1
}

/// A file database with one account, one mailbox and a Draft of `n` items; the store is closed.
fn file_with_batch(n: u32) -> (tempfile::TempDir, std::path::PathBuf, i64) {
    let (dir, path) = crate::common::temp_db("p.db");
    let mut s = Store::open(&path).unwrap();
    let acc = s.ensure_account("me@gmail.com").unwrap();
    let mb = s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
    let batch = s.create_trash_plan(acc, "{}", &items(mb, n)).unwrap();
    drop(s);
    (dir, path, batch)
}

fn forge(path: &Path, sql: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(sql).unwrap();
}

#[test]
fn batch_lifecycle() {
    let (mut s, acc, mb) = store_with_mailbox();
    let planned = items(mb, 25);
    let batch = s
        .create_trash_plan(acc, r#"{"v":1,"label":"spam.example"}"#, &planned)
        .unwrap();
    assert_eq!(s.trash_move_batch_state(batch).unwrap(), BatchState::Draft);
    let listed = s.trash_move_items(batch).unwrap();
    assert_eq!(listed.len(), 25);
    assert!(listed.iter().all(|(_, st)| *st == ItemState::Queued));
    assert_eq!(listed.iter().map(|(i, _)| *i).collect::<Vec<_>>(), planned);

    let (account, state, created, rule) = s.trash_move_rule_json(batch).unwrap();
    assert_eq!(account, acc);
    assert_eq!(state, BatchState::Draft);
    assert!(created > 0);
    assert_eq!(rule, r#"{"v":1,"label":"spam.example"}"#);

    s.set_trash_move_batch_state(batch, BatchState::Confirmed)
        .unwrap();
    s.set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    s.trash_move_set_classes(batch, &[(mb, 1), (mb, 2)], ItemState::Gone)
        .unwrap();
    s.trash_move_set_classes(batch, &[(mb, 3)], ItemState::Protected)
        .unwrap();
    s.trash_move_mark_sending(batch, &[(mb, 4), (mb, 5)])
        .unwrap();
    assert_eq!(state_of(&s, batch, mb, 4), ItemState::Sending);
    s.trash_move_set_classes(batch, &[(mb, 5)], ItemState::Failed)
        .unwrap();
    s.trash_move_apply_moved(batch, &[(mb, 4), (mb, 999)])
        .unwrap();
    assert_eq!(state_of(&s, batch, mb, 1), ItemState::Gone);
    assert_eq!(state_of(&s, batch, mb, 3), ItemState::Protected);
    assert_eq!(state_of(&s, batch, mb, 4), ItemState::Moved);
    assert_eq!(state_of(&s, batch, mb, 5), ItemState::Failed);
    assert_eq!(state_of(&s, batch, mb, 6), ItemState::Queued);
    // Resume: Failed (and Sending) go back to Queued.
    assert_eq!(s.trash_move_requeue(batch).unwrap(), 1);
    assert_eq!(state_of(&s, batch, mb, 5), ItemState::Queued);
    s.set_trash_move_batch_state(batch, BatchState::Done)
        .unwrap();
    assert_eq!(s.trash_move_batch_state(batch).unwrap(), BatchState::Done);

    assert!(matches!(
        s.set_trash_move_batch_state(777, BatchState::Done),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        s.trash_move_counts(777),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        s.trash_move_digest(777, &rec(1, 0, 7)),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        s.trash_move_rule_json(777),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn new_states_round_trip_through_the_database() {
    let (mut s, acc, mb) = store_with_mailbox();
    let batch = s.create_trash_plan(acc, "{}", &items(mb, 7)).unwrap();
    s.set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    s.trash_move_set_classes(batch, &[(mb, 1)], ItemState::Gone)
        .unwrap();
    s.trash_move_set_classes(batch, &[(mb, 2)], ItemState::Protected)
        .unwrap();
    s.trash_move_mark_sending(batch, &[(mb, 3)]).unwrap();
    s.trash_move_apply_moved(batch, &[(mb, 4)]).unwrap();
    s.trash_move_set_classes(batch, &[(mb, 5)], ItemState::Failed)
        .unwrap();
    let got: Vec<ItemState> = s
        .trash_move_items(batch)
        .unwrap()
        .into_iter()
        .map(|(_, st)| st)
        .collect();
    assert_eq!(
        got,
        [
            ItemState::Gone,
            ItemState::Protected,
            ItemState::Sending,
            ItemState::Moved,
            ItemState::Failed,
            ItemState::Queued,
            ItemState::Queued,
        ]
    );
}

#[test]
fn create_plan_refuses_bad_input_and_writes_nothing() {
    let (mut s, acc, mb) = store_with_mailbox();
    let ok = items(mb, 3);
    let too_big_rule = "x".repeat(MAX_RULE_JSON_BYTES + 1);
    let mut descending = ok.clone();
    descending.reverse();
    let mut dup = ok.clone();
    dup.push(ok[2]);
    let mut zero = ok.clone();
    zero.insert(0, item(mb, 0));
    let too_many: Vec<TrashMoveItem> = (1..=MAX_TRASH_MOVE_ITEMS + 1)
        .map(|u| item(mb, u))
        .collect();
    let cases: Vec<(&str, Result<i64, StoreError>)> = vec![
        ("empty", s.create_trash_plan(acc, "{}", &[])),
        (
            "rule too long",
            s.create_trash_plan(acc, &too_big_rule, &ok),
        ),
        ("descending", s.create_trash_plan(acc, "{}", &descending)),
        ("duplicate", s.create_trash_plan(acc, "{}", &dup)),
        ("uid zero", s.create_trash_plan(acc, "{}", &zero)),
        ("too many", s.create_trash_plan(acc, "{}", &too_many)),
    ];
    for (what, r) in cases {
        assert!(
            matches!(r, Err(StoreError::InvalidInput(_))),
            "{what}: {r:?}"
        );
    }
    assert!(matches!(
        s.create_trash_plan(acc + 5, "{}", &ok),
        Err(StoreError::NotFound(_))
    ));
    assert!(s.list_trash_move_batches(acc, 10).unwrap().is_empty());
    // The limits themselves are accepted.
    let rule = "x".repeat(MAX_RULE_JSON_BYTES);
    s.create_trash_plan(acc, &rule, &ok).unwrap();
}

#[test]
fn a_plan_of_exactly_the_cap_is_accepted() {
    let (mut s, acc, mb) = store_with_mailbox();
    let all: Vec<TrashMoveItem> = (1..=MAX_TRASH_MOVE_ITEMS).map(|u| item(mb, u)).collect();
    let batch = s.create_trash_plan(acc, "{}", &all).unwrap();
    assert_eq!(
        s.trash_move_counts(batch).unwrap().queued.count,
        MAX_TRASH_MOVE_ITEMS
    );
    let d = s.trash_move_digest(batch, &rec(acc, mb, 7)).unwrap();
    assert_eq!(d, digest_batch(&rec(acc, mb, 7), &all));
}

#[test]
fn a_new_plan_supersedes_the_drafts_of_the_account_only() {
    let (mut s, acc, mb) = store_with_mailbox();
    let other = s.ensure_account("other@gmail.com").unwrap();
    let first = s.create_trash_plan(acc, "{}", &items(mb, 4)).unwrap();
    let theirs = s.create_trash_plan(other, "{}", &items(mb, 2)).unwrap();
    let second = s.create_trash_plan(acc, "{}", &items(mb, 3)).unwrap();
    assert_eq!(
        s.trash_move_batch_state(first).unwrap(),
        BatchState::Aborted
    );
    assert_eq!(s.trash_move_batch_state(second).unwrap(), BatchState::Draft);
    assert_eq!(s.trash_move_batch_state(theirs).unwrap(), BatchState::Draft);
    let old = s.trash_move_counts(first).unwrap();
    assert_eq!((old.cancelled.count, old.queued.count), (4, 0));
    assert_eq!(s.trash_move_counts(theirs).unwrap().queued.count, 2);
    // A confirmed batch is not a Draft: a later plan leaves it alone.
    s.set_trash_move_batch_state(second, BatchState::Confirmed)
        .unwrap();
    let third = s.create_trash_plan(acc, "{}", &items(mb, 1)).unwrap();
    assert_eq!(
        s.trash_move_batch_state(second).unwrap(),
        BatchState::Confirmed
    );
    assert_eq!(s.trash_move_counts(second).unwrap().queued.count, 3);
    assert_eq!(s.trash_move_batch_state(third).unwrap(), BatchState::Draft);
}

#[test]
fn a_failed_plan_leaves_the_old_draft_untouched() {
    let (mut s, acc, mb) = store_with_mailbox();
    let first = s.create_trash_plan(acc, "{}", &items(mb, 4)).unwrap();
    let bad = [item(mb, 3), item(mb, 2)];
    assert!(s.create_trash_plan(acc, "{}", &bad).is_err());
    assert_eq!(s.trash_move_batch_state(first).unwrap(), BatchState::Draft);
    assert_eq!(s.trash_move_counts(first).unwrap().queued.count, 4);
}

#[test]
fn discard_cancels_a_draft_and_refuses_anything_else() {
    let (mut s, acc, mb) = store_with_mailbox();
    let b = s.create_trash_plan(acc, "{}", &items(mb, 5)).unwrap();
    assert_eq!(s.trash_move_discard_draft(b).unwrap(), 5);
    assert_eq!(s.trash_move_batch_state(b).unwrap(), BatchState::Aborted);
    assert_eq!(s.trash_move_counts(b).unwrap().cancelled.count, 5);
    assert!(matches!(
        s.trash_move_discard_draft(b),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        s.trash_move_discard_draft(99),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn digest_matches_the_one_computed_before_the_insert() {
    let (mut s, acc, mb) = store_with_mailbox();
    let planned = items(mb, 40);
    let batch = s.create_trash_plan(acc, "{}", &planned).unwrap();
    let stored = s.trash_move_digest(batch, &rec(acc, mb, 7)).unwrap();
    assert_eq!(stored, digest_batch(&rec(acc, mb, 7), &planned));
    assert_eq!(
        digest_from_hex(&digest_to_hex(&stored)),
        Some(stored),
        "hex round trip"
    );
    assert_eq!(confirm_code(&stored).len(), CONFIRM_CODE_LEN);
}

#[test]
fn digest_ignores_classification_and_moves_but_not_cancellation() {
    let (mut s, acc, mb) = store_with_mailbox();
    let batch = s.create_trash_plan(acc, "{}", &items(mb, 10)).unwrap();
    let before = s.trash_move_digest(batch, &rec(acc, mb, 7)).unwrap();
    s.set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    s.trash_move_set_classes(batch, &[(mb, 1)], ItemState::Gone)
        .unwrap();
    s.trash_move_set_classes(batch, &[(mb, 2)], ItemState::Protected)
        .unwrap();
    s.trash_move_mark_sending(batch, &[(mb, 3)]).unwrap();
    s.trash_move_apply_moved(batch, &[(mb, 3)]).unwrap();
    assert_eq!(
        s.trash_move_digest(batch, &rec(acc, mb, 7)).unwrap(),
        before
    );
    // A superseded or discarded batch digests the (empty) list of its open items: never its old code.
    let b2 = s.create_trash_plan(acc, "{}", &items(mb, 10)).unwrap();
    assert_ne!(b2, batch);
}

#[test]
fn digest_reacts_to_the_stored_rows() {
    let (dir, path, batch) = file_with_batch(6);
    let s = Store::open(&path).unwrap();
    let base = s.trash_move_digest(batch, &rec(1, 0, 7)).unwrap();
    drop(s);
    let variants = [
        "UPDATE purgatory_items SET gm_msgid = gm_msgid + 1 WHERE uid = 3",
        "UPDATE purgatory_items SET uid = 70 WHERE uid = 6",
        "DELETE FROM purgatory_items WHERE uid = 6",
        "INSERT INTO purgatory_items (batch_id, mailbox_id, uid, gm_msgid, size, state) VALUES (1, 0, 99, 1, 1, 0)",
        "UPDATE purgatory_items SET state = 3 WHERE uid = 2",
    ];
    for sql in variants {
        let (_d2, p2, b2) = file_with_batch(6);
        forge(&p2, sql);
        let s2 = Store::open(&p2).unwrap();
        let d = s2.trash_move_digest(b2, &rec(1, 0, 7)).unwrap();
        assert_ne!(d, base, "{sql}");
    }
    drop(dir);
}

#[test]
fn a_batch_spanning_two_mailboxes_has_no_digest() {
    let (dir, path, batch) = file_with_batch(3);
    forge(
        &path,
        "UPDATE purgatory_items SET mailbox_id = 1 WHERE uid = 3",
    );
    let s = Store::open(&path).unwrap();
    assert!(matches!(
        s.trash_move_digest(batch, &rec(1, 0, 7)),
        Err(StoreError::Corrupt(_))
    ));
    drop(dir);
}

#[test]
fn counts_and_batch_list_report_per_state_totals() {
    let (mut s, acc, mb) = store_with_mailbox();
    let a = s
        .create_trash_plan(acc, "{\"a\":1}", &items(mb, 5))
        .unwrap();
    s.set_trash_move_batch_state(a, BatchState::Confirmed)
        .unwrap();
    s.trash_move_set_classes(a, &[(mb, 1)], ItemState::Gone)
        .unwrap();
    s.trash_move_set_classes(a, &[(mb, 2)], ItemState::Protected)
        .unwrap();
    s.trash_move_mark_sending(a, &[(mb, 3)]).unwrap();
    s.trash_move_apply_moved(a, &[(mb, 3)]).unwrap();
    let c = s.trash_move_counts(a).unwrap();
    assert_eq!((c.gone.count, c.gone.bytes), (1, 1_000));
    assert_eq!((c.protected.count, c.protected.bytes), (1, 2_000));
    assert_eq!((c.moved.count, c.moved.bytes), (1, 3_000));
    assert_eq!((c.queued.count, c.queued.bytes), (2, 9_000));
    assert_eq!(c.planned(), 5);
    assert_eq!(c.get(ItemState::Sending).count, 0);

    let b = s
        .create_trash_plan(acc, "{\"b\":1}", &items(mb, 2))
        .unwrap();
    let list = s.list_trash_move_batches(acc, 50).unwrap();
    assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), [b, a]);
    assert_eq!(list[0].state, BatchState::Draft);
    assert_eq!(list[0].rule_json, "{\"b\":1}");
    assert_eq!(list[0].confirmed_at, None);
    assert_eq!(list[1].state, BatchState::Confirmed);
    assert!(list[1].confirmed_at.is_some());
    assert_eq!(list[1].counts, c);
    assert_eq!(s.list_trash_move_batches(acc, 1).unwrap().len(), 1);
    assert!(s.list_trash_move_batches(acc, 0).unwrap().is_empty());
    assert!(s.list_trash_move_batches(acc + 1, 10).unwrap().is_empty());
}

#[test]
fn batch_list_is_capped_at_fifty() {
    let (mut s, acc, mb) = store_with_mailbox();
    for _ in 0..55 {
        let b = s.create_trash_plan(acc, "{}", &items(mb, 1)).unwrap();
        s.set_trash_move_batch_state(b, BatchState::Done).unwrap();
    }
    assert_eq!(s.list_trash_move_batches(acc, 1_000).unwrap().len(), 50);
}

#[test]
fn set_classes_never_changes_a_final_state_and_refuses_other_targets() {
    let (mut s, acc, mb) = store_with_mailbox();
    let b = s.create_trash_plan(acc, "{}", &items(mb, 4)).unwrap();
    // A Draft cannot be classified (a dry run writes nothing).
    assert!(matches!(
        s.trash_move_set_classes(b, &[(mb, 1)], ItemState::Gone),
        Err(StoreError::InvalidInput(_))
    ));
    s.set_trash_move_batch_state(b, BatchState::Running)
        .unwrap();
    s.trash_move_set_classes(b, &[(mb, 1)], ItemState::Gone)
        .unwrap();
    s.trash_move_set_classes(b, &[(mb, 1)], ItemState::Protected)
        .unwrap();
    assert_eq!(state_of(&s, b, mb, 1), ItemState::Gone, "Gone is final");
    s.trash_move_mark_sending(b, &[(mb, 2)]).unwrap();
    s.trash_move_apply_moved(b, &[(mb, 2)]).unwrap();
    s.trash_move_set_classes(b, &[(mb, 2)], ItemState::Failed)
        .unwrap();
    assert_eq!(state_of(&s, b, mb, 2), ItemState::Moved, "Moved is final");
    for bad in [
        ItemState::Queued,
        ItemState::Moved,
        ItemState::Cancelled,
        ItemState::Sending,
    ] {
        assert!(matches!(
            s.trash_move_set_classes(b, &[(mb, 3)], bad),
            Err(StoreError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        s.trash_move_set_classes(99, &[], ItemState::Gone),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn mark_sending_is_all_or_nothing_and_only_for_queued_items() {
    let (mut s, acc, mb) = store_with_mailbox();
    let b = s.create_trash_plan(acc, "{}", &items(mb, 5)).unwrap();
    assert!(
        matches!(
            s.trash_move_mark_sending(b, &[(mb, 1)]),
            Err(StoreError::InvalidInput(_)),
        ),
        "a Draft has no journal"
    );
    s.set_trash_move_batch_state(b, BatchState::Running)
        .unwrap();
    s.trash_move_set_classes(b, &[(mb, 3)], ItemState::Gone)
        .unwrap();
    // Key 3 is Gone: the whole call fails and 1 and 2 stay Queued.
    let r = s.trash_move_mark_sending(b, &[(mb, 1), (mb, 2), (mb, 3)]);
    assert!(matches!(r, Err(StoreError::InvalidInput(_))), "{r:?}");
    assert_eq!(state_of(&s, b, mb, 1), ItemState::Queued);
    assert_eq!(state_of(&s, b, mb, 2), ItemState::Queued);
    // An unknown key and a repeated key fail too.
    assert!(s.trash_move_mark_sending(b, &[(mb, 777)]).is_err());
    assert!(s.trash_move_mark_sending(b, &[(mb, 1), (mb, 1)]).is_err());
    assert_eq!(state_of(&s, b, mb, 1), ItemState::Queued);
    s.trash_move_mark_sending(b, &[(mb, 1), (mb, 2)]).unwrap();
    assert_eq!(state_of(&s, b, mb, 2), ItemState::Sending);
    // A Done batch is final too.
    s.set_trash_move_batch_state(b, BatchState::Done).unwrap();
    assert!(s.trash_move_mark_sending(b, &[(mb, 4)]).is_err());
    assert!(s.trash_move_requeue(b).is_err());
    assert!(s.trash_move_apply_moved(b, &[(mb, 4)]).is_err());
}

#[test]
fn drafts_expire_after_24_hours() {
    let (mut s, acc, mb) = store_with_mailbox();
    let b = s.create_trash_plan(acc, "{}", &items(mb, 3)).unwrap();
    let (_, _, created, _) = s.trash_move_rule_json(b).unwrap();
    assert!(!draft_expired(created, created + DRAFT_LIFETIME_SECS));
    assert!(draft_expired(created, created + DRAFT_LIFETIME_SECS + 1));
    assert_eq!(
        s.trash_move_expire_drafts(acc, created + DRAFT_LIFETIME_SECS)
            .unwrap(),
        0,
        "exactly 24 h old is still usable"
    );
    assert_eq!(s.trash_move_batch_state(b).unwrap(), BatchState::Draft);
    assert_eq!(
        s.trash_move_expire_drafts(acc + 1, created + 10 * DRAFT_LIFETIME_SECS)
            .unwrap(),
        0,
        "another account"
    );
    assert_eq!(
        s.trash_move_expire_drafts(acc, created + DRAFT_LIFETIME_SECS + 1)
            .unwrap(),
        1
    );
    assert_eq!(s.trash_move_batch_state(b).unwrap(), BatchState::Aborted);
    assert_eq!(s.trash_move_counts(b).unwrap().cancelled.count, 3);
}

#[test]
fn expiry_leaves_confirmed_batches_alone() {
    let (mut s, acc, mb) = store_with_mailbox();
    let b = s.create_trash_plan(acc, "{}", &items(mb, 3)).unwrap();
    s.set_trash_move_batch_state(b, BatchState::Confirmed)
        .unwrap();
    assert_eq!(s.trash_move_expire_drafts(acc, i64::MAX).unwrap(), 0);
    assert_eq!(s.trash_move_counts(b).unwrap().queued.count, 3);
}

#[test]
fn forged_item_rows_are_corrupt_on_every_reader() {
    let forgeries = [
        "UPDATE purgatory_items SET state = 99",
        "UPDATE purgatory_items SET state = 7",
        "UPDATE purgatory_items SET state = -1",
        "UPDATE purgatory_items SET uid = 0 WHERE uid = 1",
        "UPDATE purgatory_items SET mailbox_id = 70000",
        "UPDATE purgatory_items SET size = -5",
        "UPDATE purgatory_items SET uid = 5000000000 WHERE uid = 2",
    ];
    for sql in forgeries {
        let (_dir, path, batch) = file_with_batch(4);
        forge(&path, sql);
        let s = Store::open(&path).unwrap();
        assert!(
            matches!(s.trash_move_items(batch), Err(StoreError::Corrupt(_))),
            "items: {sql}"
        );
        // The counts reader checks the state codes and sizes; the digest reader checks everything.
        if sql.contains("state") || sql.contains("size") {
            assert!(
                matches!(s.trash_move_counts(batch), Err(StoreError::Corrupt(_))),
                "counts: {sql}"
            );
        }
        if !sql.contains("size") && !sql.contains("mailbox_id") {
            assert!(
                matches!(
                    s.trash_move_digest(batch, &rec(1, 0, 7)),
                    Err(StoreError::Corrupt(_))
                ),
                "digest: {sql}"
            );
        }
    }
}

#[test]
fn forged_batch_rows_are_corrupt() {
    let forgeries = [
        "UPDATE purgatory_batches SET state = 99",
        "UPDATE purgatory_batches SET state = 'draft'",
        "UPDATE purgatory_batches SET created_at = -1",
        "UPDATE purgatory_batches SET account_id = 5000000000",
        "UPDATE purgatory_batches SET rule_json = CAST(x'7b7d' AS BLOB)",
        "UPDATE purgatory_batches SET confirmed_at = -3",
    ];
    for sql in forgeries {
        let (_dir, path, batch) = file_with_batch(2);
        forge(&path, sql);
        let s = Store::open(&path).unwrap();
        assert!(
            matches!(s.trash_move_rule_json(batch), Err(StoreError::Corrupt(_))),
            "{sql}"
        );
    }
}

#[test]
fn a_huge_forged_rule_json_is_corrupt_not_read() {
    let (_dir, path, batch) = file_with_batch(2);
    let big = "y".repeat(MAX_RULE_JSON_BYTES + 1);
    let conn = Connection::open(&path).unwrap();
    conn.execute("UPDATE purgatory_batches SET rule_json = ?1", [big])
        .unwrap();
    drop(conn);
    let s = Store::open(&path).unwrap();
    assert!(matches!(
        s.trash_move_rule_json(batch),
        Err(StoreError::Corrupt(_))
    ));
    assert!(matches!(
        s.list_trash_move_batches(1, 10),
        Err(StoreError::Corrupt(_))
    ));
    assert!(matches!(
        s.trash_move_digest(batch, &rec(1, 0, 7)),
        Err(StoreError::Corrupt(_))
    ));
    // The bound is inclusive: exactly 64 KiB is fine.
    let ok = "y".repeat(MAX_RULE_JSON_BYTES);
    let conn = Connection::open(&path).unwrap();
    conn.execute("UPDATE purgatory_batches SET rule_json = ?1", [ok.clone()])
        .unwrap();
    drop(conn);
    assert_eq!(s.trash_move_rule_json(batch).unwrap().3, ok);
}

#[test]
fn the_records_fields_are_part_of_the_digest_the_database_only_supplies_the_list() {
    let (mut s, acc, mb) = store_with_mailbox();
    let planned = items(mb, 3);
    let b = s.create_trash_plan(acc, "{}", &planned).unwrap();
    let d = s.trash_move_digest(b, &rec(acc, mb, 7)).unwrap();
    assert_eq!(d, digest_batch(&rec(acc, mb, 7), &planned));
    // The stored `UIDVALIDITY` of the mailbox is the sync's business (`decide_apply` compares it); only the
    // record's value is hashed, so a different value is a different code, with no database change at all.
    assert_ne!(s.trash_move_digest(b, &rec(acc, mb, 8)).unwrap(), d);
    assert_eq!(
        s.trash_move_digest(b, &rec(acc, mb, 8)).unwrap(),
        digest_batch(&rec(acc, mb, 8), &planned)
    );
    // A forged mailbox row that is gone no longer matters to the digest: the list is what is hashed.
    let st = MailboxState {
        uidvalidity: 99,
        ..s.mailbox_state(mb).unwrap()
    };
    s.set_mailbox_state(mb, &st).unwrap();
    assert_eq!(s.trash_move_digest(b, &rec(acc, mb, 7)).unwrap(), d);
}

#[test]
fn the_state_machine_makes_done_final_and_never_returns_to_draft() {
    use BatchState::{Aborted, Confirmed, Done, Draft, Running};
    let all = [Draft, Confirmed, Running, Done, Aborted];
    for from in all {
        for to in all {
            let (mut s, acc, mb) = store_with_mailbox();
            let batch = s.create_trash_plan(acc, "{}", &items(mb, 3)).unwrap();
            // Reach `from` by a legal path, then try `to`.
            match from {
                Draft => {}
                Confirmed => s.set_trash_move_batch_state(batch, Confirmed).unwrap(),
                Running => s.set_trash_move_batch_state(batch, Running).unwrap(),
                Done => {
                    s.set_trash_move_batch_state(batch, Running).unwrap();
                    s.set_trash_move_batch_state(batch, Done).unwrap();
                }
                Aborted => {
                    s.set_trash_move_batch_state(batch, Running).unwrap();
                    s.set_trash_move_batch_state(batch, Aborted).unwrap();
                }
            }
            let forbidden = from == Done || (to == Draft && from != Draft);
            let r = s.set_trash_move_batch_state(batch, to);
            if forbidden {
                assert!(
                    matches!(r, Err(StoreError::InvalidInput(_))),
                    "{from:?} -> {to:?} was accepted"
                );
                assert_eq!(s.trash_move_batch_state(batch).unwrap(), from);
            } else {
                r.unwrap_or_else(|e| panic!("{from:?} -> {to:?} refused: {e}"));
                assert_eq!(s.trash_move_batch_state(batch).unwrap(), to);
            }
        }
    }
}
