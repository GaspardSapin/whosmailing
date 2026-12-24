//! `whosmailing headers parse`: debug the header parser on one field value.
//!
//! JSON: for `from`/`to`, an array of
//! `{name, local, domain, addr, registrable}` (the `Address` fields plus the
//! full address and its registrable domain); for `date`,
//! `{unixSecs, day, utc}` (all `null` when unparsable).

use std::fmt::Write as _;

use serde::Serialize;
use whosmailing_headers::{Address, parse_address_list, parse_date};
use whosmailing_model::dates::{civil_from_days, day_from_unix_secs};

use crate::args::{FieldArg, HeadersParseArgs};
use crate::error::CliError;
use crate::output::{Align, Table, emit, emit_json};

/// One parsed mailbox.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedAddress {
    /// `name`, `local`, `domain` (full host).
    #[serde(flatten)]
    pub address: Address,
    /// `local@domain`.
    pub addr: String,
    /// Registrable domain of `domain` (Public Suffix List).
    pub registrable: String,
}

/// A parsed `Date` value.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedDate {
    /// Unix seconds (UTC).
    pub unix_secs: Option<i64>,
    /// Stored day number (UTC days since 1970, clamped to `0..=65535`).
    pub day: Option<u32>,
    /// `YYYY-MM-DDTHH:MM:SSZ`.
    pub utc: Option<String>,
}

/// Parses an address-list value.
pub fn parse_addresses(value: &[u8]) -> Vec<ParsedAddress> {
    parse_address_list(value)
        .into_iter()
        .map(|a| ParsedAddress {
            addr: a.addr(),
            registrable: a.registrable().to_owned(),
            address: a,
        })
        .collect()
}

/// Parses a `Date` value.
pub fn parse_date_value(value: &[u8]) -> ParsedDate {
    let secs = parse_date(value);
    ParsedDate {
        unix_secs: secs,
        day: secs.map(day_from_unix_secs),
        utc: secs.map(fmt_utc),
    }
}

fn fmt_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        tod / 3600,
        tod / 60 % 60,
        tod % 60
    )
}

/// Runs `headers parse`.
///
/// # Errors
/// Only output failures (exit 1); unparsable input yields an empty result.
pub fn parse_cmd(a: &HeadersParseArgs, json: bool) -> Result<(), CliError> {
    let value = a.value.as_bytes();
    match a.field {
        FieldArg::From | FieldArg::To => {
            let list = parse_addresses(value);
            if json {
                return emit_json(&list);
            }
            if list.is_empty() {
                return emit("No address found.\n");
            }
            let mut t = Table::new(&[
                ("#", Align::Right),
                ("address", Align::Left),
                ("name", Align::Left),
                ("host", Align::Left),
                ("registrable", Align::Left),
            ]);
            for (i, p) in list.iter().enumerate() {
                t.row(vec![
                    (i + 1).to_string(),
                    p.addr.clone(),
                    p.address.name.clone(),
                    p.address.domain.clone(),
                    p.registrable.clone(),
                ]);
            }
            let mut out = String::new();
            t.render(&mut out);
            emit(&out)
        }
        FieldArg::Date => {
            let d = parse_date_value(value);
            if json {
                return emit_json(&d);
            }
            let mut out = String::new();
            match (d.unix_secs, d.day, &d.utc) {
                (Some(s), Some(day), Some(utc)) => {
                    let _ = writeln!(out, "{utc} (unix {s}, day {day})");
                }
                _ => out.push_str("Unparsable date.\n"),
            }
            emit(&out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_with_registrable() {
        let v = parse_addresses(b"\"Doe, John\" <John@News.Example.CO.UK>, b@y.com");
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].addr, "john@news.example.co.uk");
        assert_eq!(v[0].registrable, "example.co.uk");
        assert_eq!(v[0].address.name, "Doe, John");
        let j = serde_json::to_value(&v[0]).unwrap();
        assert_eq!(j["local"], "john");
        assert_eq!(j["domain"], "news.example.co.uk");
    }

    #[test]
    fn date_value() {
        let d = parse_date_value(b"Tue, 1 Dec 2026 10:20:30 +0100");
        assert_eq!(d.utc.as_deref(), Some("2026-12-01T09:20:30Z"));
        assert_eq!(d.day, Some(20_788));
        let bad = parse_date_value(b"not a date");
        assert!(bad.unix_secs.is_none() && bad.day.is_none());
    }

    #[test]
    fn utc_before_epoch() {
        assert_eq!(fmt_utc(-1), "1969-12-31T23:59:59Z");
    }
}
