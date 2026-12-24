//! The scan layout of a fake mailbox (spec 04 section 12): which UIDs exist, which message each one holds.
//!
//! `UID FETCH lo:hi` must find the existing UIDs of a range and the sequence number of each in O(range), for
//! mailboxes of up to a few million UIDs, so the set is a bitmap plus a rank table (one cumulative count per
//! 64-bit word). The UIDs are chosen by selection sampling (Knuth algorithm S) over a seeded stream: exactly
//! `exists` of `1..uid_next`, the same ones for the same seed, sparse like a real Gmail account.

use std::sync::{Arc, PoisonError, RwLock};

use crate::config::FakeMailbox;
use crate::mailstore::{GeneratedMessage, SCAN_KEY, SplitMix, generate_headers, generate_with};
use crate::mutate::{
    self, FakeError, MailboxChanges, Mutation, MutationPlan, MutationReport, Options, Overlay,
};
use crate::structure::StructureMix;

/// Messages in the pool of `GenMode::Fast`; message `uid` reuses entry `uid % FAST_POOL_SIZE`.
pub const FAST_POOL_SIZE: u32 = 8192;
/// Largest `uid_next` a layout accepts (a bigger value is clamped): the bitmap of 20 million UIDs is 2.5 MB.
pub const MAX_UID_NEXT: u32 = 20_000_001;
/// Bits in one bitmap word.
const WORD_BITS: u32 = u64::BITS;

/// How the messages of a layout are generated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GenMode {
    /// Every message is derived from a SHA-256 of the seed and its UID, with the full mix (sent, unread,
    /// labels, hostile headers).
    #[default]
    Rich,
    /// A pool of `FAST_POOL_SIZE` prebuilt messages reused by `uid % FAST_POOL_SIZE` (no hostile ones): the
    /// cheapest mode, for benchmarks at 1,000,000 messages.
    Fast,
}

/// The shares of the generated messages, in percent (values above 100 act as 100).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageMix {
    /// Messages carrying the `\Sent` label, whose party is their first `To` address.
    pub sent_percent: u8,
    /// Received messages without `\Seen` (sent messages and drafts are always seen).
    pub unread_percent: u8,
    /// Messages that hold a hostile header (see `HostileKind`). Ignored by `GenMode::Fast`.
    pub hostile_percent: u8,
    /// Most user labels per message (system labels come on top).
    pub max_labels: u8,
    /// The shares of the `BODYSTRUCTURE` recipes (spec 06 section 13).
    pub structure: StructureMix,
}

impl Default for MessageMix {
    fn default() -> MessageMix {
        MessageMix {
            sent_percent: 10,
            unread_percent: 10,
            hostile_percent: 2,
            max_labels: 3,
            structure: StructureMix::default(),
        }
    }
}

/// The shape of a scan mailbox: how many messages, in which UID space, how they are generated.
///
/// Spec 04 section 12 names the last field `gen`, a reserved word in edition 2024: it is `gen_mode` here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageLayout {
    /// Number of messages (`EXISTS`). Clamped to `uid_next - 1`.
    pub exists: u32,
    /// `UIDNEXT`: the messages take `exists` distinct UIDs of `1..uid_next`. Clamped to `1..=MAX_UID_NEXT`.
    pub uid_next: u32,
    /// Seed of the UID selection and of every message.
    pub seed: u64,
    /// The shares of sent, unread, hostile messages and labels.
    pub mix: MessageMix,
    /// Rich or Fast generation.
    pub gen_mode: GenMode,
}

impl MessageLayout {
    /// A layout with `exists` messages among `uid_next - 1` UIDs, seed 0, the default mix, Rich mode.
    pub fn new(exists: u32, uid_next: u32) -> MessageLayout {
        MessageLayout {
            exists,
            uid_next,
            seed: 0,
            mix: MessageMix::default(),
            gen_mode: GenMode::Rich,
        }
    }

    /// Sets the seed.
    #[must_use]
    pub fn seed(mut self, seed: u64) -> MessageLayout {
        self.seed = seed;
        self
    }

    /// Sets the mix.
    #[must_use]
    pub fn mix(mut self, mix: MessageMix) -> MessageLayout {
        self.mix = mix;
        self
    }

    /// Sets the generation mode.
    #[must_use]
    pub fn gen_mode(mut self, gen_mode: GenMode) -> MessageLayout {
        self.gen_mode = gen_mode;
        self
    }

