//! The mutation overlay of a scan mailbox (spec 05 section 12, D19): what changes on the fake Gmail between
//! two syncs.
//!
//! The generated mailbox (`layout.rs`) never changes. On top of it sits an immutable `Overlay` snapshot that
//! holds only what differs: the current UID set (rebuilt after a delete or an append, about 0.2 MB at 1,000,000
//! messages), `UIDNEXT`, a new `UIDVALIDITY`, the mailbox `HIGHESTMODSEQ` and a sparse map of the messages that
//! were touched (read state, flags, labels, their own modseq). A mutation batch copies the snapshot, applies its
//! operations in order and swaps it in, so a command that already holds a snapshot always sees one consistent
//! state and a failed batch changes nothing.
//!
//! Modseq follows Gmail: every change but a delete moves `HIGHESTMODSEQ` up by one and stamps the touched
//! message with it (a no-op, such as marking a read message read, moves nothing). A delete moves it only when
//! `FakeConfig::expunge_bumps_modseq` is set, which is off by default because real Gmail may not, and the count
//! gate of the sync exists for that case. An untouched message keeps the deterministic modseq of step 4, at most
//! the `HIGHESTMODSEQ` the mailbox had before its first mutation.

use std::collections::{BTreeSet, HashMap};
use std::str::FromStr;
use std::sync::Arc;

use crate::imap::fetch::modseq_of;
use crate::layout::{MAX_UID_NEXT, ScanMailbox, UidSet};
use crate::mailstore::{GeneratedMessage, SplitMix};

/// The flag a read message carries.
const SEEN: &str = "\\Seen";
/// The flag of a starred message.
const FLAGGED: &str = "\\Flagged";
/// The label Gmail adds to a starred message.
const STARRED: &str = "\\Starred";
/// The flag of a draft message, and the label Gmail gives it with it.
const DRAFT: &str = "\\Draft";
/// The order flags are written in (the generator's order).
pub(crate) const FLAG_ORDER: [&str; 4] = ["\\Seen", "\\Answered", "\\Flagged", "\\Draft"];
/// The user labels a `MutationPlan` adds (four, so the label dictionary of the scanned database stays small).
pub(crate) const PLAN_LABELS: [&str; 4] = ["Plan A", "Plan B", "Plan C", "Plan D"];
/// A basis point is one 10,000th of the messages.
const BASIS_POINTS: u64 = 10_000;
/// Salt of the UID gaps of appended messages.
const APPEND_SALT: u64 = 0x5a17_a99e_0d15_ea5e;
/// Salt of the choice of the messages a plan touches.
const PLAN_SALT: u64 = 0x3c6e_f372_fe94_f82b;
/// Share, in percent, of appended UIDs that skip one UID (about a third, as the UIDs of a Gmail mailbox have gaps).
const APPEND_GAP_PERCENT: u64 = 36;
/// Longest label a mutation accepts, in bytes.
const MAX_LABEL_BYTES: usize = 512;
/// One in this many flag mutations of a plan stars or unstars the message instead of toggling its read state.
const STAR_EVERY: usize = 4;

/// What went wrong with a mutation, a plan or the lookup of the mailbox to mutate.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FakeError {
    /// No account of the fake has this address.
    #[error("no account with this address")]
    UnknownAccount,
    /// The account has no mailbox with this decoded name.
    #[error("no mailbox with this name")]
    UnknownMailbox,
    /// The mailbox exists but holds no generated messages.
    #[error("the mailbox has no scan layout")]
    NoScanLayout,
    /// The UID names no message of the mailbox (the batch is not applied).
    #[error("UID {0} does not exist in the mailbox")]
    UnknownUid(u32),
    /// Appending would push `UIDNEXT` past `MAX_UID_NEXT` (the batch is not applied).
    #[error("the UID space of the fake mailbox is full")]
    UidSpaceExhausted,
    /// `UIDVALIDITY` and `HIGHESTMODSEQ` are at least 1.
    #[error("UIDVALIDITY and HIGHESTMODSEQ must be at least 1")]
    InvalidCounter,
    /// An empty label, or one longer than 512 bytes.
    #[error("a label must hold 1 to 512 bytes")]
    InvalidLabel,
    /// A plan text that does not parse; the text says why.
    #[error("invalid mutation plan: {0}")]
    InvalidPlan(&'static str),
}

