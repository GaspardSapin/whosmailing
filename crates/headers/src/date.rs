//! `Date` header parsing (fallback when IMAP `INTERNALDATE` is missing).

use mail_parser::{DateTime, HeaderForm, MONTH};

/// Parses a `Date` field value into Unix seconds (UTC, zone offset applied).
///
/// Uses `mail-parser`'s lenient RFC 5322 date parser, then an RFC 3339 parse
/// as a second chance (some automated senders emit ISO dates). Dates with an
/// out-of-range component (year outside 1900–3000, day past the end of its
/// month, hour 25, ...) or an unknown month name are rejected. Returns `None`
/// when nothing parses. Never panics.
///
/// ```
/// use whosmailing_headers::parse_date;
/// assert_eq!(parse_date(b"Sat, 20 Nov 2021 14:22:01 -0800"), Some(1_637_446_921));
/// assert_eq!(parse_date(b"not a date"), None);
/// ```
pub fn parse_date(value: &[u8]) -> Option<i64> {
    let value = value.trim_ascii();
    if value.is_empty() {
        return None;
    }
    let parsed = HeaderForm::Date.parse(value);
    if let Some(date) = parsed.value().as_datetime()
        && in_range(&date)
        && names_its_month(value, &date)
    {
        return Some(date.to_timestamp());
    }
    let text = std::str::from_utf8(value).ok()?;
    DateTime::parse_rfc3339(text)
        .filter(in_range)
        .map(|date| date.to_timestamp())
}

/// `DateTime::is_valid` plus a day-of-month check (`31 Feb` is rejected).
fn in_range(date: &DateTime) -> bool {
    date.is_valid() && date.day <= days_in_month(date.year, date.month)
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// mail-parser maps month names through a perfect hash without checking the
/// letters (`Foo` parses as November); require the parsed month's
/// abbreviation to actually appear in the value.
fn names_its_month(value: &[u8], date: &DateTime) -> bool {
    let Some(name) = usize::from(date.month)
        .checked_sub(1)
        .and_then(|index| MONTH.get(index))
    else {
        return false;
    };
    let name = name.as_bytes();
    value
        .windows(name.len())
        .any(|window| window.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc5322_dates() {
        assert_eq!(
            parse_date(b" Sat, 20 Nov 2021 14:22:01 -0800\r\n"),
            Some(1_637_446_921)
        );
        assert_eq!(
            parse_date(b"20 Nov 2021 22:22:01 +0000"),
            Some(1_637_446_921)
        );
        assert_eq!(parse_date(b"Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            parse_date(b"Tue, 29 Feb 2000 00:00:00 +0000"),
            Some(951_782_400)
        );
        assert_eq!(
            parse_date(b"fri, 13 FEB 2009 23:31:30 +0000"),
            Some(1_234_567_890)
        );
        assert_eq!(
            parse_date(b"Sat, 20 Nov 2021 14:22:01 -0800 (PST)"),
            Some(1_637_446_921)
        );
    }

    #[test]
    fn rfc3339_fallback() {
        assert_eq!(parse_date(b"2021-11-20T22:22:01Z"), Some(1_637_446_921));
        assert_eq!(
            parse_date(b"2021-11-20T14:22:01-08:00"),
            Some(1_637_446_921)
        );
    }

    #[test]
    fn rejects_garbage() {
        for value in [
            &b""[..],
            b"   ",
            b"not a date",
            b"Sat, 45 Foo 2021 99:99:99 +9999",
            b"\xFF\xFE\x00",
            b"9999-99-99T99:99:99Z",
            b"Mon, 1 Jan 1800 00:00:00 +0000",
            b"Fri, 13 Foo 2009 23:31:30 +0000",
            b"Fri, 31 Feb 2009 23:31:30 +0000",
            b"Sun, 29 Feb 2100 00:00:00 +0000",
            b"2009-02-30T00:00:00Z",
        ] {
            assert_eq!(parse_date(value), None, "{value:?}");
        }
    }
}
