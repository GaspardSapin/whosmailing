//! `fake-gmail --out FILE [--locale en|fr] [--account EMAIL]... [--profile NAME] [--consent NAME] [--seed N]
//! [--messages N [--uid-next M] [--fast] [--sent-percent P] [--unread-percent P] [--hostile-percent P]
//! [--max-labels N] [--attach-percent P] [--structure-hostile-percent P] [--mutate PLAN] [--expunge-bumps-modseq]
//! [--trash | --trash-without-move]] [--app-passwords] [--max-connections C]`: runs a fake Gmail in the foreground until Ctrl-C and writes the
//! connection file (spec 03 sections 11.4 and 13, spec 04 section 12, `make fake-gmail`).
//!
//! With `--messages N` the `\All` mailbox of every account holds N generated messages that `UID FETCH`
//! serves (the 1,000,000 message bench uses `--messages 1000000 --fast`). `--mutate PLAN` then applies a seeded
//! `MutationPlan` (spec 05 section 12) before the first client connects, so the sync bench starts the fake
//! twice with the same `--messages --uid-next --seed`, first without and then with the plan.
//!
//! The connection file holds public data only (ports, addresses, the test CA certificate, the fake client id
//! and secret). It is removed on a clean stop.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use whosmailing_fake_imap::{
    Consent, FakeAccount, FakeConfig, FakeGmail, Fault, GenMode, Locale, MessageLayout, MessageMix,
    MutationPlan, Profile, TrashMoveMode, gmail_mailboxes,
};

/// Exit code of a usage error.
const EXIT_USAGE: u8 = 2;
/// Exit code of a runtime failure.
const EXIT_FAILURE: u8 = 1;
/// Number of flat labels of `--profile many` (Gmail's label cap).
const MANY_LABELS: u32 = 10_000;

const USAGE: &str = "usage: fake-gmail [--out FILE] [--locale en|fr] [--account EMAIL]... \
[--profile standard|hidden-all|hidden-trash|nested|many] [--consent approve|deny|wrong-state|never] [--seed N] \
[--messages N] [--uid-next M] [--fast] [--sent-percent P] [--unread-percent P] [--hostile-percent P] \
[--max-labels N] [--attach-percent P] [--structure-hostile-percent P] [--mutate PLAN] [--expunge-bumps-modseq] \
[--trash | --trash-without-move] [--app-passwords] [--max-connections C]\n\
Runs a fake Gmail on 127.0.0.1 until Ctrl-C. Without --account the one account is a@gmail.com.\n\
--messages N fills the All Mail mailbox with N generated messages (UIDs sparse in 1..M-1, M defaults to \
N + N/2 + 1); --fast reuses a pool of 8192 messages (benchmarks, no hostile headers); the *-percent flags \
shape the mix (defaults 10, 10, 2); --attach-percent and --structure-hostile-percent shape the BODYSTRUCTURE recipes (defaults 20 and 1, spec 06); --mutate PLAN applies a seeded mutation plan to All Mail at start \
(seed=N,flag_bp=N,label_bp=N,delete_bp=N,append=N,uidvalidity=N; the three _bp sum to at most 10000); \
--expunge-bumps-modseq makes a delete move HIGHESTMODSEQ; --trash serves SELECT and UID MOVE from All Mail to Trash \
(spec 07, needs --messages and one account), --trash-without-move does the same without the MOVE capability; \
--app-passwords accepts AUTHENTICATE PLAIN with the fake app password of the library (spec 09: it is not written in the connection file; tests and scripts know the constant) and announces AUTH=PLAIN; \
--max-connections C answers BYE Too many above C open connections.";

/// The parsed command line.
struct Options {
    out: Option<PathBuf>,
    locale: Locale,
    accounts: Vec<String>,
    profile: Profile,
    consent: Consent,
    seed: u64,
    messages: Option<u32>,
    uid_next: Option<u32>,
    fast: bool,
    mix: MessageMix,
    max_connections: Option<u32>,
    mutate: Option<MutationPlan>,
    expunge_bumps_modseq: bool,
    trash_move: TrashMoveMode,
    app_passwords: bool,
}

