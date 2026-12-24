//! `INTERNALDATE` grammar to [`InternalDate`], validated by position, no `chrono` (spec 04 section 5.6).
//!
//! The text is `"dd-Mon-yyyy hh:mm:ss +zzzz"` (RFC 3501 `date-time`): 26 bytes, the day written with two digits or
//! a space and one digit. Anything else is `None`: the engine then falls back to the `Date` header.

use super::InternalDate;

/// Exact length of the date-time text.
const DATE_TIME_LEN: usize = 26;
/// First year the scan accepts (the epoch of the model's day counter).
const MIN_YEAR: u16 = 1970;
/// Last year the scan accepts.
const MAX_YEAR: u16 = 2149;
/// Largest zone offset, in minutes (14 hours).
const MAX_ZONE_MINUTES: i16 = 14 * 60;
/// The English month abbreviations of RFC 3501, in order.
const MONTHS: [&[u8; 3]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];

/// Parses the content of the quoted `INTERNALDATE` string.
///
/// Input: the bytes between the quotes. Output: the components, or `None` when any position breaks the grammar,
/// the month is not an English abbreviation (case-insensitive), the day does not exist in that month and year,
/// the year is outside 1970..=2149, the hour is 24 or more, the minute or second 60 or more, or the zone is more
/// than 14 hours from UTC.
pub(crate) fn parse(text: &[u8]) -> Option<InternalDate> {
    if text.len() != DATE_TIME_LEN {
        return None;
    }
    let day = match (*text.first()?, *text.get(1)?) {
        (b' ', d) if d.is_ascii_digit() => d - b'0',
        (t, d) if t.is_ascii_digit() && d.is_ascii_digit() => digit(t)? * 10 + digit(d)?,
        _ => return None,
    };
    if *text.get(2)? != b'-' || *text.get(6)? != b'-' || *text.get(11)? != b' ' {
        return None;
    }
    let month_text = text.get(3..6)?;
    let month = MONTHS
        .iter()
        .position(|m| m.eq_ignore_ascii_case(month_text))?;
    let month = u8::try_from(month + 1).ok()?;
    let year = u16::try_from(number(text.get(7..11)?)?).ok()?;
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    if *text.get(14)? != b':' || *text.get(17)? != b':' || *text.get(20)? != b' ' {
        return None;
    }
    let hour = u8::try_from(number(text.get(12..14)?)?).ok()?;
    let minute = u8::try_from(number(text.get(15..17)?)?).ok()?;
    let second = u8::try_from(number(text.get(18..20)?)?).ok()?;
    if hour >= 24 || minute >= 60 || second >= 60 {
        return None;
    }
    let sign: i16 = match *text.get(21)? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let zone_hours = i16::try_from(number(text.get(22..24)?)?).ok()?;
    let zone_mins = i16::try_from(number(text.get(24..26)?)?).ok()?;
    if zone_mins >= 60 {
        return None;
    }
    let magnitude = zone_hours * 60 + zone_mins;
    if magnitude > MAX_ZONE_MINUTES {
        return None;
    }
    Some(InternalDate {
        year,
        month,
        day,
        hour,
        minute,
        second,
        zone_minutes: sign * magnitude,
    })
}

/// The value of one ASCII digit.
fn digit(b: u8) -> Option<u8> {
    b.is_ascii_digit().then(|| b - b'0')
}

/// A fixed-width run of ASCII digits as a number.
fn number(digits: &[u8]) -> Option<u32> {
    let mut value: u32 = 0;
    for &b in digits {
        value = value * 10 + u32::from(digit(b)?);
    }
    Some(value)
}

