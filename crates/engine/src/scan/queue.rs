//! The work queue of a scan: the shuffled chunks, popped by the workers, re-queued with a count of failed
//! attempts, and the list of chunks that gave up (spec `docs/specs/04-scan.md` section 6.4). Pure: no I/O.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Failed attempts (any class: timeout, drop, `TooLarge`, `NO`, `BAD`, protocol) after which a chunk is given
/// up and marked failed in the database (spec 04 section 6.4).
pub const MAX_ATTEMPTS: u8 = 4;

/// One planned chunk: the inclusive UID window `lo..=hi`. `lo` is its key in `scan_chunks`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chunk {
    /// First UID of the window.
    pub lo: u32,
    /// Last UID of the window (inclusive).
    pub hi: u32,
}

/// What [`WorkQueue::requeue`] did with a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requeued {
    /// The chunk is back in the queue; `attempts` failed attempts so far (0 for an uncounted requeue).
    Queued {
        /// Failed attempts counted so far.
        attempts: u8,
    },
    /// The chunk reached [`MAX_ATTEMPTS`]: it is on the failed list and not in the queue.
    GivenUp,
}

#[derive(Debug, Default)]
struct Inner {
    queue: VecDeque<Chunk>,
    /// Failed attempts by `lo`; an entry exists only after a first counted failure.
    attempts: HashMap<u32, u8>,
    failed: Vec<Chunk>,
    /// Chunks popped and not yet completed, requeued or failed.
    in_flight: usize,
}

/// The queue shared by every worker. A `Mutex` around plain collections: a pop takes nanoseconds against a
/// chunk that takes about a second.
#[derive(Debug, Default)]
pub struct WorkQueue {
    inner: Mutex<Inner>,
}

impl WorkQueue {
    /// A queue holding `chunks`, first element popped first.
    pub fn new(chunks: impl IntoIterator<Item = Chunk>) -> WorkQueue {
        WorkQueue {
            inner: Mutex::new(Inner {
                queue: chunks.into_iter().collect(),
                ..Inner::default()
            }),
        }
    }

    /// A panicking holder cannot leave the collections inconsistent (every method is a short sequence of
    /// infallible steps), so a poisoned lock is simply taken over.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the next chunk, counting it as in flight until [`WorkQueue::complete`], [`WorkQueue::requeue`] or
    /// [`WorkQueue::fail`]. `None` when the queue is empty (other chunks may still be in flight and come back).
    pub fn pop(&self) -> Option<Chunk> {
        let mut q = self.lock();
        let chunk = q.queue.pop_front()?;
        q.in_flight += 1;
        Some(chunk)
    }

    /// The chunk was fetched and handed to the writer: it is no longer in flight.
    pub fn complete(&self, chunk: Chunk) {
        let mut q = self.lock();
        q.in_flight = q.in_flight.saturating_sub(1);
        q.attempts.remove(&chunk.lo);
    }

    /// Puts an in-flight chunk back. `counted` is `true` for a failure (timeout, drop, `TooLarge`, protocol):
    /// the chunk goes to the **back** of the queue and its attempts grow; at [`MAX_ATTEMPTS`] it is given up
    /// instead (failed list, not queued). `counted` is `false` for a throttle (spec 04 D9): no attempt is
    /// counted and the chunk goes to the **front**, so the first connection to resume retries it.
    pub fn requeue(&self, chunk: Chunk, counted: bool) -> Requeued {
        let mut q = self.lock();
        q.in_flight = q.in_flight.saturating_sub(1);
        if !counted {
            q.queue.push_front(chunk);
            let attempts = q.attempts.get(&chunk.lo).copied().unwrap_or(0);
            return Requeued::Queued { attempts };
        }
        let attempts = {
            let n = q.attempts.entry(chunk.lo).or_insert(0);
            *n = n.saturating_add(1);
            *n
        };
        if attempts >= MAX_ATTEMPTS {
            q.attempts.remove(&chunk.lo);
            q.failed.push(chunk);
            Requeued::GivenUp
        } else {
            q.queue.push_back(chunk);
            Requeued::Queued { attempts }
        }
    }

