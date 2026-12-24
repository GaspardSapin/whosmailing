//! Where an app password enters the CLI (spec 09 D7, D16, I62, I63): one bounded line on stdin, or a hidden prompt.
//!
//! Never an argument and never an environment variable (`guard_arguments` refuses the one spelling a user could
//! try before clap echoes it). The text becomes a `Secret` at once and is validated by `AppPassword::parse`
//! before the engine, the keyring or the database is touched. This file calls no `expose`: the value travels
//! as a `Secret` into `AppPassword::from_secret`.

use std::ffi::OsString;
use std::io::{BufRead, IsTerminal, Read};

use whosmailing_auth::{AppPassword, AppPasswordError};
use whosmailing_engine::EngineError;
use whosmailing_net::Secret;

use crate::error::CliError;

/// Longest line read from stdin, in bytes of content, line break excluded (spec 09 section 10).
pub const MAX_LINE_BYTES: usize = 256;
/// Room for a CRLF and one byte more, so that an overlong line is seen and not cut to a valid length.
const LINE_BREAK_ROOM: usize = 3;
/// The two flags that exist; any other flag that starts like them is refused.
const STDIN_FLAG: &str = "--app-password-stdin";
const PROMPT_FLAG: &str = "--app-password-prompt";
/// Every flag the password could be spelled with starts with this.
const FLAG_PREFIX: &str = "--app-p";
/// The prompt of the hidden entry.
const PROMPT: &str = "App password (16 letters, nothing is shown): ";

fn format_error(e: AppPasswordError) -> CliError {
    CliError::from_engine(&EngineError::AppPasswordFormat(e), std::path::Path::new(""))
}

/// Refuses a password written on the command line **before** clap parses it (clap would echo the text in its
/// error): any `--app-p...` flag other than the two real ones, and, for `auth login`, any argument that is
/// itself a valid app password. Returns the message to print (no part of the argument is in it).
///
/// Input: the raw arguments (program name first). Output: `Some(message)` when the line must be refused.
pub fn guard_arguments(args: &[OsString]) -> Option<&'static str> {
    const MESSAGE: &str = "these arguments could be an app password, so they are not shown; nothing was read. If \
                           you typed one: it may be in your shell history and other programs could see it in the \
                           process list, so remove that line from the history, delete this app password in your \
                           Google account (App passwords page) and create a new one (an app password is never an \
                           argument: use --app-password-stdin or --app-password-prompt). If not: this is not a known \
                           command, see `whosmailing --help`";
    let texts: Vec<&str> = args.iter().filter_map(|a| a.to_str()).collect();
    let names_a_password_flag = texts
        .iter()
        .any(|t| t.starts_with(FLAG_PREFIX) && *t != STDIN_FLAG && *t != PROMPT_FLAG);
    if names_a_password_flag {
        return Some(MESSAGE);
    }
    let options = login_value_options();
    let mut scope = Scope::Root;
    let mut skip_next = false;
    let mut run: Vec<&str> = Vec::new();
    for t in texts.iter().skip(1) {
        if skip_next {
            // The value of a known option (`--db`, `--email`...) is never taken for a password.
            skip_next = false;
            run.clear();
            continue;
        }
        if let Some(option) = t.strip_prefix("--") {
            // `--name=value` carries its own value; a bare name of a value option takes the next argument.
            skip_next = !option.contains('=') && options.long.iter().any(|n| n == option);
            run.clear();
        } else if let Some(shorts) = t.strip_prefix('-') {
            skip_next = shorts.len() == 1
                && shorts
                    .chars()
                    .next()
                    .is_some_and(|c| options.short.contains(&c));
            run.clear();
        } else {
            // A positional in a place where only a subcommand (or nothing) may stand, alone or joined with its
            // neighbours (Google shows the code in four groups). A subcommand name counts as a group too: the
            // check comes first, so four letters that are also a command name never hide a code.
            if matches!(scope, Scope::Root | Scope::Auth | Scope::Login) {
                run.push(t);
                if run.len() > MAX_RUN {
                    run.remove(0);
                }
                if joins_to_a_password(&run) {
                    return Some(MESSAGE);
                }
            }
            let next = match scope {
                Scope::Root if options.commands.iter().any(|c| c == t) => Some(if *t == "auth" {
                    Scope::Auth
                } else {
                    Scope::Other
                }),
                Scope::Auth if options.auth_commands.iter().any(|c| c == t) => {
                    Some(if *t == "login" {
                        Scope::Login
                    } else {
                        Scope::Other
                    })
                }
                _ => None,
            };
            if let Some(next) = next {
                scope = next;
                // The command word itself leaves the run; strays before it stay, so that a code split around
                // it is still seen.
                run.pop();
            }
        }
    }
    None
}

