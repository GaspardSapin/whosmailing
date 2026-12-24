//! QA of spec 11 (rename), black box: the default database is `whosmailing.db` under the new folders (decision D3).
//! The path is only computed: nothing is opened or created. The former name is read from the title of spec 11, so that
//! this file does not spell it (invariant I96).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use whosmailing_store::Store;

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
    let root = std::env::temp_dir().join(format!("wm-rename-store-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("scratch folder");
    assert_eq!(spec_title(&root), None);
    std::fs::write(root.join("CLAUDE.md"), "").expect("scratch file");
    assert!(std::panic::catch_unwind(|| spec_title(&root)).is_err());
    std::fs::remove_dir_all(&root).expect("scratch cleanup");
}

#[test]
fn the_default_database_has_the_new_file_name_and_folders() {
    let Some(title) = spec_title(&repository()) else {
        return;
    };
    let old = title
        .strip_prefix("# Spec 11 - Rename: ")
        .and_then(|rest| rest.split(' ').next())
        .expect("the title names the former product")
        .to_ascii_lowercase();
    assert_ne!(old, "whosmailing");
    let path = Store::default_path().expect("a data folder");
    assert_eq!(
        path.file_name().and_then(|n| n.to_str()),
        Some("whosmailing.db")
    );
    let text = path.to_string_lossy().to_ascii_lowercase();
    assert!(text.contains("whosmailing"), "{text}");
    assert!(!text.contains(&old), "{text}");
}
