//! QA of spec 11 (rename), black box on the public API of the shell: the variables of the former product name are
//! ignored (decision D5). The former name is read from the title of spec 11, so that this file does not spell it
//! (invariant I96).

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use whosmailing_app::core::{ENV_DB, ENV_DEMO_COUNT, ShellConfig};

fn old_prefix() -> Option<String> {
    let title = spec_title(&repository())?;
    let old = title
        .strip_prefix("# Spec 11 - Rename: ")
        .and_then(|rest| rest.split(' ').next())
        .expect("the title names the former product");
    assert_ne!(old, "WhosMailing");
    Some(old.to_ascii_uppercase())
}

/// The title line of spec 11 under `root`, or `None` in the public source, which leaves the specs and `CLAUDE.md` out
/// (`.gitattributes`). Where `CLAUDE.md` is (the working repository), a missing spec is a failure.
fn spec_title(root: &Path) -> Option<String> {
    if !root.join("CLAUDE.md").is_file() {
        // Written to the stream itself: the test harness captures `eprintln!` of a passing test.
        let _ = writeln!(
            std::io::stderr(),
            "skipped: the public source has no docs/specs"
        );
        return None;
    }
    let spec =
        std::fs::read_to_string(root.join("docs/specs/11-rename.md")).expect("spec 11 is there");
    Some(spec.lines().next().expect("title").to_owned())
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_spec_is_required_where_the_working_notes_are_and_skipped_elsewhere() {
    let root = std::env::temp_dir().join(format!("wm-rename-shell-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("scratch folder");
    assert_eq!(spec_title(&root), None);
    std::fs::write(root.join("CLAUDE.md"), "").expect("scratch file");
    assert!(std::panic::catch_unwind(|| spec_title(&root)).is_err());
    std::fs::remove_dir_all(&root).expect("scratch cleanup");
}

fn config(env: &[(String, &str)]) -> ShellConfig {
    ShellConfig::from_args_env([OsString::from("app")], |name| {
        env.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| OsString::from(value))
    })
}

#[test]
fn the_variables_of_the_former_name_are_ignored() {
    let Some(old) = old_prefix() else {
        return;
    };
    let planted = [
        (format!("{old}_DB"), "planted.db"),
        (format!("{old}_DEMO_COUNT"), "7"),
    ];
    assert_eq!(config(&planted), ShellConfig::default());
    // Positive control: the same values under the new names are read.
    let new = [
        (ENV_DB.to_owned(), "planted.db"),
        (ENV_DEMO_COUNT.to_owned(), "7"),
    ];
    assert_ne!(config(&new), ShellConfig::default());
}
