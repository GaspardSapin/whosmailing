//! The native confirmation window of a real trash move (spec `docs/specs/07-trash.md` sections 8.5 and 11.5,
//! decision D20, invariant I44).
//!
//! The engine asks a [`MoveConfirmer`] once per real run, after the read-only verification and before any
//! write-capable connection exists. [`NativeConfirmer`] answers by showing a modal operating-system message box
//! (the `rfd` crate, called from Rust: no Tauri plugin, no command, no permission, nothing the webview can call,
//! draw or click). This is the only file of the shell that names `rfd` (`make check-net`, check 8), and the only one
//! that implements [`MoveConfirmer`].
//!
//! # What the window shows
//! Everything comes from [`ConfirmFacts`], which the engine builds from its own list and the digest-bound record;
//! the page contributes a batch id, a code and a language of the closed list [`UiLanguage`], and so cannot change a
//! character. The texts are not in this file: they live in `locale/<code>.json` (keyed in English, embedded with
//! `include_str!`, parsed into [`NativeStrings`]). [`NativeStrings::render_text`] is pure and tested without a window.
//!
//! # Languages (spec `docs/specs/12-languages.md` sections 3 to 5)
//! The one `match` on [`UiLanguage`] of this file (`native_language`) is exhaustive (no `_` arm), so a new language
//! does not compile until it has its block: strings, installer name, plural forms and plural rule. [`NativeConfirmer::in_language`] builds the confirmer of one
//! run; all of them share the gate, the cool-down, the presenter and the timeouts. There is no fallback to another
//! language: a file that fails validation declines every move asked in that language.
//!
//! # Fail closed
//! The first button is the safe one (the cancel label), the second the go label. Exactly one value is a yes:
//! [`answer_from`] maps `MessageDialogResult::Custom(go label)` to [`ConfirmAnswer::Confirmed`] and **every other
//! value** (the first button, `Cancel`, `No`, `Ok`, `Yes`, a different or empty `Custom`, a closed channel, a window
//! that could not be shown, a missing main window, a second request while a window is open, a timeout, strings that
//! failed to load) to [`ConfirmAnswer::Declined`]. There is no flag, feature or environment variable that makes this
//! type answer yes without a click.
//!
//! # Threads
//! The dialog is built on the main thread (`AppHandle::run_on_main_thread`) and its future is driven by a thread of
//! its own; the engine's task only awaits a channel. Nothing here blocks a Tauri main thread or a tokio worker.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rfd::{AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};
use tauri::{AppHandle, Manager};
use tokio::sync::oneshot;
use whosmailing_bridge::UiLanguage;
use whosmailing_engine::{ConfirmAnswer, ConfirmFacts, ConfirmSample, MoveConfirmer};
use whosmailing_headers::is_invisible_or_control;

/// The operating systems (the names of [`CURRENT_PLATFORM`]) where the native window has been seen by a person: the
/// default button, Escape, the close box, the only-yes mapping and the French button texts (the English window was not
/// seen yet, spec 12 section 5; spec
/// `docs/specs/08-polish-packaging.md` D5, invariant I49). On any other system the plan and the dry run work, a move
/// is refused by the shell before the engine is called (`trashRefused`, `unsupportedPlatform`) and the plan says
/// `nativeConfirm: false`. A name is added only by a commit that quotes the result of
/// `cargo run -p whosmailing-app --example confirm_window` run on that system.
pub const NATIVE_CONFIRM_VERIFIED_PLATFORMS: &[&str] = &["windows"];

/// The platform this binary was built for (`windows`, `linux`, `macos`, else `other`): a fixed property of the build,
/// not a switch (no environment variable, no feature).
pub const CURRENT_PLATFORM: &str = if cfg!(target_os = "windows") {
    "windows"
} else if cfg!(target_os = "linux") {
    "linux"
} else if cfg!(target_os = "macos") {
    "macos"
} else {
    "other"
};

/// Whether the native confirmation window has been verified on `platform`. The platform is a parameter so that the
/// tests run the refusal branch on the machine they run on (spec 08 section 14).
#[must_use]
pub fn native_confirm_supported(platform: &str) -> bool {
    NATIVE_CONFIRM_VERIFIED_PLATFORMS.contains(&platform)
}

/// How to enable Linux, written down and never compiled (spec 08 section 6.2). `rfd` 0.18's asynchronous GTK 3 path
/// answers `Ok`, `Cancel`, `Yes` or `No` and never `Custom`, so the custom-button mapping above can never say yes
/// there. The variant below uses the stock `OkCancel` buttons (GTK puts *Annuler* first) and maps `Ok` alone to yes.
/// It stays behind `cfg(any())` (always false) until a person has run the example on a Linux desktop and seen which
/// button Enter activates: the default button of a GTK 3 stock dialog is unverified, and a default of "OK" would make
/// Enter confirm, which decision D20 forbids. Enabling it also needs `"linux"` in [`NATIVE_CONFIRM_VERIFIED_PLATFORMS`]
/// and the text line `trash.native.linuxHint`, in the same commit as the screenshot of that run.
#[cfg(any())]
mod linux_stock_buttons {
    use rfd::{MessageButtons, MessageDialogResult};

    /// The buttons of the Linux variant.
    pub fn buttons() -> MessageButtons {
        MessageButtons::OkCancel
    }

    /// The one mapping: `Ok` alone is a yes (the caller turns it into the confirmed answer through the one place
    /// that builds it), everything else is a no.
    pub fn is_yes(result: &MessageDialogResult) -> bool {
        matches!(result, MessageDialogResult::Ok)
    }
}

/// A plural category of CLDR. A string that depends on a number has one key per form of the language,
/// `<base>.<suffix>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluralForm {
    /// `zero`.
    Zero,
    /// `one`.
    One,
    /// `two`.
    Two,
    /// `few`.
    Few,
    /// `many`.
    Many,
    /// `other`.
    Other,
}

impl PluralForm {
    /// The last part of the keys of this form, the CLDR name of the category.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }
}

/// Everything the window knows about one language: the one place of this file to extend for a new one.
struct NativeLanguage {
    /// The embedded strings file, keyed in English.
    strings: &'static str,
    /// The name of the language in `bundle.windows.nsis.languages`.
    nsis_name: &'static str,
    /// The plural forms its strings file holds.
    plural_forms: &'static [PluralForm],
    /// The form of the text for a number: the page's rule, with its folded categories.
    plural_form: fn(u64) -> PluralForm,
}

/// The two forms of French and English.
const ONE_OTHER: &[PluralForm] = &[PluralForm::One, PluralForm::Other];

/// The block of `language`. Exhaustive, no `_` arm: a new language does not compile without its block.
fn native_language(language: UiLanguage) -> NativeLanguage {
    match language {
        UiLanguage::Fr => NativeLanguage {
            strings: include_str!("../locale/fr.json"),
            nsis_name: "French",
            plural_forms: ONE_OTHER,
            // CLDR French: `one` for 0 and 1. Its `many` (millions) is worded like `other`.
            plural_form: |n| {
                if n <= 1 {
                    PluralForm::One
                } else {
                    PluralForm::Other
                }
            },
        },
        UiLanguage::En => NativeLanguage {
            strings: include_str!("../locale/en.json"),
            nsis_name: "English",
            plural_forms: ONE_OTHER,
            plural_form: |n| {
                if n == 1 {
                    PluralForm::One
                } else {
                    PluralForm::Other
                }
            },
        },
    }
}

/// The form of the text for `n` in `language`, pinned on both sides by `app/src/locale/plural-vectors.json`.
#[must_use]
pub fn plural_form(language: UiLanguage, n: u64) -> PluralForm {
    (native_language(language).plural_form)(n)
}

/// The forms each strings file of `language` must hold, for every plural text.
#[must_use]
pub fn plural_forms(language: UiLanguage) -> &'static [PluralForm] {
    native_language(language).plural_forms
}

/// The name of `language` in `bundle.windows.nsis.languages` of `tauri.conf.json` (the installer's languages).
#[must_use]
pub fn nsis_name(language: UiLanguage) -> &'static str {
    native_language(language).nsis_name
}

