//! Output: JSON on stdout (`--json`) or English human-readable tables.
//!
//! Everything is rendered into a `String` first and written in one call; a
//! closed pipe (`whosmailing query | head`) is not an error.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::Path;

use serde::Serialize;
use whosmailing_model::dates::format_ymd;
use whosmailing_model::{Axis, LevelResult, Node, NodeDetail};

use crate::error::CliError;

/// Writes `text` to stdout; a broken pipe is silently accepted.
///
/// # Errors
/// Any other I/O error (exit 1).
pub fn emit(text: &str) -> Result<(), CliError> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

/// Serializes `value` as pretty JSON followed by a newline, on stdout.
///
/// # Errors
/// Serialization or I/O failure (exit 1).
pub fn emit_json<T: Serialize + ?Sized>(value: &T) -> Result<(), CliError> {
    let mut s = serde_json::to_string_pretty(value)?;
    s.push('\n');
    emit(&s)
}

/// The one range the terminal escapes that `whosmailing_headers::is_invisible_or_control`
/// deliberately leaves out: the ideographic variation selectors
/// U+E0100..=U+E01EF. The headers class keeps them because display names use
/// them to select ideographic forms; a terminal gets no such selection from
/// them, they render as nothing and can hide a difference between two
/// otherwise identical strings, so they are escaped here. Everything else
/// (U+FFF0..=U+FFF8, the rest of U+E0080..=U+E0FFF, tags, Cf) is already in the
/// shared class (checked by `local_extra_is_only_the_ideographic_variation_selectors`):
/// do not add here what belongs there. The emoji variation selectors
/// U+FE00..=U+FE0F are kept as-is on purpose, so emoji still render.
fn is_local_extra(c: char) -> bool {
    matches!(c, '\u{E0100}'..='\u{E01EF}')
}

/// `true` for the characters that must never reach a terminal as-is: every C0
/// control (no exception: `\n`, `\t`, ESC, BEL included), DEL, every C1
/// control, and the invisible or direction-changing format characters used for
/// spoofing. The class is `whosmailing_headers::is_invisible_or_control` (the
/// single shared definition, G21) plus [`is_local_extra`].
fn is_unsafe_char(c: char) -> bool {
    whosmailing_headers::is_invisible_or_control(c) || is_local_extra(c)
}

/// Makes `s` safe to print on a terminal: every character for which
/// [`is_unsafe_char`] holds is replaced by its `\u{..}` escape (lowercase hex,
/// no padding, e.g. ESC becomes `\u{1b}`). Everything else, including
/// non-ASCII text and emoji, is kept. Borrowed when nothing changes; applying
/// it twice gives the same result.
///
/// Every string that human (non-JSON) output takes from a database, a header
/// or an argument goes through this function ([`Table::row`], [`node_label`],
/// [`display_path`], the error report). JSON output is escaped by `serde_json`
/// and does not use it.
pub fn sanitize(s: &str) -> Cow<'_, str> {
    if !s.chars().any(is_unsafe_char) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if is_unsafe_char(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Like [`sanitize`] but keeps `\n` as a line break, for multi-line text such
/// as clap's usage errors and `--help`. Every other unsafe character, `\r`
/// included, is escaped.
pub fn sanitize_keep_newlines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&sanitize(line));
    }
    out
}

/// A path rendered for human output ([`sanitize`]d, lossy for non-UTF-8).
pub fn display_path(p: &Path) -> String {
    sanitize(&p.to_string_lossy()).into_owned()
}

/// Human byte count, decimal units (`1 KB = 1000 B`), e.g. `18.4 MB`.
pub fn fmt_bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if b < 1000 {
        return format!("{b} B");
    }
    let mut v = b as f64 / 1000.0;
    let mut i = 0;
    while v >= 999.95 && i + 1 < UNITS.len() {
        v /= 1000.0;
        i += 1;
    }
    format!("{v:.1} {}", UNITS[i])
}

/// Milliseconds from a duration, rounded to the microsecond (JSON readability).
pub fn ms(d: std::time::Duration) -> f64 {
    (d.as_secs_f64() * 1_000_000.0).round() / 1000.0
}

