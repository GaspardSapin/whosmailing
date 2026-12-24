//! Module `s7_12` of the `trash_cli` binary: after a slice Gmail still shows, the human output says how many
//! messages are still to move or to check and never says the run is "done" (security audit 30, finding S7-12). Three slices,
//! the first one stuck behind `ViewDelay(60_000)`; no JSON or wire change. Real time: the default waits of 1, 3 and 6 s.
//! No test passes `--real-account`.

use std::collections::BTreeMap;
use std::process::Output;

use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, GeneratedMessage, Locale, MessageLayout, Profile, TrashAllowed,
    TrashMoveMode,
};

use crate::support::{Harness, code, ok_json};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";

fn text(o: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn is_sent(m: &GeneratedMessage) -> bool {
    m.labels.iter().any(|l| l == "\\Sent")
}

#[test]
fn a_stuck_first_slice_of_three_reports_the_rest_as_still_to_move_or_check_and_not_done() {
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(MessageLayout::new(3_000, 4_500));
    let h = Harness::start(
        FakeConfig::default()
            .locale(Locale::En)
            .trash_move(TrashMoveMode::On)
            .account(account),
    );
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", text(&o).1);
    let o = h.run(&[
        "scan",
        "--chunk",
        "200",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o).1);

    // The busiest domain and the UIDs its default plan holds.
    let mut by: BTreeMap<String, Vec<GeneratedMessage>> = BTreeMap::new();
    for m in h.gmail().messages(ALL_MAIL) {
        if let Some(d) = m.expected_registrable.clone() {
            by.entry(d).or_default().push(m);
        }
    }
    let (domain, group) = by
        .into_iter()
        .max_by_key(|(d, v)| (v.len(), std::cmp::Reverse(d.clone())))
        .expect("messages");
    let uids: Vec<u32> = group
        .iter()
        .filter(|m| !m.flags.contains(&"\\Flagged") && !m.flags.contains(&"\\Draft") && !is_sent(m))
        .map(|m| m.uid)
        .collect();
    let total = u32::try_from(uids.len()).unwrap();
    assert!((20..=500).contains(&total), "{total} messages");
    let chunk = total.div_ceil(3);
    assert!(chunk * 2 < total, "three slices: {chunk} of {total}");

    let node = format!("domain={domain}");
    let v = ok_json(&h.run(&[
        "trash",
        "plan",
        "--group-by",
        "domain,sender",
        "--node",
        &node,
        "--json",
    ]));
    let batch = v["plan"]["batchId"].as_i64().unwrap().to_string();
    let confirm = v["plan"]["confirmCode"].as_str().unwrap().to_owned();
    let before = h.gmail().snapshot(EMAIL).expect("snapshot");

    h.gmail().set_faults(vec![Fault::ViewDelay(60_000)]);
    let chunk_text = chunk.to_string();
    let o = h.run(&[
        "trash",
        "apply",
        "--batch",
        &batch,
        "--confirm",
        &confirm,
        "--chunk",
        &chunk_text,
        "--seed",
        "7",
        "--no-progress",
    ]);
    let (out, err) = text(&o);
    assert_eq!(code(&o), 9, "{out}\n{err}");
    let rest = total - chunk;
    // The reason: what Gmail still shows, what is still to move or to check, never "done".
    assert!(
        err.contains(&format!("Gmail still shows {chunk} messages in All Mail")),
        "{err}"
    );
    assert!(
        err.contains(&format!("{rest} more messages still to move or to check")),
        "{err}"
    );
    assert!(
        err.contains("may already be in the Trash") && err.contains("it checks first"),
        "{err}"
    );
    assert!(!err.contains("done") && !err.contains("failed"), "{err}");
    // The report: not "done", and the count of what remains.
    assert!(out.contains("trash      not finished"), "{out}");
    assert!(
        out.contains(&format!(
            "remaining  {rest} messages still to move or to check"
        )),
        "{out}"
    );
    assert!(!out.contains("trash      done"), "{out}");
    // `status` lists what still waits.
    let o = h.run(&["trash", "status"]);
    let (status, _) = text(&o);
    assert_eq!(code(&o), 0);
    assert!(status.contains("WAITING"), "{status}");
    assert!(
        status
            .lines()
            .any(|l| l.split_whitespace().any(|w| w == rest.to_string())),
        "{status}"
    );
    // One slice was sent, no more.
    assert_eq!(h.gmail().move_records().len(), 1);

    h.gmail().set_faults(Vec::new());
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()));
    h.gmail()
        .assert_conservation(&before, &uids[..chunk as usize]);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
}