/// One change of the mailbox, as Gmail would show it after the user (or a rule) acted.
///
/// `MarkSeen`, `MarkUnseen`, `SetFlagged`, `SetDraft`, `AddLabel` and `RemoveLabel` need an existing UID
/// (`FakeError::UnknownUid` otherwise) and do nothing, and move no modseq, when the message is already in the
/// asked state.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mutation {
    /// Adds `\Seen`.
    MarkSeen(u32),
    /// Removes `\Seen`.
    MarkUnseen(u32),
    /// Adds or removes `\Flagged` and, as Gmail does, the `\Starred` label.
    SetFlagged(u32, bool),
    /// Adds or removes `\Draft` and, as the generator does for a draft, the `\Draft` label (spec 07 S7-8: the
    /// FLAGS of the ids fetch then carry `\Draft`).
    SetDraft(u32, bool),
    /// Adds a label (decoded text, system labels with their backslash).
    AddLabel(u32, String),
    /// Removes a label.
    RemoveLabel(u32, String),
    /// The message leaves the mailbox (deleted, or moved to Trash or Spam): its UID is gone for good and the
    /// sequence numbers above it shift down.
    Delete(u32),
    /// This many new messages arrive with the next UIDs (from `UIDNEXT`, with seeded gaps, so they stay sparse).
    Append(u32),
    /// The mailbox reports this `UIDVALIDITY` from now on (the messages themselves are unchanged).
    NewUidValidity(u32),
    /// The mailbox reports this `HIGHESTMODSEQ` from now on (to test the reset path: a lower value than the one
    /// a client stored). Later mutations count up from it.
    SetHighestModseq(u64),
}

/// A seeded recipe for a bench: what share of the messages changes and how many arrive. The same plan on the
/// same layout always gives the same mutations, so two fake processes agree.
///
/// Text form (for `fake-gmail --mutate`): `seed=7,flag_bp=100,label_bp=50,delete_bp=100,append=10000,uidvalidity=9`,
/// every key optional, the three `_bp` values summing to at most 10,000.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MutationPlan {
    /// Seed of the choice of the messages.
    pub seed: u64,
    /// Messages (in 1/10,000th of the mailbox) whose read state toggles; one in four is starred or unstarred
    /// instead.
    pub flag_bp: u16,
    /// Messages that get one of four plan labels.
    pub label_bp: u16,
    /// Messages that leave the mailbox.
    pub delete_bp: u16,
    /// Messages that arrive.
    pub append: u32,
    /// A new `UIDVALIDITY`, applied last.
    pub new_uidvalidity: Option<u32>,
}

impl FromStr for MutationPlan {
    type Err = FakeError;

    /// Parses the text form. Errors: `FakeError::InvalidPlan` for an empty text, an unknown or repeated key, a
    /// value that is not a number, a `UIDVALIDITY` of 0, or `_bp` values that sum to more than 10,000.
    fn from_str(text: &str) -> Result<MutationPlan, FakeError> {
        if text.trim().is_empty() {
            return Err(FakeError::InvalidPlan("the plan is empty"));
        }
        let mut plan = MutationPlan::default();
        let mut seen: Vec<&str> = Vec::new();
        for pair in text.split(',') {
            let (key, value) = pair
                .split_once('=')
                .ok_or(FakeError::InvalidPlan("every item is key=value"))?;
            let (key, value) = (key.trim(), value.trim());
            if seen.contains(&key) {
                return Err(FakeError::InvalidPlan("a key is repeated"));
            }
            seen.push(key);
            let bad = FakeError::InvalidPlan("a value is not a number in range");
            match key {
                "seed" => plan.seed = value.parse().map_err(|_| bad)?,
                "flag_bp" => plan.flag_bp = value.parse().map_err(|_| bad)?,
                "label_bp" => plan.label_bp = value.parse().map_err(|_| bad)?,
                "delete_bp" => plan.delete_bp = value.parse().map_err(|_| bad)?,
                "append" => plan.append = value.parse().map_err(|_| bad)?,
                "uidvalidity" => {
                    let v: u32 = value.parse().map_err(|_| bad)?;
                    if v == 0 {
                        return Err(FakeError::InvalidPlan("uidvalidity is at least 1"));
                    }
                    plan.new_uidvalidity = Some(v);
                }
                _ => return Err(FakeError::InvalidPlan("unknown key")),
            }
        }
        let sum = u64::from(plan.flag_bp) + u64::from(plan.label_bp) + u64::from(plan.delete_bp);
        if sum > BASIS_POINTS {
            return Err(FakeError::InvalidPlan("the _bp values sum to over 10000"));
        }
        Ok(plan)
    }
}

/// What a batch of mutations did (changes that were no-ops are not counted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MutationReport {
    /// Messages whose read state or `\Flagged` flag changed.
    pub flagged: u32,
    /// Messages whose label set changed through `AddLabel` or `RemoveLabel`.
    pub relabeled: u32,
    /// Messages that left the mailbox.
    pub deleted: u32,
    /// Messages that arrived.
    pub appended: u32,
    /// `HIGHESTMODSEQ` after the batch.
    pub highest_modseq: u64,
}

