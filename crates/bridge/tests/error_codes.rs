//! `ERROR_CODES` of Rust and of `app/src/backend/backend.ts` are the same list, in the same order
//! (the TypeScript list is what the locale test iterates).

use std::fs;
use std::path::PathBuf;

use whosmailing_bridge::ERROR_CODES;

#[test]
fn typescript_error_codes_equal_the_rust_list() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("app")
        .join("src")
        .join("backend")
        .join("backend.ts");
    let text = fs::read_to_string(&path).expect("backend.ts");
    let start = text
        .find("export const ERROR_CODES = [")
        .expect("ERROR_CODES array");
    let body = &text[start..];
    let body = &body[body.find('[').unwrap() + 1..];
    let body = &body[..body.find(']').expect("end of the array")];
    let ts: Vec<&str> = body
        .split(',')
        .map(|s| s.trim().trim_matches('"'))
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        ts, ERROR_CODES,
        "backend.ts ERROR_CODES drifted from whosmailing_bridge::ERROR_CODES"
    );
}
