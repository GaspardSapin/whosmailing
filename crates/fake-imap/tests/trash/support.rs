//! Helpers of the trash move suites: a fake with the write mode on, a connection that has `SELECT`ed All Mail, the
//! ids fetch and an independent writer of canonical UID sets (it does not share a line with the fake's own).

use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeGmail, MessageLayout, TrashMoveMode};

use crate::common::{ALL_MAIL, ME, Raw, last};

/// The decoded name of the Trash mailbox (English locale).
pub const TRASH: &str = "[Gmail]/Trash";

/// A fake whose All Mail holds `exists` generated messages among `uid_next - 1` UIDs, with the given write mode.
pub async fn fake_with(exists: u32, uid_next: u32, mode: TrashMoveMode) -> FakeGmail {
    FakeGmail::start(FakeConfig::default().trash_move(mode).account(
        FakeAccount::new(ME).with_scan_layout(MessageLayout::new(exists, uid_next).seed(3)),
    ))
    .await
    .expect("fake starts")
}

/// `fake_with(.., TrashMoveMode::On)`.
pub async fn trash_move_fake(exists: u32, uid_next: u32) -> FakeGmail {
    fake_with(exists, uid_next, TrashMoveMode::On).await
}

/// A logged-in connection that has `SELECT`ed `mailbox`.
pub async fn selected_mailbox(fake: &FakeGmail, mailbox: &str) -> Raw {
    let mut raw = Raw::logged_in(fake, ME).await;
    let reply = raw.cmd("S1", &format!("SELECT \"{mailbox}\"")).await;
    assert!(last(&reply).starts_with("S1 OK [READ-WRITE]"), "{reply:?}");
    raw
}

/// A logged-in connection that has `SELECT`ed All Mail.
pub async fn selected(fake: &FakeGmail) -> Raw {
    selected_mailbox(fake, ALL_MAIL).await
}

/// A logged-in connection that has `EXAMINE`d `mailbox`.
pub async fn examined_mailbox(fake: &FakeGmail, mailbox: &str) -> Raw {
    let mut raw = Raw::logged_in(fake, ME).await;
    let reply = raw.cmd("E1", &format!("EXAMINE \"{mailbox}\"")).await;
    assert!(last(&reply).starts_with("E1 OK [READ-ONLY]"), "{reply:?}");
    raw
}

/// The canonical text of ascending UIDs without repeats: `5,9:12`. Written here on purpose, apart from the fake's.
pub fn canon(uids: &[u32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < uids.len() {
        let mut j = i;
        while j + 1 < uids.len() && uids[j + 1] == uids[j] + 1 {
            j += 1;
        }
        parts.push(if j == i {
            uids[i].to_string()
        } else {
            format!("{}:{}", uids[i], uids[j])
        });
        i = j + 1;
    }
    parts.join(",")
}

/// One response of the ids fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdRow {
    pub seq: u32,
    pub uid: u32,
    pub msgid: u64,
    pub flags: Vec<String>,
}

/// Parses `* seq FETCH (UID u X-GM-MSGID m FLAGS (...) [MODSEQ (k)])`, `None` for any other shape.
pub fn parse_ids(line: &str) -> Option<IdRow> {
    let seq = line.strip_prefix("* ")?.split(' ').next()?.parse().ok()?;
    let rest = line.split_once(" FETCH (UID ")?.1;
    let uid = rest.split(' ').next()?.parse().ok()?;
    let msgid = rest
        .split_once(" X-GM-MSGID ")?
        .1
        .split(' ')
        .next()?
        .parse()
        .ok()?;
    let flags = rest
        .split_once(" FLAGS (")?
        .1
        .split_once(')')?
        .0
        .split(' ')
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect();
    Some(IdRow {
        seq,
        uid,
        msgid,
        flags,
    })
}

/// The command text (after the tag) of the ids fetch.
pub fn ids_command(set: &str) -> String {
    format!("UID FETCH {set} (UID X-GM-MSGID FLAGS)")
}

/// `UID FETCH <set> (UID X-GM-MSGID FLAGS)`: the parsed responses and the tagged line.
pub async fn ids(raw: &mut Raw, tag: &str, set: &str) -> (Vec<IdRow>, String) {
    let mut lines = raw.cmd(tag, &ids_command(set)).await;
    let tagged = lines.pop().expect("a tagged line");
    let rows = lines
        .iter()
        .map(|l| parse_ids(l).unwrap_or_else(|| panic!("an ids line, got {l:?}")))
        .collect();
    (rows, tagged)
}

/// `UID MOVE <set> "<dest>"`: every line up to the tagged one.
pub async fn uid_move(raw: &mut Raw, tag: &str, set: &str, dest: &str) -> Vec<String> {
    raw.cmd(tag, &format!("UID MOVE {set} \"{dest}\"")).await
}

/// The number of `* n EXPUNGE` lines and their numbers.
pub fn expunges(lines: &[String]) -> Vec<u32> {
    lines
        .iter()
        .filter_map(|l| l.strip_prefix("* ")?.strip_suffix(" EXPUNGE")?.parse().ok())
        .collect()
}

/// The text inside `[COPYUID ...]` of the answer, if there is one.
pub fn copyuid(lines: &[String]) -> Option<String> {
    lines.iter().find_map(|l| {
        let body = l.strip_prefix("* OK [COPYUID ")?;
        Some(body.split_once(']')?.0.to_owned())
    })
}

/// Whether running `f` panics (the oracle failing is what a test wants to see).
pub fn panics(f: impl FnOnce()) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err()
}