/// The counters the fake reports for a scan mailbox now (`EXAMINE` and `STATUS`, faults aside).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MailboxCounters {
    /// `EXISTS`.
    pub exists: u32,
    /// `UIDNEXT`.
    pub uid_next: u32,
    /// `UIDVALIDITY`.
    pub uid_validity: u32,
    /// `HIGHESTMODSEQ`; `None` when the mailbox never reports one.
    pub highest_modseq: Option<u64>,
}

/// What the mutations changed in a scan mailbox since it was built: the expected difference between two scans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxChanges {
    /// Generated messages that still exist and whose flags, labels or modseq changed, ascending.
    pub touched: Vec<u32>,
    /// Appended messages that still exist, ascending.
    pub appended: Vec<u32>,
    /// Generated messages that left the mailbox, ascending.
    pub deleted: Vec<u32>,
    /// A `UIDVALIDITY` set by a mutation.
    pub uid_validity: Option<u32>,
}

/// What a touched message differs in from the generated one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Touch {
    /// The mod-sequence of its last change.
    pub modseq: u64,
    /// `Some(v)`: `\Seen` is `v` and the generated message says otherwise.
    pub seen: Option<bool>,
    /// `Some(v)`: `\Flagged` is `v` and the generated message says otherwise.
    pub flagged: Option<bool>,
    /// `Some(v)`: `\Draft` is `v` and the generated message says otherwise.
    pub draft: Option<bool>,
    /// Labels the generated message lacks (never one it has).
    pub label_add: Vec<String>,
    /// Labels the generated message has and this one lost (never one it lacks).
    pub label_del: Vec<String>,
}

/// An immutable snapshot of everything that differs from the generated mailbox.
#[derive(Clone, Debug)]
pub(crate) struct Overlay {
    /// The UIDs that exist now.
    pub uids: Arc<UidSet>,
    /// `UIDNEXT`.
    pub uid_next: u32,
    /// A `UIDVALIDITY` set by a mutation.
    pub uid_validity: Option<u32>,
    /// `HIGHESTMODSEQ`, once a mutation moved or set it.
    pub highest_modseq: Option<u64>,
    /// The `HIGHESTMODSEQ` before the first mutation: the ceiling of the modseq of every untouched message.
    pub base_highest: Option<u64>,
    /// The messages that differ from the generated ones.
    pub touched: HashMap<u32, Touch>,
    /// Appended messages that still exist.
    pub appended: BTreeSet<u32>,
    /// Generated messages that left.
    pub deleted: BTreeSet<u32>,
    /// Whether any mutation was applied (until then the mailbox reports its configured counters).
    pub mutated: bool,
}

/// How a batch is applied.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    /// The `HIGHESTMODSEQ` the mailbox has before its first mutation.
    pub base_highest: u64,
    /// Whether a delete moves `HIGHESTMODSEQ`.
    pub expunge_bumps_modseq: bool,
}

impl Overlay {
    /// The overlay of a mailbox nothing happened to.
    pub(crate) fn pristine(uids: UidSet) -> Overlay {
        Overlay {
            uid_next: uids.uid_next(),
            uids: Arc::new(uids),
            uid_validity: None,
            highest_modseq: None,
            base_highest: None,
            touched: HashMap::new(),
            appended: BTreeSet::new(),
            deleted: BTreeSet::new(),
            mutated: false,
        }
    }

    /// The mod-sequence of a message: its own after a change, else the deterministic value of step 4 below the
    /// mailbox's first `HIGHESTMODSEQ` (`fallback_base` while nothing was mutated).
    pub(crate) fn modseq(&self, uid: u32, fallback_base: u64) -> u64 {
        match self.touched.get(&uid) {
            Some(touch) => touch.modseq,
            None => modseq_of(uid, self.base_highest.unwrap_or(fallback_base)),
        }
    }

    /// The message of `uid` as the mailbox holds it now, `None` when the UID does not exist.
    pub(crate) fn message(&self, scan: &ScanMailbox, uid: u32) -> Option<GeneratedMessage> {
        self.uids
            .contains(uid)
            .then(|| self.compose_full(scan, uid))
    }

    /// `compose` with the structure and its ground truth (the header, changes and digest paths do not read
    /// them and use `compose`).
    pub(crate) fn compose_full(&self, scan: &ScanMailbox, uid: u32) -> GeneratedMessage {
        let mut message = scan.generate_full(uid);
        if let Some(touch) = self.touched.get(&uid) {
            apply_touch(&mut message, touch);
        }
        message
    }

    /// The generated message of `uid` with its touch applied (existing or not).
    pub(crate) fn compose(&self, scan: &ScanMailbox, uid: u32) -> GeneratedMessage {
        let mut message = scan.generate(uid);
        if let Some(touch) = self.touched.get(&uid) {
            apply_touch(&mut message, touch);
        }
        message
    }

