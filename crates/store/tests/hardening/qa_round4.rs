//! QA-5 adversarial suite of the round-4 store hardening (`7fdf214`): every read guarded by the
//! time budget, strictly increasing keys and row caps on the list reads, value limits, and the
//! `Timeout { secs, operation }` error.
//!
//! Complements `guarded_reads.rs` (swapped / repeated keys of `scan_chunks` and
//! `purgatory_items`), `hardening.rs` (swapped / repeated `messages` keys, the 260 MiB shared-page
//! file) and `value_limits/main.rs` (ASCII boundaries).
//!
//! | Section | What it attacks |
//! |---|---|
//! | `k0x` | key-order guards the other suites do not reach: `attachments`, `messages` across mailboxes, `hosts` at open, damage confined to one mailbox / batch |
//! | `d0x` | wrong-type and out-of-range column values behind every guarded read: `Corrupt`, never a raw `Sqlite` error or a panic |
//! | `r0x` | the row cap (`database bytes / 10`) never refuses the densest honest data |
//! | `v0x` | value limits counted in BYTES, not characters (multi-byte text at the limit) |
//! | `t0x` | `Timeout { secs, operation }`: wording, and the one real stall (`#[ignore]`, 75 s) |
//!
//! Timing: no test here asserts a wall-clock bound except the `#[ignore]`d `t02` (budget-driven).

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use whosmailing_model::{AttachKind, AttachSummary, MessageInput, Model, PartyInput};
use whosmailing_store::{ItemState, Store, StoreError, TrashMoveItem};

// ------------------------------------------------------------------ helpers ---

fn be16(d: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([d[at], d[at + 1]]))
}

fn assert_corrupt<T: std::fmt::Debug>(r: Result<T, StoreError>, what: &str) -> String {
    match r {
        Err(StoreError::Corrupt(msg)) => msg,
        other => panic!("{what}: expected Corrupt, got {other:?}"),
    }
}

fn temp(name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    (dir, path)
}

/// Runs `sql` on a raw connection (no WhosMailing checks), then closes it.
fn tamper(path: &Path, sql: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(sql).unwrap();
}

/// Page size and root page of `table`; also turns the closed file into a rollback-journal
/// database (one file, no `-wal`).
fn page_size_and_root(path: &Path, table: &str) -> (usize, usize) {
    let conn = Connection::open(path).unwrap();
    let _mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))
        .unwrap();
    let ps: i64 = conn
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .unwrap();
    let root: i64 = conn
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name = ?1",
            [table],
            |r| r.get(0),
        )
        .unwrap();
    (ps as usize, root as usize)
}

/// Offset of the leaf page and the offsets of its cells, in pointer order. `kind` is the page
/// type byte (0x0A index leaf = WITHOUT ROWID table, 0x0D table leaf).
fn leaf_cells(d: &[u8], ps: usize, root: usize, kind: u8) -> (usize, Vec<usize>) {
    let l = (root - 1) * ps;
    assert_eq!(d[l], kind, "the table fits one leaf page");
    (
        l,
        (0..be16(d, l + 3))
            .map(|i| l + be16(d, l + 8 + 2 * i))
            .collect(),
    )
}

/// Swaps cell pointers `i` and `j` of the leaf starting at `l`.
fn swap_pointers(d: &mut [u8], l: usize, i: usize, j: usize) {
    let (a, b) = (l + 8 + 2 * i, l + 8 + 2 * j);
    let (pa, pb): ([u8; 2], [u8; 2]) = (
        d[a..a + 2].try_into().unwrap(),
        d[b..b + 2].try_into().unwrap(),
    );
    d[a..a + 2].copy_from_slice(&pb);
    d[b..b + 2].copy_from_slice(&pa);
}

fn party<'a>(addr: &'a str, host: &'a str, domain: &'a str) -> Option<PartyInput<'a>> {
    Some(PartyInput {
        addr,
        name: "",
        host,
        domain,
    })
}

// ====================================================================== k0x ===