/// Integer with thousands separators: `1234567` → `1,234,567`.
pub fn fmt_int(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `YYYY-MM-DD`, or `-` for the empty-group sentinels.
pub fn fmt_day(day: u32) -> String {
    if day == u32::MAX {
        "-".to_owned()
    } else {
        format_ymd(day)
    }
}

/// Milliseconds with three significant decimals (`0.412 ms`, `12.3 ms`).
pub fn fmt_ms(ms: f64) -> String {
    if ms < 10.0 {
        format!("{ms:.3} ms")
    } else if ms < 1000.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.0} ms")
    }
}

/// Display text of a node label; id 0 gets an English placeholder.
pub fn node_label(node: &Node) -> String {
    if !node.label.is_empty() {
        return sanitize(&node.label).into_owned();
    }
    match node.axis {
        Axis::Label => "(no label)".to_owned(),
        _ => "(unknown)".to_owned(),
    }
}

/// Column alignment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// Pad on the right.
    Left,
    /// Pad on the left (numbers).
    Right,
}

/// A minimal text table: headers, rows, per-column alignment, two-space gutter.
pub struct Table {
    headers: Vec<&'static str>,
    align: Vec<Align>,
    rows: Vec<Vec<String>>,
}

impl Table {
    /// New table; `cols` = `(header, alignment)` per column.
    pub fn new(cols: &[(&'static str, Align)]) -> Self {
        Self {
            headers: cols.iter().map(|c| c.0).collect(),
            align: cols.iter().map(|c| c.1).collect(),
            rows: Vec::new(),
        }
    }

    /// Appends a row (missing cells render empty; extra cells are ignored).
    /// Every cell is [`sanitize`]d here, so a table can never print a control
    /// or bidi character, and column widths are computed on what is printed.
    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(
            cells
                .into_iter()
                .map(|c| sanitize(&c).into_owned())
                .collect(),
        );
    }

    /// Renders the table with a dashed rule under the header.
    pub fn render(&self, out: &mut String) {
        let n = self.headers.len();
        let mut w: Vec<usize> = self.headers.iter().map(|h| h.chars().count()).collect();
        for r in &self.rows {
            for (i, c) in r.iter().take(n).enumerate() {
                w[i] = w[i].max(c.chars().count());
            }
        }
        let line = |out: &mut String, cells: &mut dyn Iterator<Item = &str>| {
            let mut s = String::new();
            for (i, (&width, &align)) in w.iter().zip(&self.align).enumerate() {
                let c = cells.next().unwrap_or("");
                let pad = width.saturating_sub(c.chars().count());
                if i > 0 {
                    s.push_str("  ");
                }
                if align == Align::Right {
                    s.extend(std::iter::repeat_n(' ', pad));
                    s.push_str(c);
                } else {
                    s.push_str(c);
                    if i + 1 < n {
                        s.extend(std::iter::repeat_n(' ', pad));
                    }
                }
            }
            out.push_str(s.trim_end());
            out.push('\n');
        };
        line(out, &mut self.headers.iter().copied());
        let rule: Vec<String> = w.iter().map(|&k| "-".repeat(k)).collect();
        line(out, &mut rule.iter().map(String::as_str));
        for r in &self.rows {
            line(out, &mut r.iter().map(String::as_str));
        }
    }
}

fn node_row(rank: usize, n: &Node) -> Vec<String> {
    vec![
        rank.to_string(),
        n.key.to_string(),
        node_label(n),
        n.sublabel
            .as_deref()
            .map(|s| sanitize(s).into_owned())
            .unwrap_or_default(),
        fmt_int(u64::from(n.count)),
        fmt_bytes(n.bytes),
        fmt_int(u64::from(n.unread)),
        fmt_day(n.first_day),
        fmt_day(n.last_day),
    ]
}

fn node_table() -> Table {
    Table::new(&[
        ("#", Align::Right),
        ("key", Align::Right),
        ("label", Align::Left),
        ("sublabel", Align::Left),
        ("count", Align::Right),
        ("bytes", Align::Right),
        ("unread", Align::Right),
        ("first", Align::Left),
        ("last", Align::Left),
    ])
}

/// Human rendering of a [`LevelResult`].
pub fn render_level(r: &LevelResult) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Level {} ({}): {} groups, {} messages, {}, {} unread{}",
        r.depth,
        r.axis,
        fmt_int(u64::from(r.group_count)),
        fmt_int(u64::from(r.totals.count)),
        fmt_bytes(r.totals.bytes),
        fmt_int(u64::from(r.totals.unread)),
        if r.multi_membership {
            " (multi-membership: a message counts in each of its labels)"
        } else {
            ""
        }
    );
    let mut t = node_table();
    for (i, n) in r.nodes.iter().enumerate() {
        t.row(node_row(i + 1, n));
    }
    if let Some(o) = &r.others {
        t.row(vec![
            String::new(),
            String::new(),
            format!("(others: {} groups)", fmt_int(u64::from(o.groups))),
            String::new(),
            fmt_int(u64::from(o.count)),
            fmt_bytes(o.bytes),
            fmt_int(u64::from(o.unread)),
        ]);
    }
    t.render(&mut out);
    let _ = writeln!(
        out,
        "generation {}, {}",
        r.generation,
        fmt_ms(r.elapsed_us as f64 / 1000.0)
    );
    out
}