    /// Moves `HIGHESTMODSEQ` up by one and returns the new value.
    fn bump(&mut self) -> u64 {
        let next = self
            .highest_modseq
            .or(self.base_highest)
            .unwrap_or(1)
            .saturating_add(1);
        self.highest_modseq = Some(next);
        next
    }

    /// The UIDs the mutations touched, appended and deleted.
    pub(crate) fn changes(&self) -> MailboxChanges {
        MailboxChanges {
            touched: {
                let mut uids: Vec<u32> = self
                    .touched
                    .keys()
                    .copied()
                    .filter(|u| !self.appended.contains(u))
                    .collect();
                uids.sort_unstable();
                uids
            },
            appended: self.appended.iter().copied().collect(),
            deleted: self.deleted.iter().copied().collect(),
            uid_validity: self.uid_validity,
        }
    }
}

/// Puts a flag in or out, keeping the generator's order.
fn set_flag(flags: &mut Vec<&'static str>, flag: &'static str, on: bool) {
    flags.retain(|f| *f != flag);
    if on {
        flags.push(flag);
        flags.sort_by_key(|f| FLAG_ORDER.iter().position(|o| o == f).unwrap_or(usize::MAX));
    }
}

/// Applies a touch to a generated message.
fn apply_touch(message: &mut GeneratedMessage, touch: &Touch) {
    if let Some(seen) = touch.seen {
        set_flag(&mut message.flags, SEEN, seen);
    }
    if let Some(flagged) = touch.flagged {
        set_flag(&mut message.flags, FLAGGED, flagged);
    }
    if let Some(draft) = touch.draft {
        set_flag(&mut message.flags, DRAFT, draft);
    }
    message
        .labels
        .retain(|l| !touch.label_del.iter().any(|d| d == l));
    for label in &touch.label_add {
        if !message.labels.contains(label) {
            message.labels.push(label.clone());
        }
    }
}

/// Records that `label` is now present, relative to the generated message.
fn touch_add_label(touch: &mut Touch, base: &GeneratedMessage, label: &str) {
    if base.labels.iter().any(|l| l == label) {
        touch.label_del.retain(|l| l != label);
    } else if !touch.label_add.iter().any(|l| l == label) {
        touch.label_add.push(label.to_owned());
    }
}

/// Records that `label` is now absent, relative to the generated message.
fn touch_remove_label(touch: &mut Touch, base: &GeneratedMessage, label: &str) {
    if base.labels.iter().any(|l| l == label) {
        if !touch.label_del.iter().any(|l| l == label) {
            touch.label_del.push(label.to_owned());
        }
    } else {
        touch.label_add.retain(|l| l != label);
    }
}

/// Makes sure `uid` exists.
fn require(work: &Overlay, uid: u32) -> Result<(), FakeError> {
    if work.uids.contains(uid) {
        Ok(())
    } else {
        Err(FakeError::UnknownUid(uid))
    }
}

/// Sets or clears `\Seen`. Output: whether the message changed.
fn set_seen(work: &mut Overlay, scan: &ScanMailbox, uid: u32, on: bool) -> Result<bool, FakeError> {
    require(work, uid)?;
    if work.compose(scan, uid).flags.contains(&SEEN) == on {
        return Ok(false);
    }
    let base_seen = scan.generate(uid).flags.contains(&SEEN);
    let modseq = work.bump();
    let touch = work.touched.entry(uid).or_default();
    touch.seen = (on != base_seen).then_some(on);
    touch.modseq = modseq;
    Ok(true)
}

/// Sets or clears `\Flagged` and the `\Starred` label together. Output: whether the message changed.
fn set_flagged(
    work: &mut Overlay,
    scan: &ScanMailbox,
    uid: u32,
    on: bool,
) -> Result<bool, FakeError> {
    require(work, uid)?;
    let current = work.compose(scan, uid);
    let flag_matches = current.flags.contains(&FLAGGED) == on;
    let star_matches = current.labels.iter().any(|l| l == STARRED) == on;
    if flag_matches && star_matches {
        return Ok(false);
    }
    let base = scan.generate(uid);
    let base_flagged = base.flags.contains(&FLAGGED);
    let modseq = work.bump();
    let touch = work.touched.entry(uid).or_default();
    touch.flagged = (on != base_flagged).then_some(on);
    if on {
        touch_add_label(touch, &base, STARRED);
    } else {
        touch_remove_label(touch, &base, STARRED);
    }
    touch.modseq = modseq;
    Ok(true)
}