/// Eight rows of mailbox 0 with attachments (uids 10, 20, ... 80), saved and closed.
fn db_with_attachments() -> (tempfile::TempDir, PathBuf) {
    let (dir, path) = temp("k01.db");
    let mut m = Model::new();
    let rows: Vec<MessageInput<'_>> = (1..=8)
        .map(|i| MessageInput {
            uid: i * 10,
            ..MessageInput::default()
        })
        .collect();
    m.append(&rows);
    for row in 0..8u32 {
        let mut a = AttachSummary::default();
        a.add(AttachKind::Pdf, 1000 + row);
        m.set_attachments(row, a).unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    store.save_model(&m).unwrap();
    // Honest data loads and keeps its attachments.
    let back = store.load_model().unwrap();
    assert_eq!(
        back.attachments(7).unwrap().bytes[AttachKind::Pdf.index()],
        1007
    );
    drop(store);
    (dir, path)
}

/// `k01`: swapped `attachments` cells (structurally valid: `quick_check` does not compare index
/// keys) are `Corrupt` from `load_model`, naming the table. `hardening.rs` covers `messages` only.
#[test]
fn k01_out_of_order_attachment_keys_are_corrupt() {
    let (_dir, path) = db_with_attachments();
    let (ps, root) = page_size_and_root(&path, "attachments");
    let mut d = std::fs::read(&path).unwrap();
    let (l, cells) = leaf_cells(&d, ps, root, 0x0A);
    assert_eq!(cells.len(), 8);
    swap_pointers(&mut d, l, 2, 3);
    std::fs::write(&path, &d).unwrap();
    let store = Store::open(&path).expect("structurally valid: quick_check passes");
    let msg = assert_corrupt(store.load_model(), "swapped attachment cells");
    assert!(
        msg.contains("attachments") && msg.contains("out of order"),
        "{msg}"
    );
    // Only the load is refused: the message count (a different table) still answers.
    assert_eq!(store.message_count().unwrap(), 8);
}

/// `k02`: a repeated `attachments` key (the 5th cell takes the uid of the 4th) is `Corrupt`.
#[test]
fn k02_repeated_attachment_key_is_corrupt() {
    let (_dir, path) = db_with_attachments();
    let (ps, root) = page_size_and_root(&path, "attachments");
    let mut d = std::fs::read(&path).unwrap();
    let (_, cells) = leaf_cells(&d, ps, root, 0x0A);
    // Record: payload length, header size, serial types (mailbox 0 = constant 8, uid one byte =
    // 1, ...), then the uid byte right after the header.
    let uid_at = |d: &[u8], c: usize| {
        assert_eq!(d[c + 2], 8, "mailbox_id is the constant 0");
        assert_eq!(d[c + 3], 1, "uid is a one-byte integer");
        c + 1 + usize::from(d[c + 1])
    };
    let (a, b) = (uid_at(&d, cells[3]), uid_at(&d, cells[4]));
    assert_ne!(d[a], d[b]);
    d[b] = d[a];
    std::fs::write(&path, &d).unwrap();
    let store = Store::open(&path).expect("no structural damage");
    let msg = assert_corrupt(store.load_model(), "repeated attachment key");
    assert!(
        msg.contains("attachments") && msg.contains("duplicated"),
        "{msg}"
    );
}

/// `k03`: `messages` keys out of order ACROSS a mailbox boundary: the last row of mailbox 0 and
/// the first row of mailbox 1 trade places, so `(1, 1)` comes before `(0, 5)`. The comparison is
/// on the `(mailbox, uid)` pair, not on the uid alone (`hardening.rs` swaps two uids of one mailbox).
#[test]
fn k03_message_keys_out_of_order_across_mailboxes_are_corrupt() {
    let (_dir, path) = temp("k03.db");
    let mut m = Model::new();
    let rows: Vec<MessageInput<'_>> = (0..10u32)
        .map(|i| MessageInput {
            src: u16::from(i >= 5),
            uid: (i % 5) + 1, // mailbox 0: uids 1..=5, mailbox 1: uids 1..=5
            ..MessageInput::default()
        })
        .collect();
    m.append(&rows);
    Store::open(&path).unwrap().save_model(&m).unwrap();
    let (ps, root) = page_size_and_root(&path, "messages");
    let mut d = std::fs::read(&path).unwrap();
    let (l, cells) = leaf_cells(&d, ps, root, 0x0A);
    assert_eq!(cells.len(), 10);
    swap_pointers(&mut d, l, 4, 5);
    std::fs::write(&path, &d).unwrap();
    let store = Store::open(&path).expect("structurally valid");
    let msg = assert_corrupt(store.load_model(), "cross-mailbox swap");
    assert!(msg.contains("out of order"), "{msg}");
}

/// `k04`: hosts without a registrable domain are read at open and must have strictly increasing
/// ids. A damaged `hosts` b-tree (swapped cells, then a repeated rowid) must fail the open as
/// `Corrupt` -- through `quick_check` or through the guard -- for both open modes, and leave the
/// file byte-identical.
#[test]
fn k04_damaged_hosts_btree_is_refused_at_open() {
    for variant in ["swap", "repeat"] {
        let (_dir, path) = temp(&format!("k04-{variant}.db"));
        let mut m = Model::new();
        let hosts = ["a.lan", "b.lan", "c.lan", "d.lan", "e.lan", "f.lan"];
        let addrs: Vec<String> = hosts.iter().map(|h| format!("u@{h}")).collect();
        let rows: Vec<MessageInput<'_>> = hosts
            .iter()
            .zip(&addrs)
            .enumerate()
            .map(|(i, (h, a))| MessageInput {
                uid: i as u32 + 1,
                party: party(a, h, ""),
                ..MessageInput::default()
            })
            .collect();
        m.append(&rows);
        Store::open(&path).unwrap().save_model(&m).unwrap();
        let (ps, root) = page_size_and_root(&path, "hosts");
        let mut d = std::fs::read(&path).unwrap();
        let (l, cells) = leaf_cells(&d, ps, root, 0x0D);
        assert!(
            cells.len() >= 6,
            "{} hosts (id 0 is the empty host)",
            cells.len()
        );
        match variant {
            "swap" => swap_pointers(&mut d, l, 2, 3),
            _ => {
                // Table-leaf cell: payload length, rowid (one-byte varint), record. Give the
                // 4th cell the rowid of the 3rd.
                assert!(d[cells[2] + 1] < 0x80 && d[cells[3] + 1] < 0x80);
                d[cells[3] + 1] = d[cells[2] + 1];
            }
        }
        std::fs::write(&path, &d).unwrap();
        let before = std::fs::read(&path).unwrap();
        for read_only in [false, true] {
            let r = if read_only {
                Store::open_read_only(&path)
            } else {
                Store::open(&path)
            };
            match r {
                Err(StoreError::Corrupt(msg)) => {
                    assert!(!msg.is_empty());
                }
                Err(e) => panic!("{variant} read_only={read_only}: expected Corrupt, got {e:?}"),
                Ok(_) => panic!("{variant} read_only={read_only}: a damaged hosts tree was opened"),
            }
        }
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "{variant}: refused file changed"
        );
    }
}

