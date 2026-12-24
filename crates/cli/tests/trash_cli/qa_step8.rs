//! Module `qa_step8` of the `trash_cli` binary (spec `docs/specs/08-polish-packaging.md` P5, I53): `trash plan`
//! takes `<db>.lock` and fails fast, black box, through the real `whosmailing` binary against the fake Gmail.
//!
//! What must hold while another run holds `<db>.lock`:
//! - `plan` is `busy` (exit 3) whatever spelling of the database path is used, and says so on stderr as one error object;
//! - it writes nothing: the database file and its `-wal` are byte-identical, no new batch exists, no connection is made;
//! - the draft of the other run is intact (same state, same code, same count), and the very same command works once the
//!   lock is released;
//! - the local read commands (`status`) are not blocked by the lock.

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Locale, MessageLayout, Profile, TrashMoveMode,
};
use whosmailing_store::DbLock;

use crate::support::{Harness, code, err_code, ok_json};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const MESSAGES: u32 = 400;

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn scanned() -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(MessageLayout::new(MESSAGES, MESSAGES + MESSAGES / 2));
    let h = Harness::start(
        FakeConfig::default()
            .locale(Locale::En)
            .trash_move(TrashMoveMode::On)
            .account(account),
    );
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let o = h.run(&[
        "scan",
        "--chunk",
        "50",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    h
}

fn busiest_domain(h: &Harness) -> String {
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for m in h.gmail().messages(ALL_MAIL) {
        if let Some(d) = m.expected_registrable.clone() {
            *counts.entry(d).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(d, n)| (*n, std::cmp::Reverse(d.clone())))
        .expect("the fake generated messages")
        .0
}

fn plan_at(h: &Harness, db: &Path, domain: &str) -> Output {
    h.command(
        &[
            "trash",
            "plan",
            "--group-by",
            "domain,sender",
            "--node",
            &format!("domain={domain}"),
            "--json",
        ],
        false,
    )
    .arg("--db")
    .arg(db)
    .output()
    .expect("spawn whosmailing")
}

fn status(h: &Harness) -> Value {
    ok_json(&h.run(&["trash", "status", "--json"]))["batches"].clone()
}

/// The database file and its write-ahead log, as bytes (the `-shm` index is rebuilt by every open and is no data).
/// Opening a database in WAL mode may create an empty `-wal`: that is not a write of data, so a log that went from
/// absent to empty is the same state ([`assert_no_data_written`]).
fn db_bytes(db: &Path) -> (Vec<u8>, Option<Vec<u8>>) {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    (
        std::fs::read(db).expect("the database"),
        std::fs::read(PathBuf::from(wal)).ok(),
    )
}

/// No page of the database changed and no frame was added to the log (an empty log that appeared is only an open).
fn assert_no_data_written(before: &(Vec<u8>, Option<Vec<u8>>), after: &(Vec<u8>, Option<Vec<u8>>)) {
    assert!(before.0 == after.0, "the database file changed");
    let wal_ok =
        before.1 == after.1 || (before.1.is_none() && after.1.as_ref().is_some_and(Vec::is_empty));
    assert!(
        wal_ok,
        "the write-ahead log changed: {:?} -> {:?}",
        before.1.as_ref().map(Vec::len),
        after.1.as_ref().map(Vec::len)
    );
}

#[test]
fn a_plan_while_another_run_holds_the_lock_is_busy_writes_nothing_and_leaves_the_other_draft_intact()
 {
    let h = scanned();
    let domain = busiest_domain(&h);
    let first = ok_json(&plan_at(&h, &h.db, &domain));
    let batch = first["plan"]["batchId"].as_i64().expect("a batch id");
    let code_a = first["plan"]["confirmCode"]
        .as_str()
        .expect("a code")
        .to_owned();
    let before_status = status(&h);
    assert_eq!(
        before_status.as_array().map(Vec::len),
        Some(1),
        "{before_status}"
    );
    assert_eq!(before_status[0]["state"], "draft");

    let held = DbLock::acquire(&h.db).expect("take the lock like a running scan or apply would");
    let (db_before, wal_before) = db_bytes(&h.db);

    // The same file under other spellings: the lock is the file `<db>.lock`, not the string.
    let dir = h.db.parent().expect("parent").to_path_buf();
    let name = h.db.file_name().expect("name").to_owned();
    let mut spellings = vec![
        h.db.clone(),
        dir.join(".").join(&name),
        dir.join("..")
            .join(dir.file_name().expect("dir name"))
            .join(&name),
    ];
    if cfg!(windows) {
        spellings.push(dir.join(name.to_string_lossy().to_uppercase()));
    }
    for db in spellings {
        let o = plan_at(&h, &db, &domain);
        assert_eq!(code(&o), 3, "{db:?}: {}", stderr(&o));
        assert_eq!(err_code(&o), "busy", "{db:?}");
        assert!(o.stdout.is_empty(), "{db:?}: nothing on stdout");
        assert_eq!(
            stderr(&o).lines().filter(|l| !l.trim().is_empty()).count(),
            1,
            "{db:?}: one error object: {}",
            stderr(&o)
        );
    }

    // Nothing was written: the bytes are the same and no batch appeared.
    assert_no_data_written(&(db_before.clone(), wal_before.clone()), &db_bytes(&h.db));
    // `status` is local and not blocked by the lock; it shows the draft of the other run exactly as before.
    assert_eq!(status(&h), before_status);
    let one = ok_json(&h.run(&["trash", "status", "--batch", &batch.to_string(), "--json"]));
    assert_eq!(one["batches"][0]["state"], "draft", "{one}");
    assert_eq!(one["batches"][0]["id"], batch, "{one}");
    assert!(
        !one.to_string().contains("aborted"),
        "the draft was not cancelled by the refused plan: {one}"
    );
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
    let log_len_while_held = h.gmail().commands().len();

    // Released: the same command works and the earlier draft's code is still the one it was.
    drop(held);
    let second = ok_json(&plan_at(&h, &h.db, &domain));
    assert!(second["plan"]["batchId"].as_i64().expect("id") > batch);
    assert_eq!(
        second["plan"]["confirmCode"], first["plan"]["confirmCode"],
        "the same node freezes the same list (code {code_a})"
    );
    assert_eq!(
        h.gmail().commands().len(),
        log_len_while_held,
        "a plan never opens a connection"
    );
    h.gmail().assert_read_only();
}

#[test]
fn a_lock_held_again_after_a_plan_does_not_corrupt_the_batches_and_a_burst_of_refusals_is_stable() {
    let h = scanned();
    let domain = busiest_domain(&h);
    ok_json(&plan_at(&h, &h.db, &domain));
    let held = DbLock::acquire(&h.db).expect("lock");
    let (db_before, wal_before) = db_bytes(&h.db);
    // Eight refusals at once: every one is `busy`, none writes.
    let children: Vec<_> = (0..8)
        .map(|_| {
            h.command(
                &[
                    "trash",
                    "plan",
                    "--group-by",
                    "domain,sender",
                    "--node",
                    &format!("domain={domain}"),
                    "--json",
                ],
                true,
            )
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn")
        })
        .collect();
    for child in children {
        let o = child.wait_with_output().expect("wait");
        assert_eq!(code(&o), 3, "{}", stderr(&o));
        assert_eq!(err_code(&o), "busy");
    }
    assert_no_data_written(&(db_before, wal_before), &db_bytes(&h.db));
    drop(held);
    assert_eq!(
        status(&h).as_array().map(Vec::len),
        Some(1),
        "still the one draft"
    );
    h.gmail().assert_read_only();
}
