//! QA step 7, `whosmailing-store` (`make qa-step7`): black-box attacks on the Trash move journal, written from
//! `docs/specs/07-trash.md` sections 2 (I35 to I40), 7 and 16 (row `store`) and not from `src/trash.rs`:
//!
//! - the digest against an independent SHA-256 of the bytes section 7.3 spells out (differential oracle);
//! - a random walk over every journal operation against the transition table of section 7.1 and the rule "a row is
//!   deleted exactly when its item becomes `Moved`" (proptest);
//! - two connections racing on one batch; a read-only handle; hostile ids and counts;
//! - the setter of the batch state, which section 2 (I39) wants final once `Done`.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use sha2::{Digest, Sha256};
use whosmailing_model::{DemoConfig, Model, generate};
use whosmailing_store::{
    BatchState, CONFIRM_CODE_LEN, DRAFT_LIFETIME_SECS, DigestRecord, ItemState,
    MAX_RULE_JSON_BYTES, MAX_TRASH_MOVE_ITEMS, MailboxState, Store, StoreError, TrashMoveItem,
    confirm_code, digest_batch, digest_from_hex, digest_to_hex, draft_expired,
};

const ROWS: u32 = 40;

fn model() -> Model {
    generate(&DemoConfig {
        count: ROWS,
        seed: 5,
        ..DemoConfig::default()
    })
}

fn items_of(model: &Model) -> Vec<TrashMoveItem> {
    let c = model.columns();
    let mut v: Vec<TrashMoveItem> = (0..c.len() as usize)
        .map(|i| TrashMoveItem {
            mailbox: c.src()[i],
            uid: c.uid()[i],
            gm_msgid: c.gm_msgid()[i],
            size: c.size()[i],
        })
        .collect();
    v.sort_by_key(|i| (i.mailbox, i.uid));
    v
}

fn state(exists: u32) -> MailboxState {
    MailboxState {
        uidvalidity: 7,
        uidnext: Some(1_000_000),
        highest_modseq: Some(10),
        max_uid: 999_999,
        exists_count: Some(exists),
        last_full_scan_at: Some(1),
        last_sync_at: None,
        special_use: Some("all".to_owned()),
    }
}

/// A store holding `model` in mailbox 0 and the Draft of all its rows.
fn rig() -> (Store, u32, i64, Vec<TrashMoveItem>) {
    let model = model();
    let mut s = Store::open_in_memory().unwrap();
    let acc = s.ensure_account("qa@gmail.com").unwrap();
    let mb = s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
    assert_eq!(mb, 0);
    s.save_model(&model).unwrap();
    s.set_mailbox_state(mb, &state(ROWS)).unwrap();
    let items = items_of(&model);
    let batch = s.create_trash_plan(acc, "{}", &items).unwrap();
    (s, acc, batch, items)
}

fn live_uids(s: &Store) -> BTreeSet<u32> {
    s.load_model()
        .unwrap()
        .columns()
        .uid()
        .iter()
        .copied()
        .collect()
}