/// `k05`: damage is confined to what it touches. Two mailboxes with pending chunks and two
/// trash move batches: swapping cells inside mailbox 0 / batch 1 makes THOSE reads `Corrupt`; the
/// reads of mailbox 1 / batch 2 (other key ranges of the same tables) still answer with their
/// honest rows.
#[test]
fn k05_damage_in_one_mailbox_or_batch_does_not_poison_the_others() {
    let (_dir, path) = temp("k05.db");
    {
        let mut store = Store::open(&path).unwrap();
        let acc = store.ensure_account("a@x.example").unwrap();
        let m0 = store.ensure_mailbox(acc, "INBOX", 7).unwrap();
        let m1 = store.ensure_mailbox(acc, "Sent", 9).unwrap();
        assert_eq!((m0, m1), (0, 1));
        let ranges: Vec<(u32, u32)> = (1..=5).map(|i| (i * 10, i * 10 + 5)).collect();
        store.plan_chunks(m0, 7, &ranges).unwrap();
        store.plan_chunks(m1, 9, &ranges).unwrap();
        let items = |mb: u16| -> Vec<TrashMoveItem> {
            (1..=5)
                .map(|i| TrashMoveItem {
                    mailbox: mb,
                    uid: i * 10,
                    gm_msgid: 0,
                    size: 100,
                })
                .collect()
        };
        let b1 = store.create_trash_plan(acc, "{}", &items(0)).unwrap();
        let b2 = store.create_trash_plan(acc, "{}", &items(1)).unwrap();
        assert_eq!((b1, b2), (1, 2));
    }
    // Swap cells 0 and 1 of scan_chunks (both mailbox 0) and of purgatory_items (both batch 1).
    for table in ["scan_chunks", "purgatory_items"] {
        let (ps, root) = page_size_and_root(&path, table);
        let mut d = std::fs::read(&path).unwrap();
        let (l, cells) = leaf_cells(&d, ps, root, 0x0A);
        assert_eq!(cells.len(), 10, "{table}");
        swap_pointers(&mut d, l, 0, 1);
        std::fs::write(&path, &d).unwrap();
    }
    let store = Store::open(&path).expect("structurally valid");
    assert_corrupt(store.pending_chunks(0), "mailbox 0 chunks");
    assert_corrupt(store.trash_move_items(1), "batch 1 items");
    let chunks = store.pending_chunks(1).expect("mailbox 1 is intact");
    assert_eq!(
        chunks,
        (1..=5).map(|i| (i * 10, i * 10 + 5)).collect::<Vec<_>>()
    );
    let items = store.trash_move_items(2).expect("batch 2 is intact");
    assert_eq!(
        items.iter().map(|(i, _)| i.uid).collect::<Vec<_>>(),
        [10, 20, 30, 40, 50]
    );
    assert!(items.iter().all(|(_, s)| *s == ItemState::Queued));
    // The handle is not poisoned by a refused read: the damaged one fails again the same way.
    assert_corrupt(store.pending_chunks(0), "mailbox 0 chunks, second time");
    assert_eq!(store.pending_chunks(1).unwrap().len(), 5);
}

