//! WhosMailing desktop shell entry point (spec `docs/specs/02-ui.md` section 5.3). Everything lives in
//! the library crate; see `lib.rs`.
// Hide the console window of release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    whosmailing_app::run();
}