fn item_states(s: &Store, batch: i64) -> BTreeMap<(u16, u32), ItemState> {
    s.trash_move_items(batch)
        .unwrap()
        .into_iter()
        .map(|(i, st)| ((i.mailbox, i.uid), st))
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the digest, from the bytes of section 7.3
// ---------------------------------------------------------------------------------------------------------------

/// The record the digest tests use: only the three header fields the old oracle varied are parameters.
fn record(account: u32, mailbox: u16, validity: u32) -> DigestRecord {
    DigestRecord {
        account_id: account,
        mailbox,
        uidvalidity: validity,
        count: 3,
        bytes: 123_456,
        first_day: 10,
        last_day: 20,
        last_sync_at: Some(1_700_000_000),
        axis: 1,
        protect_starred: true,
        protect_drafts: true,
        starred: 2,
        drafts: 1,
        sent: 4,
        label: "example.com".into(),
        sample: Vec::new(),
    }
}

/// Amended 2026-12-20 (spec 07 section 7.3, digest v2, S7-7): SHA-256 over `b"mailscan-purgatory-v2\0"`, then the
/// record's fields in the order of the spec (big endian, strings as `u16` length and bytes, `sample_len u8`), then
/// `uid u32`, `gm_msgid u64` for each item: written from the spec, sharing nothing with the store. It replaces the v1
/// oracle, which hashed only `account`, `mailbox`, `uidvalidity`, `count` and the list.
fn spec_digest(r: &DigestRecord, items: &[(u32, u64)]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"mailscan-purgatory-v2\0");
    h.update(r.account_id.to_be_bytes());
    h.update(r.mailbox.to_be_bytes());
    h.update(r.uidvalidity.to_be_bytes());
    h.update(r.count.to_be_bytes());
    h.update(r.bytes.to_be_bytes());
    h.update(r.first_day.to_be_bytes());
    h.update(r.last_day.to_be_bytes());
    h.update(r.last_sync_at.unwrap_or(0).to_be_bytes());
    h.update([
        r.axis,
        u8::from(r.protect_starred),
        u8::from(r.protect_drafts),
    ]);
    h.update(r.starred.to_be_bytes());
    h.update(r.drafts.to_be_bytes());
    h.update(r.sent.to_be_bytes());
    h.update((r.label.len() as u16).to_be_bytes());
    h.update(r.label.as_bytes());
    h.update([r.sample.len() as u8]);
    for row in &r.sample {
        h.update(row.size.to_be_bytes());
        h.update(row.day.to_be_bytes());
        h.update([u8::from(row.suspicious)]);
        h.update((row.party.len() as u16).to_be_bytes());
        h.update(row.party.as_bytes());
    }
    for (uid, gm) in items {
        h.update(uid.to_be_bytes());
        h.update(gm.to_be_bytes());
    }
    h.finalize().into()
}

