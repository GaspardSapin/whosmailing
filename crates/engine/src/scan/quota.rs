//! The daily download budget of a scan (spec `docs/specs/04-scan.md` section 6.5, invariant I15): the scan never
//! starts a chunk that could take it past 90 % of Gmail's daily limit. Pure arithmetic on counters; the clock and
//! the database stay outside (the caller passes the day and the stored bytes).

use whosmailing_model::dates::SECS_PER_DAY;

/// The share of the daily limit the scan may use, in percent (the other 10 % covers the UTC-day approximation,
/// the bytes of other clients and the framing the counter does not see).
pub const BUDGET_PERCENT: u64 = 90;
/// Bytes per message assumed until [`CALIBRATION_MESSAGES`] messages were seen.
pub const DEFAULT_BYTES_PER_MESSAGE: u64 = 400;
/// Messages after which the running mean of this run replaces [`DEFAULT_BYTES_PER_MESSAGE`].
pub const CALIBRATION_MESSAGES: u64 = 200;

/// The UTC day number (`unix_secs / 86_400`) a budget counter is keyed by; times before 1970 are day 0.
pub fn day_of(unix_secs: i64) -> u32 {
    u32::try_from(unix_secs.div_euclid(SECS_PER_DAY).max(0)).unwrap_or(u32::MAX)
}

/// What [`DailyBudget::reserve`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reserve {
    /// The chunk may start; its estimate is now counted as in flight until [`DailyBudget::release`].
    Granted,
    /// The chunk would pass the budget, but other chunks are in flight: when they finish the actual bytes may
    /// leave room, so ask again later.
    Wait,
    /// The chunk would pass the budget and nothing is in flight: stop with `stopReason: dailyBudget`.
    Exhausted,
}

/// The counters of one day's budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DailyBudget {
    limit_bytes: u64,
    day: u32,
    /// Bytes downloaded today by every run (the `imap_usage` row), plus this run's credited bytes.
    used_today: u64,
    /// Estimates of the chunks being fetched.
    in_flight: u64,
    /// Chunks counted in `in_flight`.
    in_flight_chunks: u32,
    /// Messages and bytes seen by this run (the calibration of the estimate).
    seen_messages: u64,
    seen_bytes: u64,
    /// Bytes per message assumed before the calibration (the header scan: 400; the attachments pass: 500).
    default_bytes_per_message: u64,
}

impl DailyBudget {
    /// A budget for `day` with `used_today` bytes already downloaded (`Store::imap_bytes`) and a daily limit
    /// of `limit_bytes`.
    pub fn new(limit_bytes: u64, day: u32, used_today: u64) -> DailyBudget {
        DailyBudget {
            limit_bytes,
            day,
            used_today,
            in_flight: 0,
            in_flight_chunks: 0,
            seen_messages: 0,
            seen_bytes: 0,
            default_bytes_per_message: DEFAULT_BYTES_PER_MESSAGE,
        }
    }

    /// The same budget with another estimate before the calibration (spec 06 D12: 500 B for the structure pass).
    #[must_use]
    pub fn with_default_bytes_per_message(mut self, bytes: u64) -> DailyBudget {
        self.default_bytes_per_message = bytes.max(1);
        self
    }

    /// The most the scan may reach: 90 % of the limit.
    pub fn ceiling_bytes(&self) -> u64 {
        let n = u128::from(self.limit_bytes) * u128::from(BUDGET_PERCENT) / 100;
        u64::try_from(n).unwrap_or(u64::MAX)
    }

    /// The UTC day the counter belongs to.
    #[cfg(test)]
    pub fn day(&self) -> u32 {
        self.day
    }

    /// Bytes downloaded today (all runs, this one included).
    #[cfg(test)]
    pub fn used_today(&self) -> u64 {
        self.used_today
    }

    /// Bytes per message used for estimates: [`DEFAULT_BYTES_PER_MESSAGE`] until [`CALIBRATION_MESSAGES`]
    /// messages were seen, then the running mean of this run (at least 1).
    pub fn bytes_per_message(&self) -> u64 {
        if self.seen_messages < CALIBRATION_MESSAGES {
            self.default_bytes_per_message
        } else {
            (self.seen_bytes / self.seen_messages).max(1)
        }
    }

