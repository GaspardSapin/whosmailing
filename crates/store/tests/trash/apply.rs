//! `trash_move_apply_moved` (spec 07 invariant I40, section 7.4): one transaction that records items as `Moved`,
//! deletes their `messages` and `attachments` rows and lowers `exists_count`, and touches nothing else. The
//! byte-level diff compares every table of the database before and after.

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{Connection, types::Value};
use whosmailing_model::{AttachKind, AttachSummary, DemoConfig, Model, generate};
use whosmailing_store::{BatchState, ItemState, MailboxState, Store, StoreError, TrashMoveItem};

const ROWS: u32 = 300;
const EXISTS: u32 = 1_000;

/// A demo model with some attachment rows, saved in a file database with a complete mailbox state.
fn saved() -> (tempfile::TempDir, std::path::PathBuf, Store, Model, u32) {
    let mut model = generate(&DemoConfig {
        count: ROWS,
        seed: 11,
        ..DemoConfig::default()
    });
    for row in (0..ROWS).step_by(3) {
        let mut s = AttachSummary::default();
        s.add(AttachKind::Pdf, 100 + row);
        model.try_set_attachments(row, s).unwrap();
    }
    let (dir, path) = crate::common::temp_db("apply.db");
    let mut store = Store::open(&path).unwrap();
    let acc = store.ensure_account("qa@gmail.com").unwrap();
    let mb = store.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
    assert_eq!(mb, 0);
    store.save_model(&model).unwrap();
    store
        .set_mailbox_state(
            mb,
            &MailboxState {
                uidvalidity: 7,
                uidnext: Some(100_000),
                highest_modseq: Some(5_000),
                max_uid: 99_999,
                exists_count: Some(EXISTS),
                last_full_scan_at: Some(1_000),
                last_sync_at: Some(2_000),
                special_use: Some("all".to_owned()),
            },
        )
        .unwrap();
    store.plan_chunks(mb, 7, &[(1, 50), (51, 99_999)]).unwrap();
    (dir, path, store, model, acc)
}

/// The plan items of every row of the model, ascending by UID.
fn all_items(model: &Model) -> Vec<TrashMoveItem> {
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

type Dump = Vec<(String, Vec<Vec<Value>>)>;

/// Every row of every table, by name: the byte-level picture of the database content.
fn dump(path: &Path) -> Dump {
    let conn = Connection::open(path).unwrap();
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    names
        .into_iter()
        .map(|name| {
            let cols = conn
                .prepare(&format!("SELECT * FROM \"{name}\""))
                .unwrap()
                .column_count();
            let order: Vec<String> = (1..=cols).map(|i| i.to_string()).collect();
            let mut st = conn
                .prepare(&format!(
                    "SELECT * FROM \"{name}\" ORDER BY {}",
                    order.join(", ")
                ))
                .unwrap();
            let rows: Vec<Vec<Value>> = st
                .query_map([], |r| (0..cols).map(|i| r.get::<_, Value>(i)).collect())
                .unwrap()
                .map(Result::unwrap)
                .collect();
            (name, rows)
        })
        .collect()
}

fn table<'a>(d: &'a Dump, name: &str) -> &'a Vec<Vec<Value>> {
    &d.iter().find(|(n, _)| n == name).unwrap().1
}

fn key_of(row: &[Value]) -> (i64, i64) {
    match (&row[0], &row[1]) {
        (Value::Integer(a), Value::Integer(b)) => (*a, *b),
        other => panic!("not a key: {other:?}"),
    }
}

