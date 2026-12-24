//! Day-number arithmetic (spec §1.7): UTC days since 1970-01-01 stored as `u32`
//! clamped to `[0, MAX_DAY]`, Howard Hinnant's integer civil-calendar algorithms,
//! and the year slots used by the `Year` axis.

/// Seconds in one UTC day.
pub const SECS_PER_DAY: i64 = 86_400;

/// Largest storable day number (2149-06-06); larger dates are clamped to it.
pub const MAX_DAY: u32 = 65_535;

/// First calendar year representable by a day number (day 0 = 1970-01-01).
pub const MIN_YEAR: u16 = 1970;

/// Last calendar year containing a representable day (`MAX_DAY` falls in 2149).
pub const MAX_YEAR: u16 = 2149;

/// Number of year slots used by year accumulators (`year - MIN_YEAR` indexes them).
pub const YEAR_SLOTS: usize = 200;

/// Converts unix seconds (UTC) to a day number.
///
/// Input: seconds since the epoch, possibly negative. Output: `floor(secs / 86400)`
/// clamped to `[0, MAX_DAY]`.
pub fn day_from_unix_secs(secs: i64) -> u32 {
    clamp_day(secs.div_euclid(SECS_PER_DAY))
}

/// Clamps a signed day count to the storable range `[0, MAX_DAY]`.
pub fn clamp_day(days: i64) -> u32 {
    days.clamp(0, i64::from(MAX_DAY)) as u32
}

/// Converts a day number back to the unix seconds of its midnight (UTC).
pub fn unix_secs_from_day(day: u32) -> i64 {
    i64::from(day) * SECS_PER_DAY
}

/// Hinnant's `civil_from_days`: day count since 1970-01-01 → `(year, month 1..=12, day 1..=31)`.
///
/// Integer only; valid for any `i64` that does not overflow the intermediate arithmetic
/// (± millions of years).
pub const fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Hinnant's `days_from_civil`: `(year, month 1..=12, day 1..=31)` → day count since 1970-01-01.
///
/// No validation: out-of-range months/days produce the arithmetic continuation.
pub const fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let m = month as i64;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146_097 + doe - 719_468
}

/// Day number of January 1st of `year` (may be negative or above `MAX_DAY`).
pub const fn first_day_of_year(year: i64) -> i64 {
    days_from_civil(year, 1, 1)
}

/// Day range `[lo, hi)` covering calendar `year`, clamped to storable days.
///
/// Output: `None` when the year has no storable day (outside `MIN_YEAR..=MAX_YEAR`).
pub fn year_day_range(year: u32) -> Option<(u32, u32)> {
    if year < u32::from(MIN_YEAR) || year > u32::from(MAX_YEAR) {
        return None;
    }
    let lo = clamp_day(first_day_of_year(i64::from(year)));
    let hi = first_day_of_year(i64::from(year) + 1).clamp(0, i64::from(MAX_DAY) + 1) as u32;
    Some((lo, hi))
}

const YEAR_START_LEN: usize = (MAX_YEAR - MIN_YEAR) as usize + 2;

/// `YEAR_START[k]` = first day of year `MIN_YEAR + k` (last entry: first day of `MAX_YEAR + 1`).
const YEAR_START: [u32; YEAR_START_LEN] = {
    let mut t = [0u32; YEAR_START_LEN];
    let mut k = 0;
    while k < YEAR_START_LEN {
        t[k] = first_day_of_year(MIN_YEAR as i64 + k as i64) as u32;
        k += 1;
    }
    t
};

/// Year slot (`year - MIN_YEAR`, `0..YEAR_SLOTS`) of a stored day number. Hot path: no division
/// loop, one multiply plus at most two table comparisons.
#[inline]
pub fn year_slot(day: u32) -> usize {
    let day = day.min(MAX_DAY);
    // 146097 days per 400 years: estimate, then correct by at most one either way.
    let mut y = (u64::from(day) * 400 / 146_097) as usize;
    if y + 1 < YEAR_START_LEN && YEAR_START[y + 1] <= day {
        y += 1;
    }
    if y > 0 && YEAR_START[y] > day {
        y -= 1;
    }
    y
}

/// Calendar year of a stored day number (1970..=2149).
#[inline]
pub fn year_of_day(day: u32) -> u16 {
    MIN_YEAR + year_slot(day) as u16
}

/// Formats a day number as `YYYY-MM-DD`.
pub fn format_ymd(day: u32) -> String {
    let (y, m, d) = civil_from_days(i64::from(day));
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_and_known_days() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 1, 1), 10_957);
        assert_eq!(days_from_civil(2026, 11, 30), 20_787);
        assert_eq!(format_ymd(20_787), "2026-11-30");
        assert_eq!(format_ymd(0), "1970-01-01");
    }

    #[test]
    fn leap_days() {
        // 2000 is leap (divisible by 400), 2100 is not, 2024 is.
        let feb29_2000 = days_from_civil(2000, 2, 29);
        assert_eq!(civil_from_days(feb29_2000), (2000, 2, 29));
        assert_eq!(civil_from_days(feb29_2000 + 1), (2000, 3, 1));
        let feb28_2100 = days_from_civil(2100, 2, 28);
        assert_eq!(civil_from_days(feb28_2100 + 1), (2100, 3, 1));
        let feb29_2024 = days_from_civil(2024, 2, 29);
        assert_eq!(civil_from_days(feb29_2024), (2024, 2, 29));
        assert_eq!(first_day_of_year(2101) - first_day_of_year(2100), 365);
        assert_eq!(first_day_of_year(2025) - first_day_of_year(2024), 366);
    }

    #[test]
    fn round_trip_all_storable_days() {
        for day in 0..=MAX_DAY {
            let (y, m, d) = civil_from_days(i64::from(day));
            assert_eq!(days_from_civil(y, m, d), i64::from(day));
            assert_eq!(i64::from(year_of_day(day)), y, "day {day}");
        }
    }

    #[test]
    fn secs_conversion_and_clamp() {
        assert_eq!(day_from_unix_secs(0), 0);
        assert_eq!(day_from_unix_secs(86_399), 0);
        assert_eq!(day_from_unix_secs(86_400), 1);
        assert_eq!(day_from_unix_secs(-1), 0);
        assert_eq!(day_from_unix_secs(i64::MAX), MAX_DAY);
        assert_eq!(unix_secs_from_day(2), 172_800);
        assert_eq!(year_of_day(MAX_DAY), MAX_YEAR);
        assert!(year_slot(MAX_DAY) < YEAR_SLOTS);
    }

    #[test]
    fn year_ranges() {
        assert_eq!(year_day_range(1970), Some((0, 365)));
        assert_eq!(year_day_range(1969), None);
        assert_eq!(year_day_range(2150), None);
        let (lo, hi) = year_day_range(2149).unwrap();
        assert_eq!(hi, MAX_DAY + 1);
        assert!(lo < hi);
        let (lo, hi) = year_day_range(2024).unwrap();
        assert_eq!(hi - lo, 366);
    }
}
