//! Where the data comes from (spec 02-ui.md sections 3.2 and 3.3): the `init` request, the
//! source description returned to the UI and the account list.

use serde::{Deserialize, Serialize};

use whosmailing_model::color::{
    OTHERS_COLOR, PALETTE, TILE_INK, TILE_INK_SECONDARY_ALPHA, UNKNOWN_COLOR,
};
use whosmailing_model::demo::DEFAULT_SEED;

use crate::dto::Palette;
use crate::error::BackendError;

/// Largest demo size accepted by `init` (`1..=MAX_DEMO_COUNT`).
pub const MAX_DEMO_COUNT: u32 = 5_000_000;
/// Demo size when `demoCount` is `null`.
pub const DEFAULT_DEMO_COUNT: u32 = 1_000_000;

/// Which data `init` loads.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum InitSource {
    /// The shell decides (database from the command line or environment, else demo); the browser
    /// treats it as `demo`.
    Auto,
    /// The deterministic demo generator.
    Demo,
    /// The integer-only contract fixture (golden tests, development builds).
    Contract,
    /// The account's scan results (step 4, spec 04 decision D14): the live model of a scan of this process,
    /// else the database the shell opened, read-only. Native shell only: it carries no path and no id, and the
    /// wasm engine answers `unsupported`.
    Account,
}

/// The `init` request.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct InitConfig {
    /// Data source.
    pub source: InitSource,
    /// Demo size, `1..=5_000_000`; `null` = 1,000,000.
    pub demo_count: Option<u32>,
    /// Demo seed as a decimal or `0x` hexadecimal string; `null` = the default seed.
    pub demo_seed: Option<String>,
}

/// Origin of the loaded data.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum SourceInfo {
    /// Generated demo data.
    Demo {
        /// Messages generated.
        count: u32,
        /// Seed as a decimal string (it can exceed 2^53).
        seed: String,
    },
    /// The contract fixture.
    Contract,
    /// A WhosMailing database opened read-only.
    Database {
        /// File name only, never the full path.
        file: String,
        /// Schema version of the file.
        schema_version: u32,
    },
}

/// One account of the sidebar.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct AccountInfo {
    /// Account id.
    pub id: u32,
    /// Address (`""` for a database: the store has no account listing yet).
    pub email: String,
    /// Mailbox ids that belong to the account.
    pub sources: Vec<u16>,
}

/// The palette and ink constants of the UI: the only channel of `whosmailing_model::color` to the
/// frontend (spec section 6).
pub(crate) fn palette() -> Palette {
    Palette {
        colors: PALETTE.iter().map(|c| c.to_hex()).collect(),
        others: OTHERS_COLOR.to_hex(),
        unknown: UNKNOWN_COLOR.to_hex(),
        ink: TILE_INK.to_hex(),
        ink_secondary_alpha: TILE_INK_SECONDARY_ALPHA,
    }
}

/// Parses a demo seed: decimal digits or `0x` / `0X` followed by hexadecimal digits.
pub(crate) fn parse_seed(text: &str) -> Result<u64, BackendError> {
    let bad = || BackendError::bad_request("demoSeed must be a decimal or 0x hexadecimal u64");
    let t = text.trim();
    let parsed = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => u64::from_str_radix(hex, 16),
        Some(_) => return Err(bad()),
        None if t.bytes().all(|b| b.is_ascii_digit()) => t.parse::<u64>(),
        None => return Err(bad()),
    };
    parsed.map_err(|_| bad())
}

/// Validated demo parameters of an `init` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DemoParams {
    pub count: u32,
    pub seed: u64,
}

/// Checks an `init` request before any data is loaded (so a bad request never drops a session):
/// `demoCount` in `1..=5_000_000` (default 1,000,000) and a readable `demoSeed`.
///
/// # Errors
/// `badRequest`.
pub(crate) fn validate(cfg: &InitConfig) -> Result<DemoParams, BackendError> {
    let count = cfg.demo_count.unwrap_or(DEFAULT_DEMO_COUNT);
    if !(1..=MAX_DEMO_COUNT).contains(&count) {
        return Err(BackendError::bad_request(&format!(
            "demoCount must be in 1..={MAX_DEMO_COUNT}, got {count}"
        )));
    }
    let seed = match &cfg.demo_seed {
        Some(text) => parse_seed(text)?,
        None => DEFAULT_SEED,
    };
    Ok(DemoParams { count, seed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(count: Option<u32>, seed: Option<&str>) -> InitConfig {
        InitConfig {
            source: InitSource::Demo,
            demo_count: count,
            demo_seed: seed.map(str::to_owned),
        }
    }

    #[test]
    fn seeds() {
        assert_eq!(parse_seed("42").unwrap(), 42);
        assert_eq!(parse_seed("0x2A").unwrap(), 42);
        assert_eq!(parse_seed("18446744073709551615").unwrap(), u64::MAX);
        for bad in [
            "",
            "0x",
            "-1",
            "1.5",
            "abc",
            "0xZZ",
            "18446744073709551616",
            "1e3",
        ] {
            assert_eq!(parse_seed(bad).unwrap_err().code, "badRequest", "{bad:?}");
        }
    }

    #[test]
    fn count_bounds() {
        assert_eq!(
            validate(&cfg(None, None)).unwrap().count,
            DEFAULT_DEMO_COUNT
        );
        assert_eq!(validate(&cfg(Some(1), None)).unwrap().count, 1);
        assert_eq!(
            validate(&cfg(Some(MAX_DEMO_COUNT), None)).unwrap().count,
            MAX_DEMO_COUNT
        );
        for bad in [0, MAX_DEMO_COUNT + 1, u32::MAX] {
            assert_eq!(
                validate(&cfg(Some(bad), None)).unwrap_err().code,
                "badRequest"
            );
        }
        assert_eq!(validate(&cfg(None, None)).unwrap().seed, DEFAULT_SEED);
    }

    #[test]
    fn palette_comes_from_the_model() {
        let p = palette();
        assert_eq!(p.colors.len(), 11);
        assert!(p.colors.iter().all(|c| c.len() == 7 && c.starts_with('#')));
        assert_eq!(p.ink, "#101420");
    }
}