/// Where the walk of the arguments is: before any subcommand, inside `auth`, after `auth login`, or in another
/// command (never checked: its positionals are not passwords).
#[derive(Clone, Copy)]
enum Scope {
    Root,
    Auth,
    Login,
    Other,
}

/// The longest run of positionals joined, far more than the four groups of a pasted code.
const MAX_RUN: usize = 16;

/// `true` when some tail of `run` (its last one to all of them) joins into a valid app password.
fn joins_to_a_password(run: &[&str]) -> bool {
    (0..run.len()).any(|from| AppPassword::parse(&run[from..].concat()).is_ok())
}

/// The options of `auth login` (and the global ones) that take a value.
struct ValueOptions {
    long: Vec<String>,
    short: Vec<char>,
    /// The names of the subcommands of the root command.
    commands: Vec<String>,
    /// The names of the subcommands of `auth`.
    auth_commands: Vec<String>,
}

fn login_value_options() -> ValueOptions {
    use clap::CommandFactory as _;
    let root = crate::args::Cli::command();
    let login = root
        .find_subcommand("auth")
        .and_then(|a| a.find_subcommand("login"));
    let mut out = ValueOptions {
        long: Vec::new(),
        short: Vec::new(),
        commands: root
            .get_subcommands()
            .map(|c| c.get_name().to_owned())
            .collect(),
        auth_commands: root
            .find_subcommand("auth")
            .map(|a| {
                a.get_subcommands()
                    .map(|c| c.get_name().to_owned())
                    .collect()
            })
            .unwrap_or_default(),
    };
    for arg in root
        .get_arguments()
        .chain(login.into_iter().flat_map(|c| c.get_arguments()))
    {
        if !arg.get_action().takes_values() {
            continue;
        }
        if let Some(l) = arg.get_long() {
            out.long.push(l.to_owned());
        }
        if let Some(s) = arg.get_short() {
            out.short.push(s);
        }
    }
    out
}

/// Reads one bounded line from `reader` into a `Secret` (no newline, no carriage return).
///
/// Errors: `appPasswordFormat` when the line is over 256 bytes, empty or not UTF-8. The bytes are zeroed when
/// they are dropped without becoming a `Secret`.
pub fn read_line(reader: &mut impl BufRead) -> Result<Secret, CliError> {
    // The cap is on the content; the read is bounded by the content, a CRLF and one byte to see an overflow.
    let mut bytes = Vec::with_capacity(MAX_LINE_BYTES + LINE_BREAK_ROOM);
    let read = reader
        .take((MAX_LINE_BYTES + LINE_BREAK_ROOM) as u64)
        .read_until(b'\n', &mut bytes);
    if read.is_err() {
        bytes.fill(0);
        return Err(format_error(AppPasswordError::WrongLength));
    }
    while matches!(bytes.last(), Some(b'\n' | b'\r')) {
        bytes.pop();
    }
    if bytes.len() > MAX_LINE_BYTES {
        bytes.fill(0);
        return Err(format_error(AppPasswordError::TooLong));
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Secret::new(text)),
        Err(e) => {
            let mut raw = e.into_bytes();
            raw.fill(0);
            Err(format_error(AppPasswordError::NotLowercaseLetters))
        }
    }
}

/// `--app-password-stdin`: one line from stdin; a terminal is refused (usage error) so that nobody pastes into an
/// echoing prompt.
pub fn from_stdin() -> Result<AppPassword, CliError> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(CliError::Usage(
            "--app-password-stdin reads one line from a pipe or a file, not from a terminal (it would be echoed): \
             use --app-password-prompt"
                .to_owned(),
        ));
    }
    let secret = read_line(&mut stdin.lock())?;
    AppPassword::from_secret(&secret).map_err(format_error)
}