/// `k06`: the same damaged `hosts` tree in a file padded past 256 MiB, where `quick_check` is
/// skipped: the guard of the open-time read of unlinked hosts (`hosts: id .. repeated or out of
/// order`) is the only thing standing between the file and the store. Both open modes refuse it
/// as `Corrupt`, at once, whatever the padding.
#[test]
fn k06_damaged_hosts_btree_is_refused_even_without_quick_check() {
    use std::time::{Duration, Instant};
    let (_dir, path) = temp("k06.db");
    let mut m = Model::new();
    let hosts = ["a.lan", "b.lan", "c.lan", "d.lan", "e.lan", "f.lan"];
    let addrs: Vec<String> = hosts.iter().map(|h| format!("u@{h}")).collect();
    let rows: Vec<MessageInput<'_>> = hosts
        .iter()
        .zip(&addrs)
        .enumerate()
        .map(|(i, (h, a))| MessageInput {
            uid: i as u32 + 1,
            party: party(a, h, ""),
            ..MessageInput::default()
        })
        .collect();
    m.append(&rows);
    Store::open(&path).unwrap().save_model(&m).unwrap();
    let (ps, root) = page_size_and_root(&path, "hosts");
    let mut d = std::fs::read(&path).unwrap();
    let (l, _) = leaf_cells(&d, ps, root, 0x0D);
    swap_pointers(&mut d, l, 2, 3);
    std::fs::write(&path, &d).unwrap();
    pad_to(&path, 260);
    let t = Instant::now();
    for read_only in [false, true] {
        let r = if read_only {
            Store::open_read_only(&path)
        } else {
            Store::open(&path)
        };
        let msg = match r {
            Err(StoreError::Corrupt(msg)) => msg,
            Err(e) => panic!("read_only={read_only}: expected Corrupt, got {e:?}"),
            Ok(_) => panic!("read_only={read_only}: a damaged hosts tree was opened"),
        };
        assert!(
            msg.contains("hosts") && msg.contains("out of order"),
            "read_only={read_only}: the open-time guard must be what refuses it: {msg}"
        );
    }
    assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
}

// ====================================================================== d0x ===

/// A database with one account, two mailboxes, a batch, a chunk, a usage row, a quota and a meta
/// value, closed.
fn db_for_damage() -> (tempfile::TempDir, PathBuf) {
    let (dir, path) = temp("d0x.db");
    let mut store = Store::open(&path).unwrap();
    let acc = store.ensure_account("a@x.example").unwrap();
    assert_eq!(acc, 1);
    let mb = store.ensure_mailbox(acc, "INBOX", 7).unwrap();
    store.plan_chunks(mb, 7, &[(1, 10), (11, 20)]).unwrap();
    let items = [TrashMoveItem {
        mailbox: 0,
        uid: 5,
        gm_msgid: 1,
        size: 10,
    }];
    store.create_trash_plan(acc, "{}", &items).unwrap();
    store.add_imap_bytes(acc, 19_000, 123).unwrap();
    store.set_quota(acc, 10, 20, 1_700_000_000).unwrap();
    store.set_meta("k", "v").unwrap();
    drop(store);
    (dir, path)
}