/// Longest label kept in the window, in characters (ellipsis included).
pub const LABEL_CHARS: usize = 80;
/// Longest sample party kept in the window, in characters (ellipsis included).
pub const PARTY_CHARS: usize = 60;
/// How long [`NativeConfirmer`] waits for a click: the engine's own bound (10 minutes), repeated here so the type
/// is safe on its own.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// A yes that arrives sooner than this after the window was shown is a refusal: nobody read the text (S7-10).
pub const MIN_DISPLAY: Duration = Duration::from_secs(1);
/// After a window that did not end in a yes, no window opens, for any account, before this delay (S7-10, S7-11): a
/// page that keeps asking cannot wear the user down, and a click made in a rush on a window that just appeared lands on nothing.
pub const COOLDOWN: Duration = Duration::from_secs(3);
/// The label of the window the dialog is parented to.
pub const MAIN_WINDOW_LABEL: &str = "main";
/// Appended to a clipped text.
const ELLIPSIS: char = '\u{2026}';
/// Between a number and its unit (the same no-break space as `app/src/format/bytes.ts`).
const NBSP: char = '\u{00A0}';
/// The name of the thread that drives the dialog future.
const DIALOG_THREAD: &str = "whosmailing-confirm-window";

/// A required template key and the placeholders it must contain.
struct Template {
    key: &'static str,
    placeholders: &'static [&'static str],
}

const TITLE: &str = "trash.native.title";
const SUMMARY: &str = "trash.native.summary";
const ACCOUNT: &str = "trash.native.account";
const SENT: &str = "trash.native.sent";
const SELECTION: &str = "trash.native.selection";
const PERIOD: &str = "trash.native.period";
const SAMPLE_LINE: &str = "trash.native.sampleLine";
const LEFT_OUT: &str = "trash.native.leftOut";
const VANISHED: &str = "trash.native.vanished";
const WHERE: &str = "trash.native.where";
const RESUMED: &str = "trash.native.resumed";
const CANCEL: &str = "trash.native.cancel";
const GO: &str = "trash.native.go";
const UNITS: [&str; 5] = ["unit.o", "unit.ko", "unit.mo", "unit.go", "unit.to"];
const DECIMAL: &str = "format.decimal";
const THOUSANDS: &str = "format.thousands";
const DATE_ORDER: &str = "format.dateOrder";
const DATE_SEPARATOR: &str = "format.dateSeparator";

/// The texts that depend on a number: their keys are `<base>.<form>` for each of [`plural_forms`].
const PLURALS: [Template; 2] = [
    Template {
        key: SUMMARY,
        placeholders: &["count", "size"],
    },
    Template {
        key: SENT,
        placeholders: &["sent"],
    },
];

/// Every other template key with the placeholders it must hold; [`NativeStrings::parse`] refuses a file that misses one.
const TEMPLATES: [Template; 11] = [
    Template {
        key: TITLE,
        placeholders: &[],
    },
    Template {
        key: ACCOUNT,
        placeholders: &["account"],
    },
    Template {
        key: SELECTION,
        placeholders: &["label"],
    },
    Template {
        key: PERIOD,
        placeholders: &["first", "last"],
    },
    Template {
        key: SAMPLE_LINE,
        placeholders: &["party", "size", "date"],
    },
    Template {
        key: LEFT_OUT,
        placeholders: &["starred", "drafts", "sent"],
    },
    Template {
        key: VANISHED,
        placeholders: &["gone", "protected"],
    },
    Template {
        key: WHERE,
        placeholders: &[],
    },
    Template {
        key: RESUMED,
        placeholders: &[],
    },
    Template {
        key: CANCEL,
        placeholders: &[],
    },
    Template {
        key: GO,
        placeholders: &[],
    },
];

/// Why the embedded strings were refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StringsError {
    /// The file is not a JSON object of strings.
    Parse,
    /// A required key is absent.
    MissingKey(String),
    /// A required key holds an empty string.
    EmptyValue(String),
    /// A template lacks a placeholder it must hold.
    MissingPlaceholder {
        /// The template.
        key: String,
        /// The placeholder, without braces.
        placeholder: &'static str,
    },
    /// The two button labels are equal (the answer would be ambiguous) or one is empty.
    ButtonLabels,
    /// A format key holds a value the renderer cannot use.
    BadFormat(&'static str),
}

impl fmt::Display for StringsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse => f.write_str("the native strings are not a JSON object of strings"),
            Self::MissingKey(key) => write!(f, "the native strings lack the key {key}"),
            Self::EmptyValue(key) => write!(f, "the native string {key} is empty"),
            Self::MissingPlaceholder { key, placeholder } => {
                write!(
                    f,
                    "the native string {key} lacks the placeholder {{{placeholder}}}"
                )
            }
            Self::ButtonLabels => {
                f.write_str("the two button labels must be non-empty and different")
            }
            Self::BadFormat(key) => write!(f, "the native string {key} holds an unusable value"),
        }
    }
}

impl std::error::Error for StringsError {}

/// The order in which a date is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DateOrder {
    DayMonthYear,
    MonthDayYear,
    YearMonthDay,
}

/// The text of the window, as the three strings `rfd` takes plus the two button labels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowText {
    /// The window title.
    pub title: String,
    /// The body, one line per fact, joined with `\n`.
    pub description: String,
    /// The first button, the safe one (the default button where the platform makes the first button the default).
    pub cancel: String,
    /// The second button, the only one that means yes.
    pub go: String,
}

/// The strings of one `locale/<code>.json`, validated: every key present and not empty, every placeholder in place,
/// the two buttons different. [`NativeStrings::render_text`] is a pure function of it and of the facts.
#[derive(Clone, Debug)]
pub struct NativeStrings {
    language: UiLanguage,
    values: BTreeMap<String, String>,
    date_order: DateOrder,
}

impl NativeStrings {
    /// Parses the embedded strings of `language`.
    ///
    /// # Errors
    /// [`StringsError`] when the file is malformed or incomplete (a shipped file is tested, so this is a build
    /// problem; the confirmer then declines every request in that language).
    pub fn load(language: UiLanguage) -> Result<Self, StringsError> {
        Self::parse(language, native_language(language).strings)
    }

    /// Parses and validates a strings file of `language`.
    ///
    /// # Errors
    /// [`StringsError`]: not a JSON object of strings, a missing key (plural forms of the language included) or an
    /// empty value, a template without a placeholder it must have, equal or empty button labels, a format key the
    /// renderer cannot use.
    pub fn parse(language: UiLanguage, json: &str) -> Result<Self, StringsError> {
        let values: BTreeMap<String, String> =
            serde_json::from_str(json).map_err(|_| StringsError::Parse)?;
        let fixed = TEMPLATES.iter().map(|t| (t.key.to_owned(), t.placeholders));
        let plural = PLURALS.iter().flat_map(|t| {
            plural_forms(language)
                .iter()
                .map(|form| (plural_key(t.key, *form), t.placeholders))
        });
        let templates: Vec<(String, &[&str])> = fixed.chain(plural).collect();
        for (key, placeholders) in &templates {
            let text = values
                .get(key)
                .ok_or_else(|| StringsError::MissingKey(key.clone()))?;
            for &placeholder in *placeholders {
                if !text.contains(&format!("{{{placeholder}}}")) {
                    return Err(StringsError::MissingPlaceholder {
                        key: key.clone(),
                        placeholder,
                    });
                }
            }
        }
        let formats = [DECIMAL, THOUSANDS, DATE_ORDER, DATE_SEPARATOR];
        for key in UNITS.iter().chain(&formats) {
            if !values.contains_key(*key) {
                return Err(StringsError::MissingKey((*key).to_owned()));
            }
        }
        let cancel = values.get(CANCEL).map(String::as_str).unwrap_or_default();
        let go = values.get(GO).map(String::as_str).unwrap_or_default();
        if cancel.is_empty() || go.is_empty() || cancel == go {
            return Err(StringsError::ButtonLabels);
        }
        let date_order = match values.get(DATE_ORDER).map(String::as_str) {
            Some("dmy") => DateOrder::DayMonthYear,
            Some("mdy") => DateOrder::MonthDayYear,
            Some("ymd") => DateOrder::YearMonthDay,
            _ => return Err(StringsError::BadFormat(DATE_ORDER)),
        };
        if values.get(DECIMAL).is_none_or(String::is_empty) {
            return Err(StringsError::BadFormat(DECIMAL));
        }
        let required = templates.iter().map(|(key, _)| key.as_str());
        for key in required.chain(UNITS).chain(formats) {
            if values.get(key).is_some_and(String::is_empty) {
                return Err(StringsError::EmptyValue(key.to_owned()));
            }
        }
        Ok(Self {
            language,
            values,
            date_order,
        })
    }

