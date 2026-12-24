//! The sentinel leak test of a sync (spec `docs/specs/05-sync.md` invariant I23, spec 03 invariant I3).
//!
//! The fake Gmail issues the sentinel tokens and expects the sentinel client secret. A scan, then syncs of every
//! kind (read marks, a label whose text is a sentinel, a deletion, new mail, a refused sync, a hostile `SEARCH`
//! answer, a server without `CONDSTORE`) run through the real binary, in human and JSON mode. The bytes of
//! every stdout and stderr, of the database family and of every file left next to it are scanned: the three
//! secrets and the token prefixes may appear nowhere but the plaintext test credential store. The label text is
//! legitimate data of the database, but it is never part of a status, a report or an error (it must not reach
//! stdout or stderr: no text from the peer, I23). The tokens are built with `concat!` so that no file of the
//! repository holds one whole.

use std::path::PathBuf;
use std::process::Output;

use crate::support::{Harness, code, files_under, ok_json};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, Mutation, Profile, SearchPoison,
};

const ACCESS: &str = concat!("ya2", "9.SENTINEL_ACCESS");
const REFRESH: &str = concat!("1/", "/SENTINEL_REFRESH");
const CLIENT_SECRET: &str = "SENTINEL_CLIENT_SECRET";
/// A label text that a hostile server could use; it must stay out of every output.
const LABEL: &str = "SENTINEL_LABEL_FROM_THE_PEER";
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
    needles.push(LABEL);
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
fn the_scanner_sees_a_planted_sentinel() {
    // A negative control: a scan that cannot fail proves nothing.
    for needle in NEEDLES {
        assert_eq!(
            leaks_in(format!("x {needle} y").as_bytes(), &NEEDLES),
            vec![needle]
        );
    }
    assert!(leaks_in(b"clean text, 1/2 and ya29", &NEEDLES).is_empty());
}

#[test]
fn a_sync_in_every_shape_leaks_no_token_secret_or_peer_text() {
    let h = harness();
    let mut seen = 0_usize;
    let mut keep = |label: &str, o: Output| {
        assert_output_clean(label, &o);
        seen += 1;
        o
    };
    let small = ["--chunk", "50", "--seed", "7", "--no-progress"];
    let run = |extra: &[&str]| {
        let mut a: Vec<&str> = extra.to_vec();
        a.extend(small);
        h.run(&a)
    };

    // A sync before any scan is refused.
    let o = keep("refused sync", run(&["sync"]));
    assert_eq!(code(&o), 8);
    let o = keep("scan", run(&["scan", "--json"]));
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));

    let unread: Vec<u32> = h
        .gmail()
        .messages(ALL_MAIL)
        .iter()
        .filter(|m| !m.flags.contains(&"\\Seen"))
        .map(|m| m.uid)
        .collect();
    let uids = h.gmail().existing_uids(ALL_MAIL);
    h.gmail()
        .mutate(
            EMAIL,
            ALL_MAIL,
            &[
                Mutation::MarkSeen(unread[0]),
                Mutation::AddLabel(unread[1], LABEL.to_owned()),
                Mutation::Delete(uids[7]),
                Mutation::Append(9),
            ],
        )
        .expect("mutate");
    let o = keep("sync json", run(&["sync", "--json"]));
    let v = ok_json(&o);
    assert_eq!(v["report"]["status"]["sync"]["complete"], true);
    let o = keep("sync human", run(&["sync", "--verify"]));
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    keep("scan status", run(&["scan", "status", "--json"]));
    keep("scan status human", run(&["scan", "status"]));

    // Hostile and failing runs: the error texts are fixed words, never the peer's.
    let more = h.gmail().existing_uids(ALL_MAIL);
    h.gmail()
        .mutate(
            EMAIL,
            ALL_MAIL,
            &[Mutation::Delete(more[1]), Mutation::Delete(more[2])],
        )
        .expect("mutate");
    for poison in [SearchPoison::Truncated, SearchPoison::Garbage] {
        h.gmail().set_faults(vec![Fault::PoisonSearch(poison)]);
        let o = keep(&format!("{poison:?}"), run(&["sync", "--json"]));
        assert!(matches!(code(&o), 8 | 9), "{poison:?}");
        assert!(
            String::from_utf8_lossy(&o.stderr).len() < 2_000,
            "{poison:?}: a short fixed message"
        );
    }
    h.gmail().set_faults(vec![Fault::NoCondstore]);
    let o = keep("no condstore", run(&["sync"]));
    assert_eq!(code(&o), 8);
    h.gmail().set_faults(Vec::new());
    keep("healthy again", run(&["sync", "--json"]));

    assert!(seen >= 10, "the session ran: {seen} outputs checked");
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();

    // The files: no secret anywhere, the label text only inside the database (data), never in a side output.
    let files = files_to_scan(&h);
    assert!(files.iter().any(|p| p == &h.db), "the database is scanned");
    for p in &files {
        let bytes = std::fs::read(p).expect("read a file left by the commands");
        let leaked = leaks_in(&bytes, &NEEDLES);
        assert!(leaked.is_empty(), "{} leaks {leaked:?}", p.display());
        if p != &h.db && !p.to_string_lossy().contains("accounts.db") {
            assert!(
                leaks_in(&bytes, &[LABEL]).is_empty(),
                "{} holds the peer's label text",
                p.display()
            );
        }
    }
}
