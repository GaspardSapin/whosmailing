//! `whosmailing trash` before it touches a network or a database it can use (spec 07 section 10, decision D14):
//! usage errors, the real-account rail, a missing database, `--help`, and the refusal of the hidden `--fake-gmail`
//! flag in a build without the fake.
//!
//! No `required-features`: plain `cargo test -p whosmailing-cli` runs it (the black-box suites against the fake are the
//! `trash_cli` binary). No test passes `--real-account` or talks to a production endpoint.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn whosmailing() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.stdin(Stdio::null());
    cmd.env_remove("WHOSMAILING_GOOGLE_CLIENT_ID");
    cmd.env_remove("WHOSMAILING_GOOGLE_CLIENT_SECRET");
    cmd
}

fn run(args: &[&str]) -> Output {
    whosmailing()
        .args(args)
        .output()
        .expect("spawn whosmailing")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn missing_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("dir with space").join("missing.db");
    (dir, db)
}

const CODE: &str = "3f9a1c07d2be";

#[test]
fn every_sub_command_needs_its_database() {
    for args in [
        &["trash", "plan", "--node", "domain=a.com"][..],
        &["trash", "apply", "--batch", "1"],
        &["trash", "status"],
        &["trash", "discard", "--batch", "1"],
    ] {
        let o = run(args);
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
        assert!(stderr(&o).contains("--db"), "{args:?}: {}", stderr(&o));
    }
}

#[test]
fn a_move_against_the_production_endpoints_needs_the_real_account_flag_before_anything_else() {
    // No `--fake-gmail`, no `--real-account`: refused at once, exit 2, nothing opened or created.
    let (_dir, db) = missing_db();
    let o = whosmailing()
        .args(["trash", "apply", "--batch", "1", "--confirm", CODE, "--db"])
        .arg(&db)
        .output()
        .expect("spawn whosmailing");
    assert_eq!(code(&o), 2, "{}", stderr(&o));
    assert!(stderr(&o).contains("--real-account"), "{}", stderr(&o));
    assert!(o.stdout.is_empty());
    assert!(!db.exists());
    assert!(!db.parent().is_some_and(std::path::Path::exists));
}

#[test]
fn malformed_codes_batches_and_chunks_are_usage_errors() {
    let (_dir, db) = missing_db();
    let db = db.to_str().expect("utf-8 path");
    for bad in [
        &["--confirm", "ABC"][..],
        &["--confirm", "3F9A1C07D2BE"],
        &["--confirm", "3f9a1c07d2b"],
        &["--confirm", "3f9a1c07d2bec"],
        &["--confirm", ""],
        &["--chunk", "0"],
        &["--chunk", "501"],
    ] {
        let mut args = vec!["trash", "apply", "--batch", "1", "--db", db];
        args.extend(bad);
        let o = run(&args);
        assert_eq!(code(&o), 2, "{bad:?}: {}", stderr(&o));
    }
    for batch in ["0", "-1", "x"] {
        let o = run(&["trash", "apply", "--db", db, "--batch", batch]);
        assert_eq!(code(&o), 2, "{batch}: {}", stderr(&o));
    }
    let o = run(&["trash", "apply", "--db", db]);
    assert_eq!(code(&o), 2, "--batch is required");
}

#[test]
fn plan_refuses_demo_flags_and_out_of_range_caps() {
    let (_dir, db) = missing_db();
    let db = db.to_str().expect("utf-8 path");
    for bad in [
        &["--demo", "100"][..],
        &["--max", "0"],
        &["--max", "100001"],
        &["--node", "planet=earth"],
        &["--node", "nolabel"],
    ] {
        let mut args = vec!["trash", "plan", "--db", db];
        if !bad.contains(&"--node") {
            args.extend(["--node", "domain=a.com"]);
        }
        args.extend(bad);
        let o = run(&args);
        assert_eq!(code(&o), 2, "{bad:?}: {}", stderr(&o));
    }
}

#[test]
fn a_missing_database_is_a_store_error_and_is_never_created() {
    let (_dir, db) = missing_db();
    for args in [
        &["trash", "status"][..],
        &["trash", "apply", "--batch", "1"],
        &["trash", "discard", "--batch", "1"],
        &["trash", "plan", "--node", "domain=a.com"],
    ] {
        let o = whosmailing()
            .args(args)
            .arg("--db")
            .arg(&db)
            .output()
            .expect("spawn whosmailing");
        assert_eq!(code(&o), 3, "{args:?}: {}", stderr(&o));
        assert!(!db.exists(), "{args:?} created {}", db.display());
        assert!(
            !db.parent().is_some_and(std::path::Path::exists),
            "{args:?} created the folder of the database"
        );
    }
}