    /// The language the strings were parsed for.
    #[must_use]
    pub fn language(&self) -> UiLanguage {
        self.language
    }

    /// The template of the plural text `base` for the number `n`.
    fn plural(&self, base: &str, n: u64) -> &str {
        self.get(&plural_key(base, plural_form(self.language, n)))
    }

    /// A string by key; the keys are validated by [`NativeStrings::parse`], so the empty fallback is unreachable.
    fn get(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or_default()
    }

    /// An integer with the thousands separator of the file (`3 000`).
    fn int(&self, n: u64) -> String {
        let digits = n.to_string();
        let separator = self.get(THOUSANDS);
        let mut out = String::with_capacity(digits.len() + digits.len() / 3 * separator.len());
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push_str(separator);
            }
            out.push(c);
        }
        out
    }

    /// A byte size in SI base 1000 with the units and decimal sign of the file (`12,4 Mo`). The same rule as
    /// `formatBytes` in `app/src/format/bytes.ts`, written twice on purpose because Rust cannot call it.
    pub fn size(&self, bytes: u64) -> String {
        const STEP: f64 = 1000.0;
        let mut value = bytes as f64;
        let mut unit = 0usize;
        while value >= STEP && unit < UNITS.len() - 1 {
            value /= STEP;
            unit += 1;
        }
        let mut decimals = size_decimals(unit, value);
        // 999.6 Mo rounds to 1000 Mo: show 1,0 Go instead.
        if unit < UNITS.len() - 1 && rounded(value, decimals) >= STEP {
            value /= STEP;
            unit += 1;
            decimals = size_decimals(unit, value);
        }
        let number = format!("{value:.decimals$}").replace('.', self.get(DECIMAL));
        let symbol = UNITS.get(unit).map_or("", |key| self.get(key));
        format!("{number}{NBSP}{symbol}")
    }

    /// A day count since 1970-01-01 as `jj/mm/aaaa` (the order and separator come from the file).
    fn date(&self, day: u32) -> String {
        let (year, month, day) = civil_from_days(i64::from(day));
        let separator = self.get(DATE_SEPARATOR);
        match self.date_order {
            DateOrder::DayMonthYear => format!("{day:02}{separator}{month:02}{separator}{year:04}"),
            DateOrder::MonthDayYear => format!("{month:02}{separator}{day:02}{separator}{year:04}"),
            DateOrder::YearMonthDay => format!("{year:04}{separator}{month:02}{separator}{day:02}"),
        }
    }

    /// The text of the window for `facts` (spec 07 section 11.5, line by line). Pure.
    ///
    /// Every value that came from a database (the label, the parties) loses every NUL, control and invisible
    /// character and is clipped; the placeholders are substituted in one pass, so a value that holds `{count}` stays
    /// literal text.
    pub fn render_text(&self, facts: &ConfirmFacts) -> WindowText {
        let mut lines: Vec<String> = Vec::with_capacity(9);
        lines.push(fill(
            self.plural(SUMMARY, u64::from(facts.count)),
            &[
                ("count", &self.int(u64::from(facts.count))),
                ("size", &self.size(facts.bytes)),
            ],
        ));
        // Sent mail in the batch is said right under the summary, in a sentence of its own (S7-9).
        if facts.sent > 0 {
            lines.push(fill(
                self.plural(SENT, u64::from(facts.sent)),
                &[("sent", &self.int(u64::from(facts.sent)))],
            ));
        }
        let account = clean(&facts.account, LABEL_CHARS);
        if !account.is_empty() {
            lines.push(fill(self.get(ACCOUNT), &[("account", &account)]));
        }
        let label = clean(&facts.label, LABEL_CHARS);
        if !label.is_empty() {
            lines.push(fill(self.get(SELECTION), &[("label", &label)]));
        }
        if facts.first_day > 0 && facts.last_day > 0 {
            lines.push(fill(
                self.get(PERIOD),
                &[
                    ("first", &self.date(facts.first_day)),
                    ("last", &self.date(facts.last_day)),
                ],
            ));
        }
        for ConfirmSample { size, day, party } in facts.sample.iter().take(3) {
            lines.push(fill(
                self.get(SAMPLE_LINE),
                &[
                    ("party", &clean(party, PARTY_CHARS)),
                    ("size", &self.size(*size)),
                    ("date", &self.date(*day)),
                ],
            ));
        }
        let mut left_out = fill(
            self.get(LEFT_OUT),
            &[
                ("starred", &self.int(u64::from(facts.left_out.starred))),
                ("drafts", &self.int(u64::from(facts.left_out.drafts))),
                ("sent", &self.int(u64::from(facts.left_out.sent))),
            ],
        );
        if facts.gone > 0 || facts.protected > 0 {
            left_out.push(' ');
            left_out.push_str(&fill(
                self.get(VANISHED),
                &[
                    ("gone", &self.int(u64::from(facts.gone))),
                    ("protected", &self.int(u64::from(facts.protected))),
                ],
            ));
        }
        lines.push(left_out);
        lines.push(self.get(WHERE).to_owned());
        if facts.resumed {
            lines.push(self.get(RESUMED).to_owned());
        }
        WindowText {
            title: self.get(TITLE).to_owned(),
            description: lines.join("\n"),
            cancel: self.get(CANCEL).to_owned(),
            go: self.get(GO).to_owned(),
        }
    }
}

/// The key of the form `form` of the plural text `base`.
fn plural_key(base: &str, form: PluralForm) -> String {
    format!("{base}.{}", form.suffix())
}

/// One decimal for a value under 10, and for `Go` and `To` under 100; none for `o` and `ko`.
fn size_decimals(unit: usize, value: f64) -> usize {
    if unit <= 1 {
        0
    } else if value < 10.0 || (unit >= 3 && value < 100.0) {
        1
    } else {
        0
    }
}

/// `value` rounded to `decimals` digits, as the text that will be shown reads it back.
fn rounded(value: f64, decimals: usize) -> f64 {
    format!("{value:.decimals$}").parse().unwrap_or(value)
}

/// The proleptic Gregorian date `(year, month, day)` of a day count since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Drops every NUL, control and invisible character (`rfd`'s GTK 3 backend unwraps a `CString` of the text, so a NUL
/// would panic its thread) and clips to `max` characters with an ellipsis. Leading and trailing white space goes too.
fn clean(text: &str, max: usize) -> String {
    let kept: String = text
        .chars()
        .filter(|c| !is_invisible_or_control(*c))
        .collect();
    let kept = kept.trim();
    if kept.chars().count() <= max {
        return kept.to_owned();
    }
    let mut clipped: String = kept.chars().take(max.saturating_sub(1)).collect();
    clipped.push(ELLIPSIS);
    clipped
}