    /// The estimated size of a chunk expected to hold `messages` messages.
    pub fn estimate(&self, messages: u32) -> u64 {
        u64::from(messages).saturating_mul(self.bytes_per_message())
    }

    /// Asks to start a chunk whose estimate is `estimate`: granted when
    /// `used_today + in_flight + estimate <= 90 % of the limit`, and then counted in flight.
    pub fn reserve(&mut self, estimate: u64) -> Reserve {
        let projected = self
            .used_today
            .saturating_add(self.in_flight)
            .saturating_add(estimate);
        if projected <= self.ceiling_bytes() {
            self.in_flight = self.in_flight.saturating_add(estimate);
            self.in_flight_chunks = self.in_flight_chunks.saturating_add(1);
            Reserve::Granted
        } else if self.in_flight_chunks > 0 {
            Reserve::Wait
        } else {
            Reserve::Exhausted
        }
    }

    /// A chunk attempt ended (success, failure or abandon): its estimate is no longer in flight.
    pub fn release(&mut self, estimate: u64) {
        self.in_flight = self.in_flight.saturating_sub(estimate);
        self.in_flight_chunks = self.in_flight_chunks.saturating_sub(1);
    }

    /// Credits `bytes` actually downloaded (after **every** chunk attempt, success or failure).
    pub fn credit(&mut self, bytes: u64) {
        self.used_today = self.used_today.saturating_add(bytes);
    }

    /// Feeds the calibration with a completed chunk: `messages` accepted for `bytes` downloaded.
    pub fn observe_chunk(&mut self, messages: u64, bytes: u64) {
        self.seen_messages = self.seen_messages.saturating_add(messages);
        self.seen_bytes = self.seen_bytes.saturating_add(bytes);
    }

    /// The UTC day changed during the run: the counter is replaced by the stored bytes of the new day
    /// (`Store::imap_bytes`). Chunks in flight keep their estimates.
    pub fn roll_day(&mut self, day: u32, used_today: u64) {
        self.day = day;
        self.used_today = used_today;
    }

    /// `true` when the UTC day of `now_day` differs from the budget's.
    pub fn is_stale(&self, now_day: u32) -> bool {
        now_day != self.day
    }