#[test]
fn the_test_flags_and_the_rail_flag_are_documented_or_hidden_as_the_spec_says() {
    let o = run(&["trash", "apply", "--help"]);
    assert_eq!(code(&o), 0);
    let help = String::from_utf8_lossy(&o.stdout).into_owned();
    for shown in [
        "--batch",
        "--confirm",
        "--real-account",
        "--no-progress",
        "--db",
    ] {
        assert!(help.contains(shown), "{shown} missing from:\n{help}");
    }
    for hidden in ["--seed", "--chunk", "--fake-gmail"] {
        assert!(!help.contains(hidden), "{hidden} leaked into:\n{help}");
    }
    let o = run(&["trash", "plan", "--help"]);
    let help = String::from_utf8_lossy(&o.stdout).into_owned();
    for shown in ["--node", "--max", "--include-starred", "--group-by"] {
        assert!(help.contains(shown), "{shown} missing from:\n{help}");
    }
    let top = String::from_utf8_lossy(&run(&["--help"]).stdout).into_owned();
    assert!(top.contains("trash"), "{top}");
}

/// A build without the feature refuses the hidden flag on every `trash` command (spec 03 section 9.1, spec 07
/// section 10): the release binary can never be pointed at a fake, so it cannot be made to move mail elsewhere.
#[cfg(not(feature = "fake-endpoints"))]
#[test]
fn a_release_style_build_refuses_the_fake_gmail_flag() {
    let (_dir, db) = missing_db();
    let dir = db.parent().map(PathBuf::from).unwrap_or_default();
    let conn = dir.join("fake.json");
    let conn = conn.to_str().expect("utf-8 path");
    let db = db.to_str().expect("utf-8 path");
    for args in [
        &["trash", "plan", "--node", "domain=a.com"][..],
        &["trash", "apply", "--batch", "1"],
        &["trash", "apply", "--batch", "1", "--confirm", CODE],
        &["trash", "status"],
        &["trash", "discard", "--batch", "1"],
    ] {
        let mut full = args.to_vec();
        full.extend(["--db", db, "--fake-gmail", conn]);
        let o = run(&full);
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
        assert!(
            stderr(&o).contains("--fake-gmail"),
            "{args:?}: {}",
            stderr(&o)
        );
        assert!(o.stdout.is_empty());
    }
    assert!(!db.is_empty() && !std::path::Path::new(db).exists());
}

#[test]
fn the_old_command_name_is_unknown_and_touches_nothing() {
    // The feature was renamed to `trash`: the former name must not survive as a command or a hidden alias.
    let (_dir, db) = missing_db();
    for args in [
        &["purgatory"][..],
        &["purgatory", "--help"],
        &["purgatory", "status"],
        &["purgatory", "plan", "--node", "domain=a.com"],
        &["purgatory", "apply", "--batch", "1"],
        &["purgatory", "discard", "--batch", "1"],
    ] {
        let o = whosmailing()
            .args(args)
            .arg("--db")
            .arg(&db)
            .output()
            .expect("spawn whosmailing");
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
        assert!(o.stdout.is_empty(), "{args:?} printed on stdout");
        // `purgatory discard` is answered by another message, see the test below.
        assert!(
            args.get(1) == Some(&"discard") || stderr(&o).contains("unrecognized subcommand"),
            "{args:?}: {}",
            stderr(&o)
        );
        assert!(!db.parent().is_some_and(std::path::Path::exists));
    }
}

/// `purgatory` + `discard` is 16 letters, which the app-password guard cannot tell from a code: it refuses without
/// echoing, and says so conditionally.
#[test]
fn the_old_discard_command_is_refused_with_a_conditional_calm_message() {
    let o = run(&["purgatory", "discard"]);
    assert_eq!(code(&o), 2);
    assert!(o.stdout.is_empty());
    let err = stderr(&o);
    for needle in [
        "could be an app password, so they are not shown",
        "If you typed one:",
        "shell history",
        "Google account",
        "create a new one",
        "If not: this is not a known command, see `whosmailing --help`",
    ] {
        assert!(err.contains(needle), "{needle:?} missing from {err}");
    }
    assert!(
        !err.contains("purgatory") && !err.contains("discard"),
        "{err}"
    );
}

#[test]
fn no_help_text_of_the_feature_uses_the_old_name() {
    for args in [
        &["--help"][..],
        &["help", "trash"],
        &["trash", "--help"],
        &["trash", "plan", "--help"],
        &["trash", "apply", "--help"],
        &["trash", "status", "--help"],
        &["trash", "discard", "--help"],
    ] {
        let o = run(args);
        assert_eq!(code(&o), 0, "{args:?}: {}", stderr(&o));
        let help = String::from_utf8_lossy(&o.stdout).to_lowercase();
        assert!(help.contains("trash"), "{args:?}: {help}");
        assert!(!help.contains("purg"), "{args:?}: {help}");
    }
}