/// Substitutes `{name}` in one pass over the template. A substituted value is never scanned again, and a name that
/// is not in `values` stays as written.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        let replaced = tail.find('}').and_then(|close| {
            let name = &tail[1..close];
            values
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v, close + 1))
        });
        match replaced {
            Some((value, consumed)) => {
                out.push_str(value);
                rest = &tail[consumed..];
            }
            None => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The one mapping from what the dialog returned to an answer: `Custom(go label)` is yes, everything else is no.
#[must_use]
pub fn answer_from(result: &MessageDialogResult, go_label: &str) -> ConfirmAnswer {
    match result {
        MessageDialogResult::Custom(pressed) if !go_label.is_empty() && pressed == go_label => {
            ConfirmAnswer::Confirmed
        }
        _ => ConfirmAnswer::Declined,
    }
}

/// The process-wide state of the confirmation window: whether one is open, whether its answer was a real yes, and
/// when the cool-down after the last one ends (S7-10, S7-11). One for the whole process, not one per account.
struct Gate {
    open: AtomicBool,
    /// Milliseconds of the cool-down (a field so the tests can shorten it).
    cooldown_ms: AtomicU64,
    state: Mutex<GateState>,
}

#[derive(Default)]
struct GateState {
    /// The current window ended in a real yes: its closing starts no cool-down.
    confirmed: bool,
    /// No window may open before this instant.
    until: Option<Instant>,
}

impl Gate {
    fn new(cooldown: Duration) -> Self {
        Self {
            open: AtomicBool::new(false),
            cooldown_ms: AtomicU64::new(u64::try_from(cooldown.as_millis()).unwrap_or(u64::MAX)),
            state: Mutex::new(GateState::default()),
        }
    }

    fn cooldown(&self) -> Duration {
        Duration::from_millis(self.cooldown_ms.load(Ordering::Acquire))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the cool-down that follows the last closed window is still running.
    fn cooling_down(&self) -> bool {
        self.lock().until.is_some_and(|at| Instant::now() < at)
    }

    /// Takes the single window slot; `false` when a window is already open.
    fn try_open(&self) -> bool {
        let mut state = self.lock();
        if self.open.swap(true, Ordering::AcqRel) {
            return false;
        }
        state.confirmed = false;
        true
    }

    /// The answer was a real yes: the closing of this window starts no cool-down, and one already started by it ends.
    fn confirmed(&self) {
        let mut state = self.lock();
        state.confirmed = true;
        state.until = None;
    }
}

/// Held by whoever keeps a window open: dropping it frees the single window slot and, unless the answer was a real
/// yes, starts the cool-down. It is moved into the thread that drives the dialog, so both happen when the window is
/// really gone, even if the engine gave up waiting long before (a cancel, its own time limit), and a window can never
/// be stacked on another.
pub struct OpenGuard {
    gate: Arc<Gate>,
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        let cooldown = self.gate.cooldown();
        let mut state = self.gate.lock();
        if !state.confirmed {
            state.until = Instant::now().checked_add(cooldown);
        }
        self.gate.open.store(false, Ordering::Release);
    }
}

/// Shows a prepared text and delivers what the user pressed. [`TauriPresenter`] is the real one; the tests of this
/// file use their own. Not public: the only thing outside this file that can ask for a window is [`MoveConfirmer`].
trait Presenter: Send + Sync + 'static {
    /// Opens the window. `None` when it could not be opened (no main window, the main thread is gone): the answer
    /// is then a refusal. The guard must be kept alive until the window is closed.
    fn present(
        &self,
        text: WindowText,
        guard: OpenGuard,
    ) -> Option<oneshot::Receiver<MessageDialogResult>>;
}

/// Opens an `rfd` message box parented to the window `window_label`, on the main thread.
struct TauriPresenter {
    app: AppHandle,
    window_label: &'static str,
}

impl Presenter for TauriPresenter {
    fn present(
        &self,
        text: WindowText,
        guard: OpenGuard,
    ) -> Option<oneshot::Receiver<MessageDialogResult>> {
        self.app.get_webview_window(self.window_label)?;
        let (tx, rx) = oneshot::channel();
        let app = self.app.clone();
        let label = self.window_label;
        self.app
            .run_on_main_thread(move || {
                // If anything below does not run to the end, `tx` and `guard` are dropped: the receiver errors
                // (a refusal) and the slot is freed.
                let Some(window) = app.get_webview_window(label) else {
                    return;
                };
                let future = AsyncMessageDialog::new()
                    .set_level(MessageLevel::Warning)
                    .set_title(text.title)
                    .set_description(text.description)
                    .set_buttons(MessageButtons::OkCancelCustom(text.cancel, text.go))
                    .set_parent(&window)
                    .show();
                let _ = std::thread::Builder::new()
                    .name(DIALOG_THREAD.into())
                    .spawn(move || {
                        let result = tauri::async_runtime::block_on(future);
                        let _ = tx.send(result);
                        drop(guard);
                    });
            })
            .ok()?;
        Some(rx)
    }
}

/// The desktop's native window, one per process: it holds what every language shares (the gate and its cool-down,
/// the presenter, the timeouts) and hands out the [`MoveConfirmer`] of one run with [`NativeConfirmer::in_language`].
pub struct NativeConfirmer {
    presenter: Arc<dyn Presenter>,
    gate: Arc<Gate>,
    timeout: Duration,
    min_display: Duration,
}

/// The [`MoveConfirmer`] of one run: the strings of one language over the shared state of the [`NativeConfirmer`].
struct LanguageConfirmer {
    strings: Result<NativeStrings, StringsError>,
    presenter: Arc<dyn Presenter>,
    gate: Arc<Gate>,
    timeout: Duration,
    min_display: Duration,
}

impl NativeConfirmer {
    /// A confirmer that shows its window over the window `window_label` of `app`.
    #[must_use]
    pub fn new(app: AppHandle, window_label: &'static str) -> Self {
        Self::build(
            Arc::new(TauriPresenter { app, window_label }),
            ANSWER_TIMEOUT,
        )
    }

    fn build(presenter: Arc<dyn Presenter>, timeout: Duration) -> Self {
        Self {
            presenter,
            gate: Arc::new(Gate::new(COOLDOWN)),
            timeout,
            min_display: MIN_DISPLAY,
        }
    }

    /// The confirmer of one run whose page is in `language` (spec 12 D7): the window, its buttons and the label that
    /// means yes all come from the strings of that language, parsed here; a file that fails validation makes every
    /// request of this confirmer a refusal. Gate, cool-down, presenter and timeouts are those of `self`.
    #[must_use]
    pub fn in_language(&self, language: UiLanguage) -> impl MoveConfirmer + use<> {
        self.for_language(language)
    }

    fn for_language(&self, language: UiLanguage) -> LanguageConfirmer {
        LanguageConfirmer {
            strings: NativeStrings::load(language),
            presenter: Arc::clone(&self.presenter),
            gate: Arc::clone(&self.gate),
            timeout: self.timeout,
            min_display: self.min_display,
        }
    }

    /// Whether the embedded strings of every language load (a refusal for every request of a language that does not).
    #[must_use]
    pub fn strings_ok(&self) -> bool {
        UiLanguage::ALL
            .iter()
            .all(|&language| NativeStrings::load(language).is_ok())
    }
}

impl LanguageConfirmer {
    async fn ask(&self, facts: ConfirmFacts) -> ConfirmAnswer {
        let Ok(strings) = &self.strings else {
            return ConfirmAnswer::Declined;
        };
        // After any window that did not end in a yes (a refusal, a timeout, an abort by the engine) no window opens
        // for the cool-down, whatever the account: refused here, nothing is shown, and the refusal does not extend the
        // delay. The delay starts when the window really closes (`OpenGuard::drop`), not when this function returns.
        if self.gate.cooling_down() {
            return ConfirmAnswer::Declined;
        }
        // One window at a time: a request that finds one open is refused, never queued.
        if !self.gate.try_open() {
            return ConfirmAnswer::Declined;
        }
        let guard = OpenGuard {
            gate: Arc::clone(&self.gate),
        };
        let text = strings.render_text(&facts);
        let go = text.go.clone();
        let Some(receiver) = self.presenter.present(text, guard) else {
            return ConfirmAnswer::Declined;
        };
        let shown_at = Instant::now();
        let answer = match tokio::time::timeout(self.timeout, receiver).await {
            // A yes that comes too fast is a refusal: the window cannot have been read (S7-10).
            Ok(Ok(_)) if shown_at.elapsed() < self.min_display => ConfirmAnswer::Declined,
            Ok(Ok(result)) => answer_from(&result, &go),
            // The channel closed without an answer, or nobody answered in time.
            Ok(Err(_)) | Err(_) => ConfirmAnswer::Declined,
        };
        if answer != ConfirmAnswer::Declined {
            self.gate.confirmed();
        }
        answer
    }
}