    /// Gives an in-flight chunk up at once (a fatal, chunk-level reason): it goes to the failed list.
    pub fn fail(&self, chunk: Chunk) {
        let mut q = self.lock();
        q.in_flight = q.in_flight.saturating_sub(1);
        q.attempts.remove(&chunk.lo);
        q.failed.push(chunk);
    }

    /// Replaces an in-flight chunk by two halves, both at the **front** of the queue (`first` is popped first),
    /// each with a fresh attempt counter: the attachments pass bisects a window whose response was too large
    /// (spec 06 D21). The parent's count is dropped, so the half that shares its `lo` does not inherit it.
    pub fn split(&self, parent: Chunk, first: Chunk, second: Chunk) {
        let mut q = self.lock();
        q.in_flight = q.in_flight.saturating_sub(1);
        q.attempts.remove(&parent.lo);
        q.attempts.remove(&first.lo);
        q.attempts.remove(&second.lo);
        q.queue.push_front(second);
        q.queue.push_front(first);
    }

    /// Replaces an in-flight chunk by a narrower `child` at the **front** of the queue with a fresh attempt
    /// counter (the attachments pass narrows a one-row window to exactly its UID, spec 06 D21).
    pub fn narrow(&self, parent: Chunk, child: Chunk) {
        let mut q = self.lock();
        q.in_flight = q.in_flight.saturating_sub(1);
        q.attempts.remove(&parent.lo);
        q.attempts.remove(&child.lo);
        q.queue.push_front(child);
    }

