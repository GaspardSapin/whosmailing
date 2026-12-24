//! Throttling of a scan: the exponential backoff with equal jitter, and the AIMD connection gate (spec
//! `docs/specs/04-scan.md` section 6.5, decision D9). Pure state machines: every time is an argument (`now`),
//! nothing sleeps, so the schedule is tested in virtual time.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::ThrottlePolicy;
use super::plan::SplitMix64;

/// Chunks that must complete in a row to reset the backoff exponent.
const CHUNKS_TO_RESET_BACKOFF: u32 = 3;
/// Chunks that must complete in a row to give one connection back.
const CHUNKS_TO_GROW_TARGET: u32 = 10;
/// Equal jitter: the wait is a random fraction of the delay between these two permille values.
const JITTER_MIN_PERMILLE: u64 = 500;
const JITTER_MAX_PERMILLE: u64 = 1_000;
/// The exponent stops growing here (2^20 times the base is far above any sane cap).
const MAX_EXPONENT: u32 = 20;

/// What the scan does after a throttle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThrottleDecision {
    /// Every worker waits this long before its next command (connections stay open).
    Wait(Duration),
    /// The give-up threshold was reached: stop cleanly with `stopReason: throttled`.
    GiveUp,
}

/// The backoff schedule shared by all workers.
#[derive(Clone, Debug)]
pub struct Backoff {
    policy: ThrottlePolicy,
    rng: SplitMix64,
    /// `n` of the spec: the backoff rounds since the last reset; the wait is `base * 2^(n-1)`.
    exponent: u32,
    /// Backoff rounds with no chunk completed in between; reaching `give_up_after` stops the scan.
    streak: u32,
    /// Chunks completed in a row since the last throttle.
    completed_run: u32,
    resume_at: Option<Instant>,
}

impl Backoff {
    /// A fresh schedule; `seed` drives the jitter (same seed, same waits).
    pub fn new(policy: ThrottlePolicy, seed: u64) -> Backoff {
        Backoff {
            policy,
            rng: SplitMix64::new(seed),
            exponent: 0,
            streak: 0,
            completed_run: 0,
            resume_at: None,
        }
    }

    /// `min(cap, base * 2^(exponent-1))`, saturating.
    fn delay(&self) -> Duration {
        let shift = self.exponent.saturating_sub(1).min(MAX_EXPONENT);
        self.policy
            .base
            .saturating_mul(1u32 << shift)
            .min(self.policy.cap)
    }

    /// A `THROTTLED` answer was seen at `now`.
    ///
    /// A throttle that arrives while a wait is already running (another connection's command that was in
    /// flight when the first one was refused) belongs to the same round: it neither grows the exponent nor
    /// counts towards the give-up threshold, and the answer is the time left. Otherwise: the exponent grows,
    /// the round counts, and the wait is `min(cap, base * 2^(n-1))` times a jitter in `0.5..=1.0`
    /// (`GiveUp` instead once `give_up_after` rounds passed with no chunk completed in between).
    pub fn on_throttle(&mut self, now: Instant) -> ThrottleDecision {
        if let Some(left) = self.remaining(now) {
            return ThrottleDecision::Wait(left);
        }
        self.completed_run = 0;
        self.exponent = self.exponent.saturating_add(1).min(MAX_EXPONENT + 1);
        self.streak = self.streak.saturating_add(1);
        if self.streak >= self.policy.give_up_after {
            return ThrottleDecision::GiveUp;
        }
        let permille = JITTER_MIN_PERMILLE
            + self.rng.next_u64() % (JITTER_MAX_PERMILLE - JITTER_MIN_PERMILLE + 1);
        let nanos = self.delay().as_nanos() * u128::from(permille) / 1_000;
        let wait = Duration::new(
            u64::try_from(nanos / 1_000_000_000).unwrap_or(u64::MAX),
            u32::try_from(nanos % 1_000_000_000).unwrap_or(0),
        );
        self.resume_at = now.checked_add(wait);
        ThrottleDecision::Wait(wait)
    }

    /// A chunk was completed: the give-up streak ends; after three in a row the exponent resets.
    pub fn on_chunk_completed(&mut self) {
        self.streak = 0;
        self.completed_run = self.completed_run.saturating_add(1);
        if self.completed_run >= CHUNKS_TO_RESET_BACKOFF {
            self.exponent = 0;
        }
    }

    /// The time left before commands may resume, `None` when no wait is running.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        let left = self.resume_at?.checked_duration_since(now)?;
        (!left.is_zero()).then_some(left)
    }

    /// Backoff rounds with no chunk completed in between.
    #[cfg(test)]
    pub fn streak(&self) -> u32 {
        self.streak
    }

    /// The current exponent `n`.
    #[cfg(test)]
    pub fn exponent(&self) -> u32 {
        self.exponent
    }
}

