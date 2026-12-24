//! `whosmailing`: command-line front end of WhosMailing.
//!
//! Generates demo data, runs aggregation queries and node details against a
//! store, debugs the header parser and runs the end-to-end benchmark. Exit codes
//! and commands are specified in `docs/specs/01-core-model.md` §7:
//! 0 success, 1 internal error, 2 usage error, 3 store error, 4 query error,
//! 5 `bench --check` target missed. Step 3 adds `auth` (OAuth client, login,
//! status, logout) and `imap` (folders, examine) over `whosmailing-engine`
//! (`docs/specs/03-auth-imap.md` §9) with 6 authentication, 7 network or TLS,
//! 8 IMAP protocol or mailbox.

mod args;
mod cmd;
mod db;
mod error;
mod output;
mod resolve;
mod rss;

use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;

use clap::Parser;

use crate::args::Cli;
use crate::error::{CliError, EXIT_INTERNAL, EXIT_OK, EXIT_USAGE};

fn main() -> ExitCode {
    // Before clap: an app password written as an argument must never be echoed in a usage error (spec 09 I63).
    let raw: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(message) = cmd::auth::guard_arguments(&raw) {
        let json = raw.iter().any(|a| a == "--json");
        report(&CliError::Usage(message.to_owned()), json);
        return ExitCode::from(EXIT_USAGE);
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // Help/version print on stdout and exit 0; real usage errors exit 2.
            // Rendered to a string first: clap echoes argument values, which must
            // go through the same escaping as every other human output.
            let text = e.render().to_string();
            let text = output::sanitize_keep_newlines(&text);
            if e.use_stderr() {
                let _ = write!(std::io::stderr(), "{text}");
                return ExitCode::from(EXIT_USAGE);
            }
            let _ = write!(std::io::stdout(), "{text}");
            return ExitCode::from(EXIT_OK);
        }
    };
    let result = catch_unwind(AssertUnwindSafe(|| cmd::run(&cli)));
    match result {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            report(&e, cli.json);
            ExitCode::from(e.exit_code())
        }
        // The default panic hook already printed the message on stderr.
        Err(_) => ExitCode::from(EXIT_INTERNAL),
    }
}

/// Writes the error on stderr: one JSON object with `--json`, else `error: …`.
fn report(e: &CliError, json: bool) {
    if json {
        eprintln!("{}", e.to_json());
    } else {
        eprintln!("error: {}", output::sanitize(&e.message()));
    }
}