    /// Chunks waiting in the queue (not in flight).
    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.lock().queue.len()
    }

    /// Chunks popped and not yet completed, requeued or failed.
    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.lock().in_flight
    }

    /// `true` when nothing is queued and nothing is in flight: the workers are done.
    pub fn is_drained(&self) -> bool {
        let q = self.lock();
        q.queue.is_empty() && q.in_flight == 0
    }

    /// The chunks given up so far, in the order they were given up.
    #[cfg(test)]
    pub fn failed(&self) -> Vec<Chunk> {
        self.lock().failed.clone()
    }

    /// Number of chunks given up so far.
    pub fn failed_count(&self) -> usize {
        self.lock().failed.len()
    }

    /// Failed attempts counted so far for the chunk starting at `lo` (0 when none).
    #[cfg(test)]
    pub fn attempts(&self, lo: u32) -> u8 {
        self.lock().attempts.get(&lo).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunks(n: u32) -> Vec<Chunk> {
        (0..n)
            .map(|i| Chunk {
                lo: i * 10 + 1,
                hi: i * 10 + 10,
            })
            .collect()
    }

    #[test]
    fn split_puts_two_halves_at_the_front_with_fresh_attempts() {
        let q = WorkQueue::new(chunks(2));
        let parent = q.pop().unwrap();
        assert_eq!(parent, Chunk { lo: 1, hi: 10 });
        // A counted failure sends the parent to the back, behind chunk 2.
        assert_eq!(q.requeue(parent, true), Requeued::Queued { attempts: 1 });
        assert_eq!(q.pop(), Some(Chunk { lo: 11, hi: 20 }));
        let parent = q.pop().unwrap();
        assert_eq!(q.attempts(1), 1);
        let (a, b) = (Chunk { lo: 1, hi: 5 }, Chunk { lo: 6, hi: 10 });
        q.split(parent, a, b);
        assert_eq!(q.attempts(1), 0, "the half that shares lo starts afresh");
        assert_eq!(q.in_flight(), 1, "only chunk 2 is still in flight");
        assert_eq!(q.pop(), Some(a));
        assert_eq!(q.pop(), Some(b));
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn pop_is_fifo_and_tracks_in_flight() {
        let q = WorkQueue::new(chunks(3));
        assert_eq!(q.pending(), 3);
        let a = q.pop().unwrap();
        let b = q.pop().unwrap();
        assert_eq!((a.lo, b.lo), (1, 11));
        assert_eq!((q.pending(), q.in_flight()), (1, 2));
        assert!(!q.is_drained());
        q.complete(a);
        q.complete(b);
        let c = q.pop().unwrap();
        assert!(q.pop().is_none());
        assert!(!q.is_drained(), "one chunk is still in flight");
        q.complete(c);
        assert!(q.is_drained());
    }

    #[test]
    fn four_failures_give_the_chunk_up() {
        let q = WorkQueue::new(chunks(1));
        let c = q.pop().unwrap();
        for attempt in 1..MAX_ATTEMPTS {
            assert_eq!(q.requeue(c, true), Requeued::Queued { attempts: attempt });
            assert_eq!(q.pop().unwrap(), c);
        }
        assert_eq!(q.requeue(c, true), Requeued::GivenUp);
        assert_eq!(q.failed(), vec![c]);
        assert_eq!(q.failed_count(), 1);
        assert_eq!(q.attempts(c.lo), 0, "the counter is cleared when given up");
        assert!(q.is_drained());
        assert!(q.pop().is_none());
    }

    #[test]
    fn counted_requeue_goes_behind_the_others() {
        let q = WorkQueue::new(chunks(3));
        let a = q.pop().unwrap();
        q.requeue(a, true);
        let order: Vec<u32> = std::iter::from_fn(|| q.pop()).map(|c| c.lo).collect();
        assert_eq!(order, vec![11, 21, 1]);
    }

    #[test]
    fn throttle_requeue_counts_nothing_and_goes_first() {
        let q = WorkQueue::new(chunks(3));
        let a = q.pop().unwrap();
        for _ in 0..20 {
            assert_eq!(q.requeue(a, false), Requeued::Queued { attempts: 0 });
            assert_eq!(q.pop().unwrap(), a);
        }
        assert_eq!(q.attempts(a.lo), 0);
        assert_eq!(q.failed_count(), 0);
        q.complete(a);
        assert_eq!(q.pop().unwrap().lo, 11);
    }

    #[test]
    fn a_throttle_between_failures_keeps_the_failure_count() {
        let q = WorkQueue::new(chunks(1));
        let c = q.pop().unwrap();
        q.requeue(c, true);
        let c = q.pop().unwrap();
        assert_eq!(q.requeue(c, false), Requeued::Queued { attempts: 1 });
    }

    #[test]
    fn complete_clears_the_attempts() {
        let q = WorkQueue::new(chunks(1));
        let c = q.pop().unwrap();
        q.requeue(c, true);
        let c = q.pop().unwrap();
        assert_eq!(q.attempts(c.lo), 1);
        q.complete(c);
        assert_eq!(q.attempts(c.lo), 0);
    }

    #[test]
    fn fail_puts_the_chunk_on_the_failed_list_at_once() {
        let q = WorkQueue::new(chunks(2));
        let c = q.pop().unwrap();
        q.fail(c);
        assert_eq!(q.failed(), vec![c]);
        assert_eq!((q.pending(), q.in_flight()), (1, 0));
    }

    #[test]
    fn an_empty_queue_is_drained_and_misuse_never_underflows() {
        let q = WorkQueue::new(Vec::new());
        assert!(q.is_drained());
        assert!(q.pop().is_none());
        q.complete(Chunk { lo: 1, hi: 2 });
        q.fail(Chunk { lo: 1, hi: 2 });
        assert_eq!(q.in_flight(), 0);
    }

    #[test]
    fn every_chunk_ends_done_or_failed_under_concurrent_workers() {
        use std::sync::Arc;
        let q = Arc::new(WorkQueue::new(chunks(400)));
        let done = Arc::new(Mutex::new(Vec::new()));
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let (q, done) = (Arc::clone(&q), Arc::clone(&done));
                std::thread::spawn(move || {
                    while !q.is_drained() {
                        let Some(c) = q.pop() else {
                            std::thread::yield_now();
                            continue;
                        };
                        // Chunk lo = 11 always fails; chunks 70, 140, ... fail once.
                        let fails = c.lo == 11 || ((c.lo / 10) % 7 == 0 && q.attempts(c.lo) == 0);
                        if fails {
                            q.requeue(c, true);
                        } else {
                            q.complete(c);
                            done.lock().unwrap().push(c.lo);
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let mut seen = done.lock().unwrap().clone();
        seen.sort_unstable();
        seen.dedup();
        let failed: Vec<u32> = q.failed().iter().map(|c| c.lo).collect();
        assert_eq!(failed, vec![11]);
        assert_eq!(seen.len() + failed.len(), 400, "no chunk lost, none twice");
    }
}
