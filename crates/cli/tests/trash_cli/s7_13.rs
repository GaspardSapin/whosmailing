//! Module `s7_13` of the `trash_cli` binary: the dry run of a batch whose `Failed` items are in fact in the
//! Trash (the 0.9.0 outcome, QA-OBS-1) says how many items it left out, that they most likely reached the Trash and
//! that a confirmed run records them without sending anything. Human text only: the JSON is unchanged. Real time:
//! the default waits of 1, 3 and 6 s. No test passes `--real-account`.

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
fn a_dry_run_on_failed_items_that_are_in_the_trash_says_so_and_a_confirmed_run_records_them_silently()
 {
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

    // One slice, sent, and Gmail keeps showing it: every item ends `Failed` although the messages are in the Trash.
    h.gmail().set_faults(vec![Fault::ViewDelay(60_000)]);
    let one_slice = (total + 1).to_string();
    let apply = |extra: &[&str]| {
        let mut args = vec!["trash", "apply", "--batch", &batch, "--chunk", &one_slice];
        args.extend_from_slice(&["--seed", "7", "--no-progress"]);
        args.extend_from_slice(extra);
        h.run(&args)
    };
    let o = apply(&["--confirm", &confirm]);
    assert_eq!(code(&o), 9, "{:?}", text(&o));
    assert_eq!(h.gmail().move_records().len(), 1);
    h.gmail().set_faults(Vec::new());

    // The dry run: nothing checked, and it says what that means.
    let o = apply(&[]);
    let (out, err) = text(&o);
    assert_eq!(code(&o), 0, "{out}\n{err}");
    assert!(out.contains("checked    0 messages against Gmail"), "{out}");
    assert!(
        out.contains(&format!(
            "unchecked  {total} messages sent earlier and now absent from All Mail"
        )),
        "{out}"
    );
    assert!(out.contains("most likely reached the Trash"), "{out}");
    assert!(
        out.contains("records them as moved without sending anything"),
        "{out}"
    );
    // The JSON of the dry run carries no new key.
    let o = apply(&["--json"]);
    let json = ok_json(&o);
    let keys: Vec<&str> = json["report"]["verify"]
        .as_object()
        .expect("verify")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "checked",
            "gone",
            "protected",
            "sample",
            "verified",
            "verifiedBytes"
        ],
        "{keys:?}"
    );

    // The confirmed run records them and sends nothing.
    let o = apply(&["--confirm", &confirm]);
    let (out, err) = text(&o);
    assert_eq!(code(&o), 0, "{out}\n{err}");
    assert_eq!(h.gmail().move_records().len(), 1, "no second UID MOVE");

    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()));
    h.gmail().assert_conservation(&before, &uids);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
}