    /// The layout with its counters made consistent: `1 <= uid_next <= MAX_UID_NEXT`, `exists < uid_next`,
    /// percentages at most 100.
    #[must_use]
    pub fn normalized(mut self) -> MessageLayout {
        self.uid_next = self.uid_next.clamp(1, MAX_UID_NEXT);
        self.exists = self.exists.min(self.uid_next - 1);
        self.mix.sent_percent = self.mix.sent_percent.min(100);
        self.mix.unread_percent = self.mix.unread_percent.min(100);
        self.mix.hostile_percent = self.mix.hostile_percent.min(100);
        self.mix.structure = self.mix.structure.normalized();
        self
    }

    /// Builds the UID set and, in Fast mode, the pool. Time: O(`uid_next`) for the set (about 10 ms per
    /// million UIDs) plus 8,192 generated messages in Fast mode.
    pub fn build(self) -> ScanMailbox {
        let layout = self.normalized();
        let uids = UidSet::sample(layout.exists, layout.uid_next, layout.seed);
        let pool = match layout.gen_mode {
            GenMode::Rich => Vec::new(),
            GenMode::Fast => {
                let mix = MessageMix {
                    hostile_percent: 0,
                    structure: StructureMix {
                        hostile_percent: 0,
                        ..layout.mix.structure
                    },
                    ..layout.mix
                };
                (0..FAST_POOL_SIZE)
                    .map(|i| generate_with(layout.seed, SCAN_KEY, &mix, i))
                    .collect()
            }
        };
        ScanMailbox {
            layout,
            pool,
            overlay: RwLock::new(Arc::new(Overlay::pristine(uids))),
        }
    }
}

/// The set of UIDs of a scan mailbox: a bitmap (bit `uid` of the word `uid / 64`) and, per word, the number of
/// set bits in the words before it.
#[derive(Clone, PartialEq, Eq)]
pub struct UidSet {
    words: Vec<u64>,
    ranks: Vec<u32>,
    count: u32,
    uid_next: u32,
}

impl std::fmt::Debug for UidSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UidSet")
            .field("len", &self.count)
            .field("uid_next", &self.uid_next)
            .finish_non_exhaustive()
    }
}

impl UidSet {
    /// Selects exactly `exists` of the UIDs `1..uid_next` (Knuth algorithm S over a splitmix64 stream seeded
    /// by `seed`). Both inputs are clamped as `MessageLayout::normalized` does.
    pub fn sample(exists: u32, uid_next: u32, seed: u64) -> UidSet {
        let uid_next = uid_next.clamp(1, MAX_UID_NEXT);
        let exists = exists.min(uid_next - 1);
        let word_count = usize::try_from(uid_next / WORD_BITS).unwrap_or(0) + 1;
        let mut words = vec![0u64; word_count];
        let mut rng = SplitMix(seed ^ 0x5bd1_e995_a5a5_a5a5);
        let mut needed = u64::from(exists);
        let mut remaining = u64::from(uid_next - 1);
        for uid in 1..uid_next {
            if needed > 0 && rng.below(remaining) < needed {
                if let Some(word) = words.get_mut(usize::try_from(uid / WORD_BITS).unwrap_or(0)) {
                    *word |= 1u64 << (uid % WORD_BITS);
                }
                needed -= 1;
            }
            remaining -= 1;
        }
        UidSet::from_words(words, uid_next)
    }

    /// A set from explicit UIDs (tests). UIDs of 0 or at least `uid_next` are ignored.
    pub fn from_uids(uids: &[u32], uid_next: u32) -> UidSet {
        let uid_next = uid_next.clamp(1, MAX_UID_NEXT);
        let mut words = vec![0u64; usize::try_from(uid_next / WORD_BITS).unwrap_or(0) + 1];
        for &uid in uids.iter().filter(|u| **u >= 1 && **u < uid_next) {
            if let Some(word) = words.get_mut(usize::try_from(uid / WORD_BITS).unwrap_or(0)) {
                *word |= 1u64 << (uid % WORD_BITS);
            }
        }
        UidSet::from_words(words, uid_next)
    }

    fn from_words(words: Vec<u64>, uid_next: u32) -> UidSet {
        let mut ranks = Vec::with_capacity(words.len());
        let mut total = 0u32;
        for word in &words {
            ranks.push(total);
            total += word.count_ones();
        }
        UidSet {
            words,
            ranks,
            count: total,
            uid_next,
        }
    }