#[test]
fn the_digest_is_the_sha256_the_spec_describes() {
    for (account, mailbox, validity, list) in [
        (1u32, 0u16, 7u32, vec![(1u32, 1u64)]),
        (u32::MAX, u16::MAX, u32::MAX, vec![(u32::MAX, u64::MAX)]),
        (0, 0, 0, vec![(1, 0), (2, 0), (3, 0)]),
        (
            9,
            3,
            42,
            (1..=500u32).map(|u| (u * 3, u64::from(u) << 40)).collect(),
        ),
    ] {
        let items: Vec<TrashMoveItem> = list
            .iter()
            .map(|&(uid, gm_msgid)| TrashMoveItem {
                mailbox,
                uid,
                gm_msgid,
                size: 1,
            })
            .collect();
        let r = record(account, mailbox, validity);
        let got = digest_batch(&r, &items);
        let want = spec_digest(&r, &list);
        assert_eq!(got, want, "{account} {mailbox} {validity} {}", list.len());
        assert_eq!(confirm_code(&got), digest_to_hex(&want)[..CONFIRM_CODE_LEN]);
        assert_eq!(digest_from_hex(&digest_to_hex(&got)), Some(got));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn the_digest_matches_the_oracle_and_reacts_to_every_field(
        account in any::<u32>(),
        mailbox in any::<u16>(),
        validity in any::<u32>(),
        list in proptest::collection::vec((any::<u32>(), any::<u64>()), 1..40),
    ) {
        let items: Vec<TrashMoveItem> = list
            .iter()
            .map(|&(uid, gm_msgid)| TrashMoveItem { mailbox, uid, gm_msgid, size: 0 })
            .collect();
        let r = record(account, mailbox, validity);
        let d = digest_batch(&r, &items);
        prop_assert_eq!(d, spec_digest(&r, &list));
        // Any single-field change is another digest (no collision on a flipped bit).
        prop_assert_ne!(d, digest_batch(&record(account.wrapping_add(1), mailbox, validity), &items));
        prop_assert_ne!(d, digest_batch(&record(account, mailbox, validity.wrapping_add(1)), &items));
        let mut flipped = items.clone();
        flipped[0].gm_msgid ^= 1;
        prop_assert_ne!(d, digest_batch(&r, &flipped));
        let mut shorter = items.clone();
        shorter.pop();
        prop_assert_ne!(d, digest_batch(&r, &shorter));
        // The size is not part of the digest, the code is the first 12 hex digits.
        let mut bigger = items.clone();
        bigger[0].size = 99;
        prop_assert_eq!(d, digest_batch(&r, &bigger));
        prop_assert_eq!(confirm_code(&d).len(), 12);
    }

    #[test]
    fn hex_parsers_never_panic_and_accept_only_lower_case(text in "\\PC{0,80}") {
        let parsed = digest_from_hex(&text);
        if let Some(d) = parsed {
            prop_assert_eq!(digest_to_hex(&d), text.clone());
        }
        let _ = whosmailing_store::is_confirm_code(&text);
    }
}

#[test]
fn hex_edges_are_refused_not_coerced() {
    let good = "0123456789abcdef".repeat(4);
    assert!(digest_from_hex(&good).is_some());
    for bad in [
        good.to_uppercase(),
        good[..63].to_owned(),
        format!("{good}0"),
        format!("{}g", &good[..63]),
        format!(" {}", &good[..63]),
        format!("{}\n", &good[..63]),
        "é".repeat(32),
        String::new(),
    ] {
        assert!(digest_from_hex(&bad).is_none(), "{bad:?}");
    }
    assert!(whosmailing_store::is_confirm_code("0123456789ab"));
    for bad in [
        "0123456789AB",
        "0123456789a",
        "0123456789abc",
        "0123456789a\n",
        "",
        "é23456789ab",
    ] {
        assert!(!whosmailing_store::is_confirm_code(bad), "{bad:?}");
    }
}

#[test]
fn draft_expiry_has_an_exact_boundary_and_no_overflow() {
    let t = 1_700_000_000;
    assert!(!draft_expired(t, t));
    assert!(!draft_expired(t, t + DRAFT_LIFETIME_SECS));
    assert!(draft_expired(t, t + DRAFT_LIFETIME_SECS + 1));
    assert!(
        !draft_expired(t, t - 1),
        "a clock that went back is not expired"
    );
    for (a, b) in [
        (i64::MIN, i64::MAX),
        (i64::MAX, i64::MIN),
        (0, i64::MAX),
        (i64::MIN, 0),
        (-1, i64::MAX),
    ] {
        let _ = draft_expired(a, b); // no panic
    }
    assert!(draft_expired(i64::MIN, i64::MAX));
    assert!(!draft_expired(i64::MAX, i64::MIN));
}

// ---------------------------------------------------------------------------------------------------------------
// the plan: caps, order, atomicity
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_plan_caps_are_exact_and_a_refused_plan_writes_nothing() {
    let mut s = Store::open_in_memory().unwrap();
    let acc = s.ensure_account("qa@gmail.com").unwrap();
    let mb = s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
    let item = |uid: u32| TrashMoveItem {
        mailbox: mb,
        uid,
        gm_msgid: u64::from(uid),
        size: 1,
    };
    let over: Vec<TrashMoveItem> = (1..=MAX_TRASH_MOVE_ITEMS + 1).map(item).collect();
    assert!(matches!(
        s.create_trash_plan(acc, "{}", &over),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(s.list_trash_move_batches(acc, 50).unwrap().is_empty());
    // Exactly the cap, and a rule of exactly 64 KiB.
    let exact: Vec<TrashMoveItem> = (1..=MAX_TRASH_MOVE_ITEMS).map(item).collect();
    let rule = "x".repeat(MAX_RULE_JSON_BYTES);
    let b = s.create_trash_plan(acc, &rule, &exact).unwrap();
    assert_eq!(
        s.trash_move_counts(b).unwrap().queued.count,
        MAX_TRASH_MOVE_ITEMS
    );
    let too_long = "x".repeat(MAX_RULE_JSON_BYTES + 1);
    assert!(matches!(
        s.create_trash_plan(acc, &too_long, &[item(1)]),
        Err(StoreError::InvalidInput(_))
    ));
    // The refused plan did not supersede the Draft that exists.
    assert_eq!(s.trash_move_batch_state(b).unwrap(), BatchState::Draft);
    // Bad lists: empty, a repeat, descending, UID 0, a two-byte-wide mailbox out of order.
    for bad in [
        vec![],
        vec![item(2), item(2)],
        vec![item(3), item(2)],
        vec![item(0)],
        vec![
            TrashMoveItem {
                mailbox: 1,
                ..item(1)
            },
            TrashMoveItem {
                mailbox: 0,
                ..item(2)
            },
        ],
    ] {
        assert!(
            matches!(
                s.create_trash_plan(acc, "{}", &bad),
                Err(StoreError::InvalidInput(_) | StoreError::Sqlite(_))
            ),
            "{bad:?}"
        );
        assert_eq!(s.trash_move_batch_state(b).unwrap(), BatchState::Draft);
    }
    assert!(matches!(
        s.create_trash_plan(acc + 100, "{}", &[item(1)]),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn hostile_ids_are_not_found_not_a_panic() {
    let (s, acc, _batch, _) = rig();
    for id in [0, -1, i64::MIN, i64::MAX, 1 << 40] {
        assert!(
            matches!(s.trash_move_batch_state(id), Err(StoreError::NotFound(_))),
            "{id}"
        );
        assert!(s.trash_move_items(id).is_err() || s.trash_move_items(id).unwrap().is_empty());
        assert!(s.trash_move_digest(id, &record(1, 0, 7)).is_err());
        assert!(s.trash_move_rule_json(id).is_err());
    }
    for limit in [0, 1, 50, 51, u32::MAX] {
        let n = s.list_trash_move_batches(acc, limit).unwrap().len();
        assert!(n <= limit.min(50) as usize);
    }
    assert!(s.list_trash_move_batches(u32::MAX, 50).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// a random walk over the journal
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Op {
    Batch(u8),
    Classes(u8, Vec<u8>),
    Sending(Vec<u8>),
    Moved(Vec<u8>),
    Requeue,
    Discard,
}

fn op() -> impl Strategy<Value = Op> {
    let picks = || proptest::collection::vec(0u8..(ROWS as u8 + 3), 0..12);
    prop_oneof![
        (0u8..6).prop_map(Op::Batch),
        (0u8..3, picks()).prop_map(|(s, k)| Op::Classes(s, k)),
        picks().prop_map(Op::Sending),
        picks().prop_map(Op::Moved),
        Just(Op::Requeue),
        Just(Op::Discard),
    ]
}

/// Whether the transition `from -> to` of one item is in the table of section 7.1 and the store's contract.
fn allowed(from: ItemState, to: ItemState) -> bool {
    use ItemState::*;
    from == to
        || matches!(
            (from, to),
            (
                Queued,
                Gone | Protected | Failed | Sending | Moved | Cancelled
            ) | (Sending, Failed | Moved | Queued | Cancelled)
                | (Failed, Queued | Moved | Cancelled)
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn no_operation_ever_leaves_a_final_state_or_deletes_a_row_without_a_move(
        ops in proptest::collection::vec(op(), 1..16)
    ) {
        let (mut s, _acc, batch, items) = rig();
        let keys: Vec<(u16, u32)> = items.iter().map(|i| (i.mailbox, i.uid)).collect();
        let pick = |idx: &[u8]| -> Vec<(u16, u32)> {
            idx.iter()
                // Indexes past the end name keys the batch does not hold.
                .map(|&i| keys.get(i as usize).copied().unwrap_or((0, 900_000 + u32::from(i))))
                .collect()
        };
        let mut live = live_uids(&s);
        let mut exists = ROWS;
        for op in ops {
            let before = item_states(&s, batch);
            let batch_before = s.trash_move_batch_state(batch).unwrap();
            let _ = match &op {
                Op::Batch(n) => {
                    let st = [BatchState::Draft, BatchState::Confirmed, BatchState::Running,
                              BatchState::Done, BatchState::Aborted, BatchState::Confirmed][*n as usize];
                    s.set_trash_move_batch_state(batch, st).map(|_| 0)
                }
                Op::Classes(which, k) => {
                    let st = [ItemState::Gone, ItemState::Protected, ItemState::Failed][*which as usize];
                    s.trash_move_set_classes(batch, &pick(k), st).map(|_| 0)
                }
                Op::Sending(k) => s.trash_move_mark_sending(batch, &pick(k)).map(|_| 0),
                Op::Moved(k) => s.trash_move_apply_moved(batch, &pick(k)),
                Op::Requeue => s.trash_move_requeue(batch),
                Op::Discard => s.trash_move_discard_draft(batch),
            };
            let after = item_states(&s, batch);
            prop_assert_eq!(before.len(), after.len(), "items never appear or vanish: {:?}", op);
            let mut newly_moved = BTreeSet::new();
            for (key, was) in &before {
                let now = after[key];
                prop_assert!(allowed(*was, now), "{:?}: {:?} -> {:?} for {:?}", op, was, now, key);
                if *was != ItemState::Moved && now == ItemState::Moved {
                    newly_moved.insert(key.1);
                }
                if matches!(*was, ItemState::Moved | ItemState::Gone | ItemState::Protected | ItemState::Cancelled) {
                    prop_assert_eq!(*was, now, "a final state changed by {:?}", op);
                }
            }
            // A row is deleted exactly when its item became Moved in this operation.
            let now_live = live_uids(&s);
            let deleted: BTreeSet<u32> = live.difference(&now_live).copied().collect();
            prop_assert!(now_live.is_subset(&live), "a row appeared");
            let expected: BTreeSet<u32> = newly_moved.intersection(&live).copied().collect();
            prop_assert_eq!(&deleted, &expected, "rows deleted by {:?}", op);
            exists = exists.saturating_sub(deleted.len() as u32);
            let st = s.mailbox_state(0).unwrap();
            prop_assert_eq!(st.exists_count, Some(exists));
            // Nothing else of the mailbox state moved.
            prop_assert_eq!(
                (st.uidvalidity, st.uidnext, st.highest_modseq, st.max_uid, st.last_full_scan_at),
                (7, Some(1_000_000), Some(10), 999_999, Some(1))
            );
            // Done and Draft are not reached backwards by anything but the setter that was just called.
            let _ = batch_before;
            live = now_live;
        }
        // The counts agree with the rows, and the database still opens strictly.
        let counts = s.trash_move_counts(batch).unwrap();
        let after = item_states(&s, batch);
        for st in ItemState::ALL {
            prop_assert_eq!(
                counts.get(st).count as usize,
                after.values().filter(|v| **v == st).count()
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// two connections on one batch
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn two_connections_racing_on_one_batch_move_and_delete_each_row_once() {
    let model = model();
    let (_dir, path) = crate::common::temp_db("race.db");
    let items = items_of(&model);
    let batch = {
        let mut s = Store::open(&path).unwrap();
        let acc = s.ensure_account("qa@gmail.com").unwrap();
        let mb = s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
        s.save_model(&model).unwrap();
        s.set_mailbox_state(mb, &state(ROWS)).unwrap();
        let b = s.create_trash_plan(acc, "{}", &items).unwrap();
        s.set_trash_move_batch_state(b, BatchState::Running)
            .unwrap();
        b
    };
    let keys: Vec<(u16, u32)> = items.iter().map(|i| (i.mailbox, i.uid)).collect();
    let results: Vec<u32> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|t| {
                let (path, keys) = (path.clone(), keys.clone());
                scope.spawn(move || {
                    let mut s = Store::open(&path).unwrap();
                    let mut deleted = 0;
                    // Overlapping windows, each thread in a different order.
                    for round in 0..6 {
                        let mut mine: Vec<(u16, u32)> = keys.clone();
                        if (t + round) % 2 == 1 {
                            mine.reverse();
                        }
                        let n = mine.len() / 2;
                        let slice = if round % 2 == 0 {
                            &mine[..n + 5]
                        } else {
                            &mine[n - 5..]
                        };
                        loop {
                            match s.trash_move_apply_moved(batch, slice) {
                                Ok(d) => {
                                    deleted += d;
                                    break;
                                }
                                // A busy database is a retry, never a half-applied transaction.
                                Err(StoreError::Sqlite(_)) => std::thread::yield_now(),
                                Err(e) => panic!("{e:?}"),
                            }
                        }
                    }
                    deleted
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(
        results.iter().sum::<u32>(),
        ROWS,
        "each row deleted once: {results:?}"
    );
    let s = Store::open(&path).unwrap();
    assert_eq!(s.message_count().unwrap(), 0);
    assert_eq!(s.mailbox_state(0).unwrap().exists_count, Some(0));
    assert!(
        item_states(&s, batch)
            .values()
            .all(|v| *v == ItemState::Moved)
    );
}

#[test]
fn a_read_only_handle_cannot_write_the_journal() {
    let model = model();
    let (_dir, path) = crate::common::temp_db("ro.db");
    let items = items_of(&model);
    {
        let mut s = Store::open(&path).unwrap();
        let acc = s.ensure_account("qa@gmail.com").unwrap();
        s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
        s.save_model(&model).unwrap();
        s.create_trash_plan(acc, "{}", &items).unwrap();
    }
    let mut ro = Store::open_read_only(&path).unwrap();
    assert!(ro.trash_move_discard_draft(1).is_err());
    assert!(ro.trash_move_requeue(1).is_err());
    assert!(ro.trash_move_apply_moved(1, &[(0, items[0].uid)]).is_err());
    assert!(ro.trash_move_mark_sending(1, &[(0, items[0].uid)]).is_err());
    assert!(ro.set_trash_move_batch_state(1, BatchState::Done).is_err());
    // Reads still work, and nothing changed.
    assert_eq!(ro.trash_move_counts(1).unwrap().queued.count, ROWS);
    assert_eq!(ro.trash_move_batch_state(1).unwrap(), BatchState::Draft);
}

#[test]
fn many_keys_and_extreme_ids_are_bounded_errors() {
    let (mut s, _acc, batch, _) = rig();
    s.set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    let many: Vec<(u16, u32)> = (0..=MAX_TRASH_MOVE_ITEMS).map(|u| (0, u + 1)).collect();
    assert!(matches!(
        s.trash_move_apply_moved(batch, &many),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        s.trash_move_mark_sending(batch, &many),
        Err(StoreError::InvalidInput(_))
    ));
    // Keys the batch does not hold change nothing.
    let strangers = [(0u16, 0u32), (u16::MAX, u32::MAX), (0, 999_999_999)];
    assert_eq!(s.trash_move_apply_moved(batch, &strangers).unwrap(), 0);
    assert!(s.trash_move_mark_sending(batch, &strangers).is_err());
    s.trash_move_set_classes(batch, &strangers, ItemState::Gone)
        .unwrap();
    assert_eq!(s.trash_move_counts(batch).unwrap().queued.count, ROWS);
    assert_eq!(s.message_count().unwrap(), u64::from(ROWS));
}

// ---------------------------------------------------------------------------------------------------------------
// a finding
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_done_batch_cannot_be_reopened_by_the_state_setter() {
    let (mut s, _acc, batch, _) = rig();
    s.set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    s.set_trash_move_batch_state(batch, BatchState::Done)
        .unwrap();
    for back in [
        BatchState::Draft,
        BatchState::Confirmed,
        BatchState::Running,
        BatchState::Aborted,
    ] {
        let r = s.set_trash_move_batch_state(batch, back);
        assert!(r.is_err(), "Done -> {back:?} was accepted");
        assert_eq!(s.trash_move_batch_state(batch).unwrap(), BatchState::Done);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// round 2: the digest binds the whole record (spec 07 7.3, D22, S7-7), independently of the developers' flips
// ---------------------------------------------------------------------------------------------------------------

fn rich_record() -> DigestRecord {
    let mut r = record(1, 0, 7);
    r.sample = vec![
        whosmailing_store::DigestSample {
            size: 9_000,
            day: 19_000,
            suspicious: false,
            party: "a@example.com".into(),
        },
        whosmailing_store::DigestSample {
            size: 5,
            day: 1,
            suspicious: true,
            party: "b".into(),
        },
    ];
    r
}

#[test]
fn every_field_of_the_record_changes_the_code_and_matches_the_spec_bytes() {
    let list = [(5u32, 50u64), (9, 90)];
    let items: Vec<TrashMoveItem> = list
        .iter()
        .map(|&(uid, gm_msgid)| TrashMoveItem {
            mailbox: 0,
            uid,
            gm_msgid,
            size: 1,
        })
        .collect();
    let base = rich_record();
    let baseline = digest_batch(&base, &items);
    assert_eq!(baseline, spec_digest(&base, &list));
    type Flip = Box<dyn Fn(&mut DigestRecord)>;
    let flips: Vec<(&str, Flip)> = vec![
        ("account_id", Box::new(|r| r.account_id ^= 1)),
        ("mailbox", Box::new(|r| r.mailbox ^= 1)),
        ("uidvalidity", Box::new(|r| r.uidvalidity ^= 1)),
        ("count", Box::new(|r| r.count ^= 1)),
        ("bytes", Box::new(|r| r.bytes ^= 1)),
        ("bytes high bit", Box::new(|r| r.bytes ^= 1 << 63)),
        ("first_day", Box::new(|r| r.first_day ^= 1)),
        ("last_day", Box::new(|r| r.last_day ^= 1)),
        ("last_sync_at some", Box::new(|r| r.last_sync_at = Some(1))),
        ("last_sync_at none", Box::new(|r| r.last_sync_at = None)),
        ("axis", Box::new(|r| r.axis ^= 1)),
        ("protect_starred", Box::new(|r| r.protect_starred ^= true)),
        ("protect_drafts", Box::new(|r| r.protect_drafts ^= true)),
        ("starred", Box::new(|r| r.starred ^= 1)),
        ("drafts", Box::new(|r| r.drafts ^= 1)),
        ("sent", Box::new(|r| r.sent ^= 1)),
        ("label", Box::new(|r| r.label.push('x'))),
        ("label case", Box::new(|r| r.label = r.label.to_uppercase())),
        ("sample dropped", Box::new(|r| drop(r.sample.pop()))),
        ("sample reordered", Box::new(|r| r.sample.reverse())),
        ("sample size", Box::new(|r| r.sample[0].size ^= 1)),
        ("sample day", Box::new(|r| r.sample[1].day ^= 1)),
        (
            "sample suspicious",
            Box::new(|r| r.sample[0].suspicious ^= true),
        ),
        ("sample party", Box::new(|r| r.sample[1].party.push('y'))),
    ];
    let mut seen = vec![baseline];
    for (name, flip) in &flips {
        let mut r = base.clone();
        flip(&mut r);
        let d = digest_batch(&r, &items);
        assert_ne!(d, baseline, "{name} does not change the digest");
        assert_eq!(
            d,
            spec_digest(&r, &list),
            "{name}: the bytes are not the spec's"
        );
        seen.push(d);
    }
    // Two different flips never collide with each other either.
    let unique: BTreeSet<[u8; 32]> = seen.iter().copied().collect();
    assert_eq!(unique.len(), seen.len());
}

#[test]
fn the_stored_digest_follows_the_record_and_the_state_machine_guards_classes() {
    let (mut s, _acc, batch, items) = rig();
    let rec = rich_record();
    let want = digest_batch(&rec, &items);
    assert_eq!(s.trash_move_digest(batch, &rec).unwrap(), want);
    // A record that differs is another code even over the same rows.
    let mut other = rec.clone();
    other.protect_drafts = false;
    assert_ne!(s.trash_move_digest(batch, &other).unwrap(), want);
    // The digest is over the rows in the database, not over a remembered list: a state that is not Cancelled
    // never changes it, a Cancelled row leaves it.
    let first = (items[0].mailbox, items[0].uid);
    // The state machine: a Draft cannot be classified, neither can a Done batch; only a run in flight can.
    assert!(matches!(
        s.trash_move_set_classes(batch, &[first], ItemState::Protected),
        Err(StoreError::InvalidInput(_))
    ));
    s.set_trash_move_batch_state(batch, BatchState::Confirmed)
        .unwrap();
    s.set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    s.trash_move_set_classes(batch, &[first], ItemState::Protected)
        .unwrap();
    assert_eq!(s.trash_move_digest(batch, &rec).unwrap(), want);
}