/// Parses the arguments (without the program name). Errors: the message to print.
fn parse_args(args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        out: None,
        locale: Locale::En,
        accounts: Vec::new(),
        profile: Profile::Standard,
        consent: Consent::Approve,
        seed: 0,
        messages: None,
        uid_next: None,
        fast: false,
        mix: MessageMix::default(),
        max_connections: None,
        mutate: None,
        expunge_bumps_modseq: false,
        trash_move: TrashMoveMode::Off,
        app_passwords: false,
    };
    let mut args = args;
    while let Some(flag) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match flag.as_str() {
            "--help" | "-h" => return Ok(None),
            "--out" => options.out = Some(PathBuf::from(value("--out")?)),
            "--locale" => {
                options.locale = match value("--locale")?.as_str() {
                    "en" => Locale::En,
                    "fr" => Locale::Fr,
                    other => return Err(format!("unknown locale {other:?}")),
                };
            }
            "--account" => options.accounts.push(value("--account")?),
            "--profile" => {
                options.profile = match value("--profile")?.as_str() {
                    "standard" => Profile::Standard,
                    "hidden-all" => Profile::HiddenAll,
                    "hidden-trash" => Profile::HiddenTrash,
                    "nested" => Profile::Nested,
                    "many" => Profile::Many(MANY_LABELS),
                    other => return Err(format!("unknown profile {other:?}")),
                };
            }
            "--consent" => {
                options.consent = match value("--consent")?.as_str() {
                    "approve" => Consent::Approve,
                    "deny" => Consent::Deny,
                    "wrong-state" => Consent::WrongState,
                    "never" => Consent::NeverRedirect,
                    other => return Err(format!("unknown consent {other:?}")),
                };
            }
            "--seed" => {
                let text = value("--seed")?;
                options.seed = text
                    .parse()
                    .map_err(|_| format!("--seed needs a number, got {text:?}"))?;
            }
            "--messages" => options.messages = Some(number("--messages", &value("--messages")?)?),
            "--uid-next" => options.uid_next = Some(number("--uid-next", &value("--uid-next")?)?),
            "--fast" => options.fast = true,
            "--sent-percent" => {
                options.mix.sent_percent = percent("--sent-percent", &value("--sent-percent")?)?;
            }
            "--unread-percent" => {
                options.mix.unread_percent =
                    percent("--unread-percent", &value("--unread-percent")?)?;
            }
            "--hostile-percent" => {
                options.mix.hostile_percent =
                    percent("--hostile-percent", &value("--hostile-percent")?)?;
            }
            "--attach-percent" => {
                options.mix.structure.attach_percent =
                    percent("--attach-percent", &value("--attach-percent")?)?;
            }
            "--structure-hostile-percent" => {
                options.mix.structure.hostile_percent = percent(
                    "--structure-hostile-percent",
                    &value("--structure-hostile-percent")?,
                )?;
            }
            "--max-labels" => {
                options.mix.max_labels = number("--max-labels", &value("--max-labels")?)?;
            }
            "--max-connections" => {
                options.max_connections =
                    Some(number("--max-connections", &value("--max-connections")?)?);
            }
            "--mutate" => {
                let text = value("--mutate")?;
                options.mutate = Some(
                    text.parse::<MutationPlan>()
                        .map_err(|err| format!("--mutate: {err}"))?,
                );
            }
            "--expunge-bumps-modseq" => options.expunge_bumps_modseq = true,
            "--trash" => options.trash_move = TrashMoveMode::On,
            "--app-passwords" => options.app_passwords = true,
            "--trash-without-move" => options.trash_move = TrashMoveMode::OnWithoutMove,
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    check_layout_flags(&options)?;
    Ok(Some(options))
}

/// A number flag. Errors: the message to print.
fn number<T: std::str::FromStr>(name: &str, text: &str) -> Result<T, String> {
    text.parse()
        .map_err(|_| format!("{name} needs a number, got {text:?}"))
}