    /// Adds a UID below `uid_next` (call `grow` first for a higher one); `true` when it was not in the set.
    /// The rank table is stale until `refresh`.
    pub(crate) fn insert(&mut self, uid: u32) -> bool {
        if uid == 0 || uid >= self.uid_next {
            return false;
        }
        let Some(word) = self
            .words
            .get_mut(usize::try_from(uid / WORD_BITS).unwrap_or(usize::MAX))
        else {
            return false;
        };
        let bit = 1u64 << (uid % WORD_BITS);
        let added = *word & bit == 0;
        *word |= bit;
        self.count += u32::from(added);
        added
    }

    /// Removes a UID; `true` when it was in the set. The rank table is stale until `refresh`.
    pub(crate) fn remove(&mut self, uid: u32) -> bool {
        let Some(word) = self
            .words
            .get_mut(usize::try_from(uid / WORD_BITS).unwrap_or(usize::MAX))
        else {
            return false;
        };
        let bit = 1u64 << (uid % WORD_BITS);
        let removed = *word & bit != 0;
        *word &= !bit;
        self.count -= u32::from(removed);
        removed
    }

    /// Raises `uid_next` (the bitmap grows with it). The rank table is stale until `refresh`.
    pub(crate) fn grow(&mut self, uid_next: u32) {
        let uid_next = uid_next.clamp(self.uid_next, MAX_UID_NEXT);
        let words = usize::try_from(uid_next / WORD_BITS).unwrap_or(0) + 1;
        if words > self.words.len() {
            self.words.resize(words, 0);
        }
        self.uid_next = uid_next;
    }

    /// Rebuilds the rank table and the count after `insert`, `remove` and `grow`.
    pub(crate) fn refresh(&mut self) {
        self.ranks.clear();
        let mut total = 0u32;
        for word in &self.words {
            self.ranks.push(total);
            total += word.count_ones();
        }
        self.count = total;
    }

    /// Number of UIDs in the set.
    pub fn len(&self) -> u32 {
        self.count
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// `UIDNEXT` of the set (every UID is below it).
    pub fn uid_next(&self) -> u32 {
        self.uid_next
    }

    /// Whether the UID exists.
    pub fn contains(&self, uid: u32) -> bool {
        self.words
            .get(usize::try_from(uid / WORD_BITS).unwrap_or(usize::MAX))
            .is_some_and(|w| w & (1u64 << (uid % WORD_BITS)) != 0)
    }

    /// The sequence number (1-based rank among the existing UIDs) of a UID, `None` when it does not exist.
    pub fn seq(&self, uid: u32) -> Option<u32> {
        let index = usize::try_from(uid / WORD_BITS).ok()?;
        let word = *self.words.get(index)?;
        let bit = uid % WORD_BITS;
        if word & (1u64 << bit) == 0 {
            return None;
        }
        let below = (word & ((1u64 << bit) - 1)).count_ones();
        Some(self.ranks.get(index).copied()?.saturating_add(below) + 1)
    }

    /// The existing UIDs of `lo..=hi` in ascending order, each with its sequence number. O(`hi - lo` / 64 +
    /// hits). An empty or reversed range yields nothing.
    pub fn range(&self, lo: u32, hi: u32) -> UidRange<'_> {
        UidRange {
            set: self,
            next: u64::from(lo.max(1)),
            end: u64::from(hi.min(self.uid_next.saturating_sub(1))),
        }
    }

    /// The UIDs this set holds that `newer` no longer holds, ascending, each with its sequence number **in this
    /// set** (what a session that still sees this set has to expunge). Word by word, so a million-message mailbox
    /// costs a pass over its bitmap, not over its UIDs.
    pub(crate) fn removed_in(&self, newer: &UidSet) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for (index, word) in self.words.iter().enumerate() {
            let kept = newer.words.get(index).copied().unwrap_or(0);
            let mut gone = word & !kept;
            while gone != 0 {
                let bit = gone.trailing_zeros();
                gone &= gone - 1;
                let uid = u32::try_from(index)
                    .unwrap_or(u32::MAX)
                    .saturating_mul(WORD_BITS)
                    .saturating_add(bit);
                if let Some(seq) = self.seq(uid) {
                    out.push((uid, seq));
                }
            }
        }
        out
    }

    /// Every UID, ascending (4 bytes each: use it in tests, not on a 20-million set).
    pub fn to_vec(&self) -> Vec<u32> {
        self.range(1, u32::MAX).map(|(uid, _)| uid).collect()
    }

    /// Heap bytes the set holds.
    pub fn heap_bytes(&self) -> usize {
        self.words.len() * size_of::<u64>() + self.ranks.len() * size_of::<u32>()
    }
}