/// `d01`: every guarded read maps a wrong-typed or out-of-range stored value onto `Corrupt`
/// (never a raw `Sqlite(InvalidColumnType)`, never a panic), and a refused read leaves the others
/// working. Each case damages the column on a fresh copy of an honest database.
#[test]
fn d01_wrong_typed_and_out_of_range_values_are_corrupt_on_every_guarded_read() {
    type Read = Box<dyn Fn(&Store) -> Result<String, StoreError>>;
    let cases: Vec<(&str, &str, Read)> = vec![
        (
            "meta value BLOB",
            "UPDATE meta SET value = x'ff00ff' WHERE key = 'k'",
            Box::new(|s| s.meta("k").map(|v| format!("{v:?}"))),
        ),
        (
            "mailbox uidvalidity TEXT",
            "UPDATE mailboxes SET uidvalidity = 'abc'",
            Box::new(|s| s.mailbox_state(0).map(|v| format!("{v:?}"))),
        ),
        (
            "mailbox uidvalidity above u32",
            "UPDATE mailboxes SET uidvalidity = 4294967296",
            Box::new(|s| s.mailbox_state(0).map(|v| format!("{v:?}"))),
        ),
        (
            "mailbox max_uid negative",
            "UPDATE mailboxes SET max_uid = -1",
            Box::new(|s| s.mailbox_state(0).map(|v| format!("{v:?}"))),
        ),
        (
            "mailbox uidnext REAL",
            "UPDATE mailboxes SET uidnext = 1.5",
            Box::new(|s| s.mailbox_state(0).map(|v| format!("{v:?}"))),
        ),
        (
            "mailbox special_use BLOB",
            "UPDATE mailboxes SET special_use = x'ff'",
            Box::new(|s| s.mailbox_state(0).map(|v| format!("{v:?}"))),
        ),
        (
            "quota negative",
            "UPDATE accounts SET quota_used_kb = -1",
            Box::new(|s| s.quota(1).map(|v| format!("{v:?}"))),
        ),
        (
            "quota TEXT",
            "UPDATE accounts SET quota_limit_kb = 'many'",
            Box::new(|s| s.quota(1).map(|v| format!("{v:?}"))),
        ),
        (
            "imap_bytes negative",
            "UPDATE imap_usage SET bytes_down = -5",
            Box::new(|s| s.imap_bytes(1, 19_000).map(|v| format!("{v:?}"))),
        ),
        (
            "imap_bytes TEXT",
            "UPDATE imap_usage SET bytes_down = 'lots'",
            Box::new(|s| s.imap_bytes(1, 19_000).map(|v| format!("{v:?}"))),
        ),
        (
            "batch state unknown code",
            "UPDATE purgatory_batches SET state = 99",
            Box::new(|s| s.trash_move_batch_state(1).map(|v| format!("{v:?}"))),
        ),
        (
            "batch state TEXT",
            "UPDATE purgatory_batches SET state = 'done'",
            Box::new(|s| s.trash_move_batch_state(1).map(|v| format!("{v:?}"))),
        ),
        (
            "chunk uid_hi negative",
            "UPDATE scan_chunks SET uid_hi = -1 WHERE uid_lo = 1",
            Box::new(|s| s.pending_chunks(0).map(|v| format!("{v:?}"))),
        ),
        (
            "chunk uid_lo above u32",
            "UPDATE scan_chunks SET uid_lo = 5000000000 WHERE uid_lo = 11",
            Box::new(|s| s.pending_chunks(0).map(|v| format!("{v:?}"))),
        ),
        (
            "chunk uid_hi TEXT",
            "UPDATE scan_chunks SET uid_hi = 'x' WHERE uid_lo = 1",
            Box::new(|s| s.pending_chunks(0).map(|v| format!("{v:?}"))),
        ),
        (
            "item state unknown code",
            "UPDATE purgatory_items SET state = 42",
            Box::new(|s| s.trash_move_items(1).map(|v| format!("{v:?}"))),
        ),
        (
            "item mailbox above u16",
            "UPDATE purgatory_items SET mailbox_id = 70000",
            Box::new(|s| s.trash_move_items(1).map(|v| format!("{v:?}"))),
        ),
        (
            "item size negative",
            "UPDATE purgatory_items SET size = -1",
            Box::new(|s| s.trash_move_items(1).map(|v| format!("{v:?}"))),
        ),
        (
            "item uid TEXT",
            "UPDATE purgatory_items SET uid = 'u'",
            Box::new(|s| s.trash_move_items(1).map(|v| format!("{v:?}"))),
        ),
    ];
    for (what, sql, read) in &cases {
        let (_dir, path) = db_for_damage();
        tamper(&path, sql);
        for read_only in [false, true] {
            let store = if read_only {
                Store::open_read_only(&path)
            } else {
                Store::open(&path)
            }
            .unwrap_or_else(|e| panic!("{what}: the file must open (value damage only): {e:?}"));
            let msg = assert_corrupt(read(&store), what);
            assert!(!msg.is_empty(), "{what}");
            // The rest of the store still answers.
            assert_eq!(store.message_count().unwrap(), 0, "{what}");
        }
    }
}

// ====================================================================== r0x ===