/// A percentage flag (0 to 100).
fn percent(name: &str, text: &str) -> Result<u8, String> {
    let value: u8 = number(name, text)?;
    if value > 100 {
        return Err(format!("{name} is a percentage (0 to 100), got {value}"));
    }
    Ok(value)
}

/// The layout flags are meaningful only with `--messages`, and `--uid-next` must leave room for them.
fn check_layout_flags(options: &Options) -> Result<(), String> {
    let Some(messages) = options.messages else {
        if options.uid_next.is_some() || options.fast {
            return Err("--uid-next and --fast need --messages".to_owned());
        }
        if options.mutate.is_some() || options.expunge_bumps_modseq {
            return Err("--mutate and --expunge-bumps-modseq need --messages".to_owned());
        }
        if options.trash_move.is_on() {
            return Err("--trash needs --messages".to_owned());
        }
        return Ok(());
    };
    // The accounts of the binary share one All Mail, so a move by one would empty it for all: one account only.
    if options.trash_move.is_on() && options.accounts.len() > 1 {
        return Err("--trash serves one account (the accounts share one All Mail)".to_owned());
    }
    if let Some(next) = options.uid_next
        && next <= messages
    {
        return Err(format!(
            "--uid-next {next} must be greater than --messages {messages} (UIDs are 1..UIDNEXT-1)"
        ));
    }
    Ok(())
}

/// The layout the flags ask for, `None` without `--messages`.
fn layout_of(options: &Options) -> Option<MessageLayout> {
    let messages = options.messages?;
    let uid_next = options
        .uid_next
        .unwrap_or_else(|| messages.saturating_add(messages / 2).saturating_add(1));
    Some(
        MessageLayout::new(messages, uid_next)
            .seed(options.seed)
            .mix(options.mix)
            .gen_mode(if options.fast {
                GenMode::Fast
            } else {
                GenMode::Rich
            }),
    )
}