/// Sets or clears `\Draft` and the `\Draft` label together. Output: whether the message changed.
fn set_draft(
    work: &mut Overlay,
    scan: &ScanMailbox,
    uid: u32,
    on: bool,
) -> Result<bool, FakeError> {
    require(work, uid)?;
    let current = work.compose(scan, uid);
    let flag_matches = current.flags.contains(&DRAFT) == on;
    let label_matches = current.labels.iter().any(|l| l == DRAFT) == on;
    if flag_matches && label_matches {
        return Ok(false);
    }
    let base = scan.generate(uid);
    let base_draft = base.flags.contains(&DRAFT);
    let modseq = work.bump();
    let touch = work.touched.entry(uid).or_default();
    touch.draft = (on != base_draft).then_some(on);
    if on {
        touch_add_label(touch, &base, DRAFT);
    } else {
        touch_remove_label(touch, &base, DRAFT);
    }
    touch.modseq = modseq;
    Ok(true)
}

/// Adds or removes a label. Output: whether the message changed.
fn change_label(
    work: &mut Overlay,
    scan: &ScanMailbox,
    uid: u32,
    label: &str,
    add: bool,
) -> Result<bool, FakeError> {
    if label.is_empty() || label.len() > MAX_LABEL_BYTES {
        return Err(FakeError::InvalidLabel);
    }
    require(work, uid)?;
    let has = work.compose(scan, uid).labels.iter().any(|l| l == label);
    if has == add {
        return Ok(false);
    }
    let base = scan.generate(uid);
    let modseq = work.bump();
    let touch = work.touched.entry(uid).or_default();
    if add {
        touch_add_label(touch, &base, label);
    } else {
        touch_remove_label(touch, &base, label);
    }
    touch.modseq = modseq;
    Ok(true)
}

/// Applies `ops` in order to a copy of `start`. Output: the new overlay and what happened. An error drops the
/// copy: the batch leaves no trace.
pub(crate) fn apply(
    scan: &ScanMailbox,
    start: &Overlay,
    ops: &[Mutation],
    options: Options,
) -> Result<(Overlay, MutationReport), FakeError> {
    let mut work = start.clone();
    work.base_highest.get_or_insert(options.base_highest);
    let mut report = MutationReport::default();
    let mut uids_dirty = false;
    for op in ops {
        match op {
            Mutation::MarkSeen(uid) => {
                report.flagged += u32::from(set_seen(&mut work, scan, *uid, true)?);
            }
            Mutation::MarkUnseen(uid) => {
                report.flagged += u32::from(set_seen(&mut work, scan, *uid, false)?);
            }
            Mutation::SetFlagged(uid, on) => {
                report.flagged += u32::from(set_flagged(&mut work, scan, *uid, *on)?);
            }
            Mutation::SetDraft(uid, on) => {
                report.flagged += u32::from(set_draft(&mut work, scan, *uid, *on)?);
            }
            Mutation::AddLabel(uid, label) => {
                report.relabeled += u32::from(change_label(&mut work, scan, *uid, label, true)?);
            }
            Mutation::RemoveLabel(uid, label) => {
                report.relabeled += u32::from(change_label(&mut work, scan, *uid, label, false)?);
            }
            Mutation::Delete(uid) => {
                require(&work, *uid)?;
                Arc::make_mut(&mut work.uids).remove(*uid);
                uids_dirty = true;
                work.touched.remove(uid);
                if !work.appended.remove(uid) {
                    work.deleted.insert(*uid);
                }
                if options.expunge_bumps_modseq {
                    work.bump();
                }
                report.deleted += 1;
            }
            Mutation::Append(count) => {
                for _ in 0..*count {
                    let mut rng =
                        SplitMix(scan.layout().seed ^ APPEND_SALT ^ u64::from(work.uid_next));
                    let gap = u32::from(rng.below(100) < APPEND_GAP_PERCENT);
                    let uid = work.uid_next.saturating_add(gap);
                    if uid >= MAX_UID_NEXT {
                        return Err(FakeError::UidSpaceExhausted);
                    }
                    let uids = Arc::make_mut(&mut work.uids);
                    uids.grow(uid + 1);
                    uids.insert(uid);
                    uids_dirty = true;
                    work.uid_next = uid + 1;
                    let modseq = work.bump();
                    work.touched.insert(
                        uid,
                        Touch {
                            modseq,
                            ..Touch::default()
                        },
                    );
                    work.appended.insert(uid);
                    report.appended += 1;
                }
            }
            Mutation::NewUidValidity(value) => {
                if *value == 0 {
                    return Err(FakeError::InvalidCounter);
                }
                work.uid_validity = Some(*value);
            }
            Mutation::SetHighestModseq(value) => {
                if *value == 0 {
                    return Err(FakeError::InvalidCounter);
                }
                work.highest_modseq = Some(*value);
            }
        }
    }
    if uids_dirty {
        Arc::make_mut(&mut work.uids).refresh();
    }
    if !ops.is_empty() {
        work.mutated = true;
    }
    report.highest_modseq = work
        .highest_modseq
        .or(work.base_highest)
        .unwrap_or(options.base_highest);
    Ok((work, report))
}

