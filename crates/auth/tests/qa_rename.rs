//! QA of spec 11 (rename), black box: the OAuth client variables and the config folder of the former product name are
//! not used (decisions D3 and D5). No file is read or created. The former name is read from the title of spec 11, so
//! that this file does not spell it (invariant I96).

use std::cell::RefCell;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use whosmailing_auth::{ClientSource, OAuthClient};

fn old_name() -> Option<String> {
    let title = spec_title(&repository())?;
    let old = title
        .strip_prefix("# Spec 11 - Rename: ")
        .and_then(|rest| rest.split(' ').next())
        .expect("the title names the former product");
    Some(old.to_owned())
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
    let root = std::env::temp_dir().join(format!("wm-rename-auth-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("scratch folder");
    assert_eq!(spec_title(&root), None);
    std::fs::write(root.join("CLAUDE.md"), "").expect("scratch file");
    assert!(std::panic::catch_unwind(|| spec_title(&root)).is_err());
    std::fs::remove_dir_all(&root).expect("scratch cleanup");
}

#[test]
fn the_client_variables_of_the_former_name_are_ignored() {
    let Some(old) = old_name() else {
        return;
    };
    let prefix = old.to_ascii_uppercase();
    assert_ne!(prefix, "WHOSMAILING");
    let asked = RefCell::new(Vec::new());
    let env = |name: &str| {
        asked.borrow_mut().push(name.to_owned());
        name.starts_with(&prefix).then(|| "planted".to_owned())
    };
    assert!(OAuthClient::resolve(&env, None).is_err());
    assert!(
        asked.borrow().iter().all(|n| n.starts_with("WHOSMAILING_")),
        "{:?}",
        asked.borrow()
    );
    // Positive control: the new names are read.
    let new = |name: &str| {
        name.starts_with("WHOSMAILING_")
            .then(|| "planted".to_owned())
    };
    let (_, source) = OAuthClient::resolve(&new, None).expect("new variables");
    assert_eq!(source, ClientSource::Env);
}

#[test]
fn the_default_client_file_is_under_the_new_folder_only() {
    let Some(former) = old_name() else {
        return;
    };
    let path = OAuthClient::default_file().expect("a config folder");
    let parts: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    assert!(parts.iter().any(|p| p == "whosmailing"), "{path:?}");
    let old = former.to_ascii_lowercase();
    // The repository folder is not involved: this is the per-user config path.
    assert!(!parts.iter().any(|p| p.contains(&old)), "{path:?}");
}