impl MoveConfirmer for LanguageConfirmer {
    fn confirm(
        &self,
        facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
        Box::pin(self.ask(facts))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    use whosmailing_engine::LeftOut;

    use super::*;

    fn strings() -> NativeStrings {
        NativeStrings::load(UiLanguage::Fr).expect("the shipped strings load")
    }

    fn english() -> NativeStrings {
        NativeStrings::load(UiLanguage::En).expect("the shipped strings load")
    }

    impl NativeConfirmer {
        /// The French confirmer of one run, the language the tests of the gate run in.
        fn confirm(
            &self,
            facts: ConfirmFacts,
        ) -> impl Future<Output = ConfirmAnswer> + Send + 'static + use<> {
            let one = self.for_language(UiLanguage::Fr);
            async move { one.ask(facts).await }
        }
    }

    fn facts() -> ConfirmFacts {
        ConfirmFacts {
            batch_id: 7,
            account: "me@example.com".into(),
            sent: 0,
            count: 3000,
            bytes: 9_400_000,
            first_day: 15_000,
            last_day: 20_000,
            label: "example.com".into(),
            sample: vec![
                ConfirmSample {
                    size: 5_000_000,
                    day: 19_000,
                    party: "news@example.com".into(),
                },
                ConfirmSample {
                    size: 2_000_000,
                    day: 18_000,
                    party: "b@example.com".into(),
                },
                ConfirmSample {
                    size: 900_000,
                    day: 17_000,
                    party: "c@example.com".into(),
                },
                ConfirmSample {
                    size: 100,
                    day: 16_000,
                    party: "never shown".into(),
                },
            ],
            left_out: LeftOut {
                starred: 4,
                drafts: 1,
                sent: 12,
            },
            gone: 0,
            protected: 0,
            resumed: false,
        }
    }

    fn s_where() -> String {
        strings().get(WHERE).to_owned()
    }

    fn lines(text: &WindowText) -> Vec<&str> {
        text.description.split('\n').collect()
    }

    #[test]
    fn the_shipped_strings_load_and_the_buttons_differ() {
        let s = strings();
        let text = s.render_text(&facts());
        assert_ne!(text.cancel, text.go);
        assert!(!text.title.is_empty());
    }

    #[test]
    fn render_text_follows_the_table_of_the_spec_line_by_line() {
        let text = strings().render_text(&facts());
        let l = lines(&text);
        assert_eq!(l.len(), 9, "{l:?}");
        assert!(
            l[0].starts_with("3\u{202f}000 messages (9,4\u{a0}Mo) seront"),
            "{}",
            l[0]
        );
        assert!(l[1].contains("me@example.com"), "{}", l[1]);
        assert!(l[2].contains("example.com"), "{}", l[2]);
        assert!(
            l[3].contains("26/01/2011") && l[3].contains("04/10/2024"),
            "{}",
            l[3]
        );
        assert!(
            l[4].starts_with('\u{2022}')
                && l[4].contains("news@example.com")
                && l[4].contains("5,0\u{a0}Mo")
        );
        assert_eq!(
            l.iter().filter(|x| x.starts_with('\u{2022}')).count(),
            3,
            "at most three sample rows"
        );
        assert!(l[7].contains('4') && l[7].contains("12"), "{}", l[7]);
        assert_eq!(l[8], s_where(), "the fixed sentence of the locale file");
    }

    #[test]
    fn the_summary_is_singular_at_one_and_plural_otherwise() {
        let mut f = facts();
        f.count = 1;
        let one = strings().render_text(&f);
        assert!(lines(&one)[0].contains("1 message (") && lines(&one)[0].contains(" sera "));
        f.count = 2;
        let two = strings().render_text(&f);
        assert!(lines(&two)[0].contains("2 messages (") && lines(&two)[0].contains(" seront "));
        f.count = 0;
        // French is singular at zero (spec 12 section 2b), English is not.
        assert!(lines(&strings().render_text(&f))[0].starts_with("0 message ("));
        assert!(lines(&english().render_text(&f))[0].starts_with("0 messages ("));
    }

    #[test]
    fn the_label_has_its_own_line_and_is_omitted_when_empty_after_cleaning() {
        let mut f = facts();
        f.label = "\u{200E}\u{0}\u{7}  ".into();
        let text = strings().render_text(&f);
        assert_eq!(lines(&text).len(), 8);
        assert!(
            !text.description.contains('\u{ab}'),
            "no guillemets without a label"
        );
        f.label = "a.example".into();
        let with = strings().render_text(&f);
        let line = lines(&with)
            .into_iter()
            .find(|l| l.contains("a.example"))
            .expect("a line with the label");
        assert!(line.contains('\u{ab}') && line.contains('\u{bb}'));
        assert_eq!(with.description.matches("a.example").count(), 1);
    }

    #[test]
    fn the_period_is_omitted_when_a_day_is_unknown() {
        let mut f = facts();
        f.first_day = 0;
        assert_eq!(lines(&strings().render_text(&f)).len(), 8);
        f.first_day = 15_000;
        f.last_day = 0;
        assert_eq!(lines(&strings().render_text(&f)).len(), 8);
    }

    #[test]
    fn gone_and_protected_extend_the_left_out_line_and_resumed_adds_a_line() {
        let mut f = facts();
        f.gone = 9;
        f.protected = 1_234;
        f.resumed = true;
        let text = strings().render_text(&f);
        let l = lines(&text);
        assert_eq!(l.len(), 10, "{l:?}");
        assert!(
            l[7].ends_with(
                " Laiss\u{e9}s tels quels\u{a0}: disparus de Gmail 9, maintenant suivis ou en brouillon \
                 1\u{202f}234."
            ),
            "{}",
            l[7]
        );
        assert_eq!(l[9], strings().get(RESUMED), "{}", l[9]);
    }

    #[test]
    fn a_hostile_label_cannot_panic_reorder_or_expand() {
        let hostile = [
            format!("evil\u{0}.example{}", "x".repeat(10_000)),
            "\u{202E}moc.elpmaxe\u{202C}\u{2067}".to_owned(),
            "{count} {size} {label} {gone}".to_owned(),
            "a\nb\r\nc\td".to_owned(),
            "\u{0627}\u{0644}\u{0639}\u{0631}\u{0628}\u{064A}\u{0629}".to_owned(),
        ];
        for label in hostile {
            let mut f = facts();
            f.label = label.clone();
            f.sample[0].party = label.clone();
            let text = strings().render_text(&f);
            assert!(!text.description.contains('\u{0}'));
            assert!(
                !text
                    .description
                    .chars()
                    .any(|c| c != '\n' && is_invisible_or_control(c)),
                "{label:?}"
            );
            assert_eq!(
                lines(&text).len(),
                9,
                "a label never adds a line: {label:?}"
            );
            for line in lines(&text) {
                assert!(line.chars().count() < 400, "clipped");
            }
        }
        // The placeholders of a value are never substituted.
        let mut f = facts();
        f.label = "{count}".into();
        let text = strings().render_text(&f);
        assert!(text.description.contains("{count}"));
        // A long label is clipped to 80 characters with an ellipsis.
        f.label = "y".repeat(500);
        let text = strings().render_text(&f);
        let selection = lines(&text)[2].to_owned();
        assert!(selection.contains('\u{2026}'));
        assert!(selection.chars().filter(|c| *c == 'y').count() == LABEL_CHARS - 1);
    }

    #[test]
    fn a_party_with_a_right_to_left_letter_stays_on_its_line() {
        let mut f = facts();
        f.sample[0].party = "\u{05D0}@example.com".into();
        let text = strings().render_text(&f);
        assert_eq!(lines(&text).len(), 9);
        assert!(lines(&text)[4].contains('\u{05D0}'));
    }

