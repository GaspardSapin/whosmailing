//! Row-pass execution: split `0..len` into contiguous parts, fold each part
//! sequentially in chunks of [`CHUNK_ROWS`], then reduce the parts in order.
//!
//! With feature `parallel` the parts run on `rayon`; without it (wasm) the same
//! fold closure runs over the same chunks in one sequential loop. Every reducer
//! used by the crate is associative and commutative on integers, so both paths
//! return identical results.

use core::ops::Range;

/// Rows per chunk handed to a fold closure.
pub const CHUNK_ROWS: usize = 65_536;

/// Hard cap on transient aggregation scratch (all parallel accumulators together).
pub const SCRATCH_BUDGET: usize = 32 << 20;

/// Minimum rows per part before splitting further is worthwhile.
const MIN_PART_ROWS: usize = 16_384;

/// Worker threads available to a row pass (1 without feature `parallel`).
pub fn threads() -> usize {
    #[cfg(feature = "parallel")]
    {
        rayon::current_num_threads().max(1)
    }
    #[cfg(not(feature = "parallel"))]
    {
        1
    }
}

/// Number of parallel accumulators for a pass over `len` rows with dense
/// accumulators of `key_space × acc_bytes` bytes each:
/// `clamp(SCRATCH_BUDGET / (K × acc_bytes), 1, threads)`, and no more than one
/// part per [`MIN_PART_ROWS`] rows.
pub(crate) fn parts_for(len: usize, key_space: usize, acc_bytes: usize) -> usize {
    let by_mem = SCRATCH_BUDGET / (key_space.max(1) * acc_bytes.max(1));
    let by_rows = len.div_ceil(MIN_PART_ROWS).max(1);
    by_mem.clamp(1, threads()).min(by_rows)
}

/// Splits `0..len` into `parts` contiguous, balanced, non-empty ranges (at least one range).
#[cfg(any(feature = "parallel", test))]
pub(crate) fn split(len: usize, parts: usize) -> Vec<Range<usize>> {
    let parts = parts.clamp(1, len.max(1));
    let base = len / parts;
    let extra = len % parts;
    let mut out = Vec::with_capacity(parts);
    let mut start = 0;
    for p in 0..parts {
        let n = base + usize::from(p < extra);
        out.push(start..start + n);
        start += n;
    }
    out
}

/// Folds `range` chunk by chunk into `acc`.
#[inline]
fn fold_range<A>(
    acc: &mut A,
    range: Range<usize>,
    fold: &(impl Fn(&mut A, Range<usize>) + ?Sized),
) {
    let mut s = range.start;
    while s < range.end {
        let e = (s + CHUNK_ROWS).min(range.end);
        fold(acc, s..e);
        s = e;
    }
}

/// Folds rows `0..len` with `parts` accumulators.
///
/// Inputs: `identity` creates an empty accumulator, `fold` adds a row range to one,
/// `reduce` merges two (left = lower rows). `parallel = false` forces the sequential
/// path even when the feature is on (used by parity tests).
/// Output: the merged accumulator. Never panics by itself.
pub(crate) fn fold_parts<A, I, F, R>(
    len: usize,
    parts: usize,
    parallel: bool,
    identity: I,
    fold: F,
    reduce: R,
) -> A
where
    A: Send,
    I: Fn() -> A + Sync + Send,
    F: Fn(&mut A, Range<usize>) + Sync + Send,
    R: Fn(A, A) -> A + Sync + Send,
{
    #[cfg(feature = "parallel")]
    if parallel && parts > 1 && len > 1 {
        use rayon::prelude::*;
        return split(len, parts)
            .into_par_iter()
            .map(|r| {
                let mut a = identity();
                fold_range(&mut a, r, &fold);
                a
            })
            .reduce_with(&reduce)
            .unwrap_or_else(&identity);
    }
    let _ = (parallel, parts, &reduce);
    let mut a = identity();
    fold_range(&mut a, 0..len, &fold);
    a
}

/// Wall-clock stopwatch; always reports 0 on `wasm32` (no `Instant` there,
/// fragile point 8 — the web worker times queries in JS).
pub(crate) struct Stopwatch {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
}

impl Stopwatch {
    /// Starts timing.
    pub(crate) fn start() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            start: std::time::Instant::now(),
        }
    }

    /// Microseconds since `start` (0 on wasm32).
    pub(crate) fn elapsed_us(&self) -> u64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.start.elapsed().as_micros() as u64
        }
        #[cfg(target_arch = "wasm32")]
        {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small xorshift for test data.
    fn data(n: usize) -> Vec<u32> {
        let mut x = 0x1234_5678_9abc_def0u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % 1000) as u32
            })
            .collect()
    }

    fn histogram(v: &[u32], parts: usize, parallel: bool) -> (Vec<u64>, u64, u32, u32) {
        fold_parts(
            v.len(),
            parts,
            parallel,
            || (vec![0u64; 1000], 0u64, u32::MAX, 0u32),
            |acc, r| {
                for &x in &v[r] {
                    acc.0[x as usize] += 1;
                    acc.1 += u64::from(x);
                    acc.2 = acc.2.min(x);
                    acc.3 = acc.3.max(x);
                }
            },
            |mut a, b| {
                for (x, y) in a.0.iter_mut().zip(b.0) {
                    *x += y;
                }
                (a.0, a.1 + b.1, a.2.min(b.2), a.3.max(b.3))
            },
        )
    }

    #[test]
    fn parallel_equals_sequential() {
        for n in [0usize, 1, 7, 1000, 300_000] {
            let v = data(n);
            let seq = histogram(&v, 1, false);
            for parts in [1, 2, 3, 7, 16] {
                assert_eq!(histogram(&v, parts, true), seq, "n={n} parts={parts}");
            }
        }
    }

    #[test]
    fn split_is_exact() {
        for len in [0usize, 1, 5, 17, 1_000_003] {
            for parts in [1usize, 2, 3, 16, 100] {
                let r = split(len, parts);
                assert!(!r.is_empty());
                assert_eq!(r[0].start, 0);
                assert_eq!(r.last().unwrap().end, len);
                for w in r.windows(2) {
                    assert_eq!(w[0].end, w[1].start);
                }
            }
        }
    }

    #[test]
    fn parts_respect_budget() {
        assert_eq!(parts_for(10, 1, 24), 1);
        let p = parts_for(1_000_000, 200_000, 24);
        assert!((1..=6).contains(&p));
        assert!(parts_for(1_000_000, 10, 24) <= threads());
    }

    #[test]
    fn stopwatch_runs() {
        let s = Stopwatch::start();
        let _ = s.elapsed_us();
    }
}
