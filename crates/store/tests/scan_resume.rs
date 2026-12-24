//! Scan resume state (spec 04 section 7): `list_mailboxes`, `chunk_summary`, `mark_chunk_failed`,
//! `requeue_failed_chunks`, the crash and `uidvalidity` paths, and the order independence of plan then persist.
//!
//! Hostile files are made by writing out-of-range integers with a second SQLite connection: the schema
//! stays valid (so `Store::open` accepts the file) and only the values are wrong.

mod common;

use std::path::Path;

use proptest::prelude::*;
use rusqlite::Connection;
use whosmailing_model::{DemoConfig, Model, generate};
use whosmailing_store::{ChunkSummary, MailboxState, Store, StoreError};

const UIDVALIDITY: u32 = 7;
const ALL_MAIL: &str = "[Gmail]/All Mail";

fn demo(count: u32, seed: u64) -> Model {
    generate(&DemoConfig {
        count,
        seed,
        ..DemoConfig::default()
    })
}

/// A store with one account, mailbox 0 and the given chunks planned.
fn planned(path: &Path, chunks: &[(u32, u32)]) -> Store {
    let mut s = Store::open(path).unwrap();
    let acc = s.ensure_account("scan@gmail.com").unwrap();
    let mb = s.ensure_mailbox(acc, ALL_MAIL, UIDVALIDITY).unwrap();
    assert_eq!(mb, 0);
    s.plan_chunks(mb, UIDVALIDITY, chunks).unwrap();
    s
}

fn sql(path: &Path, statement: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(statement).unwrap();
}

#[test]
fn list_mailboxes_is_empty_on_a_fresh_database() {
    let s = Store::open_in_memory().unwrap();
    assert!(s.list_mailboxes().unwrap().is_empty());
}

#[test]
fn list_mailboxes_returns_identity_and_state_in_id_order() {
    let mut s = Store::open_in_memory().unwrap();
    let a = s.ensure_account("a@gmail.com").unwrap();
    let b = s.ensure_account("b@gmail.com").unwrap();
    let m0 = s.ensure_mailbox(a, ALL_MAIL, 11).unwrap();
    let m1 = s.ensure_mailbox(b, ALL_MAIL, 12).unwrap();
    let st = MailboxState {
        uidvalidity: 11,
        uidnext: Some(500),
        highest_modseq: Some(u64::MAX - 3),
        max_uid: 499,
        exists_count: Some(480),
        last_full_scan_at: Some(1_790_000_000),
        last_sync_at: None,
        special_use: Some("all".into()),
    };
    s.set_mailbox_state(m0, &st).unwrap();
    let rows = s.list_mailboxes().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].id, rows[0].account_id), (m0, a));
    assert_eq!(rows[0].name, ALL_MAIL);
    assert_eq!(rows[0].state, st);
    assert_eq!((rows[1].id, rows[1].account_id), (m1, b));
    assert_eq!(rows[1].state.uidvalidity, 12);
    assert_eq!(rows[1].state.uidnext, None);
    // Same values as the single-mailbox read.
    assert_eq!(rows[0].state, s.mailbox_state(m0).unwrap());
}

#[test]
fn list_mailboxes_refuses_out_of_range_values_as_corrupt() {
    for (label, statement) in [
        (
            "negative uidvalidity",
            "UPDATE mailboxes SET uidvalidity = -1",
        ),
        (
            "uidnext above u32",
            "UPDATE mailboxes SET uidnext = 5000000000",
        ),
        ("negative max_uid", "UPDATE mailboxes SET max_uid = -5"),
        (
            "account id above u32",
            "PRAGMA foreign_keys = OFF; UPDATE mailboxes SET account_id = 5000000000",
        ),
    ] {
        let (_dir, path) = common::temp_db("hostile_mailboxes.db");
        drop(planned(&path, &[(1, 10)]));
        sql(&path, statement);
        let s = Store::open(&path).unwrap();
        assert!(
            matches!(s.list_mailboxes(), Err(StoreError::Corrupt(_))),
            "{label}"
        );
    }
}

#[test]
fn chunk_summary_of_a_mailbox_without_chunks_is_zero() {
    let mut s = Store::open_in_memory().unwrap();
    let a = s.ensure_account("a@gmail.com").unwrap();
    let mb = s.ensure_mailbox(a, ALL_MAIL, 1).unwrap();
    assert_eq!(s.chunk_summary(mb).unwrap(), ChunkSummary::default());
    assert_eq!(s.chunk_summary(mb).unwrap().max_uid_hi, None);
}