/// `--app-password-prompt`: a hidden prompt on the terminal; no terminal is a usage error.
pub fn from_prompt() -> Result<AppPassword, CliError> {
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err(CliError::Usage(
            "--app-password-prompt needs a terminal; use --app-password-stdin to pipe the password"
                .to_owned(),
        ));
    }
    let typed = rpassword::prompt_password(PROMPT).map_err(|_| {
        CliError::Usage("the password could not be read from the terminal".to_owned())
    })?;
    let secret = Secret::new(typed);
    AppPassword::from_secret(&secret).map_err(format_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An obvious fake, never a real password.
    const FAKE: &str = "abcdefghijklmnop";

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_password_written_as_an_argument_is_refused_without_echo() {
        for line in [
            &[
                "whosmailing",
                "auth",
                "login",
                "--email",
                "a@b.example",
                "--app-password",
                FAKE,
            ][..],
            &[
                "whosmailing",
                "auth",
                "login",
                "--app-password=abcdefghijklmnop",
            ],
            &["whosmailing", "auth", "login", "--app-passwords", "x"],
            &[
                "whosmailing",
                "auth",
                "login",
                "--email",
                "a@b.example",
                FAKE,
            ],
            &[
                "whosmailing",
                "--json",
                "auth",
                "login",
                "abcd efgh ijkl mnop",
            ],
        ] {
            let message =
                guard_arguments(&os(line)).unwrap_or_else(|| panic!("not refused: {line:?}"));
            assert!(!message.contains("abcd"), "{message}");
        }
    }

    #[test]
    fn the_value_of_a_known_option_is_never_taken_for_a_password() {
        // A relative database name of exactly 16 lowercase letters, an address, a timeout.
        for line in [
            &[
                "whosmailing",
                "auth",
                "login",
                "--db",
                "whosmailingstore",
                "--app-password-stdin",
            ][..],
            &[
                "whosmailing",
                "auth",
                "login",
                "--email",
                "a@b.example",
                "--db=whosmailingstore",
            ],
            &[
                "whosmailing",
                "--json",
                "auth",
                "login",
                "--app-password-stdin",
                "--db",
                "whosmailingstore",
            ],
        ] {
            assert!(guard_arguments(&os(line)).is_none(), "{line:?}");
        }
        // A stray positional is still refused, also after a value option.
        let stray = [
            "whosmailing",
            "auth",
            "login",
            "--db",
            "x.db",
            "whosmailingstore",
        ];
        assert!(guard_arguments(&os(&stray)).is_some());
    }

    #[test]
    fn a_code_split_in_groups_or_placed_before_the_subcommand_is_refused() {
        for line in [
            &[
                "whosmailing",
                "auth",
                "login",
                "abcd",
                "efgh",
                "ijkl",
                "mnop",
            ][..],
            &[
                "whosmailing",
                "auth",
                "login",
                "--email",
                "a@b.example",
                "abcd",
                "efgh",
                "ijkl",
                "mnop",
            ],
            &["whosmailing", "auth", "login", "xx", "abcdefgh", "ijklmnop"],
            &["whosmailing", "abcdefghijklmnop", "auth", "login"],
            &[
                "whosmailing",
                "abcd",
                "efgh",
                "ijkl",
                "mnop",
                "auth",
                "login",
            ],
            &["whosmailing", "abcdefghijklmnop"],
            &["whosmailing", "auth", "abcdefghijklmnop", "login"],
            &["whosmailing", "auth", "abcd", "efgh", "ijkl", "mnop"],
            &[
                "whosmailing",
                "auth",
                "login",
                "scan",
                "sync",
                "info",
                "demo",
            ],
            &["whosmailing", "abcd", "efgh", "ijkl", "scan"],
            &["whosmailing", "auth", "abcdefgh", "login", "ijklmnop"],
        ] {
            let message =
                guard_arguments(&os(line)).unwrap_or_else(|| panic!("not refused: {line:?}"));
            assert!(!message.contains("abcd"), "{message}");
        }
        // Real subcommands, values of options and other commands are never caught.
        for line in [
            &[
                "whosmailing",
                "auth",
                "login",
                "--email",
                "abcdefghijklmnop",
                "--app-password-stdin",
            ][..],
            &["whosmailing", "auth", "status", "--db", "abcdefghijklmnop"],
            &["whosmailing", "scan", "status", "--db", "whosmailingstore"],
            &[
                "whosmailing",
                "--json",
                "auth",
                "login",
                "--app-password-stdin",
            ],
        ] {
            assert!(guard_arguments(&os(line)).is_none(), "{line:?}");
        }
    }

    #[test]
    fn every_real_command_form_of_the_readme_is_never_caught() {
        // One line per command form of `crates/cli/README.md`, with 16-letter values where a value may be one.
        let forms: &[&[&str]] = &[
            &[
                "demo",
                "generate",
                "--db",
                "whosmailingstore",
                "--count",
                "10",
                "--force",
            ],
            &["query", "--demo", "1000", "--group-by", "domain"],
            &[
                "detail",
                "--db",
                "whosmailingstore",
                "--node",
                "domain=example.com",
            ],
            &["info", "--db", "whosmailingstore"],
            &[
                "headers",
                "parse",
                "--field",
                "from",
                "--value",
                "abcdefghijklmnop",
            ],
            &["bench", "--count", "1000", "--json"],
            &["auth", "client"],
            &["auth", "client", "--import", "abcdefghijklmnop.json"],
            &[
                "auth",
                "login",
                "--email",
                "me@gmail.com",
                "--db",
                "whosmailingstore",
                "--no-browser",
            ],
            &[
                "auth",
                "login",
                "--email",
                "me@gmail.com",
                "--app-password-stdin",
                "--timeout",
                "30",
            ],
            &[
                "auth",
                "login",
                "--email",
                "me@gmail.com",
                "--app-password-prompt",
            ],
            &[
                "auth",
                "status",
                "--email",
                "me@gmail.com",
                "--db",
                "whosmailingstore",
                "--check",
            ],
            &[
                "auth",
                "logout",
                "--email",
                "me@gmail.com",
                "--db",
                "whosmailingstore",
            ],
            &[
                "imap",
                "folders",
                "--account",
                "1",
                "--db",
                "whosmailingstore",
            ],
            &[
                "imap",
                "examine",
                "mailboxnameabcdef",
                "--db",
                "whosmailingstore",
            ],
            &[
                "scan",
                "--db",
                "whosmailingstore",
                "--connections",
                "6",
                "--no-progress",
            ],
            &["scan", "status", "--db", "whosmailingstore"],
            &["sync", "--db", "whosmailingstore", "--verify"],
            &["attachments", "--db", "whosmailingstore", "--rescan"],
            &["attachments", "status", "--db", "whosmailingstore"],
            &[
                "trash",
                "plan",
                "--db",
                "whosmailingstore",
                "--node",
                "domain=example.com",
                "--max",
                "10",
            ],
            &[
                "trash",
                "apply",
                "--db",
                "whosmailingstore",
                "--batch",
                "1",
                "--confirm",
                "0123456789ab",
            ],
            &["trash", "status", "--db", "whosmailingstore"],
            &[
                "trash",
                "discard",
                "--db",
                "whosmailingstore",
                "--batch",
                "1",
            ],
            &["--json", "auth", "status"],
            &["--help"],
            &["auth", "--help"],
            &["--version"],
        ];
        for form in forms {
            let mut line = vec!["whosmailing"];
            line.extend_from_slice(form);
            assert!(guard_arguments(&os(&line)).is_none(), "{line:?}");
        }
    }

    #[test]
    fn the_two_real_flags_and_other_commands_pass_the_guard() {
        assert!(
            guard_arguments(&os(&[
                "whosmailing",
                "auth",
                "login",
                "--app-password-stdin"
            ]))
            .is_none()
        );
        assert!(
            guard_arguments(&os(&[
                "whosmailing",
                "auth",
                "login",
                "--app-password-prompt"
            ]))
            .is_none()
        );
        // A 16-letter word elsewhere is not a login.
        assert!(guard_arguments(&os(&["whosmailing", "query", "--demo", FAKE])).is_none());
        assert!(guard_arguments(&os(&["whosmailing", "auth", "status"])).is_none());
    }

    #[test]
    fn a_line_is_read_and_bounded() {
        let ok = read_line(&mut std::io::Cursor::new(format!("{FAKE}\r\nrest\n"))).expect("line");
        assert!(AppPassword::from_secret(&ok).is_ok());
        let spaced = read_line(&mut std::io::Cursor::new("abcd efgh ijkl mnop\n")).expect("line");
        assert!(AppPassword::from_secret(&spaced).is_ok());
        // Only the first line is read.
        let long = "a".repeat(300);
        let e = read_line(&mut std::io::Cursor::new(long)).expect_err("too long");
        assert_eq!(e.code(), "appPasswordFormat");
        assert_eq!(e.exit_code(), 2);
        let empty = read_line(&mut std::io::Cursor::new("")).expect("empty line");
        assert!(AppPassword::from_secret(&empty).is_err());
        let binary =
            read_line(&mut std::io::Cursor::new(vec![0xff_u8, 0xfe, b'\n'])).expect_err("not text");
        assert_eq!(binary.code(), "appPasswordFormat");
    }

    #[test]
    fn errors_hold_no_character_of_the_input() {
        let secret = read_line(&mut std::io::Cursor::new("SENTINELpasswordtext1\n")).expect("line");
        let e = AppPassword::from_secret(&secret).expect_err("refused");
        let text = format_error(e).message();
        assert!(!text.contains("SENTINEL"), "{text}");
    }
}
