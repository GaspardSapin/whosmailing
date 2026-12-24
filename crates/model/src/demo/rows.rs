//! Parallel row fill (spec §6): columns are resized to `count`, split into
//! chunks of [`CHUNK_ROWS`] rows, and each chunk is filled from its own RNG
//! (`Rng::for_chunk(seed, k)`), so the output is identical with or without
//! feature `parallel`. Attachment entries are collected per chunk, in row order.

use super::catalog::{Catalog, Kind};
use super::dist::{Alias, lognormal};
use super::rng::Rng;
use crate::attach::{AttachKind, AttachSummary};
use crate::columns::Columns;
use crate::dates::first_day_of_year;
use crate::exec::CHUNK_ROWS;
use crate::flags::Flags;

/// Share of sent mail.
const SENT_P: f64 = 0.10;
/// Share of received mail coming from personal contacts.
const PERSONAL_RECV_P: f64 = 0.12;
/// Every `COVER_STRIDE`-th row is a coverage row (see [`fill_chunk`]).
const COVER_STRIDE: usize = 10;
/// First `X-GM-MSGID` value.
const GM_BASE: u64 = 0x1600_0000_0000_0000;
/// First demo year.
const FIRST_YEAR: i64 = 2011;
/// Yearly growth of mail volume.
const YEAR_GROWTH: f64 = 1.22;

/// Inverse CDF of the day distribution: year weights `1.22^(y − 2011)`, the
/// current year truncated at `today`, days uniform within a year.
pub(crate) struct DayMap {
    /// `(first day, covered days, cumulative weight at end of year)`.
    years: Vec<(u32, u32, f64)>,
}

impl DayMap {
    pub(crate) fn new(today: u32) -> Self {
        let today_i = i64::from(today);
        let mut last = FIRST_YEAR;
        while first_day_of_year(last + 1) <= today_i {
            last += 1;
        }
        let mut years = Vec::new();
        let mut cum = 0.0;
        for y in FIRST_YEAR..=last {
            let start = first_day_of_year(y);
            let len = first_day_of_year(y + 1) - start;
            let covered = if y == last {
                (today_i - start + 1).clamp(1, len)
            } else {
                len
            };
            cum += YEAR_GROWTH.powi((y - FIRST_YEAR) as i32) * covered as f64 / len as f64;
            years.push((start.max(0) as u32, covered as u32, cum));
        }
        Self { years }
    }

    /// Day of quantile `u ∈ [0, 1)`; non-decreasing in `u`.
    pub(crate) fn day(&self, u: f64) -> u32 {
        let total = self.years.last().map_or(1.0, |y| y.2);
        let x = u * total;
        let mut lo = 0.0;
        for &(start, covered, hi) in &self.years {
            if x < hi {
                let frac = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
                let off = ((frac * f64::from(covered)) as u32).min(covered - 1);
                return start + off;
            }
            lo = hi;
        }
        self.years
            .last()
            .map_or(0, |&(start, covered, _)| start + covered - 1)
    }
}

/// Read-only context shared by all chunks.
pub(crate) struct Ctx<'a> {
    pub cat: &'a Catalog,
    pub ranked: Alias,
    pub personal_recv: Alias,
    pub personal_sent: Alias,
    pub attach_kind: Alias,
    pub days: DayMap,
    pub addr_domain: &'a [u32],
    pub addr_host: &'a [u32],
    pub count: usize,
    pub recent_from: u32,
    pub seed: u64,
}

/// Mutable slices of one chunk of rows.
pub(crate) struct ChunkMut<'a> {
    start: usize,
    uid: &'a mut [u32],
    gm_msgid: &'a mut [u64],
    src: &'a mut [u16],
    flags: &'a mut [u16],
    size: &'a mut [u32],
    day: &'a mut [u32],
    sender: &'a mut [u32],
    domain: &'a mut [u32],
    host: &'a mut [u32],
    labels: &'a mut [u32],
}

/// Splits every column into aligned chunks of [`CHUNK_ROWS`] rows.
pub(crate) fn chunks(c: &mut Columns) -> Vec<ChunkMut<'_>> {
    let len = c.uid.len();
    let mut out = Vec::with_capacity(len.div_ceil(CHUNK_ROWS));
    let mut uid = c.uid.as_mut_slice();
    let mut gm_msgid = c.gm_msgid.as_mut_slice();
    let mut src = c.src.as_mut_slice();
    let mut flags = c.flags.as_mut_slice();
    let mut size = c.size.as_mut_slice();
    let mut day = c.day.as_mut_slice();
    let mut sender = c.sender.as_mut_slice();
    let mut domain = c.domain.as_mut_slice();
    let mut host = c.host.as_mut_slice();
    let mut labels = c.labels.as_mut_slice();
    let mut start = 0;
    while start < len {
        let n = CHUNK_ROWS.min(len - start);
        macro_rules! take {
            ($v:ident) => {{
                let (a, b) = core::mem::take(&mut $v).split_at_mut(n);
                $v = b;
                a
            }};
        }
        out.push(ChunkMut {
            start,
            uid: take!(uid),
            gm_msgid: take!(gm_msgid),
            src: take!(src),
            flags: take!(flags),
            size: take!(size),
            day: take!(day),
            sender: take!(sender),
            domain: take!(domain),
            host: take!(host),
            labels: take!(labels),
        });
        start += n;
    }
    out
}