/// The AIMD connection gate: halve on a throttle, add one back after 10 chunks in a row, never above the
/// configured count. Worker `i` (0-based) may fetch only while `i < target`; the others park, keeping their
/// connection.
#[derive(Clone, Debug)]
pub struct ConnectionGate {
    /// Highest target: the configured connections, lowered for good by a "too many connections" refusal.
    ceiling: u8,
    target: u8,
    completed_run: u32,
}

impl ConnectionGate {
    /// A gate that starts at `connections` (at least 1).
    pub fn new(connections: u8) -> ConnectionGate {
        let connections = connections.max(1);
        ConnectionGate {
            ceiling: connections,
            target: connections,
            completed_run: 0,
        }
    }

    /// Connections allowed now.
    pub fn target(&self) -> u8 {
        self.target
    }

    /// `true` when worker `index` (0-based) may take a chunk.
    pub fn allows(&self, index: u8) -> bool {
        index < self.target
    }

    /// A throttle: the target halves (never below 1) and the run of completed chunks restarts.
    pub fn on_throttle(&mut self) {
        self.target = (self.target / 2).max(1);
        self.completed_run = 0;
    }

    /// A chunk was completed: after 10 in a row the target grows by one, up to the ceiling.
    pub fn on_chunk_completed(&mut self) {
        self.completed_run = self.completed_run.saturating_add(1);
        if self.completed_run >= CHUNKS_TO_GROW_TARGET {
            self.completed_run = 0;
            self.target = self.target.saturating_add(1).min(self.ceiling);
        }
    }

    /// The server refused a connection as "too many": the ceiling and the target drop by one for the whole run
    /// (never below 1).
    pub fn on_too_many_connections(&mut self) {
        self.ceiling = self.ceiling.saturating_sub(1).max(1);
        self.target = self.target.min(self.ceiling);
        self.completed_run = 0;
    }
}

/// The backoff and the gate of one scan behind one lock, as the workers see them.
#[derive(Debug)]
pub struct Throttle {
    inner: Mutex<(Backoff, ConnectionGate)>,
}

impl Throttle {
    /// The throttle of a scan with `connections` workers; `seed` drives the jitter.
    pub fn new(policy: ThrottlePolicy, connections: u8, seed: u64) -> Throttle {
        Throttle {
            inner: Mutex::new((Backoff::new(policy, seed), ConnectionGate::new(connections))),
        }
    }

    fn lock(&self) -> MutexGuard<'_, (Backoff, ConnectionGate)> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A `THROTTLED` answer at `now`: the backoff decides, and a new round also halves the connection target
    /// (a throttle absorbed into a running wait changes nothing else).
    pub fn on_throttled(&self, now: Instant) -> ThrottleDecision {
        let mut g = self.lock();
        let (backoff, gate) = &mut *g;
        let new_round = backoff.remaining(now).is_none();
        let decision = backoff.on_throttle(now);
        if new_round {
            gate.on_throttle();
        }
        decision
    }

    /// A chunk was completed by some worker.
    pub fn on_chunk_completed(&self) {
        let mut g = self.lock();
        g.0.on_chunk_completed();
        g.1.on_chunk_completed();
    }

    /// A connect was refused as "too many simultaneous connections".
    pub fn on_too_many_connections(&self) {
        self.lock().1.on_too_many_connections();
    }