#[test]
fn only_the_four_allowed_things_change() {
    let (_dir, path, mut store, model, acc) = saved();
    let planned = all_items(&model);
    let batch = store.create_trash_plan(acc, "{}", &planned).unwrap();
    store
        .set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    store.checkpoint().unwrap();
    let before = dump(&path);

    let moved: Vec<(u16, u32)> = planned
        .iter()
        .step_by(4)
        .map(|i| (i.mailbox, i.uid))
        .collect();
    let moved_set: BTreeSet<(i64, i64)> = moved
        .iter()
        .map(|&(m, u)| (i64::from(m), i64::from(u)))
        .collect();
    store.trash_move_mark_sending(batch, &moved).unwrap();
    let deleted = store.trash_move_apply_moved(batch, &moved).unwrap();
    assert_eq!(deleted as usize, moved.len());
    store.checkpoint().unwrap();
    let after = dump(&path);

    // Tables that must be byte-identical.
    for t in [
        "meta",
        "accounts",
        "names",
        "hosts",
        "domains",
        "labels",
        "addresses",
        "label_sets",
        "scan_chunks",
        "imap_usage",
        "purgatory_batches",
    ] {
        assert_eq!(table(&before, t), table(&after, t), "table {t} changed");
    }
    // messages and attachments lose exactly the moved keys.
    for t in ["messages", "attachments"] {
        let expected: Vec<Vec<Value>> = table(&before, t)
            .iter()
            .filter(|r| !moved_set.contains(&key_of(r)))
            .cloned()
            .collect();
        assert_eq!(&expected, table(&after, t), "table {t}");
    }
    assert!(
        table(&before, "attachments").len() > table(&after, "attachments").len(),
        "the demo moved at least one row with attachments"
    );
    // mailboxes: only exists_count (column 8) changed, by the rows deleted.
    let (mb_before, mb_after) = (
        &table(&before, "mailboxes")[0],
        &table(&after, "mailboxes")[0],
    );
    for (i, (b, a)) in mb_before.iter().zip(mb_after).enumerate() {
        if i == 8 {
            assert_eq!(*b, Value::Integer(i64::from(EXISTS)));
            assert_eq!(*a, Value::Integer(i64::from(EXISTS) - moved.len() as i64));
        } else {
            assert_eq!(b, a, "mailboxes column {i}");
        }
    }
    // purgatory_items: the moved keys are state 1 with moved_at, the rest is identical.
    for (b, a) in table(&before, "purgatory_items")
        .iter()
        .zip(table(&after, "purgatory_items"))
    {
        let key = (
            match &b[1] {
                Value::Integer(m) => *m,
                _ => unreachable!(),
            },
            match &b[2] {
                Value::Integer(u) => *u,
                _ => unreachable!(),
            },
        );
        if moved_set.contains(&key) {
            assert_eq!(a[5], Value::Integer(1), "state");
            assert!(matches!(a[6], Value::Integer(t) if t > 0), "moved_at");
            assert_eq!(a[..5], b[..5]);
        } else {
            assert_eq!(a, b);
        }
    }
}

#[test]
fn a_replay_and_non_movable_items_change_nothing() {
    let (_dir, path, mut store, model, acc) = saved();
    let planned = all_items(&model);
    let batch = store.create_trash_plan(acc, "{}", &planned).unwrap();
    store
        .set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    let (a, b, c) = (
        (planned[0].mailbox, planned[0].uid),
        (planned[1].mailbox, planned[1].uid),
        (planned[2].mailbox, planned[2].uid),
    );
    store
        .trash_move_set_classes(batch, &[a], ItemState::Gone)
        .unwrap();
    store
        .trash_move_set_classes(batch, &[b], ItemState::Protected)
        .unwrap();
    store.trash_move_mark_sending(batch, &[c]).unwrap();
    assert_eq!(store.trash_move_apply_moved(batch, &[a, b, c]).unwrap(), 1);
    store.checkpoint().unwrap();
    let after_first = dump(&path);
    // Gone and Protected keep their local rows (spec 07 D13); the replay moves and deletes nothing.
    assert_eq!(store.trash_move_apply_moved(batch, &[a, b, c]).unwrap(), 0);
    store.checkpoint().unwrap();
    assert_eq!(dump(&path), after_first);
    let conn = Connection::open(&path).unwrap();
    let rows: i64 = conn
        .query_row(
            "SELECT count(*) FROM messages WHERE (mailbox_id = ?1 AND uid = ?2) OR (mailbox_id = ?3 AND uid = ?4)",
            (a.0, a.1, b.0, b.1),
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 2);
}