/// `r01`: the row cap of the list reads (`database bytes / 10`) never refuses the densest honest
/// data: 60,000 pending chunks and 60,000 trash move items with every numeric field as small as it
/// can be, read back in full, before AND after a checkpoint / reopen.
#[test]
fn r01_row_cap_never_refuses_dense_honest_lists() {
    const N: u32 = 60_000;
    let (_dir, path) = temp("r01.db");
    let ranges: Vec<(u32, u32)> = (0..N).map(|i| (i * 2 + 1, i * 2 + 2)).collect();
    let items: Vec<TrashMoveItem> = (0..N)
        .map(|i| TrashMoveItem {
            mailbox: 0,
            uid: i + 1,
            gm_msgid: 0,
            size: 0,
        })
        .collect();
    let mut store = Store::open(&path).unwrap();
    let acc = store.ensure_account("a@x.example").unwrap();
    let mb = store.ensure_mailbox(acc, "INBOX", 1).unwrap();
    store.plan_chunks(mb, 1, &ranges).unwrap();
    let batch = store.create_trash_plan(acc, "{}", &items).unwrap();
    for pass in 0..2 {
        assert_eq!(store.pending_chunks(mb).unwrap(), ranges, "pass {pass}");
        let read = store.trash_move_items(batch).unwrap();
        assert_eq!(read.len(), N as usize, "pass {pass}");
        assert_eq!(read[0].0.uid, 1);
        assert_eq!(read[N as usize - 1].0.uid, N);
        // Second pass: a fresh read-only handle on the same file (WAL still on disk or merged).
        drop(store);
        store = Store::open_read_only(&path).unwrap();
    }
}

// ====================================================================== v0x ===

/// `v01`: value limits are in BYTES. A name made of 2-byte characters at exactly the largest
/// accepted byte length round-trips; one byte more (an ASCII character appended) is
/// `InvalidInput`, even though it is far fewer than 1,048,570 characters. Same for 3- and 4-byte
/// characters.
#[test]
fn v01_name_limit_counts_bytes_not_characters() {
    const MAX_NAME: usize = (1 << 20) - 6;
    for ch in ["\u{00E9}", "\u{20AC}", "\u{1F600}"] {
        let w = ch.len();
        let fits = MAX_NAME / w * w; // largest multiple of the char width
        let base = ch.repeat(fits / w);
        assert!(base.len() <= MAX_NAME && MAX_NAME - base.len() < w);
        let one = |name: &str| {
            let mut m = Model::new();
            m.append(&[MessageInput {
                uid: 1,
                party: Some(PartyInput {
                    addr: "a@x.example",
                    name,
                    host: "x.example",
                    domain: "x.example",
                }),
                ..MessageInput::default()
            }]);
            m
        };
        // Exactly (or just below) the limit: saved and reloaded identically.
        let m = one(&base);
        let mut store = Store::open_in_memory().unwrap();
        store
            .save_model(&m)
            .unwrap_or_else(|e| panic!("{ch:?} x{}: {e:?}", fits / w));
        assert_eq!(store.load_model().unwrap().dict().names(), m.dict().names());
        // Pad with ASCII up to the limit: still fine.
        let pad = "n".repeat(MAX_NAME - base.len());
        let at_limit = format!("{base}{pad}");
        assert_eq!(at_limit.len(), MAX_NAME);
        let m = one(&at_limit);
        let mut store = Store::open_in_memory().unwrap();
        store.save_model(&m).unwrap();
        assert_eq!(store.load_model().unwrap().dict().names(), m.dict().names());
        // One byte over: refused, nothing written, handle still usable.
        let over = format!("{at_limit}n");
        let m = one(&over);
        let mut store = Store::open_in_memory().unwrap();
        match store.save_model(&m) {
            Err(StoreError::InvalidInput(msg)) => assert!(msg.contains("limit"), "{msg}"),
            other => panic!("{ch:?}: expected InvalidInput, got {other:?}"),
        }
        assert_eq!(store.message_count().unwrap(), 0);
        store.set_meta("still", "usable").unwrap();
    }
}

