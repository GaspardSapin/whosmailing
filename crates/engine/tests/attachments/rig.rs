//! What every attachments suite needs on top of the scan rig: a database that holds a complete scan, the options
//! of a pass, and the comparison of the database with the fake's ground truth.

#![allow(dead_code)]

pub use crate::common::*;

use whosmailing_engine::{AccountRef, EngineError, RunMode, ScanOptions, ScanReport};
use whosmailing_fake_imap::{
    ExpectedKind, FakeAccount, FakeConfig, GeneratedMessage, Locale, MessageLayout, MessageMix,
    Profile, StructureMix,
};
use whosmailing_model::{AttachKind, AttachSummary, Flags, Model};
use whosmailing_store::Store;

/// A fake whose `\All` mailbox holds `exists` messages among `uid_next - 1` UIDs; `hostile_percent` of the
/// structures are hostile (0 keeps the traffic realistic).
pub fn config(exists: u32, uid_next: u32, seed: u64, hostile_percent: u8) -> FakeConfig {
    let mix = MessageMix {
        structure: StructureMix {
            hostile_percent,
            ..StructureMix::default()
        },
        ..MessageMix::default()
    };
    FakeConfig::default().account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(exists, uid_next).seed(seed).mix(mix)),
    )
}

/// A signed-in rig whose first scan is complete.
pub async fn base(exists: u32, uid_next: u32, seed: u64, hostile_percent: u8) -> Env {
    let env = scan_env_with(config(exists, uid_next, seed, hostile_percent), |_| {}).await;
    let report = scan(&env, opts()).await.expect("the first scan");
    assert!(report.summary.complete, "the base must be a complete scan");
    env
}

/// The options of a pass: 50-row windows, 4 connections, a fixed shuffle.
pub fn pass_opts() -> ScanOptions {
    let mut o = opts();
    o.mode = RunMode::Attachments;
    o.attach_window_rows = 50;
    o
}

/// Runs a pass to its end.
pub async fn pass(env: &Env, o: ScanOptions) -> Result<ScanReport, EngineError> {
    env.engine
        .start_scan(AccountRef::Id(1), o)
        .await?
        .wait()
        .await
}

/// Ends a pass test: read-only, no password login, no body byte, the mailbox untouched.
pub async fn finish(env: Env, digest: u64) {
    env.fake.assert_no_body_bytes();
    env.fake
        .assert_mailbox_digest_unchanged(FAKE_ALL_MAIL, digest);
    env.finish().await;
}

/// The digest of the fake's mailbox now.
pub fn digest(env: &Env) -> u64 {
    env.fake.mailbox_digest(FAKE_ALL_MAIL).expect("digest")
}

fn kind_of(k: ExpectedKind) -> AttachKind {
    match k {
        ExpectedKind::Pdf => AttachKind::Pdf,
        ExpectedKind::Image => AttachKind::Image,
        ExpectedKind::Archive => AttachKind::Archive,
        _ => AttachKind::Other,
    }
}

/// What the pass must record for a generated message: the generator's own ground truth, clamped to the size.
pub fn expected_summary(m: &GeneratedMessage) -> AttachSummary {
    let mut s = AttachSummary::default();
    if m.expected_unreadable {
        return s;
    }
    for p in &m.expected_parts {
        s.add(kind_of(p.kind), p.decoded_bytes);
    }
    let total = s.total_bytes();
    let limit = u64::from(m.size);
    if total > limit {
        for b in &mut s.bytes {
            *b = u32::try_from(u128::from(*b) * u128::from(limit) / u128::from(total)).unwrap_or(0);
        }
    }
    s
}

/// The row of `uid` in mailbox 0.
fn row_of(model: &Model, uid: u32) -> usize {
    let c = model.columns();
    c.uid()
        .iter()
        .zip(c.src())
        .position(|(&u, &s)| u == uid && s == 0)
        .unwrap_or_else(|| panic!("uid {uid} missing"))
}

/// Every message in `uids` is scanned and equals the ground truth in `model`.
pub fn assert_scanned_equal_truth(env: &Env, model: &Model, uids: &[u32]) {
    let c = model.columns();
    for &uid in uids {
        let truth = env.fake.message(FAKE_ALL_MAIL, uid).expect("truth");
        let row = row_of(model, uid);
        let flags = c.flags()[row];
        assert!(flags & Flags::ATTACH_SCANNED != 0, "uid {uid} not scanned");
        let want = expected_summary(&truth);
        assert_eq!(
            flags & Flags::HAS_ATTACHMENT != 0,
            !want.is_empty(),
            "has_attachment of {uid} ({:?})",
            truth.structure_recipe
        );
        let got = model.attachments(u32::try_from(row).unwrap()).copied();
        assert_eq!(
            got.unwrap_or_default(),
            want,
            "summary of {uid} ({:?})",
            truth.structure_recipe
        );
    }
}

/// How many rows of the database are scanned, and how many hold attachments.
pub fn counts(env: &Env) -> (u64, u64, u64) {
    let c = Store::open_read_only(&env.db)
        .unwrap()
        .attachment_row_counts(0)
        .unwrap();
    (c.rows, c.scanned, c.with_attachments)
}

/// The fetches of the structure kind the fake logged.
pub fn structure_fetches(env: &Env) -> Vec<whosmailing_fake_imap::FetchRecord> {
    env.fake
        .fetch_log()
        .into_iter()
        .filter(|f| f.kind == whosmailing_fake_imap::FetchKind::Structure)
        .collect()
}