    #[test]
    fn sizes_use_the_rule_of_the_ui_formatter() {
        let s = strings();
        let plain = |t: String| t.replace(['\u{a0}', '\u{202f}'], " ");
        for (bytes, expected) in [
            (952_000_000u64, "952 Mo"),
            (1_400_000_000, "1,4 Go"),
            (16_200_000_000, "16,2 Go"),
            (57_000_000, "57 Mo"),
            (812_000, "812 ko"),
            (0, "0 o"),
            (999, "999 o"),
            (1000, "1 ko"),
            (9_500, "10 ko"),
            (9_500_000, "9,5 Mo"),
            (999_600_000, "1,0 Go"),
            (u64::MAX, "18446744 To"),
        ] {
            assert_eq!(plain(s.size(bytes)), expected, "{bytes}");
        }
    }

    #[test]
    fn dates_are_day_month_year() {
        let s = strings();
        assert_eq!(s.date(0), "01/01/1970");
        assert_eq!(s.date(19_723), "01/01/2024");
        assert_eq!(s.date(11_016), "29/02/2000");
        assert!(!s.date(u32::MAX).is_empty(), "a huge day does not panic");
    }

    #[test]
    fn answer_from_has_exactly_one_yes() {
        let go = "go";
        assert_eq!(
            answer_from(&MessageDialogResult::Custom(go.into()), go),
            ConfirmAnswer::Confirmed
        );
        for other in [
            MessageDialogResult::Custom("cancel".into()),
            MessageDialogResult::Custom(String::new()),
            MessageDialogResult::Custom("GO".into()),
            MessageDialogResult::Custom(format!("{go} ")),
            MessageDialogResult::Cancel,
            MessageDialogResult::No,
            MessageDialogResult::Ok,
            MessageDialogResult::Yes,
        ] {
            assert_eq!(
                answer_from(&other, go),
                ConfirmAnswer::Declined,
                "{other:?}"
            );
        }
        // With an empty go label nothing is a yes, not even an empty `Custom`.
        assert_eq!(
            answer_from(&MessageDialogResult::Custom(String::new()), ""),
            ConfirmAnswer::Declined
        );
    }

    #[test]
    fn strings_that_are_incomplete_are_refused() {
        for &language in UiLanguage::ALL {
            let good: BTreeMap<String, String> =
                serde_json::from_str(native_language(language).strings).expect("json");
            let parse = |values: &BTreeMap<String, String>| {
                NativeStrings::parse(language, &serde_json::to_string(values).expect("json")).err()
            };
            let mut templates: Vec<(String, &[&str])> = TEMPLATES
                .iter()
                .map(|t| (t.key.to_owned(), t.placeholders))
                .collect();
            for t in &PLURALS {
                for form in plural_forms(language) {
                    templates.push((plural_key(t.key, *form), t.placeholders));
                }
            }
            let formats = [DECIMAL, THOUSANDS, DATE_ORDER, DATE_SEPARATOR];
            let others = UNITS.iter().chain(&formats).map(|k| (*k).to_owned());
            for key in templates.iter().map(|(k, _)| k.clone()).chain(others) {
                let mut broken = good.clone();
                broken.remove(&key);
                assert_eq!(
                    parse(&broken),
                    Some(StringsError::MissingKey(key.clone())),
                    "{language:?} {key}"
                );
                let mut empty = good.clone();
                empty.insert(key.clone(), String::new());
                assert!(parse(&empty).is_some(), "{language:?} {key} empty");
            }
            for (key, placeholders) in &templates {
                for placeholder in *placeholders {
                    let mut broken = good.clone();
                    let text = broken[key].replace(&format!("{{{placeholder}}}"), "");
                    broken.insert(key.clone(), text);
                    assert!(
                        matches!(
                            parse(&broken),
                            Some(StringsError::MissingPlaceholder { .. })
                        ),
                        "{language:?} {key} {placeholder}"
                    );
                }
            }
            for json in ["[]", "{"] {
                assert_eq!(
                    NativeStrings::parse(language, json).err(),
                    Some(StringsError::Parse)
                );
            }
            let mut same = good.clone();
            same.insert(GO.into(), good[CANCEL].clone());
            assert_eq!(parse(&same), Some(StringsError::ButtonLabels));
            let mut order = good;
            order.insert(DATE_ORDER.into(), "xyz".into());
            assert_eq!(parse(&order), Some(StringsError::BadFormat(DATE_ORDER)));
        }
    }

    #[test]
    fn the_english_window_follows_the_table_of_spec_12() {
        let mut f = facts();
        f.sent = 1;
        f.gone = 9;
        f.protected = 1_234;
        f.resumed = true;
        let text = english().render_text(&f);
        assert_eq!(
            (text.title.as_str(), text.cancel.as_str(), text.go.as_str()),
            ("Move to Gmail Trash", "Cancel", "Move to Trash")
        );
        assert_eq!(
            lines(&text),
            [
                "3,000 messages (9.4\u{a0}MB) will be moved to Gmail Trash.",
                "Warning: this includes 1 message you sent.",
                "Gmail account: me@example.com",
                "Selection: \u{201c}example.com\u{201d}",
                "Period: 2011-01-26 \u{2013} 2024-10-04",
                "\u{2022} news@example.com, 5.0\u{a0}MB, 2022-01-08",
                "\u{2022} b@example.com, 2.0\u{a0}MB, 2019-04-14",
                "\u{2022} c@example.com, 900\u{a0}kB, 2016-07-18",
                "Not included: 4 starred, 1 drafts, 12 sent. Left as they are: 9 no longer in Gmail, 1,234 now \
                 starred or drafts.",
                "The moved messages go to Gmail Trash. Gmail keeps them for 30 days, then deletes them \
                 permanently. WhosMailing itself never deletes anything permanently.",
                "Resuming a move already started: these figures are what is left.",
            ]
        );
        f.count = 1;
        f.sent = 2;
        let text = english().render_text(&f);
        assert!(lines(&text)[0].starts_with("1 message ("));
        assert_eq!(
            lines(&text)[1],
            "Warning: this includes 2 messages you sent."
        );
    }

    #[test]
    fn every_language_has_plural_forms_that_cover_its_rule() {
        for &language in UiLanguage::ALL {
            for n in (0..=200).chain([1_000, 100_000, 1_000_000]) {
                assert!(
                    plural_forms(language).contains(&plural_form(language, n)),
                    "{language:?} {n}"
                );
            }
        }
    }

    #[tokio::test]
    async fn the_yes_is_the_go_label_of_the_window_that_was_shown() {
        for &language in UiLanguage::ALL {
            for &other in UiLanguage::ALL {
                let go = NativeStrings::load(other)
                    .expect("load")
                    .render_text(&facts())
                    .go;
                let (c, shown, texts) = confirmer(
                    Some(Some(MessageDialogResult::Custom(go))),
                    false,
                    Duration::from_secs(5),
                );
                let answer = c.in_language(language).confirm(facts()).await;
                assert_eq!(shown.load(Ordering::SeqCst), 1);
                let expected = NativeStrings::load(language)
                    .expect("load")
                    .render_text(&facts());
                assert_eq!(texts.lock().expect("lock")[0], expected);
                // Two languages may word the button alike: the yes follows the label, not the code.
                let same_label = NativeStrings::load(other)
                    .expect("load")
                    .render_text(&facts())
                    .go
                    == expected.go;
                assert_eq!(
                    answer == ConfirmAnswer::Confirmed,
                    same_label,
                    "{language:?} window, {other:?} label"
                );
            }
        }
    }

    #[tokio::test]
    async fn the_cooldown_and_the_single_window_cross_languages() {
        let (c, shown, _) = confirmer_many(
            vec![Some(MessageDialogResult::Cancel)],
            Duration::ZERO,
            false,
            Duration::from_secs(5),
        );
        set_cooldown(&c, Duration::from_secs(60));
        for language in [UiLanguage::Fr, UiLanguage::En, UiLanguage::Fr] {
            assert_eq!(
                c.in_language(language).confirm(facts()).await,
                ConfirmAnswer::Declined
            );
        }
        assert_eq!(
            shown.load(Ordering::SeqCst),
            1,
            "no window for any language"
        );
    }

