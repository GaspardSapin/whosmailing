//! Shows the native confirmation window with a fixed fake fact sheet and prints `confirmed` or `declined`
//! (spec `docs/specs/07-trash.md` section 18, step 0).
//!
//! It opens no database, no network and no Tauri webview: it builds the same text with
//! `NativeStrings::render_text`, the same two buttons in the same order (safe one first) and maps the answer with the
//! same `answer_from` as the shell, so what a person sees here is what the shell shows. Run it by hand on each
//! operating system you have:
//!
//! ```text
//! cargo run -p whosmailing-app --example confirm_window            # 3,000 messages of example.com
//! cargo run -p whosmailing-app --example confirm_window -- --language en   # the English window (`fr` by default)
//! cargo run -p whosmailing-app --example confirm_window -- --rtl   # an Arabic label and an Arabic sender
//! cargo run -p whosmailing-app --example confirm_window -- --long  # a 10,000-character label
//! cargo run -p whosmailing-app --example confirm_window -- --resumed --gone
//! cargo run -p whosmailing-app --example confirm_window -- --sent  # the sent-mail warning line (--sent-one: its singular form)
//! ```
//!
//! Check: the default button is the first one (Enter gives `declined`), Escape and the close box give `declined`,
//! only a click on the second button gives `confirmed`, the button texts of the language show, a long label does not break the
//! window, an Arabic label does not reorder the other lines, the no-break spaces before `:` and inside the French quotation marks keep their
//! text on one line (spec `docs/specs/08-polish-packaging.md` D5 and P7).

use rfd::{AsyncMessageDialog, MessageButtons, MessageLevel};
use whosmailing_app::confirm::{NativeStrings, answer_from};
use whosmailing_bridge::UiLanguage;
use whosmailing_engine::{ConfirmAnswer, ConfirmFacts, ConfirmSample, LeftOut};

/// Days since 1970-01-01 of 2011-01-26.
const FIRST_DAY: u32 = 15_000;
/// Days since 1970-01-01 of 2024-10-04.
const LAST_DAY: u32 = 20_000;
/// The length of the label of `--long`.
const LONG_LABEL_CHARS: usize = 10_000;
/// The number of sent messages of `--sent` (the plural form of the line; `--sent-one` shows the singular).
const SENT_MANY: u32 = 12;
/// An Arabic label (right to left) for `--rtl`.
const RTL_LABEL: &str = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} \u{0628}\u{0627}\u{0644}\u{0639}\u{0627}\u{0644}\u{0645}";

fn facts(args: &[String]) -> ConfirmFacts {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let (label, party) = if has("--rtl") {
        (RTL_LABEL.to_owned(), format!("{RTL_LABEL}@example.com"))
    } else if has("--long") {
        ("x".repeat(LONG_LABEL_CHARS), "news@example.com".to_owned())
    } else {
        ("example.com".to_owned(), "news@example.com".to_owned())
    };
    ConfirmFacts {
        batch_id: 1,
        account: "me@example.com".into(),
        sent: if has("--sent-one") {
            1
        } else if has("--sent") {
            SENT_MANY
        } else {
            0
        },
        count: 3_000,
        bytes: 958_201_344,
        first_day: FIRST_DAY,
        last_day: LAST_DAY,
        label,
        sample: vec![
            ConfirmSample {
                size: 41_000_000,
                day: 19_900,
                party,
            },
            ConfirmSample {
                size: 12_500_000,
                day: 19_000,
                party: "orders@example.com".to_owned(),
            },
            ConfirmSample {
                size: 900_000,
                day: 17_500,
                party: "hello@example.com".to_owned(),
            },
        ],
        left_out: LeftOut {
            starred: 12,
            drafts: 1,
            sent: 140,
        },
        gone: if has("--gone") { 9 } else { 0 },
        protected: if has("--gone") { 5 } else { 0 },
        resumed: has("--resumed"),
    }
}

/// The language of `--language <code>`: French without the flag, `None` for a missing or unknown code.
fn language(args: &[String]) -> Option<UiLanguage> {
    let Some(at) = args.iter().position(|a| a == "--language") else {
        return Some(UiLanguage::Fr);
    };
    let code = args.get(at + 1)?;
    UiLanguage::ALL.iter().copied().find(|l| l.code() == code)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(language) = language(&args) else {
        eprintln!("--language takes the code of a language of the app, such as fr or en");
        println!("declined");
        return;
    };
    let strings = match NativeStrings::load(language) {
        Ok(strings) => strings,
        Err(e) => {
            eprintln!("the native strings do not load: {e}");
            println!("declined");
            return;
        }
    };
    let text = strings.render_text(&facts(&args));
    let go = text.go.clone();
    let result = tauri::async_runtime::block_on(
        AsyncMessageDialog::new()
            .set_level(MessageLevel::Warning)
            .set_title(text.title)
            .set_description(text.description)
            .set_buttons(MessageButtons::OkCancelCustom(text.cancel, text.go))
            .show(),
    );
    match answer_from(&result, &go) {
        ConfirmAnswer::Confirmed => println!("confirmed"),
        ConfirmAnswer::Declined => println!("declined"),
    }
}