#[test]
fn a_moved_item_without_a_local_row_is_recorded_and_lowers_nothing() {
    let (_dir, _path, mut store, model, acc) = saved();
    let mut planned = all_items(&model);
    let last_uid = planned.last().unwrap().uid;
    planned.push(TrashMoveItem {
        mailbox: 0,
        uid: last_uid + 1,
        gm_msgid: 9,
        size: 5,
    });
    let batch = store.create_trash_plan(acc, "{}", &planned).unwrap();
    store
        .set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    // No `messages` row has this UID: the item still becomes Moved; nothing is deleted or lowered.
    let ghost = (0u16, last_uid + 1);
    assert_eq!(store.trash_move_apply_moved(batch, &[ghost]).unwrap(), 0);
    assert_eq!(store.mailbox_state(0).unwrap().exists_count, Some(EXISTS));
    let items = store.trash_move_items(batch).unwrap();
    assert_eq!(items.last().unwrap().1, ItemState::Moved);
}

#[test]
fn exists_count_never_goes_below_zero_and_null_stays_null() {
    let (_dir, _path, mut store, model, acc) = saved();
    let mut st = store.mailbox_state(0).unwrap();
    st.exists_count = Some(2);
    store.set_mailbox_state(0, &st).unwrap();
    let planned = all_items(&model);
    let batch = store.create_trash_plan(acc, "{}", &planned).unwrap();
    store
        .set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    let keys: Vec<(u16, u32)> = planned
        .iter()
        .take(10)
        .map(|i| (i.mailbox, i.uid))
        .collect();
    assert_eq!(store.trash_move_apply_moved(batch, &keys).unwrap(), 10);
    assert_eq!(store.mailbox_state(0).unwrap().exists_count, Some(0));

    st.exists_count = None;
    store.set_mailbox_state(0, &st).unwrap();
    let keys2: Vec<(u16, u32)> = planned
        .iter()
        .skip(10)
        .take(5)
        .map(|i| (i.mailbox, i.uid))
        .collect();
    assert_eq!(store.trash_move_apply_moved(batch, &keys2).unwrap(), 5);
    assert_eq!(store.mailbox_state(0).unwrap().exists_count, None);
}

#[test]
fn rows_of_other_mailboxes_and_batches_are_not_touched() {
    let (_dir, path, mut store, model, acc) = saved();
    let planned = all_items(&model);
    let (first, rest) = planned.split_at(10);
    let b1 = store.create_trash_plan(acc, "{}", first).unwrap();
    store
        .set_trash_move_batch_state(b1, BatchState::Running)
        .unwrap();
    // A second plan supersedes b1 only while it is a Draft; Running stays.
    let b2 = store.create_trash_plan(acc, "{}", rest).unwrap();
    store
        .set_trash_move_batch_state(b2, BatchState::Running)
        .unwrap();
    // Asking b1 to move a key that belongs to b2 changes nothing.
    let foreign = (rest[0].mailbox, rest[0].uid);
    store.checkpoint().unwrap();
    let before = dump(&path);
    assert_eq!(store.trash_move_apply_moved(b1, &[foreign]).unwrap(), 0);
    store.checkpoint().unwrap();
    assert_eq!(dump(&path), before);
}

#[test]
fn draft_and_unknown_batches_refuse_a_move() {
    let (_dir, _path, mut store, model, acc) = saved();
    let planned = all_items(&model);
    let batch = store.create_trash_plan(acc, "{}", &planned).unwrap();
    let key = (planned[0].mailbox, planned[0].uid);
    assert!(matches!(
        store.trash_move_apply_moved(batch, &[key]),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.trash_move_apply_moved(999, &[key]),
        Err(StoreError::NotFound(_))
    ));
    assert_eq!(
        store.mailbox_state(0).unwrap().exists_count,
        Some(EXISTS),
        "nothing was lowered"
    );
}

#[test]
fn the_database_still_opens_and_loads_after_a_removal() {
    let (_dir, path, mut store, model, acc) = saved();
    let planned = all_items(&model);
    let batch = store.create_trash_plan(acc, "{}", &planned).unwrap();
    store
        .set_trash_move_batch_state(batch, BatchState::Running)
        .unwrap();
    let keys: Vec<(u16, u32)> = planned
        .iter()
        .step_by(2)
        .map(|i| (i.mailbox, i.uid))
        .collect();
    store.trash_move_apply_moved(batch, &keys).unwrap();
    drop(store);
    // The schema comparison of `Store::open` is on DDL: states 4 to 6 and the removal changed none.
    let store = Store::open(&path).unwrap();
    let loaded = store.load_model().unwrap();
    assert_eq!(loaded.len() as usize, planned.len() - keys.len());
}