/// `v02`: address, host and domain are limited to 4096 BYTES: a host of 2,048 two-byte characters
/// (4,096 bytes) is accepted and reloads equal, 2,049 (4,098 bytes) is `InvalidInput`.
#[test]
fn v02_host_limit_counts_bytes_not_characters() {
    let make = |host: &str| {
        let mut m = Model::new();
        m.append(&[MessageInput {
            uid: 1,
            party: Some(PartyInput {
                addr: "a@x.example",
                name: "",
                host,
                domain: "x.example",
            }),
            ..MessageInput::default()
        }]);
        m
    };
    let fits = "\u{00E9}".repeat(2048);
    assert_eq!(fits.len(), 4096);
    let m = make(&fits);
    let mut store = Store::open_in_memory().unwrap();
    store.save_model(&m).unwrap();
    assert_eq!(store.load_model().unwrap().dict().hosts(), m.dict().hosts());

    let over = "\u{00E9}".repeat(2049);
    let m = make(&over);
    let mut store = Store::open_in_memory().unwrap();
    match store.save_model(&m) {
        Err(StoreError::InvalidInput(msg)) => assert!(msg.contains("limit"), "{msg}"),
        other => panic!("expected InvalidInput, got {other:?}"),
    }
    assert_eq!(store.message_count().unwrap(), 0);
    // A 3-byte character straddling the limit: 1,365 chars = 4,095 bytes fit, 1,366 = 4,098 do not.
    for (n, ok) in [(1365usize, true), (1366, false)] {
        let m = make(&"\u{20AC}".repeat(n));
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.save_model(&m).is_ok(), ok, "{n} euro signs");
    }
}

// ====================================================================== t0x ===

/// `t01`: the `Timeout` error text names the operation and the budget, and the error is not
/// `Corrupt` (G22). A real stall needs 75 s (`t02`).
#[test]
fn t01_timeout_message_names_the_operation() {
    for (secs, operation) in [
        (10, "the model"),
        (75, "the message count"),
        (1, "the pending scan chunks"),
        (3600, "the trash move items"),
    ] {
        let e = StoreError::Timeout { secs, operation };
        let text = e.to_string();
        assert!(text.contains(operation), "{text}");
        assert!(text.contains(&format!("{secs} s")), "{text}");
        assert!(text.contains("took longer"), "{text}");
        assert!(!matches!(e, StoreError::Corrupt(_)));
        assert!(!text.to_lowercase().contains("corrupt"), "{text}");
    }
}