#[test]
fn chunk_summary_counts_every_state_and_sums_done_chunks() {
    let model = demo(3_000, 5);
    let (_dir, path) = common::temp_db("summary.db");
    let mut s = planned(
        &path,
        &[(1, 1000), (1001, 2000), (2001, 3000), (3001, 4000)],
    );
    s.persist_chunk(&model, 0..1000, 0, 1, 111).unwrap();
    s.persist_chunk(&model, 1000..2000, 0, 1001, 222).unwrap();
    s.mark_chunk_failed(0, 2001).unwrap();
    let sum = s.chunk_summary(0).unwrap();
    assert_eq!(
        sum,
        ChunkSummary {
            pending: 1,
            done: 2,
            failed: 1,
            rows_done: 2_000,
            bytes_done: 333,
            max_uid_hi: Some(4000),
        }
    );
    assert!(matches!(s.chunk_summary(9), Err(StoreError::NotFound(_))));
}

#[test]
fn chunk_summary_ignores_the_chunks_of_other_mailboxes() {
    let mut s = planned(&common::temp_db("two.db").1, &[(1, 10)]);
    let acc = s.ensure_account("scan@gmail.com").unwrap();
    let other = s.ensure_mailbox(acc, "Other", 3).unwrap();
    s.plan_chunks(other, 3, &[(1, 50), (51, 99)]).unwrap();
    assert_eq!(s.chunk_summary(0).unwrap().pending, 1);
    assert_eq!(s.chunk_summary(other).unwrap().pending, 2);
    assert_eq!(s.chunk_summary(other).unwrap().max_uid_hi, Some(99));
}

#[test]
fn chunk_summary_refuses_out_of_range_values_as_corrupt() {
    for (label, statement) in [
        ("unknown state", "UPDATE scan_chunks SET state = 9"),
        ("negative state", "UPDATE scan_chunks SET state = -1"),
        ("negative fetched", "UPDATE scan_chunks SET fetched = -1"),
        ("negative bytes", "UPDATE scan_chunks SET bytes = -1"),
        (
            "uid_hi above u32",
            "UPDATE scan_chunks SET uid_hi = 5000000000",
        ),
        (
            "uid_lo above u32",
            "UPDATE scan_chunks SET uid_lo = 5000000000 WHERE uid_lo = 1",
        ),
    ] {
        let (_dir, path) = common::temp_db("hostile_chunks.db");
        drop(planned(&path, &[(1, 10), (11, 20)]));
        sql(&path, statement);
        let s = Store::open(&path).unwrap();
        assert!(
            matches!(s.chunk_summary(0), Err(StoreError::Corrupt(_))),
            "{label}"
        );
    }
}

/// S4-1 (security round 17): a stored window that is reversed, starts at UID 0 or spans more than 100,000 UIDs is
/// damage. It must never reach the planner (`pending_chunks`, `max_uid_hi` of `chunk_summary`) as a number.
#[test]
fn forged_windows_are_corrupt_for_the_planner_reads() {
    let wide = format!(
        "UPDATE scan_chunks SET uid_hi = {} WHERE uid_lo = 1",
        u32::MAX
    );
    for (label, statement) in [
        (
            "reversed",
            "UPDATE scan_chunks SET uid_lo = 50, uid_hi = 10 WHERE uid_lo = 1",
        ),
        (
            "starts at 0",
            "UPDATE scan_chunks SET uid_lo = 0 WHERE uid_lo = 1",
        ),
        (
            "0 to u32::MAX",
            "UPDATE scan_chunks SET uid_lo = 0, uid_hi = 4294967295 WHERE uid_lo = 1",
        ),
        ("1 to u32::MAX", wide.as_str()),
        (
            "100,001 wide",
            "UPDATE scan_chunks SET uid_hi = 100001 WHERE uid_lo = 1",
        ),
    ] {
        let (_dir, path) = common::temp_db("forged_window.db");
        drop(planned(&path, &[(1, 10), (11, 20)]));
        sql(&path, statement);
        let s = Store::open(&path).unwrap();
        assert!(
            matches!(s.pending_chunks(0), Err(StoreError::Corrupt(_))),
            "pending: {label}"
        );
        assert!(
            matches!(s.chunk_summary(0), Err(StoreError::Corrupt(_))),
            "summary: {label}"
        );
    }
    // The widest honest window (100,000 UIDs) is still accepted.
    let (_dir, path) = common::temp_db("wide_window.db");
    drop(planned(&path, &[(1, 100_000)]));
    let s = Store::open(&path).unwrap();
    assert_eq!(s.pending_chunks(0).unwrap(), vec![(1, 100_000)]);
    assert_eq!(s.chunk_summary(0).unwrap().max_uid_hi, Some(100_000));
}

#[test]
fn chunk_summary_refuses_a_counter_that_overflows() {
    let (_dir, path) = common::temp_db("overflow.db");
    drop(planned(&path, &[(1, 10), (11, 20), (21, 30)]));
    sql(
        &path,
        &format!("UPDATE scan_chunks SET state = 1, fetched = {}", i64::MAX),
    );
    let s = Store::open(&path).unwrap();
    assert!(matches!(s.chunk_summary(0), Err(StoreError::Corrupt(_))));
}

