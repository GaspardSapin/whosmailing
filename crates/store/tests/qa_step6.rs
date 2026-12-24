//! QA step 6, `whosmailing-store` (`make qa-step6`): black-box attacks on what the attachments pass leaves in the
//! database, written from `docs/specs/06-attachments.md` sections 2 (I27, I29), 9 and 17 (row `store`): the reset
//! of `--rescan`, the byte-level diff of what a pass may write, the two `meta` hints under hostile values, the row
//! counts of `attachments status`, forged `attachments` rows and the strictness of the schema after all of it.
//! Hostile files are made with a second SQLite connection: the schema stays valid and only values are wrong.

mod common;

use std::path::Path;

use rusqlite::Connection;
use whosmailing_model::{AttachKind, AttachSummary, DemoConfig, Flags, Model, generate};
use whosmailing_store::{Store, StoreError};

const BITS: u16 = Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED;

fn demo(count: u32, seed: u64) -> Model {
    generate(&DemoConfig {
        count,
        seed,
        ..DemoConfig::default()
    })
}

fn saved(model: &Model, name: &str) -> (tempfile::TempDir, std::path::PathBuf, Store) {
    let (dir, path) = common::temp_db(name);
    let mut store = Store::open(&path).unwrap();
    let account = store.ensure_account("qa@gmail.com").unwrap();
    let mailbox = store
        .ensure_mailbox(account, "[Gmail]/All Mail", 7)
        .unwrap();
    assert_eq!(mailbox, 0);
    store.save_model(model).unwrap();
    (dir, path, store)
}

type MessageRow = (i64, i64, i64, i64, i64, i64, i64, i64);