/// `t02`: the ONE real stall reachable through the public API. `message_count` on a 260 MiB
/// shared-page file runs `count(*)` over about 10^10 leaf visits; the watchdog cuts it off at the
/// 75 s budget with `Timeout { secs: 75, operation: "the message count" }` and its text names both.
/// Same fixture as `hardening.rs::padded_shared_page_btree_cannot_hang_the_reader`, which asserts
/// the variant; this one also pins the rendered message and that the handle keeps working after a
/// timeout.
#[test]
#[ignore = "260 MiB file, waits for the 75 s time budget; run with --release --ignored"]
fn t02_message_count_stall_is_a_timeout_naming_the_operation() {
    use std::time::{Duration, Instant};
    let (_dir, path) = temp("t02.db");
    let mut m = Model::new();
    let rows: Vec<MessageInput<'_>> = (1..=5000u32)
        .map(|uid| MessageInput {
            uid,
            ..MessageInput::default()
        })
        .collect();
    m.append(&rows);
    Store::open(&path).unwrap().save_model(&m).unwrap();
    make_shared_page_btree(&path, "messages", 5, 260);
    let store = Store::open_read_only(&path).expect("quick_check is skipped above 256 MiB");
    let t = Instant::now();
    let err = store.message_count().expect_err("count(*) on shared pages");
    let took = t.elapsed();
    match &err {
        StoreError::Timeout { secs, operation } => {
            assert_eq!((*secs, *operation), (75, "the message count"), "{err:?}");
        }
        other => panic!("expected Timeout, got {other:?}"),
    }
    assert_eq!(
        err.to_string(),
        "reading the message count from the database took longer than 75 s"
    );
    assert!(
        took >= Duration::from_secs(70) && took < Duration::from_secs(90),
        "{took:?}"
    );
    // The handle is usable afterwards, and a guarded read of another table answers at once.
    let t = Instant::now();
    assert!(store.meta("anything").unwrap().is_none());
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

/// `t03`: a stall in a LIST read, not just `message_count`. 2,000 pending chunks, every one marked
/// done (`state = 1`), in a b-tree rewritten as a shared-page DAG in a 260 MiB file. The SQL
/// filter `state = 0` hides every row, so neither the key-order guard nor the row cap ever sees
/// one; only the time budget can end the scan. `pending_chunks` must return
/// `Timeout { secs: 75, operation: "the pending scan chunks" }` (not hang, not `Corrupt`).
#[test]
#[ignore = "260 MiB file, waits for the 75 s time budget; run with --ignored"]
fn t03_pending_chunks_stall_is_a_timeout_naming_the_operation() {
    use std::time::{Duration, Instant};
    let (_dir, path) = temp("t03.db");
    {
        let mut store = Store::open(&path).unwrap();
        let acc = store.ensure_account("a@x.example").unwrap();
        let mb = store.ensure_mailbox(acc, "INBOX", 7).unwrap();
        let ranges: Vec<(u32, u32)> = (0..2000).map(|i| (i * 10 + 1, i * 10 + 5)).collect();
        store.plan_chunks(mb, 7, &ranges).unwrap();
    }
    tamper(&path, "UPDATE scan_chunks SET state = 1");
    make_shared_page_btree(&path, "scan_chunks", 5, 260);
    let store = Store::open_read_only(&path).expect("quick_check is skipped above 256 MiB");
    let t = Instant::now();
    let err = store.pending_chunks(0).expect_err("a scan that never ends");
    let took = t.elapsed();
    match &err {
        StoreError::Timeout { secs, operation } => {
            assert_eq!(
                (*secs, *operation),
                (75, "the pending scan chunks"),
                "{err:?}"
            );
        }
        other => panic!("expected Timeout, got {other:?} after {took:?}"),
    }
    assert!(
        took >= Duration::from_secs(70) && took < Duration::from_secs(90),
        "{took:?}"
    );
    // The handle is still usable.
    assert!(store.meta("anything").unwrap().is_none());
}

/// Zero-extends the closed database `path` to `pad_mib` MiB and patches the header page count
/// (and the "version valid for" counter) so SQLite accepts the size; `quick_check` is skipped
/// above 256 MiB.
fn pad_to(path: &Path, pad_mib: u64) {
    let mut d = std::fs::read(path).unwrap();
    let ps = usize::from(u16::from_be_bytes([d[16], d[17]]));
    let ps = if ps == 1 { 65536 } else { ps };
    let total = ((pad_mib << 20) as usize) / ps;
    d[28..32].copy_from_slice(&(total as u32).to_be_bytes());
    let counter: [u8; 4] = d[24..28].try_into().unwrap();
    d[92..96].copy_from_slice(&counter);
    std::fs::write(path, &d).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_len((total * ps) as u64).unwrap();
}

/// Rewrites the b-tree of `table` in the closed database `path` into a DAG of `depth` levels of
/// interior pages that all point to one child, zero-padded to `pad_mib` MiB (so `quick_check` is
/// skipped). Same construction as `hardening.rs::make_shared_page_btree`.
fn make_shared_page_btree(path: &Path, table: &str, depth: u32, pad_mib: u64) {
    let (ps, root) = page_size_and_root(path, table);
    let mut d = std::fs::read(path).unwrap();
    let be32 = |d: &[u8], at: usize| u32::from_be_bytes(d[at..at + 4].try_into().unwrap());
    let page_at = |n: u32| (n as usize - 1) * ps;
    let mut npages = d.len() / ps;
    let r = page_at(root as u32);
    assert_eq!(d[r], 0x02, "{table} root must be an interior index page");
    let leaf = be32(&d, r + 8);
    let l = page_at(leaf);
    assert_eq!(d[l], 0x0A, "the rightmost child must be a leaf");
    let p0 = be16(&d, l + 8);
    let plen = usize::from(d[l + p0]);
    assert!(plen < 0x80);
    let cell: Vec<u8> = d[l + p0..l + p0 + 1 + plen].to_vec();
    let interior = |child: u32| -> Vec<u8> {
        let csz = 4 + cell.len();
        let m = (ps - 12) / (2 + csz);
        let start = ps - m * csz;
        let mut pg = vec![0u8; ps];
        pg[0] = 0x02;
        pg[3..5].copy_from_slice(&(m as u16).to_be_bytes());
        pg[5..7].copy_from_slice(&(start as u16).to_be_bytes());
        pg[8..12].copy_from_slice(&child.to_be_bytes());
        for i in 0..m {
            let off = start + i * csz;
            pg[12 + 2 * i..14 + 2 * i].copy_from_slice(&(off as u16).to_be_bytes());
            pg[off..off + 4].copy_from_slice(&child.to_be_bytes());
            pg[off + 4..off + csz].copy_from_slice(&cell);
        }
        pg
    };
    let mut child = leaf;
    for _ in 0..depth - 1 {
        d.extend_from_slice(&interior(child));
        npages += 1;
        child = npages as u32;
    }
    let top = interior(child);
    d[r..r + ps].copy_from_slice(&top);
    let total = ((pad_mib << 20) as usize) / ps;
    d[28..32].copy_from_slice(&(total as u32).to_be_bytes());
    let counter: [u8; 4] = d[24..28].try_into().unwrap();
    d[92..96].copy_from_slice(&counter);
    std::fs::write(path, &d).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_len((total * ps) as u64).unwrap();
}