    /// The time left of the running wait, if any.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.lock().0.remaining(now)
    }

    /// Connections allowed now.
    pub fn target(&self) -> u8 {
        self.lock().1.target()
    }

    /// `true` when worker `index` (0-based) may take a chunk.
    pub fn allows(&self, index: u8) -> bool {
        self.lock().1.allows(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> ThrottlePolicy {
        ThrottlePolicy::default()
    }

    /// Throttles at the instant the previous wait ended: one round each.
    fn round(b: &mut Backoff, now: &mut Instant) -> ThrottleDecision {
        let d = b.on_throttle(*now);
        if let ThrottleDecision::Wait(w) = d {
            *now += w;
        }
        d
    }

    #[test]
    fn the_wait_doubles_to_the_cap_with_equal_jitter() {
        let mut b = Backoff::new(
            ThrottlePolicy {
                give_up_after: 100,
                ..policy()
            },
            1,
        );
        let mut now = Instant::now();
        let mut ceilings = Vec::new();
        for n in 1..=10u32 {
            let ThrottleDecision::Wait(w) = round(&mut b, &mut now) else {
                panic!("gave up");
            };
            let full = Duration::from_secs(5)
                .saturating_mul(1 << (n - 1))
                .min(Duration::from_secs(300));
            assert!(
                w >= full / 2 && w <= full,
                "n={n}: {w:?} not in [{:?}, {full:?}]",
                full / 2
            );
            ceilings.push(full.as_secs());
        }
        assert_eq!(ceilings, vec![5, 10, 20, 40, 80, 160, 300, 300, 300, 300]);
    }

    #[test]
    fn jitter_is_deterministic_in_the_seed_and_varies() {
        let waits = |seed| {
            let mut b = Backoff::new(
                ThrottlePolicy {
                    base: Duration::from_millis(1_000),
                    give_up_after: 100,
                    ..policy()
                },
                seed,
            );
            let mut now = Instant::now();
            // Reset between rounds so every wait has the same ceiling.
            (0..20)
                .map(|_| {
                    let w = round(&mut b, &mut now);
                    for _ in 0..3 {
                        b.on_chunk_completed();
                    }
                    w
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(waits(5), waits(5));
        assert_ne!(waits(5), waits(6));
        let distinct: std::collections::HashSet<_> = waits(5).into_iter().collect();
        assert!(distinct.len() > 5, "the jitter varies");
    }

    #[test]
    fn eight_rounds_in_a_row_give_up_and_a_completed_chunk_restarts_the_count() {
        let mut b = Backoff::new(policy(), 3);
        let mut now = Instant::now();
        for _ in 0..7 {
            assert!(matches!(round(&mut b, &mut now), ThrottleDecision::Wait(_)));
        }
        assert_eq!(b.streak(), 7);
        b.on_chunk_completed();
        assert_eq!(b.streak(), 0);
        for _ in 0..7 {
            assert!(matches!(round(&mut b, &mut now), ThrottleDecision::Wait(_)));
        }
        assert_eq!(round(&mut b, &mut now), ThrottleDecision::GiveUp);
    }

    #[test]
    fn three_completed_chunks_in_a_row_reset_the_exponent() {
        let mut b = Backoff::new(policy(), 3);
        let mut now = Instant::now();
        for _ in 0..4 {
            round(&mut b, &mut now);
        }
        assert_eq!(b.exponent(), 4);
        b.on_chunk_completed();
        b.on_chunk_completed();
        assert_eq!(b.exponent(), 4);
        b.on_chunk_completed();
        assert_eq!(b.exponent(), 0);
        // Back to the base wait.
        let ThrottleDecision::Wait(w) = round(&mut b, &mut now) else {
            panic!("gave up");
        };
        assert!(w <= Duration::from_secs(5));
    }

    #[test]
    fn a_throttle_between_completions_breaks_the_run_of_three() {
        let mut b = Backoff::new(policy(), 3);
        let mut now = Instant::now();
        round(&mut b, &mut now);
        b.on_chunk_completed();
        b.on_chunk_completed();
        round(&mut b, &mut now);
        b.on_chunk_completed();
        assert_eq!(
            b.exponent(),
            2,
            "only one completion since the last throttle"
        );
    }

    #[test]
    fn a_throttle_during_a_wait_is_the_same_round() {
        let mut b = Backoff::new(policy(), 3);
        let start = Instant::now();
        let ThrottleDecision::Wait(first) = b.on_throttle(start) else {
            panic!("gave up");
        };
        // Five other connections report the same refusal a moment later.
        for ms in [10u64, 20, 30, 40, 50] {
            let ThrottleDecision::Wait(left) = b.on_throttle(start + Duration::from_millis(ms))
            else {
                panic!("gave up");
            };
            assert_eq!(left, first - Duration::from_millis(ms));
        }
        assert_eq!((b.exponent(), b.streak()), (1, 1));
    }

    #[test]
    fn remaining_counts_down_to_none() {
        let mut b = Backoff::new(policy(), 3);
        let start = Instant::now();
        assert_eq!(b.remaining(start), None);
        let ThrottleDecision::Wait(w) = b.on_throttle(start) else {
            panic!("gave up");
        };
        assert_eq!(b.remaining(start), Some(w));
        assert_eq!(b.remaining(start + w), None);
        assert_eq!(b.remaining(start + w + Duration::from_secs(1)), None);
    }

    #[test]
    fn millisecond_policy_for_tests_works() {
        let mut b = Backoff::new(
            ThrottlePolicy {
                base: Duration::from_millis(2),
                cap: Duration::from_millis(10),
                give_up_after: 3,
            },
            9,
        );
        let mut now = Instant::now();
        let ThrottleDecision::Wait(w) = round(&mut b, &mut now) else {
            panic!("gave up");
        };
        assert!(w <= Duration::from_millis(2));
        assert!(matches!(round(&mut b, &mut now), ThrottleDecision::Wait(_)));
        assert_eq!(round(&mut b, &mut now), ThrottleDecision::GiveUp);
    }

    #[test]
    fn zero_policy_never_panics() {
        let mut b = Backoff::new(
            ThrottlePolicy {
                base: Duration::ZERO,
                cap: Duration::ZERO,
                give_up_after: 0,
            },
            1,
        );
        assert_eq!(b.on_throttle(Instant::now()), ThrottleDecision::GiveUp);
    }

    #[test]
    fn gate_halves_on_throttle_and_regrows_one_per_ten_chunks() {
        let mut g = ConnectionGate::new(6);
        assert_eq!(g.target(), 6);
        g.on_throttle();
        assert_eq!(g.target(), 3);
        g.on_throttle();
        assert_eq!(g.target(), 1);
        g.on_throttle();
        assert_eq!(g.target(), 1, "never below one");
        for _ in 0..9 {
            g.on_chunk_completed();
        }
        assert_eq!(g.target(), 1);
        g.on_chunk_completed();
        assert_eq!(g.target(), 2);
        for _ in 0..100 {
            g.on_chunk_completed();
        }
        assert_eq!(g.target(), 6, "never above the configured count");
    }

    #[test]
    fn a_throttle_restarts_the_run_of_ten() {
        let mut g = ConnectionGate::new(4);
        g.on_throttle();
        for _ in 0..9 {
            g.on_chunk_completed();
        }
        g.on_throttle();
        for _ in 0..9 {
            g.on_chunk_completed();
        }
        assert_eq!(g.target(), 1);
    }

    #[test]
    fn gate_allows_only_the_workers_below_the_target() {
        let mut g = ConnectionGate::new(4);
        assert!((0..4).all(|i| g.allows(i)));
        assert!(!g.allows(4));
        g.on_throttle();
        assert_eq!((0..4).filter(|&i| g.allows(i)).count(), 2);
        assert!(g.allows(0) && g.allows(1) && !g.allows(2));
    }

    #[test]
    fn too_many_connections_lowers_the_ceiling_for_good() {
        let mut g = ConnectionGate::new(6);
        g.on_too_many_connections();
        assert_eq!(g.target(), 5);
        for _ in 0..1_000 {
            g.on_chunk_completed();
        }
        assert_eq!(g.target(), 5, "the lost connection never comes back");
        g.on_throttle();
        for _ in 0..1_000 {
            g.on_chunk_completed();
        }
        assert_eq!(g.target(), 5);
        let mut one = ConnectionGate::new(1);
        one.on_too_many_connections();
        assert_eq!(one.target(), 1);
        assert_eq!(ConnectionGate::new(0).target(), 1);
    }

    #[test]
    fn the_throttle_wrapper_halves_once_per_round() {
        let t = Throttle::new(policy(), 6, 1);
        let start = Instant::now();
        let ThrottleDecision::Wait(w) = t.on_throttled(start) else {
            panic!("gave up");
        };
        assert_eq!(t.target(), 3);
        // Four more refusals of commands that were already in flight: same round.
        for _ in 0..4 {
            t.on_throttled(start + Duration::from_millis(5));
        }
        assert_eq!(t.target(), 3);
        assert!(t.remaining(start + Duration::from_millis(5)).is_some());
        // Next round after the wait.
        t.on_throttled(start + w);
        assert_eq!(t.target(), 1);
        assert!(t.allows(0) && !t.allows(1));
    }

    #[test]
    fn the_throttle_wrapper_gives_up_after_the_threshold() {
        let t = Throttle::new(policy(), 6, 1);
        let mut now = Instant::now();
        let mut decisions = Vec::new();
        for _ in 0..8 {
            let d = t.on_throttled(now);
            if let ThrottleDecision::Wait(w) = d {
                now += w;
            }
            decisions.push(d);
        }
        assert_eq!(decisions.last(), Some(&ThrottleDecision::GiveUp));
        assert!(
            decisions[..7]
                .iter()
                .all(|d| matches!(d, ThrottleDecision::Wait(_)))
        );
    }

    #[test]
    fn the_throttle_wrapper_recovers_after_completed_chunks() {
        let t = Throttle::new(policy(), 4, 1);
        let start = Instant::now();
        t.on_throttled(start);
        assert_eq!(t.target(), 2);
        for _ in 0..10 {
            t.on_chunk_completed();
        }
        assert_eq!(t.target(), 3);
        t.on_too_many_connections();
        assert_eq!(t.target(), 3);
        t.on_too_many_connections();
        assert_eq!(t.target(), 2);
    }
}