    #[test]
    fn fill_is_one_pass() {
        assert_eq!(
            fill("a {x} b {y} {z}", &[("x", "{y}"), ("y", "1")]),
            "a {y} b 1 {z}"
        );
        assert_eq!(fill("{", &[]), "{");
        assert_eq!(fill("{}{x", &[("x", "1")]), "{}{x");
        assert_eq!(fill("\u{e9}{x}", &[("x", "1")]), "\u{e9}1");
    }

    /// A presenter for the tests: records the text, counts the windows and answers as scripted.
    struct Scripted {
        answer: Mutex<std::collections::VecDeque<Option<MessageDialogResult>>>,
        /// How long after the window opens the click arrives (zero: at once).
        delay: Duration,
        shown: Arc<AtomicUsize>,
        texts: Arc<Mutex<Vec<WindowText>>>,
        hold: bool,
    }

    impl Presenter for Scripted {
        fn present(
            &self,
            text: WindowText,
            guard: OpenGuard,
        ) -> Option<oneshot::Receiver<MessageDialogResult>> {
            self.shown.fetch_add(1, Ordering::SeqCst);
            self.texts.lock().expect("lock").push(text);
            let step = self
                .answer
                .lock()
                .expect("lock")
                .pop_front()
                .unwrap_or(None);
            let (tx, rx) = oneshot::channel();
            match step {
                None => None,
                Some(result) => {
                    if self.hold {
                        // The window "stays open": keep the guard and the sender alive in a thread.
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(400));
                            let _ = tx.send(result);
                            drop(guard);
                        });
                    } else if self.delay > Duration::ZERO {
                        let delay = self.delay;
                        std::thread::spawn(move || {
                            std::thread::sleep(delay);
                            let _ = tx.send(result);
                            drop(guard);
                        });
                    } else {
                        let _ = tx.send(result);
                        drop(guard);
                    }
                    Some(rx)
                }
            }
        }
    }

    type Rig = (
        NativeConfirmer,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<WindowText>>>,
    );

    /// A confirmer over the scripted presenter with the minimum display time and the cool-down switched off, so the
    /// older tests answer at once; the S7-10 tests set them back.
    fn confirmer_many(
        answers: Vec<Option<MessageDialogResult>>,
        delay: Duration,
        hold: bool,
        timeout: Duration,
    ) -> Rig {
        let shown = Arc::new(AtomicUsize::new(0));
        let texts = Arc::new(Mutex::new(Vec::new()));
        let presenter = Scripted {
            answer: Mutex::new(answers.into()),
            delay,
            shown: Arc::clone(&shown),
            texts: Arc::clone(&texts),
            hold,
        };
        let mut c = NativeConfirmer::build(Arc::new(presenter), timeout);
        c.min_display = Duration::ZERO;
        set_cooldown(&c, Duration::ZERO);
        (c, shown, texts)
    }

    fn confirmer(
        answer: Option<Option<MessageDialogResult>>,
        hold: bool,
        timeout: Duration,
    ) -> Rig {
        confirmer_many(answer.into_iter().collect(), Duration::ZERO, hold, timeout)
    }

    /// Sets the cool-down of `c` (a few milliseconds in the tests).
    fn set_cooldown(c: &NativeConfirmer, cooldown: Duration) {
        c.gate.cooldown_ms.store(
            u64::try_from(cooldown.as_millis()).expect("small"),
            Ordering::Release,
        );
    }

    fn go_label() -> String {
        strings().render_text(&facts()).go
    }

    #[tokio::test]
    async fn only_a_click_on_the_go_button_confirms() {
        let go = go_label();
        let (c, shown, texts) = confirmer(
            Some(Some(MessageDialogResult::Custom(go))),
            false,
            Duration::from_secs(5),
        );
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Confirmed);
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        assert!(
            texts.lock().expect("lock")[0]
                .description
                .contains("example.com")
        );
        assert!(
            !c.gate.open.load(Ordering::SeqCst),
            "the slot is free again"
        );
    }

    #[tokio::test]
    async fn every_other_outcome_is_declined() {
        let cancel = strings().render_text(&facts()).cancel;
        for result in [
            Some(MessageDialogResult::Custom(cancel)),
            Some(MessageDialogResult::Cancel),
            Some(MessageDialogResult::Ok),
            Some(MessageDialogResult::Yes),
            Some(MessageDialogResult::No),
            Some(MessageDialogResult::Custom(String::new())),
            None, // the window could not be shown
        ] {
            let (c, _, _) = confirmer(Some(result.clone()), false, Duration::from_secs(5));
            assert_eq!(
                c.confirm(facts()).await,
                ConfirmAnswer::Declined,
                "{result:?}"
            );
            assert!(!c.gate.open.load(Ordering::SeqCst));
        }
    }

    #[tokio::test]
    async fn a_dropped_channel_and_a_zero_timeout_are_declined() {
        // The presenter hands back a receiver whose sender is gone.
        struct Closed;
        impl Presenter for Closed {
            fn present(
                &self,
                _: WindowText,
                guard: OpenGuard,
            ) -> Option<oneshot::Receiver<MessageDialogResult>> {
                let (tx, rx) = oneshot::channel();
                drop(tx);
                drop(guard);
                Some(rx)
            }
        }
        let c = NativeConfirmer::build(Arc::new(Closed), Duration::from_secs(5));
        set_cooldown(&c, Duration::ZERO);
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        // A click that comes after the time limit is not seen.
        let go = go_label();
        let (c, _, _) = confirmer(
            Some(Some(MessageDialogResult::Custom(go))),
            true,
            Duration::from_millis(0),
        );
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
    }

    #[tokio::test]
    async fn a_second_request_never_stacks_a_second_window() {
        let go = go_label();
        let (c, shown, _) = confirmer(
            Some(Some(MessageDialogResult::Custom(go))),
            true,
            Duration::from_secs(5),
        );
        let c = Arc::new(c);
        let first = {
            let c = Arc::clone(&c);
            tokio::spawn(async move { c.confirm(facts()).await })
        };
        // Wait until the first window is open.
        for _ in 0..200 {
            if shown.load(Ordering::SeqCst) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(
            c.confirm(facts()).await,
            ConfirmAnswer::Declined,
            "refused while a window is open"
        );
        assert_eq!(
            shown.load(Ordering::SeqCst),
            1,
            "no second window was built"
        );
        assert_eq!(first.await.expect("task"), ConfirmAnswer::Confirmed);
        assert!(!c.gate.open.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_window_left_open_after_the_timeout_still_holds_the_slot() {
        let go = go_label();
        let (c, shown, _) = confirmer(
            Some(Some(MessageDialogResult::Custom(go))),
            true,
            Duration::from_millis(20),
        );
        assert_eq!(
            c.confirm(facts()).await,
            ConfirmAnswer::Declined,
            "timed out"
        );
        assert!(
            c.gate.open.load(Ordering::SeqCst),
            "the window is still on screen"
        );
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(
            !c.gate.open.load(Ordering::SeqCst),
            "freed once the dialog thread ends"
        );
    }

    #[tokio::test]
    async fn strings_that_fail_to_load_decline_without_a_window() {
        let go = go_label();
        let (c, shown, _) = confirmer(
            Some(Some(MessageDialogResult::Custom(go))),
            false,
            Duration::from_secs(1),
        );
        assert!(c.strings_ok());
        let mut broken = c.for_language(UiLanguage::En);
        broken.strings = Err(StringsError::Parse);
        assert_eq!(broken.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(shown.load(Ordering::SeqCst), 0);
    }

    // ---- S7-10: minimum display time and cool-down ----

    #[test]
    fn the_constants_of_the_spec() {
        assert_eq!(MIN_DISPLAY, Duration::from_secs(1));
        assert_eq!(COOLDOWN, Duration::from_secs(3));
        let (c, _, _) = confirmer(None, false, ANSWER_TIMEOUT);
        let fresh = NativeConfirmer::build(
            Arc::new(Scripted {
                answer: Mutex::new(Default::default()),
                delay: Duration::ZERO,
                shown: Arc::new(AtomicUsize::new(0)),
                texts: Arc::new(Mutex::new(Vec::new())),
                hold: false,
            }),
            ANSWER_TIMEOUT,
        );
        assert_eq!(
            (fresh.min_display, fresh.gate.cooldown()),
            (MIN_DISPLAY, COOLDOWN)
        );
        assert_eq!(c.timeout, ANSWER_TIMEOUT);
    }

    #[tokio::test]
    async fn a_yes_that_arrives_too_fast_is_declined_and_a_slower_one_confirms() {
        let go = go_label();
        let click = Some(MessageDialogResult::Custom(go));
        // The real constant: an immediate click is a refusal.
        let (mut c, shown, _) = confirmer_many(
            vec![click.clone()],
            Duration::ZERO,
            false,
            Duration::from_secs(5),
        );
        c.min_display = MIN_DISPLAY;
        assert_eq!(
            c.confirm(facts()).await,
            ConfirmAnswer::Declined,
            "too fast"
        );
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        // A click after the minimum display time is a yes.
        let (mut c, _, _) = confirmer_many(
            vec![click],
            MIN_DISPLAY + Duration::from_millis(150),
            false,
            Duration::from_secs(5),
        );
        c.min_display = MIN_DISPLAY;
        assert_eq!(
            c.confirm(facts()).await,
            ConfirmAnswer::Confirmed,
            "read, then clicked"
        );
    }

    #[tokio::test]
    async fn a_refusal_blocks_every_next_window_whatever_the_account_until_the_cooldown_ends() {
        let go = go_label();
        let click = Some(MessageDialogResult::Custom(go));
        let answers = vec![
            Some(MessageDialogResult::Cancel),
            click.clone(),
            click.clone(),
            click,
        ];
        let (c, shown, _) = confirmer_many(answers, Duration::ZERO, false, Duration::from_secs(5));
        set_cooldown(&c, Duration::from_millis(400));
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        // Inside the cool-down, for the same account: refused, no window.
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(
            shown.load(Ordering::SeqCst),
            1,
            "no window inside the cool-down"
        );
        // Another account is held back too: one cool-down for the whole process (S7-11).
        let mut other = facts();
        other.account = "you@example.com".into();
        assert_eq!(c.confirm(other).await, ConfirmAnswer::Declined);
        // Back to the first account: still refused, and neither refused request extended the delay.
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(shown.load(Ordering::SeqCst), 1, "no window for anyone");
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Confirmed);
        assert_eq!(shown.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn an_aborted_request_starts_the_cooldown_when_its_window_closes() {
        let go = go_label();
        let click = Some(MessageDialogResult::Custom(go));
        // The window stays up 400 ms; the engine aborts the request (cancel or its own limit) after 50 ms.
        let (c, shown, _) = confirmer_many(
            vec![click.clone(), click],
            MIN_DISPLAY,
            true,
            Duration::from_secs(5),
        );
        set_cooldown(&c, Duration::from_millis(500));
        let c = Arc::new(c);
        let task = tokio::spawn({
            let c = Arc::clone(&c);
            async move { c.confirm(facts()).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        task.abort();
        assert!(task.await.is_err(), "the request was aborted");
        assert!(
            c.gate.open.load(Ordering::SeqCst),
            "the window is still on screen"
        );
        // Wait for the leftover window to close (about 400 ms after it opened): the cool-down starts only now.
        while c.gate.open.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(shown.load(Ordering::SeqCst), 1, "no window after the abort");
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Confirmed);
        assert_eq!(shown.load(Ordering::SeqCst), 2, "the cool-down ended");
    }

    #[tokio::test]
    async fn a_timeout_and_a_fast_yes_start_the_cooldown_but_a_yes_does_not() {
        let go = go_label();
        let click = Some(MessageDialogResult::Custom(go));
        // A confirmed move starts no cool-down.
        let (c, shown, _) = confirmer_many(
            vec![click.clone(), click.clone()],
            Duration::ZERO,
            false,
            Duration::from_secs(5),
        );
        set_cooldown(&c, Duration::from_secs(60));
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Confirmed);
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Confirmed);
        assert_eq!(shown.load(Ordering::SeqCst), 2);
        // A window that could not be shown counts as a refusal: the slot was taken and is released.
        let (c, shown, _) = confirmer_many(
            vec![None, click.clone()],
            Duration::ZERO,
            false,
            Duration::from_secs(5),
        );
        set_cooldown(&c, Duration::from_secs(60));
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        // A timeout does.
        let (c, shown, _) = confirmer_many(
            vec![click.clone(), click],
            MIN_DISPLAY,
            true,
            Duration::from_millis(20),
        );
        set_cooldown(&c, Duration::from_secs(60));
        assert_eq!(c.confirm(facts()).await, ConfirmAnswer::Declined);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(
            c.confirm(facts()).await,
            ConfirmAnswer::Declined,
            "cool-down after the timeout"
        );
        assert_eq!(shown.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_account_and_the_sent_line_are_in_the_text() {
        let mut f = facts();
        let none = strings().render_text(&f);
        assert!(lines(&none).iter().any(|l| l.contains("me@example.com")));
        assert!(
            !none.description.contains("Attention"),
            "no sent line for a received batch"
        );
        f.sent = 1;
        let one = strings().render_text(&f);
        assert_eq!(
            lines(&one)[1],
            strings().plural(SENT, 1).replace("{sent}", "1")
        );
        f.sent = 1_234;
        let many = strings().render_text(&f);
        assert_eq!(
            lines(&many)[1],
            strings().plural(SENT, 2).replace("{sent}", "1\u{202f}234")
        );
        assert!(
            lines(&many)[2].contains("me@example.com"),
            "the account follows"
        );
        // A hostile account is cleaned like a label.
        f.account = "a\u{0}\u{202E}b@example.com".into();
        let text = strings().render_text(&f);
        assert!(text.description.contains("ab@example.com"));
        f.account = String::new();
        assert!(!strings().render_text(&f).description.contains("Compte"));
    }
    #[test]
    fn the_no_break_spaces_of_the_templates_reach_the_window_but_a_hostile_value_loses_its_own() {
        let mut f = facts();
        f.sent = 2;
        f.label = "a\u{a0}b\u{200b}c".into();
        f.gone = 1;
        f.protected = 1;
        f.resumed = true;
        let text = strings().render_text(&f);
        let l = lines(&text);
        // The template's own U+00A0 before `:` and inside the guillemets is kept as written.
        assert!(
            l[1].starts_with("Attention\u{a0}: dont 2 messages"),
            "{}",
            l[1]
        );
        assert!(
            l[2].starts_with("Compte Gmail\u{a0}: me@example.com"),
            "{}",
            l[2]
        );
        assert!(
            l[3].starts_with("S\u{e9}lection\u{a0}: \u{ab}\u{a0}a"),
            "{}",
            l[3]
        );
        assert!(l[3].ends_with("\u{a0}\u{bb}"), "{}", l[3]);
        assert!(l.iter().any(|x| x.starts_with("P\u{e9}riode\u{a0}: ")));
        assert!(l.iter().any(|x| x.contains("de c\u{f4}t\u{e9}\u{a0}: ")));
        assert!(text.description.contains(
            "Laiss\u{e9}s tels quels\u{a0}: disparus de Gmail 1, maintenant suivis ou en brouillon 1."
        ));
        assert!(
            text.description
                .contains("commenc\u{e9}\u{a0}: ces chiffres")
        );
        // `clean` removes the invisible characters of a database value (zero-width space), not the template's.
        assert!(!text.description.contains('\u{200b}'));
        // No plain space is left before a colon in the whole text.
        assert!(!text.description.contains(" :"), "{}", text.description);
    }

    #[test]
    fn the_platform_table_names_windows_only_and_matches_exactly() {
        assert_eq!(NATIVE_CONFIRM_VERIFIED_PLATFORMS, &["windows"]);
        assert!(native_confirm_supported("windows"));
        for other in ["linux", "macos", "Windows", "", "windows "] {
            assert!(!native_confirm_supported(other), "{other:?}");
        }
    }
}