#[test]
fn mark_chunk_failed_moves_pending_to_failed_and_hides_it_from_pending_chunks() {
    let (_dir, path) = common::temp_db("fail.db");
    let mut s = planned(&path, &[(1, 10), (11, 20), (21, 30)]);
    s.mark_chunk_failed(0, 11).unwrap();
    assert_eq!(s.pending_chunks(0).unwrap(), vec![(1, 10), (21, 30)]);
    let sum = s.chunk_summary(0).unwrap();
    assert_eq!((sum.pending, sum.failed, sum.done), (2, 1, 0));
    // Idempotent.
    s.mark_chunk_failed(0, 11).unwrap();
    assert_eq!(s.chunk_summary(0).unwrap().failed, 1);
    // The state survives a reopen.
    drop(s);
    let s = Store::open(&path).unwrap();
    assert_eq!(s.chunk_summary(0).unwrap().failed, 1);
}

#[test]
fn mark_chunk_failed_refuses_unknown_and_done_chunks() {
    let model = demo(100, 2);
    let mut s = planned(&common::temp_db("fail2.db").1, &[(1, 100)]);
    assert!(matches!(
        s.mark_chunk_failed(0, 5),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        s.mark_chunk_failed(4, 1),
        Err(StoreError::NotFound(_))
    ));
    s.persist_chunk(&model, 0..100, 0, 1, 10).unwrap();
    assert!(matches!(
        s.mark_chunk_failed(0, 1),
        Err(StoreError::InvalidInput(_))
    ));
    // The done chunk is untouched.
    assert_eq!(s.chunk_summary(0).unwrap().done, 1);
    assert_eq!(s.message_count().unwrap(), 100);
}