/// The iterator of `UidSet::range`: `(uid, seq)` pairs.
#[derive(Debug)]
pub struct UidRange<'a> {
    set: &'a UidSet,
    next: u64,
    end: u64,
}

impl Iterator for UidRange<'_> {
    type Item = (u32, u32);

    fn next(&mut self) -> Option<(u32, u32)> {
        let width = u64::from(WORD_BITS);
        while self.next <= self.end {
            let index = usize::try_from(self.next / width).ok()?;
            let bit = u32::try_from(self.next % width).ok()?;
            let word = *self.set.words.get(index)? & (u64::MAX << bit);
            if word == 0 {
                self.next = (self.next / width + 1) * width;
                continue;
            }
            let found = u64::from(word.trailing_zeros()) + (self.next / width) * width;
            if found > self.end {
                self.next = self.end + 1;
                return None;
            }
            self.next = found + 1;
            let uid = u32::try_from(found).ok()?;
            let seq = self.set.seq(uid)?;
            return Some((uid, seq));
        }
        None
    }
}

/// A message `ScanMailbox::move_out` took out of the mailbox.
#[derive(Clone, Debug)]
pub(crate) struct Moved {
    /// Its UID in the mailbox.
    pub uid: u32,
    /// The sequence number the `EXPUNGE` line of its removal carries (the messages before it in this batch are
    /// already gone, so it is its rank at the start minus the number removed before it).
    pub expunge_seq: u32,
    /// The message as the mailbox held it (no structure).
    pub message: GeneratedMessage,
}

/// A built scan mailbox: the layout, its generated messages (the UID set, in Fast mode the pool) and the
/// mutation overlay on top of them. Shared by `Arc`.
///
/// `exists`, `uid_next`, `uids`, `message`, `current_message` and `digest` describe the mailbox **now**, overlay
/// included; `layout()` is the generated base. Mutations go through `FakeGmail::mutate`.
pub struct ScanMailbox {
    layout: MessageLayout,
    pool: Vec<GeneratedMessage>,
    /// The current state; readers clone the `Arc` and work on a consistent snapshot without holding the lock.
    overlay: RwLock<Arc<Overlay>>,
}

impl std::fmt::Debug for ScanMailbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanMailbox")
            .field("layout", &self.layout)
            .field("exists", &self.exists())
            .finish_non_exhaustive()
    }
}

impl PartialEq for ScanMailbox {
    fn eq(&self, other: &ScanMailbox) -> bool {
        self.layout == other.layout
    }
}

impl Eq for ScanMailbox {}

impl ScanMailbox {
    /// The (normalized) layout the mailbox was generated from, before any mutation.
    pub fn layout(&self) -> &MessageLayout {
        &self.layout
    }