/// Expands a plan into operations on the current state: disjoint sets of messages chosen by a seeded partial
/// shuffle of the existing UIDs, then the appends, then the new `UIDVALIDITY`.
pub(crate) fn plan_ops(
    plan: &MutationPlan,
    scan: &ScanMailbox,
    current: &Overlay,
) -> Vec<Mutation> {
    let mut pool = current.uids.to_vec();
    let total_messages = pool.len() as u64;
    let share = |bp: u16| {
        let bp = u64::from(bp).min(BASIS_POINTS);
        usize::try_from(total_messages * bp / BASIS_POINTS).unwrap_or(0)
    };
    let (flag_count, label_count, delete_count) = (
        share(plan.flag_bp),
        share(plan.label_bp),
        share(plan.delete_bp),
    );
    let chosen = (flag_count + label_count + delete_count).min(pool.len());
    let mut rng = SplitMix(plan.seed ^ PLAN_SALT);
    for i in 0..chosen {
        let span = u64::try_from(pool.len() - i).unwrap_or(1);
        let j = i + usize::try_from(rng.below(span)).unwrap_or(0);
        pool.swap(i, j);
    }
    let mut ops = Vec::with_capacity(chosen + 2);
    for (i, uid) in pool.iter().copied().take(chosen).enumerate() {
        let current_message = current.compose(scan, uid);
        if i < flag_count {
            if i % STAR_EVERY == STAR_EVERY - 1 {
                ops.push(Mutation::SetFlagged(
                    uid,
                    !current_message.flags.contains(&FLAGGED),
                ));
            } else if current_message.flags.contains(&SEEN) {
                ops.push(Mutation::MarkUnseen(uid));
            } else {
                ops.push(Mutation::MarkSeen(uid));
            }
        } else if i < flag_count + label_count {
            let label = PLAN_LABELS
                .get((i - flag_count) % PLAN_LABELS.len())
                .copied()
                .unwrap_or("Plan A");
            if current_message.labels.iter().any(|l| l == label) {
                ops.push(Mutation::RemoveLabel(uid, label.to_owned()));
            } else {
                ops.push(Mutation::AddLabel(uid, label.to_owned()));
            }
        } else {
            ops.push(Mutation::Delete(uid));
        }
    }
    if plan.append > 0 {
        ops.push(Mutation::Append(plan.append));
    }
    if let Some(value) = plan.new_uidvalidity {
        ops.push(Mutation::NewUidValidity(value));
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::MessageLayout;
    use std::collections::BTreeSet;

    const BASE: u64 = 601;

    fn options() -> Options {
        Options {
            base_highest: BASE,
            expunge_bumps_modseq: false,
        }
    }

    fn mailbox() -> ScanMailbox {
        MessageLayout::new(60, 100).seed(3).build()
    }

    /// A naive model of one message: the read and star state and the label set.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Model {
        seen: bool,
        flagged: bool,
        labels: BTreeSet<String>,
    }

    fn model_of(message: &GeneratedMessage) -> Model {
        Model {
            seen: message.flags.contains(&SEEN),
            flagged: message.flags.contains(&FLAGGED),
            labels: message.labels.iter().cloned().collect(),
        }
    }

    #[test]
    fn set_draft_moves_the_flag_and_the_label_together_and_only_on_a_real_change() {
        let scan = mailbox();
        let start = scan.snapshot();
        let uid = start
            .uids
            .to_vec()
            .into_iter()
            .find(|u| !scan.generate(*u).flags.contains(&DRAFT))
            .expect("a message that is not a draft");
        let (on, report) =
            apply(&scan, &start, &[Mutation::SetDraft(uid, true)], options()).expect("applies");
        assert_eq!((report.flagged, report.highest_modseq), (1, BASE + 1));
        let message = on.compose(&scan, uid);
        assert!(message.flags.contains(&DRAFT) && message.labels.iter().any(|l| l == DRAFT));
        // Already a draft: nothing changes and no modseq moves.
        let (same, report) =
            apply(&scan, &on, &[Mutation::SetDraft(uid, true)], options()).expect("applies");
        assert_eq!((report.flagged, report.highest_modseq), (0, BASE + 1));
        assert_eq!(same.compose(&scan, uid), message);
        // Back to the generated state.
        let (off, _) =
            apply(&scan, &on, &[Mutation::SetDraft(uid, false)], options()).expect("applies");
        let back = off.compose(&scan, uid);
        assert_eq!(back.flags, scan.generate(uid).flags);
        assert_eq!(back.labels, scan.generate(uid).labels);
        // An unknown UID is an error.
        assert!(
            apply(
                &scan,
                &start,
                &[Mutation::SetDraft(u32::MAX, true)],
                options()
            )
            .is_err()
        );
    }

    #[test]
    fn random_batches_agree_with_a_naive_model_and_count_modseq_per_real_change() {
        let scan = mailbox();
        let uids = scan.uids().to_vec();
        let mut models: HashMap<u32, Model> = uids
            .iter()
            .map(|u| (*u, model_of(&scan.generate(*u))))
            .collect();
        let mut state = scan.snapshot().as_ref().clone();
        let pool = [
            "\\Inbox",
            "Work",
            "Plan A",
            "Plan B",
            "\\Starred",
            "\\Important",
        ];
        let mut rng = SplitMix(0xfeed);
        let mut changes = 0u64;
        for round in 0..40 {
            let mut ops = Vec::new();
            for _ in 0..10 {
                let uid = uids
                    .get(usize::try_from(rng.below(uids.len() as u64)).unwrap_or(0))
                    .copied()
                    .unwrap_or(1);
                let label = pool
                    .get(usize::try_from(rng.below(pool.len() as u64)).unwrap_or(0))
                    .copied()
                    .unwrap_or("Work");
                let Some(model) = models.get_mut(&uid) else {
                    continue;
                };
                match rng.below(5) {
                    0 => {
                        changes += u64::from(!model.seen);
                        model.seen = true;
                        ops.push(Mutation::MarkSeen(uid));
                    }
                    1 => {
                        changes += u64::from(model.seen);
                        model.seen = false;
                        ops.push(Mutation::MarkUnseen(uid));
                    }
                    2 => {
                        let on = rng.below(2) == 0;
                        let star = model.labels.contains("\\Starred");
                        changes += u64::from(model.flagged != on || star != on);
                        model.flagged = on;
                        if on {
                            model.labels.insert("\\Starred".to_owned());
                        } else {
                            model.labels.remove("\\Starred");
                        }
                        ops.push(Mutation::SetFlagged(uid, on));
                    }
                    3 => {
                        changes += u64::from(model.labels.insert(label.to_owned()));
                        ops.push(Mutation::AddLabel(uid, label.to_owned()));
                    }
                    _ => {
                        changes += u64::from(model.labels.remove(label));
                        ops.push(Mutation::RemoveLabel(uid, label.to_owned()));
                    }
                }
            }
            let (next, report) = apply(&scan, &state, &ops, options()).expect("applies");
            state = next;
            assert_eq!(report.highest_modseq, BASE + changes, "round {round}");
        }
        for uid in uids {
            let message = state.compose(&scan, uid);
            assert_eq!(model_of(&message), models[&uid], "uid {uid}");
            // The flags stay in the generator's order and without duplicates.
            let positions: Vec<usize> = message
                .flags
                .iter()
                .filter_map(|f| FLAG_ORDER.iter().position(|o| o == f))
                .collect();
            assert!(
                positions.windows(2).all(|w| w[0] < w[1]),
                "{:?}",
                message.flags
            );
            assert_eq!(
                message.labels.len(),
                message.labels.iter().collect::<BTreeSet<_>>().len(),
                "no duplicate label"
            );
            // Touch invariants: additions are labels the generated message lacks, removals ones it has.
            if let Some(touch) = state.touched.get(&uid) {
                let base = scan.generate(uid);
                assert!(touch.label_add.iter().all(|l| !base.labels.contains(l)));
                assert!(touch.label_del.iter().all(|l| base.labels.contains(l)));
                assert!(touch.label_add.iter().all(|l| !touch.label_del.contains(l)));
            }
        }
    }

    #[test]
    fn the_untouched_modseq_is_the_step_four_value_below_the_first_highest() {
        let scan = mailbox();
        let (state, _) = apply(
            &scan,
            &scan.snapshot(),
            &[
                Mutation::MarkSeen(scan.uids().to_vec()[0]),
                Mutation::Append(3),
            ],
            options(),
        )
        .expect("applies");
        for uid in scan.uids().to_vec() {
            let modseq = state.modseq(uid, 5);
            assert!((1..=BASE + 1).contains(&modseq), "uid {uid}: {modseq}");
        }
        // A fresh overlay has no base: the caller's fallback is the ceiling.
        let fresh = scan.snapshot();
        assert_eq!(fresh.modseq(7, 40), modseq_of(7, 40));
        // Once mutated, the base the overlay captured wins over the caller's fallback.
        let untouched = scan.uids().to_vec().last().copied().unwrap_or(1);
        assert_eq!(state.modseq(untouched, 40), modseq_of(untouched, BASE));
    }

    #[test]
    fn appends_are_sparse_deterministic_and_bounded() {
        let scan = mailbox();
        let ops = [Mutation::Append(200)];
        let (a, report) = apply(&scan, &scan.snapshot(), &ops, options()).expect("applies");
        let (b, _) = apply(&scan, &scan.snapshot(), &ops, options()).expect("applies");
        assert_eq!(report.appended, 200);
        assert_eq!(a.appended, b.appended);
        assert_eq!(a.uid_next, b.uid_next);
        let list: Vec<u32> = a.appended.iter().copied().collect();
        assert!(list[0] >= 100);
        assert!(list.windows(2).all(|w| (1..=2).contains(&(w[1] - w[0]))));
        assert!(list.windows(2).any(|w| w[1] - w[0] == 2));
        assert_eq!(a.uid_next, list[list.len() - 1] + 1);
        assert_eq!(a.uids.len(), 260);
        assert_eq!(a.uids.uid_next(), a.uid_next);
        // The rank table was rebuilt: sequence numbers are the ranks.
        for (i, uid) in a.uids.to_vec().iter().enumerate() {
            assert_eq!(a.uids.seq(*uid), Some(u32::try_from(i).unwrap() + 1));
        }
        // The UID space has a ceiling.
        let (full, _) = apply(
            &scan,
            &scan.snapshot(),
            &[Mutation::SetHighestModseq(9)],
            options(),
        )
        .expect("applies");
        let mut edge = full.clone();
        edge.uid_next = MAX_UID_NEXT - 1;
        assert_eq!(
            apply(&scan, &edge, &[Mutation::Append(3)], options()).err(),
            Some(FakeError::UidSpaceExhausted)
        );
    }

    #[test]
    fn deletes_rebuild_the_rank_table_and_forget_the_touch() {
        let scan = mailbox();
        let uids = scan.uids().to_vec();
        let (state, _) = apply(
            &scan,
            &scan.snapshot(),
            &[
                Mutation::AddLabel(uids[10], "Plan A".to_owned()),
                Mutation::Delete(uids[10]),
                Mutation::Delete(uids[0]),
            ],
            options(),
        )
        .expect("applies");
        assert!(!state.touched.contains_key(&uids[10]));
        assert_eq!(state.uids.len(), 58);
        assert_eq!(state.uids.seq(uids[1]), Some(1));
        assert_eq!(state.uids.seq(uids[11]), Some(10));
        assert_eq!(
            state.deleted.iter().copied().collect::<Vec<_>>(),
            vec![uids[0], uids[10]]
        );
        assert_eq!(state.message(&scan, uids[0]), None);
        assert_eq!(state.uid_next, 100, "UIDNEXT never goes down");
    }

    #[test]
    fn plan_expansion_is_a_pure_function_of_the_seed_and_the_state() {
        let scan = MessageLayout::new(300, 500).seed(2).build();
        let plan = MutationPlan {
            seed: 4,
            flag_bp: 1000,
            label_bp: 500,
            delete_bp: 200,
            append: 3,
            new_uidvalidity: Some(8),
        };
        let a = plan_ops(&plan, &scan, &scan.snapshot());
        assert_eq!(a, plan_ops(&plan, &scan, &scan.snapshot()));
        assert_ne!(
            a,
            plan_ops(&MutationPlan { seed: 5, ..plan }, &scan, &scan.snapshot())
        );
        // 300 messages: 30 flags, 15 labels, 6 deletes, then the append and the new UIDVALIDITY.
        let kinds = |f: fn(&Mutation) -> bool| a.iter().filter(|m| f(m)).count();
        assert_eq!(
            kinds(|m| matches!(
                m,
                Mutation::MarkSeen(_) | Mutation::MarkUnseen(_) | Mutation::SetFlagged(..)
            )),
            30
        );
        assert_eq!(kinds(|m| matches!(m, Mutation::AddLabel(..))), 15);
        assert_eq!(kinds(|m| matches!(m, Mutation::Delete(_))), 6);
        assert_eq!(
            a[a.len() - 2..],
            [Mutation::Append(3), Mutation::NewUidValidity(8)]
        );
        // Every message is chosen at most once.
        let mut uids: Vec<u32> = a
            .iter()
            .filter_map(|m| match m {
                Mutation::MarkSeen(u)
                | Mutation::MarkUnseen(u)
                | Mutation::SetFlagged(u, _)
                | Mutation::AddLabel(u, _)
                | Mutation::Delete(u) => Some(*u),
                _ => None,
            })
            .collect();
        uids.sort_unstable();
        uids.dedup();
        assert_eq!(uids.len(), 51);
        // An empty mailbox and a plan over 100 % are harmless.
        let none = MessageLayout::new(0, 10).build();
        assert!(plan_ops(&plan, &none, &none.snapshot()).len() <= 2);
        let all = MutationPlan {
            flag_bp: 10_000,
            label_bp: 10_000,
            delete_bp: 10_000,
            ..MutationPlan::default()
        };
        assert_eq!(plan_ops(&all, &scan, &scan.snapshot()).len(), 300);
    }
}