#[tokio::main]
async fn main() -> ExitCode {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("fake-gmail: {message}\n{USAGE}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let mut config = FakeConfig::default()
        .locale(options.locale)
        .consent(options.consent)
        .seed(options.seed)
        .expunge_bumps_modseq(options.expunge_bumps_modseq)
        .trash_move(options.trash_move)
        .app_passwords(options.app_passwords);
    let emails = if options.accounts.is_empty() {
        vec![whosmailing_fake_imap::DEFAULT_ACCOUNT.to_owned()]
    } else {
        options.accounts.clone()
    };
    let built = Instant::now();
    let scan = layout_of(&options).map(|layout| Arc::new(layout.build()));
    if let Some(scan) = &scan {
        eprintln!(
            "fake-gmail: scan layout of {} messages, UIDNEXT {}, built in {} ms",
            scan.exists(),
            scan.uid_next(),
            built.elapsed().as_millis()
        );
    }
    for email in &emails {
        let mut account = FakeAccount::with_profile(email.clone(), options.locale, options.profile);
        if let Some(scan) = &scan {
            account = account.with_scan_mailbox(Arc::clone(scan));
        }
        config = config.account(account);
    }
    let first_email = emails.first().cloned();
    let fake = match FakeGmail::start(config).await {
        Ok(fake) => fake,
        Err(err) => {
            eprintln!("fake-gmail: cannot start: {err}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    if let (Some(plan), Some(email)) = (&options.mutate, &first_email) {
        let Some(all_mail) = all_mail_name(&options) else {
            eprintln!("fake-gmail: the profile has no \\All mailbox to mutate");
            fake.shutdown().await;
            return ExitCode::from(EXIT_USAGE);
        };
        match fake.mutate_plan(email, &all_mail, plan) {
            Ok(report) => eprintln!(
                "fake-gmail: mutation plan applied: {} flagged, {} relabeled, {} deleted, {} appended, HIGHESTMODSEQ {}",
                report.flagged,
                report.relabeled,
                report.deleted,
                report.appended,
                report.highest_modseq
            ),
            Err(err) => {
                eprintln!("fake-gmail: cannot apply --mutate: {err}");
                fake.shutdown().await;
                return ExitCode::from(EXIT_FAILURE);
            }
        }
    }
    if let Some(over) = options.max_connections {
        fake.set_faults(vec![Fault::ByeTooMany { over }]);
    }
    let info = fake.connection_info();
    if let Some(path) = &options.out
        && let Err(err) = fake.write_connection_file(path)
    {
        eprintln!("fake-gmail: cannot write {}: {err}", path.display());
        fake.shutdown().await;
        return ExitCode::from(EXIT_FAILURE);
    }
    eprintln!(
        "fake-gmail: IMAP {}:{}, OAuth {}, accounts {}",
        info.imap_host,
        info.imap_port,
        info.oauth_base_url,
        info.accounts.join(", ")
    );
    if let Some(path) = &options.out {
        eprintln!(
            "fake-gmail: connection file {} (Ctrl-C to stop)",
            path.display()
        );
    } else {
        eprintln!("fake-gmail: no --out file, connection data on stdout (Ctrl-C to stop)");
        println!("{}", serde_json_pretty(&info));
    }
    if let Err(err) = tokio::signal::ctrl_c().await {
        eprintln!("fake-gmail: cannot wait for Ctrl-C: {err}");
    }
    fake.shutdown().await;
    if let Some(path) = &options.out {
        // The ports are dead now: a stale file would send a client to nothing.
        let _ = std::fs::remove_file(path);
    }
    ExitCode::SUCCESS
}

/// The decoded name of the `\\All` mailbox of the chosen locale and profile (`[Gmail]/All Mail` in English).
fn all_mail_name(options: &Options) -> Option<String> {
    gmail_mailboxes(options.locale, options.profile)
        .into_iter()
        .find(|m| m.attributes.iter().any(|a| a.eq_ignore_ascii_case("\\All")))
        .map(|m| m.name)
}

/// The connection info as JSON for stdout.
fn serde_json_pretty(info: &whosmailing_fake_imap::ConnectionInfo) -> String {
    serde_json::to_string_pretty(info).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Options>, String> {
        parse_args(args.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn parses_the_documented_flags() {
        let o = parse(&[
            "--out",
            "a b/c.json",
            "--locale",
            "fr",
            "--account",
            "x@y.z",
            "--seed",
            "9",
        ])
        .ok()
        .flatten();
        let o = o.expect("options");
        assert_eq!(o.out, Some(PathBuf::from("a b/c.json")));
        assert_eq!(o.locale, Locale::Fr);
        assert_eq!(o.accounts, vec!["x@y.z".to_owned()]);
        assert_eq!(o.seed, 9);
    }

    #[test]
    fn rejects_unknown_input() {
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["--locale", "de"]).is_err());
        assert!(parse(&["--out"]).is_err());
        assert!(parse(&["--seed", "x"]).is_err());
        assert!(matches!(parse(&["--help"]), Ok(None)));
    }

    #[test]
    fn parses_the_scan_layout_flags() {
        let o = parse(&[
            "--messages",
            "1000000",
            "--uid-next",
            "1500001",
            "--seed",
            "4",
            "--fast",
            "--sent-percent",
            "20",
            "--unread-percent",
            "30",
            "--hostile-percent",
            "0",
            "--max-labels",
            "5",
            "--max-connections",
            "8",
        ])
        .ok()
        .flatten()
        .expect("options");
        assert_eq!(
            (o.messages, o.uid_next, o.fast),
            (Some(1_000_000), Some(1_500_001), true)
        );
        assert_eq!(o.max_connections, Some(8));
        let layout = layout_of(&o).expect("a layout");
        assert_eq!(
            (layout.exists, layout.uid_next, layout.seed),
            (1_000_000, 1_500_001, 4)
        );
        assert_eq!(layout.gen_mode, GenMode::Fast);
        assert_eq!(
            (
                layout.mix.sent_percent,
                layout.mix.unread_percent,
                layout.mix.hostile_percent,
                layout.mix.max_labels
            ),
            (20, 30, 0, 5)
        );
    }

    #[test]
    fn parses_the_structure_flags() {
        let o = parse(&[
            "--messages",
            "10",
            "--attach-percent",
            "35",
            "--structure-hostile-percent",
            "0",
        ])
        .ok()
        .flatten()
        .expect("options");
        assert_eq!(
            (
                o.mix.structure.attach_percent,
                o.mix.structure.hostile_percent
            ),
            (35, 0)
        );
        assert!(parse(&["--attach-percent", "101"]).is_err());
        assert!(parse(&["--structure-hostile-percent"]).is_err());
    }

    #[test]
    fn the_default_uid_next_leaves_gaps_and_no_messages_means_no_layout() {
        let o = parse(&["--messages", "100"])
            .ok()
            .flatten()
            .expect("options");
        assert_eq!(layout_of(&o).map(|l| l.uid_next), Some(151));
        let none = parse(&[]).ok().flatten().expect("options");
        assert!(layout_of(&none).is_none());
    }

    #[test]
    fn parses_the_mutation_flags() {
        let o = parse(&[
            "--messages",
            "100",
            "--mutate",
            "seed=7,flag_bp=100,delete_bp=100,append=10",
            "--expunge-bumps-modseq",
        ])
        .ok()
        .flatten()
        .expect("options");
        let plan = o.mutate.expect("a plan");
        assert_eq!(
            (plan.seed, plan.flag_bp, plan.delete_bp, plan.append),
            (7, 100, 100, 10)
        );
        assert!(o.expunge_bumps_modseq);
        assert_eq!(all_mail_name(&o).as_deref(), Some("[Gmail]/All Mail"));
        let fr = parse(&["--messages", "5", "--locale", "fr"])
            .ok()
            .flatten()
            .expect("options");
        assert_eq!(
            all_mail_name(&fr).as_deref(),
            Some("[Gmail]/Tous les messages")
        );
    }

    #[test]
    fn rejects_bad_or_orphan_mutation_flags() {
        assert!(parse(&["--mutate", "seed=1"]).is_err(), "needs --messages");
        assert!(parse(&["--expunge-bumps-modseq"]).is_err());
        for bad in [
            "",
            "seed",
            "seed=x",
            "bogus=1",
            "seed=1,seed=2",
            "flag_bp=6000,delete_bp=5000",
            "uidvalidity=0",
        ] {
            assert!(
                parse(&["--messages", "10", "--mutate", bad]).is_err(),
                "{bad:?}"
            );
        }
        assert!(parse(&["--messages", "10", "--mutate"]).is_err());
    }

    #[test]
    fn parses_the_trash_flags() {
        let on = parse(&["--messages", "10", "--trash"])
            .ok()
            .flatten()
            .expect("options");
        assert_eq!(on.trash_move, TrashMoveMode::On);
        let without = parse(&["--messages", "10", "--trash-without-move"])
            .ok()
            .flatten()
            .expect("options");
        assert_eq!(without.trash_move, TrashMoveMode::OnWithoutMove);
        let off = parse(&["--messages", "10"])
            .ok()
            .flatten()
            .expect("options");
        assert_eq!(off.trash_move, TrashMoveMode::Off);
        assert!(parse(&["--trash"]).is_err(), "needs --messages");
        assert!(
            parse(&[
                "--messages",
                "10",
                "--trash",
                "--account",
                "a@x.test",
                "--account",
                "b@x.test"
            ])
            .is_err(),
            "one account only"
        );
        assert!(parse(&["--messages", "10", "--trash", "--account", "a@x.test"]).is_ok());
    }

    #[test]
    fn rejects_inconsistent_layout_flags() {
        assert!(parse(&["--uid-next", "10"]).is_err());
        assert!(parse(&["--fast"]).is_err());
        assert!(parse(&["--messages", "10", "--uid-next", "10"]).is_err());
        assert!(parse(&["--messages", "10", "--uid-next", "5"]).is_err());
        assert!(parse(&["--messages", "x"]).is_err());
        assert!(parse(&["--messages", "-1"]).is_err());
        assert!(parse(&["--messages", "5", "--sent-percent", "101"]).is_err());
        assert!(parse(&["--messages", "5", "--max-connections"]).is_err());
    }
}