#[test]
fn requeue_failed_chunks_puts_them_back_to_pending() {
    let mut s = planned(
        &common::temp_db("requeue.db").1,
        &[(1, 10), (11, 20), (21, 30)],
    );
    assert_eq!(s.requeue_failed_chunks(0).unwrap(), 0);
    s.mark_chunk_failed(0, 1).unwrap();
    s.mark_chunk_failed(0, 21).unwrap();
    assert_eq!(s.requeue_failed_chunks(0).unwrap(), 2);
    assert_eq!(
        s.pending_chunks(0).unwrap(),
        vec![(1, 10), (11, 20), (21, 30)]
    );
    assert_eq!(s.chunk_summary(0).unwrap().failed, 0);
    assert!(matches!(
        s.requeue_failed_chunks(3),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn requeue_leaves_done_chunks_done() {
    let model = demo(100, 3);
    let mut s = planned(&common::temp_db("requeue2.db").1, &[(1, 50), (51, 100)]);
    s.persist_chunk(&model, 0..50, 0, 1, 10).unwrap();
    s.mark_chunk_failed(0, 51).unwrap();
    assert_eq!(s.requeue_failed_chunks(0).unwrap(), 1);
    let sum = s.chunk_summary(0).unwrap();
    assert_eq!((sum.done, sum.pending, sum.failed), (1, 1, 0));
}

#[test]
fn a_failed_chunk_can_still_be_persisted_after_a_requeue_or_directly() {
    let model = demo(100, 4);
    let mut s = planned(&common::temp_db("refetch.db").1, &[(1, 100)]);
    s.mark_chunk_failed(0, 1).unwrap();
    s.requeue_failed_chunks(0).unwrap();
    s.persist_chunk(&model, 0..100, 0, 1, 10).unwrap();
    let sum = s.chunk_summary(0).unwrap();
    assert_eq!((sum.done, sum.rows_done), (1, 100));
}

#[test]
fn a_crash_before_commit_leaves_the_chunk_pending_and_the_summary_unchanged() {
    // The store's own unit test injects the failure before COMMIT; here the black-box view: a rolled-back
    // persist (chunk never planned) changes neither the rows nor the summary.
    let model = demo(200, 6);
    let mut s = planned(&common::temp_db("crash.db").1, &[(1, 100), (101, 200)]);
    s.persist_chunk(&model, 0..100, 0, 1, 5).unwrap();
    let before = s.chunk_summary(0).unwrap();
    assert!(s.persist_chunk(&model, 100..200, 0, 555, 5).is_err());
    assert_eq!(s.chunk_summary(0).unwrap(), before);
    assert_eq!(s.message_count().unwrap(), 100);
    s.persist_chunk(&model, 100..200, 0, 101, 5).unwrap();
    assert_eq!(s.chunk_summary(0).unwrap().rows_done, 200);
}

#[test]
fn a_uidvalidity_change_then_reset_mailbox_empties_the_summary() {
    let model = demo(100, 8);
    let mut s = planned(&common::temp_db("uv.db").1, &[(1, 50), (51, 100)]);
    s.persist_chunk(&model, 0..50, 0, 1, 9).unwrap();
    s.mark_chunk_failed(0, 51).unwrap();
    // A new UIDVALIDITY is refused until the mailbox is reset.
    assert!(s.plan_chunks(0, UIDVALIDITY + 1, &[(1, 10)]).is_err());
    s.reset_mailbox(0).unwrap();
    assert_eq!(s.chunk_summary(0).unwrap(), ChunkSummary::default());
    assert_eq!(s.message_count().unwrap(), 0);
    let st = s.mailbox_state(0).unwrap();
    s.set_mailbox_state(
        0,
        &MailboxState {
            uidvalidity: UIDVALIDITY + 1,
            special_use: Some("all".into()),
            ..st
        },
    )
    .unwrap();
    s.plan_chunks(0, UIDVALIDITY + 1, &[(1, 10)]).unwrap();
    assert_eq!(s.chunk_summary(0).unwrap().pending, 1);
    assert_eq!(
        s.list_mailboxes().unwrap()[0].state.uidvalidity,
        UIDVALIDITY + 1
    );
}

/// Splits `0..rows` into `parts` row ranges and loads the chunk key `uid_lo = start + 1` of each.
fn ranges(rows: u32, parts: u32) -> Vec<(u32, u32, std::ops::Range<u32>)> {
    let step = rows.div_ceil(parts);
    (0..parts)
        .map(|i| (i * step, ((i + 1) * step).min(rows)))
        .filter(|(a, b)| a < b)
        .map(|(a, b)| (a + 1, b, a..b))
        .collect()
}

/// The plan, in the given order of persistence, then the whole database read back.
fn run_in_order(
    model: &Model,
    parts: &[(u32, u32, std::ops::Range<u32>)],
    order: &[usize],
) -> (Model, ChunkSummary) {
    let (_dir, path) = common::temp_db("order.db");
    let plan: Vec<(u32, u32)> = parts.iter().map(|(lo, hi, _)| (*lo, *hi)).collect();
    let mut s = planned(&path, &plan);
    for &i in order {
        let (lo, _, rows) = &parts[i];
        s.persist_chunk(model, rows.clone(), 0, *lo, 100 + u64::from(*lo))
            .unwrap();
    }
    let summary = s.chunk_summary(0).unwrap();
    (s.load_model().unwrap(), summary)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Planning, then persisting the chunks in any order, gives the same database as the ascending order.
    #[test]
    fn plan_then_persist_in_any_order_gives_the_same_database(
        rows in 50u32..400,
        parts in 1u32..9,
        seed in any::<u64>(),
        keys in proptest::collection::vec(any::<u32>(), 9),
    ) {
        let model = demo(rows, seed);
        let chunks = ranges(rows, parts);
        let ascending: Vec<usize> = (0..chunks.len()).collect();
        let mut shuffled = ascending.clone();
        shuffled.sort_by_key(|&i| keys[i % keys.len()]);
        let (m1, s1) = run_in_order(&model, &chunks, &ascending);
        let (m2, s2) = run_in_order(&model, &chunks, &shuffled);
        prop_assert_eq!(s1, s2);
        prop_assert_eq!(s1.done as usize, chunks.len());
        prop_assert_eq!(s1.rows_done, u64::from(rows));
        common::assert_same_data(&m1, &m2);
    }
}

/// P4 quick figure: `persist_chunk` of 5,000 rows. Run with
/// `cargo test --release -p whosmailing-store --test scan_resume p4 -- --ignored --nocapture`.
#[test]
#[ignore = "timing figure for docs/specs/04-scan.md P4, not an assertion"]
fn p4_persist_chunk_rate() {
    const CHUNK: u32 = 5_000;
    const CHUNKS: u32 = 20;
    let model = demo(CHUNK * CHUNKS, 1);
    let (_dir, path) = common::temp_db("p4.db");
    let plan: Vec<(u32, u32)> = (0..CHUNKS)
        .map(|i| (i * CHUNK + 1, (i + 1) * CHUNK))
        .collect();
    let mut s = planned(&path, &plan);
    let start = std::time::Instant::now();
    for i in 0..CHUNKS {
        s.persist_chunk(&model, i * CHUNK..(i + 1) * CHUNK, 0, i * CHUNK + 1, 1)
            .unwrap();
    }
    let secs = start.elapsed().as_secs_f64();
    println!(
        "P4: {} rows in {secs:.3} s = {:.0} rows/s",
        CHUNK * CHUNKS,
        f64::from(CHUNK * CHUNKS) / secs
    );
}
