//! Module `leaks` of the `trash_cli` binary: the sentinel leak test of the Trash move (spec 07 section 16
//! `trash_leaks`, invariants I3 and I41), on the pattern of `tests/sync/leaks.rs`.
//!
//! The fake Gmail issues sentinel tokens and expects a sentinel client secret. A plan, a dry run, a move, `status`,
//! `discard` and a refused move run through the real binary, in human and JSON mode, with progress on. Every byte of
//! every stdout and stderr and of every file left next to the database must be free of the three secrets and the
//! token prefixes, and free of a label text the peer controls. The tokens are built with `concat!` so that no file
//! of the repository holds one whole.

use std::path::PathBuf;
use std::process::Output;

use serde_json::Value;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, Mutation, Profile, TrashMoveMode,
};

use crate::support::{Harness, code, files_under, ok_json};

const ACCESS: &str = concat!("ya2", "9.SENTINEL_ACCESS");
const REFRESH: &str = concat!("1/", "/SENTINEL_REFRESH");
const CLIENT_SECRET: &str = "SENTINEL_CLIENT_SECRET";
/// A label text that a hostile server could use; it must stay out of every output.
const LABEL: &str = "SENTINEL_LABEL_FROM_THE_PEER";
/// Text of a `NO` answer that a hostile server could use; it must stay out of every output.
const NO_TEXT: &str = "SENTINELNO";
const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";

/// What must never appear anywhere but the credential store.
const NEEDLES: [&str; 5] = [
    "SENTINEL_ACCESS",
    "SENTINEL_REFRESH",
    "SENTINEL_CLIENT_SECRET",
    concat!("ya2", "9."),
    concat!("1/", "/0"),
];

fn leaks_in(bytes: &[u8], needles: &[&'static str]) -> Vec<&'static str> {
    let text = String::from_utf8_lossy(bytes);
    needles
        .iter()
        .copied()
        .filter(|n| text.contains(n))
        .collect()
}

fn assert_output_clean(what: &str, o: &Output) {
    let mut needles = NEEDLES.to_vec();
    needles.extend([LABEL, NO_TEXT]);
    for (stream, bytes) in [("stdout", &o.stdout), ("stderr", &o.stderr)] {
        let leaked = leaks_in(bytes, &needles);
        assert!(leaked.is_empty(), "{what} {stream} leaks {leaked:?}");
    }
}

fn harness() -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(MessageLayout::new(400, 600));
    let h = Harness::start(
        FakeConfig::default()
            .locale(Locale::En)
            .client("fake-client-id", CLIENT_SECRET)
            .fixed_tokens(ACCESS, REFRESH)
            .trash_move(TrashMoveMode::On)
            .account(account),
    );
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    h
}

/// Every file the commands left that must be clean: all but the connection file (it holds the client secret, a
/// public datum of the fake) and the plaintext credential directory.
fn files_to_scan(h: &Harness) -> Vec<PathBuf> {
    let creds = h.credentials_dir();
    files_under(&h.dir)
        .into_iter()
        .filter(|p| p != &h.conn && !p.starts_with(&creds))
        .collect()
}

#[test]
fn a_trash_in_every_shape_leaks_no_token_secret_or_peer_text() {
    let h = harness();
    let mut seen = 0_usize;
    let mut keep = |label: &str, o: Output| {
        assert_output_clean(label, &o);
        seen += 1;
        o
    };
    let o = keep(
        "scan",
        h.run(&[
            "scan",
            "--chunk",
            "50",
            "--seed",
            "7",
            "--no-progress",
            "--json",
        ]),
    );
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));

    // A label that is the peer's text sits on one message of the busiest domain: it is data of the database, never
    // part of a plan, a report, a status or an error.
    let uids = h.gmail().existing_uids(ALL_MAIL);
    h.gmail()
        .mutate(
            EMAIL,
            ALL_MAIL,
            &[Mutation::AddLabel(uids[3], LABEL.to_owned())],
        )
        .expect("mutate");
    let o = keep(
        "sync",
        h.run(&["sync", "--seed", "7", "--no-progress", "--json"]),
    );
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));

    let domain = h
        .gmail()
        .messages(ALL_MAIL)
        .into_iter()
        .find_map(|m| m.expected_registrable)
        .expect("a domain");
    let node = format!("domain={domain}");
    let plan_args = [
        "trash",
        "plan",
        "--group-by",
        "domain,sender",
        "--node",
        node.as_str(),
    ];
    let o = keep("plan human", h.run(&plan_args));
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let mut json_args = plan_args.to_vec();
    json_args.push("--json");
    let v: Value = ok_json(&keep("plan json", h.run(&json_args)));
    let batch = v["plan"]["batchId"].as_i64().expect("batch").to_string();
    let confirm = v["plan"]["confirmCode"].as_str().expect("code").to_owned();

    // The dry run, with progress lines on (the default).
    keep(
        "dry run human",
        h.run(&["trash", "apply", "--batch", &batch, "--seed", "7"]),
    );
    keep(
        "dry run json",
        h.run(&["trash", "apply", "--batch", &batch, "--seed", "7", "--json"]),
    );
    keep("status", h.run(&["trash", "status"]));
    keep("status json", h.run(&["trash", "status", "--json"]));

    // A refused move: the server's `NO` text must not reach any output.
    h.gmail()
        .set_faults(vec![Fault::MoveNo(NO_TEXT.to_owned())]);
    let o = keep(
        "refused move",
        h.run(&[
            "trash",
            "apply",
            "--batch",
            &batch,
            "--confirm",
            &confirm,
            "--chunk",
            "50",
            "--json",
        ]),
    );
    assert_eq!(code(&o), 8, "{}", String::from_utf8_lossy(&o.stderr));
    h.gmail().set_faults(Vec::new());
    let o = keep(
        "move human",
        h.run(&[
            "trash",
            "apply",
            "--batch",
            &batch,
            "--confirm",
            &confirm,
            "--chunk",
            "50",
        ]),
    );
    assert!(
        matches!(code(&o), 0 | 9),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    keep("status after", h.run(&["trash", "status", "--json"]));
    keep(
        "discard of a done batch",
        h.run(&["trash", "discard", "--batch", &batch]),
    );
    assert!(seen >= 10, "{seen} commands were scanned");

    let needles: Vec<&'static str> = NEEDLES.iter().copied().chain([NO_TEXT]).collect();
    for file in files_to_scan(&h) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let leaked = leaks_in(&bytes, &needles);
        assert!(leaked.is_empty(), "{} leaks {leaked:?}", file.display());
    }
}