/// Human rendering of a [`NodeDetail`].
pub fn render_detail(d: &NodeDetail) -> String {
    let mut out = String::new();
    let n = &d.node;
    let _ = writeln!(
        out,
        "{} `{}` (key {}){}",
        n.axis,
        node_label(n),
        n.key,
        n.sublabel
            .as_deref()
            .map(|s| format!(" - {}", sanitize(s)))
            .unwrap_or_default()
    );
    let _ = writeln!(
        out,
        "  {} messages, {}, {} unread, {:.2} % of the level",
        fmt_int(u64::from(n.count)),
        fmt_bytes(n.bytes),
        fmt_int(u64::from(n.unread)),
        d.share_of_level * 100.0
    );
    let _ = writeln!(
        out,
        "  first {}, last {}, color {}",
        fmt_day(n.first_day),
        fmt_day(n.last_day),
        n.color.to_hex()
    );
    let a = &d.attachments;
    let _ = writeln!(
        out,
        "  attachments: {} of {} scanned messages ({} in this node); pdf {} ({}), images {} ({}), archives {} ({}), other {} ({})",
        fmt_int(u64::from(a.with_attachments)),
        fmt_int(u64::from(a.scanned)),
        fmt_int(u64::from(n.count)),
        fmt_int(u64::from(a.pdf.count)),
        fmt_bytes(a.pdf.bytes),
        fmt_int(u64::from(a.images.count)),
        fmt_bytes(a.images.bytes),
        fmt_int(u64::from(a.archives.count)),
        fmt_bytes(a.archives.bytes),
        fmt_int(u64::from(a.other.count)),
        fmt_bytes(a.other.bytes),
    );
    if !d.per_year.is_empty() {
        out.push_str("\nPer year\n");
        let mut t = Table::new(&[
            ("year", Align::Left),
            ("count", Align::Right),
            ("bytes", Align::Right),
        ]);
        for y in &d.per_year {
            t.row(vec![
                y.year.to_string(),
                fmt_int(u64::from(y.count)),
                fmt_bytes(y.bytes),
            ]);
        }
        t.render(&mut out);
    }
    if !d.top_senders.is_empty() {
        out.push_str("\nTop senders\n");
        let mut t = node_table();
        for (i, s) in d.top_senders.iter().enumerate() {
            t.row(node_row(i + 1, s));
        }
        t.render(&mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DOC: the shared headers class covers the whole old `is_local_extra` list
    /// except U+E0100..=U+E01EF (which `is_local_extra` now covers alone).
    #[test]
    fn local_extra_is_only_the_ideographic_variation_selectors() {
        let shared = whosmailing_headers::is_invisible_or_control;
        for c in ('\u{FFF0}'..='\u{FFF8}').chain('\u{E0080}'..='\u{E0FFF}') {
            let vs = ('\u{E0100}'..='\u{E01EF}').contains(&c);
            assert_eq!(shared(c), !vs, "U+{:04X}", u32::from(c));
            assert_eq!(is_local_extra(c), vs, "U+{:04X}", u32::from(c));
            assert!(is_unsafe_char(c), "U+{:04X}", u32::from(c));
        }
        assert!(!is_local_extra('\u{E0FFF}') && !is_local_extra('\u{FE0F}'));
        assert_eq!(sanitize("a\u{E0100}b"), "a\\u{e0100}b");
        assert_eq!(sanitize("a\u{FE0F}b"), "a\u{FE0F}b");
    }

    #[test]
    fn bytes_format() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(999), "999 B");
        assert_eq!(fmt_bytes(1_000), "1.0 KB");
        assert_eq!(fmt_bytes(18_400_000), "18.4 MB");
        assert_eq!(fmt_bytes(999_999), "1.0 MB");
        assert_eq!(fmt_bytes(u64::MAX), "18446.7 PB");
    }

    #[test]
    fn int_format() {
        assert_eq!(fmt_int(0), "0");
        assert_eq!(fmt_int(999), "999");
        assert_eq!(fmt_int(1_000), "1,000");
        assert_eq!(fmt_int(1_234_567), "1,234,567");
    }

    #[test]
    fn day_format() {
        assert_eq!(fmt_day(0), "1970-01-01");
        assert_eq!(fmt_day(u32::MAX), "-");
    }

    #[test]
    fn sanitize_escapes_controls_and_format_chars() {
        assert_eq!(sanitize("plain é 📁 ü"), "plain é 📁 ü");
        assert!(matches!(sanitize("plain"), Cow::Borrowed(_)));
        assert_eq!(sanitize("a\u{1b}[2Jb"), "a\\u{1b}[2Jb");
        assert_eq!(sanitize("\u{1b}]0;T\u{7}"), "\\u{1b}]0;T\\u{7}");
        assert_eq!(sanitize("x\ny\tz\r"), "x\\u{a}y\\u{9}z\\u{d}");
        assert_eq!(sanitize("\u{0}\u{7f}"), "\\u{0}\\u{7f}");
        // C1.
        assert_eq!(sanitize("\u{80}\u{9b}\u{9f}"), "\\u{80}\\u{9b}\\u{9f}");
        // Bidi, zero width, BOM, isolates.
        assert_eq!(
            sanitize("a\u{202e}b\u{200b}c\u{feff}d\u{2066}e\u{200f}\u{061c}"),
            "a\\u{202e}b\\u{200b}c\\u{feff}d\\u{2066}e\\u{200f}\\u{61c}"
        );
        // Idempotent.
        let once = sanitize("\u{1b}x\u{202e}").into_owned();
        assert_eq!(sanitize(&once), once);
    }

    /// G21: the class is the shared headers definition, so a character headers
    /// strips can never be printed raw by the CLI (the former private copy
    /// missed U+1BCA0..=U+1BCA3 and U+1D173..=U+1D17A).
    #[test]
    fn unsafe_class_is_a_superset_of_the_shared_headers_class() {
        for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
            if whosmailing_headers::is_invisible_or_control(c) {
                assert!(
                    is_unsafe_char(c),
                    "{c:?} escaped by headers, raw in the CLI"
                );
            }
        }
        assert_eq!(sanitize("a\u{1BCA0}\u{1D173}b"), "a\\u{1bca0}\\u{1d173}b");
        assert_eq!(sanitize("\u{2028}\u{2029}"), "\\u{2028}\\u{2029}");
    }

    #[test]
    fn local_extras_are_escaped_and_ordinary_text_is_kept() {
        assert_eq!(sanitize("\u{FFF0}\u{FFF8}"), "\\u{fff0}\\u{fff8}");
        assert_eq!(sanitize("\u{E0080}\u{E0FFF}"), "\\u{e0080}\\u{e0fff}");
        // Not unsafe: the neighbours of the extras, text, emoji, a no-break space.
        let kept = "\u{FFEF}é€日本\u{1F4C1}\u{A0}\u{E1000}";
        assert!(matches!(sanitize(kept), Cow::Borrowed(_)));
    }

    #[test]
    fn sanitize_keep_newlines_only_spares_the_line_break() {
        assert_eq!(
            sanitize_keep_newlines("a\n  b\r\u{202e}c\n"),
            "a\n  b\\u{d}\\u{202e}c\n"
        );
        assert_eq!(sanitize_keep_newlines("plain"), "plain");
    }

    #[test]
    fn table_cells_are_sanitized() {
        let mut t = Table::new(&[("name", Align::Left), ("n", Align::Right)]);
        t.row(vec!["\u{1b}[31m".into(), "1".into()]);
        let mut s = String::new();
        t.render(&mut s);
        assert!(!s.contains('\u{1b}'));
        assert!(s.contains("\\u{1b}[31m"));
    }

    #[test]
    fn table_alignment() {
        let mut t = Table::new(&[("name", Align::Left), ("n", Align::Right)]);
        t.row(vec!["a".into(), "1".into()]);
        t.row(vec!["long name".into(), "1,000".into()]);
        let mut s = String::new();
        t.render(&mut s);
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(lines[0], "name           n");
        assert_eq!(lines[2], "a              1");
        assert_eq!(lines[3], "long name  1,000");
    }
}