/// Draws the user-label part of a label set: none 60 %, one 32 %, two 8 %.
fn pick_labels(ctx: &Ctx<'_>, rng: &mut Rng, inbox: bool) -> u32 {
    let t = &ctx.cat.labels;
    let ib = usize::from(inbox);
    let u = rng.f64();
    if u < 0.60 {
        t.none[ib]
    } else if u < 0.92 {
        t.single[ib][rng.below(12) as usize]
    } else {
        let a = rng.below(12) as usize;
        let b = (a + 1 + rng.below(11) as usize) % 12;
        t.pair[ib][a][b]
    }
}

/// Fills one chunk; returns its attachment entries in row order.
///
/// Coverage rows (every [`COVER_STRIDE`]-th row while the catalog lasts) take the
/// next address of a shuffled list of the whole catalog, so every address
/// appears at least once in a full-size demo; other rows sample the Zipf tables.
pub(crate) fn fill_chunk(ctx: &Ctx<'_>, k: usize, ch: ChunkMut<'_>) -> Vec<(u32, AttachSummary)> {
    let mut rng = Rng::for_chunk(ctx.seed, k as u64);
    let mut attach = Vec::new();
    let n = ch.uid.len();
    for j in 0..n {
        let i = ch.start + j;
        let day = ctx.days.day((i as f64 + 0.5) / ctx.count as f64);
        let cover = (i % COVER_STRIDE == COVER_STRIDE - 1)
            .then(|| ctx.cat.coverage.get(i / COVER_STRIDE))
            .flatten();
        let sent_draw = rng.chance(SENT_P);
        let (party, kind, sent) = match cover {
            Some(&(a, kind)) => (a, kind, sent_draw && kind == Kind::Personal),
            None if sent_draw => (
                ctx.cat.personal[ctx.personal_sent.sample(&mut rng)],
                Kind::Personal,
                true,
            ),
            None if rng.chance(PERSONAL_RECV_P) => (
                ctx.cat.personal[ctx.personal_recv.sample(&mut rng)],
                Kind::Personal,
                false,
            ),
            None => {
                let r = ctx.ranked.sample(&mut rng);
                (ctx.cat.ranked[r], ctx.cat.ranked_kind[r], false)
            }
        };

        let mut flags = Flags::ATTACH_SCANNED;
        if sent {
            flags |= Flags::SENT | Flags::SEEN;
        } else {
            let unread_p = match kind {
                Kind::Brand => 0.22,
                Kind::Tail => 0.18,
                Kind::Personal => 0.04,
            };
            if !rng.chance(unread_p) {
                flags |= Flags::SEEN;
            }
        }
        if rng.chance(0.02) {
            flags |= Flags::FLAGGED;
        }
        if rng.chance(0.06) {
            flags |= Flags::IMPORTANT;
        }

        let body = lognormal(&mut rng, 18_000.0, 1.0);
        let has_attach = rng.chance(if sent { 0.25 } else { 0.18 });
        let attach_raw = if has_attach {
            lognormal(&mut rng, 200_000.0, 1.3)
        } else {
            0.0
        };
        let size = (body + attach_raw).clamp(600.0, 45_000_000.0) as u32;
        if has_attach {
            flags |= Flags::HAS_ATTACHMENT;
            let attach_total = attach_raw.min(f64::from(size) * 0.95) as u32;
            let first = AttachKind::ALL[ctx.attach_kind.sample(&mut rng)];
            let mut s = AttachSummary::default();
            let second = rng
                .chance(0.25)
                .then(|| AttachKind::ALL[ctx.attach_kind.sample(&mut rng)])
                .filter(|&k2| k2 != first);
            let split = match second {
                Some(_) => (f64::from(attach_total) * (0.3 + 0.4 * rng.f64())) as u32,
                None => attach_total,
            };
            for (kind, bytes) in [(Some(first), split), (second, attach_total - split)] {
                if let Some(kind) = kind {
                    let parts = 1 + u32::from(rng.chance(0.3)) + u32::from(rng.chance(0.1));
                    let per = bytes / parts;
                    for p in 0..parts {
                        let b = if p + 1 == parts {
                            bytes - per * (parts - 1)
                        } else {
                            per
                        };
                        s.add(kind, b);
                    }
                }
            }
            attach.push((i as u32, s));
        }

        let inbox = !sent && rng.chance(if day >= ctx.recent_from { 0.50 } else { 0.25 });
        let labels = pick_labels(ctx, &mut rng, inbox);

        ch.uid[j] = i as u32 + 1;
        ch.gm_msgid[j] = GM_BASE + (i as u64) * 4096 + rng.below(4096);
        ch.src[j] = 0;
        ch.flags[j] = flags;
        ch.size[j] = size;
        ch.day[j] = day;
        ch.sender[j] = party;
        ch.domain[j] = ctx.addr_domain.get(party as usize).copied().unwrap_or(0);
        ch.host[j] = ctx.addr_host.get(party as usize).copied().unwrap_or(0);
        ch.labels[j] = labels;
    }
    attach
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dates::{days_from_civil, year_of_day};

    #[test]
    fn day_map_monotonic_and_bounded() {
        let today = days_from_civil(2026, 11, 30) as u32;
        let m = DayMap::new(today);
        let mut prev = 0;
        for i in 0..10_000 {
            let d = m.day((f64::from(i) + 0.5) / 10_000.0);
            assert!(d >= prev);
            assert!(d <= today);
            assert!(year_of_day(d) >= 2011);
            prev = d;
        }
        assert_eq!(year_of_day(m.day(0.0)), 2011);
        assert_eq!(m.day(0.999_999_9), today);
        // Before 2011: never panics, stays inside 2011.
        let early = DayMap::new(10);
        assert_eq!(year_of_day(early.day(0.5)), 2011);
    }
}