/// Days of `month` (1..=12) in `year` (Gregorian).
fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn date(text: &str) -> Option<InternalDate> {
        parse(text.as_bytes())
    }

    #[test]
    fn gmail_dates_parse() {
        let d = date("17-Jul-1996 02:44:25 -0700").unwrap();
        assert_eq!(
            d,
            InternalDate {
                year: 1996,
                month: 7,
                day: 17,
                hour: 2,
                minute: 44,
                second: 25,
                zone_minutes: -420
            }
        );
        let d = date(" 5-Feb-2024 23:59:59 +0530").unwrap();
        assert_eq!((d.day, d.month, d.zone_minutes), (5, 2, 330));
        assert_eq!(date("01-JAN-1970 00:00:00 +0000").unwrap().month, 1);
        assert_eq!(
            date("31-dec-2149 23:59:59 -1400").unwrap().zone_minutes,
            -840
        );
        assert_eq!(date("01-Jan-2000 00:00:00 -0000").unwrap().zone_minutes, 0);
    }

    #[test]
    fn leap_days_follow_the_gregorian_rule() {
        assert!(date("29-Feb-2024 10:00:00 +0000").is_some());
        assert!(date("29-Feb-2000 10:00:00 +0000").is_some());
        assert!(date("29-Feb-2023 10:00:00 +0000").is_none());
        assert!(date("29-Feb-2100 10:00:00 +0000").is_none());
        assert!(date("31-Apr-2024 10:00:00 +0000").is_none());
        assert!(date("00-Jan-2024 10:00:00 +0000").is_none());
    }

    #[test]
    fn every_deviation_is_none() {
        for bad in [
            "",
            "17-Jul-1996 02:44:25 -07:00",
            "17-Jul-1996 02:44:25 -070",
            "17-Jul-1996 02:44:25 -07000",
            "17-Jul-1996 02:44:25 *0700",
            "17-Jul-1996 02:44:25 -0760",
            "17-Jul-1996 02:44:25 +1401",
            "17-Jul-1996 02:44:25 +1500",
            "17-Jul-1996 24:00:00 +0000",
            "17-Jul-1996 23:60:00 +0000",
            "17-Jul-1996 23:00:60 +0000",
            "17-Jul-1969 23:00:00 +0000",
            "17-Jul-2150 23:00:00 +0000",
            "17-Jux-1996 02:44:25 -0700",
            "17/Jul/1996 02:44:25 -0700",
            "17-Jul-1996T02:44:25 -0700",
            "17-Jul-1996 02-44-25 -0700",
            "17-Jul-1996 02:44:25  0700",
            "1-Jul-1996 02:44:25 -0700 ",
            "x7-Jul-1996 02:44:25 -0700",
            "  -Jul-1996 02:44:25 -0700",
            "17-Jul-19a6 02:44:25 -0700",
            "17-Jul-1996 0a:44:25 -0700",
            "17-Jul-1996 02:44:25 -0700 extra",
        ] {
            assert_eq!(date(bad), None, "{bad:?}");
        }
        assert_eq!(parse("17-Jul-1996 02:44:25 \u{e9}0700".as_bytes()), None);
    }

    proptest! {
        #[test]
        fn never_panics_and_valid_results_are_in_range(bytes in proptest::collection::vec(any::<u8>(), 0..40)) {
            if let Some(d) = parse(&bytes) {
                prop_assert!((1970..=2149).contains(&d.year));
                prop_assert!((1..=12).contains(&d.month));
                prop_assert!((1..=31).contains(&d.day));
                prop_assert!(d.hour < 24 && d.minute < 60 && d.second < 60);
                prop_assert!((-840..=840).contains(&d.zone_minutes));
            }
        }

        #[test]
        fn well_formed_dates_always_parse(
            y in 1970_u16..=2149, m in 0_usize..12, d in 1_u8..=28,
            h in 0_u8..24, mi in 0_u8..60, s in 0_u8..60,
            neg in any::<bool>(), zh in 0_u8..14, zm in 0_u8..60,
        ) {
            let month = std::str::from_utf8(MONTHS[m]).unwrap();
            let sign = if neg { '-' } else { '+' };
            let text = format!("{d:2}-{month}-{y:04} {h:02}:{mi:02}:{s:02} {sign}{zh:02}{zm:02}");
            let got = parse(text.as_bytes());
            prop_assert!(got.is_some(), "{}", text);
            let got = got.unwrap();
            prop_assert_eq!((got.year, usize::from(got.month) - 1, got.day), (y, m, d));
        }
    }
}