    /// The current state. Cheap (one reference count); the snapshot never changes.
    pub(crate) fn snapshot(&self) -> Arc<Overlay> {
        Arc::clone(&self.overlay.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The UIDs that exist now (a snapshot: later mutations do not change it).
    pub fn uids(&self) -> Arc<UidSet> {
        Arc::clone(&self.snapshot().uids)
    }

    /// Number of messages now (`EXISTS`).
    pub fn exists(&self) -> u32 {
        self.snapshot().uids.len()
    }

    /// `UIDNEXT` now.
    pub fn uid_next(&self) -> u32 {
        self.snapshot().uid_next
    }

    /// `HIGHESTMODSEQ` the mailbox had before its first mutation (`10 * exists + 1` of the layout).
    pub fn base_highest_modseq(&self) -> u64 {
        u64::from(self.layout.exists) * 10 + 1
    }

    /// The message of an existing UID as the mailbox holds it now (generated, then the mutations), `None`
    /// when the UID does not exist. The ground truth of a test.
    pub fn current_message(&self, uid: u32) -> Option<GeneratedMessage> {
        self.snapshot().message(self, uid)
    }

    /// The same as `current_message`.
    pub fn message(&self, uid: u32) -> Option<GeneratedMessage> {
        self.current_message(uid)
    }

    /// What the mutations changed since the mailbox was built.
    pub fn changes(&self) -> MailboxChanges {
        self.snapshot().changes()
    }

    /// Generates the message of `uid` as the layout defines it, whether it exists or not and whatever the
    /// mutations did, **without its structure** (the header, changes and digest paths never read it).
    pub(crate) fn generate(&self, uid: u32) -> GeneratedMessage {
        match self.layout.gen_mode {
            GenMode::Rich => generate_headers(self.layout.seed, SCAN_KEY, &self.layout.mix, uid),
            GenMode::Fast => {
                let slot = usize::try_from(uid % FAST_POOL_SIZE).unwrap_or(0);
                match self.pool.get(slot) {
                    Some(base) => GeneratedMessage {
                        uid,
                        gm_msgid: (1u64 << 60)
                            | (u64::from(uid) << 20)
                            | (base.gm_msgid & 0xf_ffff),
                        gm_thrid: (1u64 << 60) | (u64::from(uid >> 2) << 20),
                        ..base.headers_only()
                    },
                    None => generate_headers(self.layout.seed, SCAN_KEY, &self.layout.mix, uid),
                }
            }
        }
    }

    /// The same as `generate`, structure and ground truth included.
    pub(crate) fn generate_full(&self, uid: u32) -> GeneratedMessage {
        match self.layout.gen_mode {
            GenMode::Rich => generate_with(self.layout.seed, SCAN_KEY, &self.layout.mix, uid),
            GenMode::Fast => {
                let slot = usize::try_from(uid % FAST_POOL_SIZE).unwrap_or(0);
                match self.pool.get(slot) {
                    Some(base) => GeneratedMessage {
                        uid,
                        gm_msgid: (1u64 << 60)
                            | (u64::from(uid) << 20)
                            | (base.gm_msgid & 0xf_ffff),
                        gm_thrid: (1u64 << 60) | (u64::from(uid >> 2) << 20),
                        ..base.clone()
                    },
                    None => generate_with(self.layout.seed, SCAN_KEY, &self.layout.mix, uid),
                }
            }
        }
    }

    /// The wire text of the `BODYSTRUCTURE` value of `uid` as the layout defines it (a Fast mailbox copies the
    /// pool entry's structure and nothing else).
    pub(crate) fn structure_of(&self, uid: u32) -> Vec<u8> {
        if self.layout.gen_mode == GenMode::Fast {
            let slot = usize::try_from(uid % FAST_POOL_SIZE).unwrap_or(0);
            if let Some(base) = self.pool.get(slot) {
                return base.structure.clone();
            }
        }
        self.generate_full(uid).structure
    }

    /// Applies a batch of mutations atomically (all or nothing).
    pub(crate) fn mutate(
        &self,
        ops: &[Mutation],
        options: Options,
    ) -> Result<MutationReport, FakeError> {
        self.mutate_with(|_| ops.to_vec(), options)
    }

    /// Expands a plan on the current state and applies it atomically.
    pub(crate) fn mutate_plan(
        &self,
        plan: &MutationPlan,
        options: Options,
    ) -> Result<MutationReport, FakeError> {
        self.mutate_with(|current| mutate::plan_ops(plan, self, current), options)
    }

    /// Takes the write lock, builds the operations from the current state, applies them to a copy and swaps it
    /// in. Mutations are therefore serialized and each sees the result of the previous one.
    fn mutate_with(
        &self,
        build: impl FnOnce(&Overlay) -> Vec<Mutation>,
        options: Options,
    ) -> Result<MutationReport, FakeError> {
        let mut guard = self.overlay.write().unwrap_or_else(PoisonError::into_inner);
        let ops = build(&guard);
        let (next, report) = mutate::apply(self, &guard, &ops, options)?;
        *guard = Arc::new(next);
        Ok(report)
    }

    /// Takes the messages of `wanted` that exist out of the mailbox (the move of the Trash: they are
    /// deleted here and the caller puts them in Trash). `wanted` is ascending and without repeats; a UID that
    /// does not exist is skipped, and `limit` keeps only the first existing ones. Nothing happens, not even a
    /// counter, when no UID is left. The whole batch is one atomic overlay swap under the write lock, so a command
    /// that runs meanwhile sees the mailbox before or after it, never half of it.
    ///
    /// Output: the removed messages in ascending UID order. Errors: only `FakeError::UidSpaceExhausted`-style
    /// failures of `mutate::apply`, none for a delete.
    pub(crate) fn move_out(
        &self,
        wanted: &[u32],
        limit: Option<usize>,
        options: Options,
    ) -> Result<Vec<Moved>, FakeError> {
        let mut guard = self.overlay.write().unwrap_or_else(PoisonError::into_inner);
        let present: Vec<u32> = wanted
            .iter()
            .copied()
            .filter(|uid| guard.uids.contains(*uid))
            .take(limit.unwrap_or(usize::MAX))
            .collect();
        if present.is_empty() {
            return Ok(Vec::new());
        }
        let moved: Vec<Moved> = present
            .iter()
            .enumerate()
            .map(|(removed_before, uid)| Moved {
                uid: *uid,
                expunge_seq: guard
                    .uids
                    .seq(*uid)
                    .unwrap_or(1)
                    .saturating_sub(u32::try_from(removed_before).unwrap_or(u32::MAX)),
                message: guard.compose(self, *uid),
            })
            .collect();
        let ops: Vec<Mutation> = present.iter().map(|uid| Mutation::Delete(*uid)).collect();
        let (next, _) = mutate::apply(self, &guard, &ops, options)?;
        *guard = Arc::new(next);
        Ok(moved)
    }

    /// Replaces the counters of a mailbox with the ones the mutations moved. Nothing changes while no mutation
    /// was applied, so a counter set by hand on a fresh mailbox (a hostile value) is still what is reported.
    pub(crate) fn apply_counters(&self, mailbox: &mut FakeMailbox) {
        let state = self.snapshot();
        if !state.mutated {
            return;
        }
        mailbox.messages = state.uids.len();
        mailbox.uid_next = state.uid_next;
        if let Some(validity) = state.uid_validity {
            mailbox.uid_validity = validity;
        }
        if let Some(modseq) = state.highest_modseq {
            mailbox.highest_modseq = Some(modseq);
        }
    }

    /// A hash of the UIDs, flags and labels of every message (FNV-1a over their text): equal before and after
    /// a scan proves the scan changed no flag and no label; a mutation changes it. O(`exists`) message
    /// generations.
    pub fn digest(&self) -> u64 {
        const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
        let state = self.snapshot();
        let mut hash = FNV_OFFSET;
        let mut eat = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(FNV_PRIME);
            }
        };
        for (uid, _) in state.uids.range(1, u32::MAX) {
            let message = state.compose(self, uid);
            eat(&uid.to_le_bytes());
            for flag in &message.flags {
                eat(flag.as_bytes());
                eat(&[0]);
            }
            eat(&[1]);
            for label in &message.labels {
                eat(label.as_bytes());
                eat(&[0]);
            }
            eat(&[2]);
        }
        hash
    }