    /// `true` when the budget is spent even for a single message: used plus in flight is at or above the
    /// ceiling. Cheap pre-check for the status line; the decision is [`DailyBudget::reserve`].
    #[cfg(test)]
    pub fn is_spent(&self) -> bool {
        self.used_today.saturating_add(self.in_flight) >= self.ceiling_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: u64 = 2_500_000_000;

    #[test]
    fn the_default_estimate_can_be_changed_and_never_reaches_zero() {
        let b = DailyBudget::new(LIMIT, 1, 0).with_default_bytes_per_message(500);
        assert_eq!(b.bytes_per_message(), 500);
        assert_eq!(b.estimate(1_000), 500_000);
        let z = DailyBudget::new(LIMIT, 1, 0).with_default_bytes_per_message(0);
        assert_eq!(z.bytes_per_message(), 1);
    }

    #[test]
    fn the_ceiling_is_ninety_percent() {
        assert_eq!(DailyBudget::new(LIMIT, 1, 0).ceiling_bytes(), 2_250_000_000);
        assert_eq!(DailyBudget::new(0, 1, 0).ceiling_bytes(), 0);
        let exact = u128::from(u64::MAX) * 90 / 100;
        assert_eq!(
            u128::from(DailyBudget::new(u64::MAX, 1, 0).ceiling_bytes()),
            exact
        );
    }

    #[test]
    fn estimates_use_400_bytes_until_200_messages_then_the_running_mean() {
        let mut b = DailyBudget::new(LIMIT, 1, 0);
        assert_eq!(b.bytes_per_message(), 400);
        assert_eq!(b.estimate(5_000), 2_000_000);
        b.observe_chunk(199, 199 * 1_000);
        assert_eq!(
            b.bytes_per_message(),
            400,
            "one message short of the calibration"
        );
        b.observe_chunk(1, 1_000);
        assert_eq!(b.bytes_per_message(), 1_000);
        b.observe_chunk(200, 0);
        assert_eq!(b.bytes_per_message(), 500);
        b.observe_chunk(1_000_000, 0);
        assert_eq!(b.bytes_per_message(), 1, "never zero");
    }

    #[test]
    fn reserve_grants_up_to_the_ceiling_counting_what_is_in_flight() {
        let mut b = DailyBudget::new(1_000, 1, 0); // ceiling 900
        assert_eq!(b.reserve(400), Reserve::Granted);
        assert_eq!(b.reserve(400), Reserve::Granted);
        assert_eq!(b.reserve(101), Reserve::Wait, "800 in flight + 101 > 900");
        assert_eq!(
            b.reserve(100),
            Reserve::Granted,
            "exactly at the ceiling is allowed"
        );
        assert_eq!(b.reserve(1), Reserve::Wait);
    }

    #[test]
    fn a_failed_check_with_nothing_in_flight_is_exhausted() {
        let mut b = DailyBudget::new(1_000, 1, 850);
        assert_eq!(b.reserve(51), Reserve::Exhausted);
        assert_eq!(b.reserve(50), Reserve::Granted);
        assert_eq!(b.reserve(1), Reserve::Wait);
        b.release(50);
        b.credit(10);
        assert_eq!(
            b.reserve(41),
            Reserve::Exhausted,
            "860 + 41 > 900, nothing in flight"
        );
        assert_eq!(b.reserve(40), Reserve::Granted);
    }

    #[test]
    fn actual_bytes_below_the_estimate_leave_room_for_waiting_workers() {
        let mut b = DailyBudget::new(1_000, 1, 0);
        assert_eq!(b.reserve(800), Reserve::Granted);
        assert_eq!(b.reserve(300), Reserve::Wait);
        b.release(800);
        b.credit(200);
        assert_eq!(b.reserve(300), Reserve::Granted);
    }

    #[test]
    fn credit_counts_failed_attempts_too_and_saturates() {
        let mut b = DailyBudget::new(LIMIT, 1, 5);
        b.credit(10);
        b.credit(u64::MAX);
        assert_eq!(b.used_today(), u64::MAX);
        assert!(b.is_spent());
        assert_eq!(b.reserve(0), Reserve::Exhausted);
    }

    #[test]
    fn release_never_underflows() {
        let mut b = DailyBudget::new(LIMIT, 1, 0);
        b.release(100);
        assert_eq!(b.reserve(1), Reserve::Granted);
    }

    #[test]
    fn a_new_utc_day_replaces_the_counter() {
        let mut b = DailyBudget::new(1_000, 7, 900);
        assert_eq!(b.reserve(1), Reserve::Exhausted);
        assert!(!b.is_stale(7));
        assert!(b.is_stale(8));
        b.roll_day(8, 0);
        assert_eq!((b.day(), b.used_today()), (8, 0));
        assert_eq!(b.reserve(500), Reserve::Granted);
    }

    #[test]
    fn day_of_is_the_utc_day() {
        assert_eq!(day_of(0), 0);
        assert_eq!(day_of(86_399), 0);
        assert_eq!(day_of(86_400), 1);
        assert_eq!(day_of(1_796_461_800), 20_792);
        assert_eq!(day_of(-1), 0);
        assert_eq!(day_of(i64::MAX), u32::MAX);
    }

    #[test]
    fn a_two_megabyte_limit_stops_at_ninety_percent_of_it() {
        // 2 MB limit, 400-byte estimates of 100-message chunks (40 kB each): 45 chunks fit under 1.8 MB.
        let mut b = DailyBudget::new(2_000_000, 1, 0);
        let est = b.estimate(100);
        let mut granted = 0;
        loop {
            match b.reserve(est) {
                Reserve::Granted => {
                    granted += 1;
                    b.release(est);
                    b.credit(est);
                }
                Reserve::Exhausted => break,
                Reserve::Wait => unreachable!("nothing stays in flight here"),
            }
        }
        assert_eq!(granted, 45);
        assert!(b.used_today() <= b.ceiling_bytes());
    }
}