fn messages(path: &Path) -> Vec<MessageRow> {
    let conn = Connection::open(path).unwrap();
    let mut st = conn
        .prepare(
            "SELECT mailbox_id, uid, gm_msgid, size, day, flags, label_set, party_id \
             FROM messages ORDER BY mailbox_id, uid",
        )
        .unwrap();
    st.query_map([], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn table_dump(path: &Path, table: &str) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut st = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
    let n = st.column_count();
    st.query_map([], |r| {
        let mut parts = Vec::new();
        for i in 0..n {
            parts.push(format!("{:?}", r.get_ref(i).unwrap()));
        }
        Ok(parts.join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn attachments_rows(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM attachments", [], |r| r.get(0))
        .unwrap()
}

// ---------------------------------------------------------------------------------------------------------------
// reset_attachments (D15): exactly two bits and the mailbox's attachment rows, in one step
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_reset_clears_exactly_the_two_bits_and_the_attachment_rows_and_nothing_else() {
    let model = demo(2_000, 5);
    let (_dir, path, mut store) = saved(&model, "reset.db");
    store.set_meta("attachments.rev.0", "5").unwrap();
    store.set_attachments_done_at(0, 123).unwrap();
    let before = messages(&path);
    let with_bits = before.iter().filter(|r| r.5 & i64::from(BITS) != 0).count() as u64;
    assert!(
        with_bits > 100,
        "the demo must hold attachment data ({with_bits})"
    );
    let boxes = store.list_mailboxes().unwrap();
    let attach_before = attachments_rows(&path);
    assert!(attach_before > 0);
    let other_tables: Vec<Vec<String>> = [
        "accounts",
        "addresses",
        "domains",
        "labels",
        "label_sets",
        "scan_chunks",
        "imap_usage",
    ]
    .iter()
    .map(|t| table_dump(&path, t))
    .collect();

    let changed = store.reset_attachments(0).unwrap();
    assert_eq!(changed, with_bits);
    let after = messages(&path);
    assert_eq!(after.len(), before.len(), "no row added or deleted");
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(
            (b.0, b.1, b.2, b.3, b.4, b.6, b.7),
            (a.0, a.1, a.2, a.3, a.4, a.6, a.7)
        );
        assert_eq!(
            a.5,
            b.5 & !i64::from(BITS),
            "uid {}: only the two bits go",
            b.1
        );
    }
    assert_eq!(attachments_rows(&path), 0);
    assert_eq!(
        store.list_mailboxes().unwrap(),
        boxes,
        "I27: mailboxes untouched"
    );
    assert_eq!(
        store.attachments_rev(0).unwrap(),
        6,
        "the reset bumps the revision (S6-3) and nothing else of the hints"
    );
    assert_eq!(store.attachments_done_at(0).unwrap(), Some(123));
    let tables_after: Vec<Vec<String>> = [
        "accounts",
        "addresses",
        "domains",
        "labels",
        "label_sets",
        "scan_chunks",
        "imap_usage",
    ]
    .iter()
    .map(|t| table_dump(&path, t))
    .collect();
    assert_eq!(tables_after, other_tables);
    // Idempotent: a second reset changes nothing.
    assert_eq!(store.reset_attachments(0).unwrap(), 0);
    assert_eq!(messages(&path), after);
    assert_eq!(
        store.attachments_rev(0).unwrap(),
        7,
        "every committed reset bumps"
    );
    // The reloaded model has no trace and the file still opens under the strict schema check.
    let loaded = store.load_model().unwrap();
    assert!(loaded.attachment_table().is_empty());
    assert!(loaded.columns().flags().iter().all(|f| f & BITS == 0));
    drop(store);
    Store::open(&path).expect("the schema is still exactly the migrations' (no DDL)");
}

#[test]
fn a_reset_of_an_unknown_mailbox_is_not_found_and_touches_nothing() {
    let model = demo(300, 6);
    let (_dir, path, mut store) = saved(&model, "reset_unknown.db");
    let before = messages(&path);
    for id in [1_u16, 77, u16::MAX] {
        let e = store.reset_attachments(id).unwrap_err();
        assert!(matches!(e, StoreError::NotFound(_)), "{id}: {e:?}");
    }
    assert_eq!(messages(&path), before);
    assert_eq!(store.attachment_row_counts(77).unwrap().rows, 0);
}

#[test]
fn a_reset_leaves_another_mailbox_alone() {
    let model = demo(400, 7);
    let (_dir, path, mut store) = saved(&model, "reset_other.db");
    let acc = store.list_accounts().unwrap()[0].id;
    let other = store.ensure_mailbox(acc, "Other", 9).unwrap();
    assert_ne!(other, 0);
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO messages VALUES (?1, 1, 1, 1000, 100, ?2, 0, 0)",
            (other, i64::from(BITS)),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO attachments VALUES (?1, 1, 1, 10, 0, 0, 0, 0, 0, 0)",
            [other],
        )
        .unwrap();
    }
    store.reset_attachments(0).unwrap();
    let counts = store.attachment_row_counts(other).unwrap();
    assert_eq!(
        (counts.rows, counts.scanned, counts.with_attachments),
        (1, 1, 1)
    );
    assert_eq!(
        attachments_rows(&path),
        1,
        "the other mailbox keeps its attachment row"
    );
    let c0 = store.attachment_row_counts(0).unwrap();
    assert_eq!((c0.scanned, c0.with_attachments), (0, 0));
}

// ---------------------------------------------------------------------------------------------------------------
// I27: what a pass may write, byte by byte
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn applying_attachment_summaries_changes_only_the_two_bits_and_the_attachment_rows() {
    let mut model = demo(1_500, 8);
    let (_dir, path, mut store) = saved(&model, "diff.db");
    store.reset_attachments(0).unwrap();
    model.reset_attachments();
    let before = messages(&path);
    let boxes = store.list_mailboxes().unwrap();
    let chunks = table_dump(&path, "scan_chunks");
    // The writer of a pass: windows of 100 rows, each one transaction.
    let mut expected_with = 0;
    for start in (0..1_500_u32).step_by(100) {
        let rows: Vec<u32> = (start..start + 100).collect();
        for &row in &rows {
            let mut s = AttachSummary::default();
            match row % 7 {
                0 => s.add(AttachKind::Pdf, 1_000 + row),
                1 => {
                    s.add(AttachKind::Image, 10);
                    s.add(AttachKind::Other, u32::MAX);
                    s.add(AttachKind::Other, 5);
                }
                _ => {}
            }
            if !s.is_empty() {
                expected_with += 1;
            }
            model.try_set_attachments(row, s).unwrap();
        }
        store.persist_updates(&model, &rows).unwrap();
    }
    let after = messages(&path);
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(
            (b.0, b.1, b.2, b.3, b.4, b.6, b.7),
            (a.0, a.1, a.2, a.3, a.4, a.6, a.7)
        );
        assert_eq!(
            a.5 & !i64::from(BITS),
            b.5 & !i64::from(BITS),
            "uid {}: another bit moved",
            b.1
        );
        assert!(a.5 & i64::from(Flags::ATTACH_SCANNED) != 0);
    }
    assert_eq!(attachments_rows(&path), expected_with);
    assert_eq!(store.list_mailboxes().unwrap(), boxes, "I27");
    assert_eq!(table_dump(&path, "scan_chunks"), chunks, "I27");
    // A reload is the same model, saturation included.
    let loaded = store.load_model().unwrap();
    for row in 0..1_500_u32 {
        assert_eq!(loaded.attachments(row), model.attachments(row), "row {row}");
    }
    let counts = store.attachment_row_counts(0).unwrap();
    assert_eq!(counts.rows, 1_500);
    assert_eq!(counts.scanned, 1_500);
    assert_eq!(counts.with_attachments, expected_with as u64);
}

#[test]
fn a_bad_row_in_the_list_writes_nothing_of_the_window() {
    let mut model = demo(500, 9);
    let (_dir, path, mut store) = saved(&model, "atomic.db");
    store.reset_attachments(0).unwrap();
    model.reset_attachments();
    let before = messages(&path);
    let mut rows = Vec::new();
    for row in 0..50_u32 {
        let mut s = AttachSummary::default();
        s.add(AttachKind::Archive, 7);
        model.try_set_attachments(row, s).unwrap();
        rows.push(row);
    }
    rows.push(10_000_000);
    let e = store.persist_updates(&model, &rows).unwrap_err();
    assert!(matches!(e, StoreError::InvalidInput(_)), "{e:?}");
    assert_eq!(
        messages(&path),
        before,
        "flags and attachment rows are written together or not at all"
    );
    assert_eq!(attachments_rows(&path), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// The two hints under hostile values
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn hostile_hint_values_read_as_zero_or_none_never_as_an_error() {
    let mut store = Store::open_in_memory().unwrap();
    let acc = store.ensure_account("a@gmail.com").unwrap();
    let mb = store.ensure_mailbox(acc, "[Gmail]/All Mail", 1).unwrap();
    for bad in [
        "",
        " ",
        "abc",
        "-1",
        "1.5",
        "1e3",
        "0x10",
        "١٢٣",
        "18446744073709551616",
        "99999999999999999999999",
        "\u{0}",
        "5\n",
        " 5",
        "5 ",
        "NaN",
        "∞",
        "9223372036854775808",
    ] {
        store
            .set_meta(&format!("attachments.rev.{mb}"), bad)
            .unwrap();
        store
            .set_meta(&format!("attachments.done_at.{mb}"), bad)
            .unwrap();
        // A value that happens to be a valid number is read as that number (a hint, not a secret); the others
        // read as 0 or None.
        let rev = bad.parse::<u64>().unwrap_or(0);
        assert_eq!(store.attachments_rev(mb).unwrap(), rev, "rev {bad:?}");
        assert_eq!(
            store.attachments_done_at(mb).unwrap(),
            bad.parse::<i64>().ok(),
            "done_at {bad:?}"
        );
        // A bump from a hostile value starts again at 1, never panics.
        store.bump_attachments_rev(mb).unwrap();
        assert_eq!(
            store.attachments_rev(mb).unwrap(),
            rev + 1,
            "bump after {bad:?}"
        );
    }
    // Limits round trip; the counter saturates instead of wrapping.
    store
        .set_meta(&format!("attachments.rev.{mb}"), &u64::MAX.to_string())
        .unwrap();
    store.bump_attachments_rev(mb).unwrap();
    assert_eq!(store.attachments_rev(mb).unwrap(), u64::MAX);
    for at in [i64::MIN, -1, 0, 1, i64::MAX] {
        store.set_attachments_done_at(mb, at).unwrap();
        assert_eq!(store.attachments_done_at(mb).unwrap(), Some(at));
    }
    // Keys are per mailbox: mailbox 7's hints are not mailbox 0's.
    store.set_attachments_done_at(7, 99).unwrap();
    store.bump_attachments_rev(7).unwrap();
    assert_eq!(store.attachments_done_at(mb).unwrap(), Some(i64::MAX));
    assert_ne!(
        store.attachments_rev(7).unwrap(),
        store.attachments_rev(mb).unwrap()
    );
    assert_eq!(store.attachments_rev(u16::MAX).unwrap(), 0);
    store.bump_attachments_rev(u16::MAX).unwrap();
    assert_eq!(store.attachments_rev(u16::MAX).unwrap(), 1);
}

#[test]
fn the_hints_survive_a_reopen_and_a_read_only_open_sees_them() {
    let (_dir, path) = common::temp_db("hints.db");
    {
        let mut store = Store::open(&path).unwrap();
        let acc = store.ensure_account("a@gmail.com").unwrap();
        let mb = store.ensure_mailbox(acc, "[Gmail]/All Mail", 1).unwrap();
        store.bump_attachments_rev(mb).unwrap();
        store.bump_attachments_rev(mb).unwrap();
        store.set_attachments_done_at(mb, 1_700_000_000).unwrap();
    }
    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.attachments_rev(0).unwrap(), 2);
    assert_eq!(ro.attachments_done_at(0).unwrap(), Some(1_700_000_000));
    let mut ro = ro;
    assert!(
        ro.bump_attachments_rev(0).is_err(),
        "a read-only store never writes"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Row counts (attachments status)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_row_counts_equal_what_the_flags_say_for_any_pattern() {
    let model = demo(1_200, 10);
    let (_dir, path, mut store) = saved(&model, "counts.db");
    store.reset_attachments(0).unwrap();
    let mut m = store.load_model().unwrap();
    let mut scanned = 0_u64;
    let mut with = 0_u64;
    let mut rows = Vec::new();
    for row in 0..1_200_u32 {
        match row.wrapping_mul(2_654_435_761) >> 29 {
            0 | 1 => {}
            2 => {
                m.set_attachments(row, AttachSummary::default()).unwrap();
                scanned += 1;
                rows.push(row);
            }
            _ => {
                let mut s = AttachSummary::default();
                s.add(AttachKind::Image, row + 1);
                m.set_attachments(row, s).unwrap();
                scanned += 1;
                with += 1;
                rows.push(row);
            }
        }
    }
    store.persist_updates(&m, &rows).unwrap();
    let c = store.attachment_row_counts(0).unwrap();
    assert_eq!(
        (c.rows, c.scanned, c.with_attachments),
        (1_200, scanned, with)
    );
    let _ = path;
}

// ---------------------------------------------------------------------------------------------------------------
// Forged attachments rows (hostile files)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn forged_attachments_rows_are_corrupt_or_ignored_and_never_a_panic_or_a_wrong_entry() {
    let forgeries: &[(&str, &str)] = &[
        (
            "uid without a message",
            "INSERT INTO attachments VALUES (0, 4000000000, 1, 10, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "count over 255",
            "INSERT INTO attachments VALUES (0, UID, 300, 10, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "negative count",
            "INSERT INTO attachments VALUES (0, UID, -1, 10, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "bytes over u32",
            "INSERT INTO attachments VALUES (0, UID, 1, 4294967296, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "negative bytes",
            "INSERT INTO attachments VALUES (0, UID, 1, -5, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "text count",
            "INSERT INTO attachments VALUES (0, UID, 'x', 10, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "real bytes",
            "INSERT INTO attachments VALUES (0, UID, 1, 1.5, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "blob count",
            "INSERT INTO attachments VALUES (0, UID, x'00', 10, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "null-ish zero summary",
            "INSERT INTO attachments VALUES (0, UID, 0, 0, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "mailbox out of range",
            "INSERT INTO attachments VALUES (70000, 1, 1, 10, 0, 0, 0, 0, 0, 0)",
        ),
        (
            "max counts",
            "INSERT INTO attachments VALUES (0, UID, 255, 4294967295, 255, 4294967295, 255, 4294967295, 255, 4294967295)",
        ),
    ];
    for (name, statement) in forgeries {
        let mut model = demo(200, 11);
        let (_dir, path, mut store) = saved(&model, "forged.db");
        store.reset_attachments(0).unwrap();
        model.reset_attachments();
        // A row without HAS_ATTACHMENT, and the uid of a row that has the bit.
        let uid_plain = model.columns().uid()[3];
        let mut s = AttachSummary::default();
        s.add(AttachKind::Pdf, 5);
        model.try_set_attachments(9, s).unwrap();
        store.persist_updates(&model, &[9]).unwrap();
        let uid_marked = model.columns().uid()[9];
        drop(store);
        let target = if statement.contains("UID") {
            uid_plain
        } else {
            0
        };
        let sql = statement.replace("UID", &target.to_string());
        // The unmarked row must never get an entry, whatever the table says.
        Connection::open(&path).unwrap().execute(&sql, []).unwrap();
        match Store::open_read_only(&path).and_then(|s| s.load_model()) {
            Ok(m) => {
                let c = m.columns();
                let row3 = 3_usize;
                assert_eq!(c.uid()[row3], uid_plain);
                assert!(
                    m.attachments(3).is_none(),
                    "{name}: a row without HAS_ATTACHMENT got an entry"
                );
                assert_eq!(
                    m.attachments(9).map(|s| s.count[AttachKind::Pdf.index()]),
                    Some(1),
                    "{name}"
                );
                assert_eq!(c.uid()[9], uid_marked);
            }
            Err(e) => assert!(
                matches!(e, StoreError::Corrupt(_) | StoreError::Timeout { .. }),
                "{name}: {e:?}"
            ),
        }
        // The counts reader never panics on a hostile file either.
        if let Ok(s) = Store::open_read_only(&path) {
            let _ = s.attachment_row_counts(0);
            let _ = s.attachments_rev(0);
        }
    }
}

#[test]
fn forged_flags_with_both_bits_and_no_attachment_row_load_as_scanned_and_empty() {
    let mut model = demo(100, 12);
    let (_dir, path, mut store) = saved(&model, "flags_only.db");
    store.reset_attachments(0).unwrap();
    model.reset_attachments();
    drop(store);
    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE messages SET flags = flags | ?1 WHERE uid % 2 = 0",
            [i64::from(BITS)],
        )
        .unwrap();
    let loaded = Store::open_read_only(&path).unwrap().load_model().unwrap();
    let c = Store::open_read_only(&path)
        .unwrap()
        .attachment_row_counts(0)
        .unwrap();
    assert!(c.with_attachments > 0 && c.scanned == c.with_attachments);
    for row in 0..loaded.len() {
        assert!(
            loaded.attachments(row).is_none(),
            "no entry may be invented for row {row}"
        );
    }
}