    /// Heap bytes held by the UID set, the pool and the overlay (an estimate: the pool counts its header and
    /// label text, a touched message about 128 bytes).
    pub fn heap_bytes(&self) -> usize {
        const TOUCH_BYTES: usize = 128;
        let state = self.snapshot();
        state.uids.heap_bytes()
            + state.touched.len() * TOUCH_BYTES
            + self
                .pool
                .iter()
                .map(|m| {
                    size_of::<GeneratedMessage>()
                        + m.header.len()
                        + m.labels
                            .iter()
                            .map(|l| l.len() + size_of::<String>())
                            .sum::<usize>()
                        + m.expected_party.as_ref().map_or(0, String::len)
                        + m.expected_registrable.as_ref().map_or(0, String::len)
                        + m.structure.len()
                        + m.expected_parts.len() * size_of::<crate::structure::ExpectedPart>()
                })
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_picks_exactly_exists_distinct_uids_in_range() {
        for (exists, next) in [
            (0, 1),
            (0, 10),
            (1, 2),
            (9, 10),
            (500, 777),
            (12_000, 20_000),
        ] {
            let set = UidSet::sample(exists, next, 3);
            let uids = set.to_vec();
            assert_eq!(
                uids.len(),
                usize::try_from(exists).unwrap(),
                "{exists}/{next}"
            );
            assert_eq!(set.len(), exists);
            assert!(uids.windows(2).all(|w| w[0] < w[1]));
            assert!(uids.iter().all(|u| (1..next).contains(u)));
        }
    }

    #[test]
    fn full_set_when_exists_fills_the_space() {
        let set = UidSet::sample(100, 101, 9);
        assert_eq!(set.to_vec(), (1..=100).collect::<Vec<u32>>());
    }

    #[test]
    fn selection_is_deterministic_and_seed_sensitive_and_sparse() {
        let a = UidSet::sample(1000, 1500, 1);
        assert_eq!(a, UidSet::sample(1000, 1500, 1));
        assert_ne!(a, UidSet::sample(1000, 1500, 2));
        let uids = a.to_vec();
        // Real gaps exist and the set is not a prefix.
        assert!(uids.windows(2).any(|w| w[1] - w[0] > 1));
        assert!(uids.last().copied().unwrap_or(0) > 1400);
    }

    #[test]
    fn selection_is_roughly_uniform() {
        let set = UidSet::sample(10_000, 20_000, 77);
        let first_half = set.range(1, 10_000).count();
        assert!((4_500..=5_500).contains(&first_half), "{first_half}");
    }

    #[test]
    fn seq_is_the_one_based_rank_and_contains_agrees() {
        let set = UidSet::sample(3_000, 4_500, 5);
        let uids = set.to_vec();
        for (i, uid) in uids.iter().enumerate() {
            assert_eq!(set.seq(*uid), Some(u32::try_from(i).unwrap() + 1));
            assert!(set.contains(*uid));
        }
        let missing = (1..4_500u32).filter(|u| !uids.contains(u)).take(200);
        for uid in missing {
            assert_eq!(set.seq(uid), None);
            assert!(!set.contains(uid));
        }
        assert_eq!(set.seq(0), None);
        assert_eq!(set.seq(4_500), None);
        assert_eq!(set.seq(u32::MAX), None);
    }

    #[test]
    fn range_matches_a_naive_filter_on_every_boundary() {
        let set = UidSet::from_uids(&[1, 2, 63, 64, 65, 127, 128, 129, 1000], 1001);
        let all = set.to_vec();
        for lo in [
            0u32, 1, 2, 3, 63, 64, 65, 66, 127, 128, 129, 130, 999, 1000, 1001,
        ] {
            for hi in [
                0u32,
                1,
                2,
                63,
                64,
                65,
                127,
                128,
                129,
                999,
                1000,
                1001,
                u32::MAX,
            ] {
                let got: Vec<u32> = set.range(lo, hi).map(|(u, _)| u).collect();
                let want: Vec<u32> = all
                    .iter()
                    .copied()
                    .filter(|u| *u >= lo && *u <= hi)
                    .collect();
                assert_eq!(got, want, "{lo}..={hi}");
                for (uid, seq) in set.range(lo, hi) {
                    let rank = all.iter().position(|u| *u == uid).unwrap();
                    assert_eq!(usize::try_from(seq).unwrap(), rank + 1);
                }
            }
        }
    }

    #[test]
    fn edits_keep_count_and_ranks_in_step_after_a_refresh() {
        let mut set = UidSet::from_uids(&[3, 64, 65, 900], 1000);
        assert!(set.remove(64));
        assert!(!set.remove(64), "already gone");
        assert!(!set.remove(5), "never there");
        assert!(!set.remove(u32::MAX), "far outside the bitmap");
        assert!(set.insert(70));
        assert!(!set.insert(70), "already there");
        assert!(!set.insert(0) && !set.insert(1000), "outside 1..uid_next");
        set.grow(5000);
        assert_eq!(set.uid_next(), 5000);
        assert!(set.insert(4999) && set.insert(1000));
        set.refresh();
        assert_eq!(set.to_vec(), vec![3, 65, 70, 900, 1000, 4999]);
        assert_eq!(set.len(), 6);
        for (i, uid) in set.to_vec().iter().enumerate() {
            assert_eq!(set.seq(*uid), Some(u32::try_from(i).unwrap() + 1));
        }
        // Growing never shrinks and is clamped to the layout ceiling.
        set.grow(10);
        assert_eq!(set.uid_next(), 5000);
        set.grow(u32::MAX);
        assert_eq!(set.uid_next(), MAX_UID_NEXT);
    }

    #[test]
    fn a_built_mailbox_has_a_pristine_overlay_until_it_is_mutated() {
        let mailbox = MessageLayout::new(50, 90).seed(2).build();
        assert_eq!((mailbox.exists(), mailbox.uid_next()), (50, 90));
        assert_eq!(mailbox.base_highest_modseq(), 501);
        let mut counters = FakeMailbox::new("x").with_messages(7).with_uid_validity(5);
        mailbox.apply_counters(&mut counters);
        assert_eq!(
            (counters.messages, counters.uid_next, counters.uid_validity),
            (7, 8, 5)
        );
        assert_eq!(mailbox.current_message(0), None);
        let uid = mailbox.uids().to_vec()[0];
        assert_eq!(mailbox.current_message(uid), mailbox.message(uid));
        assert_eq!(mailbox.changes().touched, Vec::<u32>::new());
    }

    #[test]
    fn removed_in_lists_what_left_with_the_old_sequence_numbers() {
        let old = UidSet::from_uids(&[1, 3, 64, 65, 70, 200], 300);
        let newer = UidSet::from_uids(&[1, 65, 200], 300);
        assert_eq!(old.removed_in(&newer), [(3, 2), (64, 3), (70, 5)]);
        assert!(old.removed_in(&old).is_empty());
        // A UID the newer set never had a word for counts as removed.
        let tiny = UidSet::from_uids(&[1], 10);
        assert_eq!(old.removed_in(&tiny).len(), 5);
    }

    #[test]
    fn move_out_takes_the_existing_uids_in_order_and_numbers_the_expunges() {
        let mailbox = MessageLayout::new(20, 40).seed(6).build();
        let uids = mailbox.uids().to_vec();
        let options = Options {
            base_highest: mailbox.base_highest_modseq(),
            expunge_bumps_modseq: false,
        };
        let wanted = [uids[2], 9_999, uids[5], uids[6]];
        let wanted_sorted: Vec<u32> = {
            let mut w = wanted.to_vec();
            w.sort_unstable();
            w
        };
        let moved = mailbox.move_out(&wanted_sorted, None, options).unwrap();
        let got: Vec<(u32, u32)> = moved.iter().map(|m| (m.uid, m.expunge_seq)).collect();
        // Ranks 3, 6 and 7 at the start; each earlier removal shifts the next down by one.
        assert_eq!(got, vec![(uids[2], 3), (uids[5], 5), (uids[6], 5)]);
        assert_eq!(mailbox.exists(), 17);
        assert!(moved.iter().all(|m| m.message.uid == m.uid));
        assert_eq!(mailbox.changes().deleted, vec![uids[2], uids[5], uids[6]]);
        // The limit keeps the first existing ones; a second call finds nothing of what already left.
        let again = mailbox.move_out(&wanted_sorted, Some(1), options).unwrap();
        assert!(again.is_empty());
        let next = mailbox
            .move_out(&[uids[0], uids[1], uids[3]], Some(2), options)
            .unwrap();
        assert_eq!(
            next.iter().map(|m| m.uid).collect::<Vec<_>>(),
            vec![uids[0], uids[1]]
        );
    }

    #[test]
    fn normalization_clamps_hostile_counters() {
        let layout = MessageLayout::new(u32::MAX, 10).normalized();
        assert_eq!((layout.exists, layout.uid_next), (9, 10));
        let layout = MessageLayout::new(5, 0).normalized();
        assert_eq!((layout.exists, layout.uid_next), (0, 1));
        let layout = MessageLayout::new(5, u32::MAX).normalized();
        assert_eq!(layout.uid_next, MAX_UID_NEXT);
        let mix = MessageMix {
            sent_percent: 250,
            ..MessageMix::default()
        };
        assert_eq!(
            MessageLayout::new(1, 3)
                .mix(mix)
                .normalized()
                .mix
                .sent_percent,
            100
        );
    }

    #[test]
    fn fast_mode_reuses_a_pool_and_keeps_unique_ids() {
        let mailbox = MessageLayout::new(100, 200).gen_mode(GenMode::Fast).build();
        let uids = mailbox.uids().to_vec();
        let a = mailbox.message(uids[0]).unwrap();
        let b = mailbox.message(uids[0]).unwrap();
        assert_eq!(a, b);
        assert!(mailbox.message(0).is_none());
        let same_slot = a.uid + FAST_POOL_SIZE;
        let c = mailbox.generate(same_slot);
        assert_eq!((c.header.clone(), c.size), (a.header.clone(), a.size));
        assert_ne!(c.gm_msgid, a.gm_msgid);
        assert!(mailbox.heap_bytes() > mailbox.uids().heap_bytes());
    }

    #[test]
    fn digest_is_stable_and_sensitive_to_the_seed_and_the_mix() {
        let layout = MessageLayout::new(300, 500).seed(4);
        let a = layout.build().digest();
        assert_eq!(a, layout.build().digest());
        assert_ne!(a, layout.seed(5).build().digest());
        let mix = MessageMix {
            sent_percent: 90,
            ..MessageMix::default()
        };
        assert_ne!(a, layout.mix(mix).build().digest());
    }
}
