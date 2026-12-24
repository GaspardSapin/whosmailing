//! Read-only enforcement, layer 2 and 3 by source scan (spec 03 section 6.3 and 14): nothing in `src/` can name
//! the raw `async-imap` session or a write method outside the one file that is allowed to, and no write verb is
//! spelled in a string outside the deny table of the grammar. The scan reads the code, not the tests: a unit-test
//! module (`#[cfg(test)] mod tests`, always the last item of a file) is cut off.

use std::fs;
use std::path::{Path, PathBuf};

/// The files of `src/`, `src/fetch/` and `src/trash/` with their code (comments and the test module removed),
/// one entry per line. Files of the folders are named `fetch/<file>` and `trash/<file>`.
fn sources() -> Vec<(String, Vec<String>)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    for (dir, prefix) in [
        (root.clone(), ""),
        (root.join("fetch"), "fetch/"),
        (root.join("trash"), "trash/"),
    ] {
        for entry in fs::read_dir(&dir).expect("source directory") {
            let path: PathBuf = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let file = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap()
                .to_owned();
            if prefix.is_empty() && file == "testing.rs" {
                continue; // compiled only under `cfg(test)` (see lib.rs): the scripted peer of the unit tests
            }
            let text = fs::read_to_string(&path)
                .expect("source")
                .replace("\r\n", "\n");
            let code = match text.find("#[cfg(test)]\nmod tests") {
                Some(at) => &text[..at],
                None => &text[..],
            };
            let lines = code
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                // Atomics have a `store` of their own, unrelated to IMAP `STORE`.
                .filter(|l| !l.contains("Ordering::"))
                .map(str::to_owned)
                .collect();
            out.push((format!("{prefix}{file}"), lines));
        }
    }
    assert!(out.len() >= 15, "the scan found only {} files", out.len());
    out
}

fn offenders(
    sources: &[(String, Vec<String>)],
    allowed: &[&str],
    matches: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut found = Vec::new();
    for (file, lines) in sources {
        if allowed.contains(&file.as_str()) {
            continue;
        }
        for (n, line) in lines.iter().enumerate() {
            if matches(line) {
                found.push(format!("{file}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    found
}

/// Whether `line` names `word` as a whole identifier.
fn has_word(line: &str, word: &str) -> bool {
    let bytes = line.as_bytes();
    line.match_indices(word).any(|(at, _)| {
        let before_ok =
            at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        let end = at + word.len();
        let after_ok =
            end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        before_ok && after_ok
    })
}

#[test]
fn only_session_and_raw_name_the_async_imap_session() {
    let sources = sources();
    let bad = offenders(&sources, &["session.rs", "raw.rs"], |l| {
        has_word(l, "Session") && !l.contains("ReadOnlySession")
    });
    assert!(
        bad.is_empty(),
        "async_imap::Session named outside session.rs and raw.rs:\n{}",
        bad.join("\n")
    );
}

#[test]
fn no_write_or_raw_method_is_called_outside_raw_rs() {
    let methods = [
        ".run_command(",
        ".run_command_and_check_ok(",
        ".run_command_untagged(",
        ".select(",
        ".select_condstore(",
        ".store(",
        ".uid_store(",
        ".expunge(",
        ".uid_expunge(",
        ".copy(",
        ".uid_copy(",
        ".mv(",
        ".uid_mv(",
        ".create(",
        ".delete(",
        ".rename(",
        ".subscribe(",
        ".unsubscribe(",
        ".append(",
        ".close(",
        ".idle(",
        ".login(",
        ".login_with_capabilities(",
    ];
    let sources = sources();
    let bad = offenders(&sources, &["raw.rs"], |l| {
        methods.iter().any(|m| l.contains(m))
    });
    assert!(
        bad.is_empty(),
        "a write or raw method outside raw.rs:\n{}",
        bad.join("\n")
    );
}

#[test]
fn raw_rs_holds_exactly_one_raw_call_with_a_constant() {
    let sources = sources();
    let (_, raw) = sources.iter().find(|(f, _)| f == "raw.rs").expect("raw.rs");
    let calls: Vec<&String> = raw.iter().filter(|l| l.contains(".run_command")).collect();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].contains("run_command_and_check_ok(ENABLE_CONDSTORE)"),
        "{calls:?}"
    );
    let constants: Vec<&String> = raw
        .iter()
        .filter(|l| l.contains("const ENABLE_CONDSTORE"))
        .collect();
    assert_eq!(constants.len(), 1);
    assert!(constants[0].contains("\"ENABLE CONDSTORE\""));
}

#[test]
fn the_lint_exception_exists_in_raw_rs_only() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut allows = Vec::new();
    for sub in ["src", "tests"] {
        for entry in fs::read_dir(dir.join(sub)).expect("directory") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap()
                .to_owned();
            if name == "readonly_source_scan.rs" {
                continue; // this file spells the attribute in its own assertions
            }
            let text = fs::read_to_string(&path).expect("source");
            let count = text.matches("disallowed_methods").count();
            if count > 0 {
                allows.push((format!("{sub}/{name}"), count));
            }
        }
    }
    assert_eq!(allows, vec![("src/raw.rs".to_owned(), 1)]);
}

#[test]
fn no_write_verb_is_spelled_in_a_string_outside_the_grammar() {
    const VERBS: [&str; 19] = [
        "STORE",
        "EXPUNGE",
        "SELECT",
        "COPY",
        "MOVE",
        "APPEND",
        "CREATE",
        "DELETE",
        "RENAME",
        "SUBSCRIBE",
        "UNSUBSCRIBE",
        "LOGIN",
        "CLOSE",
        "IDLE",
        "SETMETADATA",
        "SETQUOTA",
        "SETACL",
        "COMPRESS",
        "STARTTLS",
    ];
    let sources = sources();
    // The grammar of the two write lines and the reader of their answers (`EXPUNGE` is a response word) are the
    // only other files that spell a verb; `wire.rs` words its refusals in lower case.
    // `trash/session.rs` names the capability `MOVE` it requires before arming (a capability, not a command).
    let allowed = [
        "command.rs",
        "trash/command.rs",
        "trash/response.rs",
        "trash/session.rs",
    ];
    let bad = offenders(&sources, &allowed, |line| {
        // Only the text between double quotes counts.
        line.split('"')
            .skip(1)
            .step_by(2)
            .any(|literal| VERBS.iter().any(|verb| has_word(literal, verb)))
    });
    assert!(
        bad.is_empty(),
        "a write verb in a string outside command.rs:\n{}",
        bad.join("\n")
    );
}

#[test]
fn the_grammar_has_no_variant_for_a_write_a_select_or_a_login() {
    let sources = sources();
    let (_, command) = sources
        .iter()
        .find(|(f, _)| f == "command.rs")
        .expect("command.rs");
    let enum_start = command
        .iter()
        .position(|l| l.contains("pub(crate) enum ReadOnlyCommand"))
        .expect("the enum");
    let body: Vec<&String> = command[enum_start..]
        .iter()
        .take_while(|l| l.trim() != "}")
        .collect();
    let variants: Vec<String> = body
        .iter()
        .map(|l| {
            l.trim()
                .trim_end_matches(',')
                .trim_end_matches('{')
                .trim()
                .to_owned()
        })
        .filter(|l| l.chars().next().is_some_and(char::is_uppercase))
        .collect();
    assert_eq!(
        variants,
        [
            "Capability",
            "Noop",
            "Logout",
            "AuthenticateXoauth2",
            "AuthenticatePlain",
            "EnableCondstore",
            "List",
            "Examine",
            "Status",
            "UidFetchHeaders",
            "UidFetchChanges",
            "UidSearchRange",
            "UidFetchStructure",
            "UidFetchIds"
        ]
    );
}

/// Whether `line` holds a bare `RFC822` token (any `RFC822` not followed by `.SIZE`).
fn has_bare_rfc822(line: &str) -> bool {
    line.match_indices("RFC822")
        .any(|(at, _)| !line[at + "RFC822".len()..].starts_with(".SIZE"))
}

#[test]
fn the_fetch_command_text_is_spelled_only_in_command_rs() {
    // Invariant I10: the grammar is the one producer of `UID FETCH` and of the `BODY.PEEK` item.
    let sources = sources();
    for token in ["UID FETCH", "UID SEARCH", "CHANGEDSINCE", "BODY.PEEK"] {
        let bad = offenders(&sources, &["command.rs"], |l| l.contains(token));
        assert!(
            bad.is_empty(),
            "`{token}` outside command.rs:\n{}",
            bad.join("\n")
        );
    }
    let (_, command) = sources.iter().find(|(f, _)| f == "command.rs").unwrap();
    assert!(command.iter().any(|l| l.contains("UID FETCH")));
    assert!(command.iter().any(|l| l.contains("UID SEARCH")));
    assert!(command.iter().any(|l| l.contains("CHANGEDSINCE")));
    assert!(command.iter().any(|l| l.contains("BODY.PEEK")));
}

/// Whether `line` holds `word` as a whole word, case-sensitively (`MODSEQ`, but not `HIGHESTMODSEQ`).
fn has_whole_word(line: &str, word: &str) -> bool {
    has_word(line, word)
}

#[test]
fn modseq_and_the_search_keyword_are_spelled_only_in_the_response_parsers() {
    // Spec 05 section 6.1: the response item `MODSEQ` and the response keyword `SEARCH` appear only in the three
    // parsers of `fetch/`; `command.rs` also names `SEARCH` in its table of refused verbs and in its one line.
    // (The structure reader skips a `MODSEQ` after the structure as an unknown item: it never spells it.)
    let sources = sources();
    let parsers = ["fetch/parse.rs", "fetch/changes.rs", "fetch/search.rs"];
    let bad = offenders(&sources, &parsers, |l| has_whole_word(l, "MODSEQ"));
    assert!(
        bad.is_empty(),
        "`MODSEQ` outside the parsers:\n{}",
        bad.join("\n")
    );
    let bad = offenders(
        &sources,
        &[
            "command.rs",
            "fetch/parse.rs",
            "fetch/changes.rs",
            "fetch/search.rs",
        ],
        |l| has_whole_word(l, "SEARCH"),
    );
    assert!(
        bad.is_empty(),
        "`SEARCH` outside the parsers:\n{}",
        bad.join("\n")
    );
    // The two parsers that use them really do.
    let spelled = |file: &str, word: &str| {
        sources
            .iter()
            .find(|(f, _)| f == file)
            .is_some_and(|(_, lines)| lines.iter().any(|l| has_whole_word(l, word)))
    };
    assert!(spelled("fetch/parse.rs", "MODSEQ"));
    assert!(spelled("fetch/search.rs", "MODSEQ"));
    assert!(spelled("fetch/parse.rs", "SEARCH"));
}

#[test]
fn the_sync_methods_take_a_range_and_never_a_string() {
    let sources = sources();
    let (_, module) = sources.iter().find(|(f, _)| f == "session.rs").unwrap();
    for method in [
        "pub async fn uid_fetch_changes",
        "pub async fn uid_search_range",
    ] {
        let start = module
            .iter()
            .position(|l| l.contains(method))
            .unwrap_or_else(|| panic!("{method}"));
        let signature: String = module[start..]
            .iter()
            .take_while(|l| !l.trim_start().starts_with('{'))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(signature.contains("UidRange"), "{signature}");
        assert!(
            !signature.contains("str") && !signature.contains("String"),
            "{signature}"
        );
    }
}

#[test]
fn only_the_grammar_encodes_the_sync_lines_and_no_other_enable_exists() {
    // The one `ENABLE` is the constant of raw.rs; the grammar accepts `ENABLE CONDSTORE` and nothing else, so
    // `QRESYNC` is spelled nowhere in the sources.
    let sources = sources();
    let bad = offenders(&sources, &[], |l| {
        l.contains("QRESYNC") || l.contains("VANISHED")
    });
    assert!(
        bad.is_empty(),
        "QRESYNC or VANISHED in the code:\n{}",
        bad.join("\n")
    );
}

#[test]
fn the_body_tokens_are_spelled_only_in_the_response_parser() {
    // The server echoes `BODY[HEADER.FIELDS (...)]`; no other file may name a body fetch item.
    let sources = sources();
    let allowed = ["fetch/parse.rs"];
    for (token, matches) in [
        ("BODY[", (|l: &str| l.contains("BODY[")) as fn(&str) -> bool),
        ("RFC822.TEXT", |l| l.contains("RFC822.TEXT")),
        ("RFC822.HEADER", |l| l.contains("RFC822.HEADER")),
        ("bare RFC822", has_bare_rfc822),
    ] {
        let bad = offenders(&sources, &allowed, matches);
        assert!(
            bad.is_empty(),
            "`{token}` outside fetch/parse.rs:\n{}",
            bad.join("\n")
        );
    }
    // command.rs asks for the size item, which is not a body fetch.
    let (_, command) = sources.iter().find(|(f, _)| f == "command.rs").unwrap();
    assert!(command.iter().any(|l| l.contains("RFC822.SIZE")));
    assert!(!command.iter().any(|l| has_bare_rfc822(l)));
}

#[test]
fn the_fetch_module_has_no_way_to_write_or_to_name_a_command() {
    // `fetch/` only reads: no write call, no stream writer trait, no command text, and the one public method
    // takes a range and a callback, never a string.
    let sources = sources();
    let fetch: Vec<&(String, Vec<String>)> = sources
        .iter()
        .filter(|(f, _)| f.starts_with("fetch/"))
        .collect();
    assert!(
        fetch.len() >= 7,
        "{:?}",
        fetch.iter().map(|(f, _)| f).collect::<Vec<_>>()
    );
    for (file, lines) in &fetch {
        for (n, line) in lines.iter().enumerate() {
            for forbidden in [
                ".write_all(",
                ".write(",
                ".flush(",
                "AsyncWrite",
                "write!(",
                "writeln!(",
                "ReadOnlyCommand",
                "FETCH_ITEMS",
            ] {
                assert!(
                    !line.contains(forbidden),
                    "{file}:{}: `{forbidden}` in the read-only fetch module",
                    n + 1
                );
            }
        }
    }
    let (_, module) = sources.iter().find(|(f, _)| f == "session.rs").unwrap();
    let start = module
        .iter()
        .position(|l| l.contains("pub async fn uid_fetch_headers"))
        .expect("the method");
    let signature: String = module[start..]
        .iter()
        .take_while(|l| !l.trim_start().starts_with('{'))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !signature.contains("str") && !signature.contains("String"),
        "{signature}"
    );
    assert!(signature.contains("UidRange"), "{signature}");
}

#[test]
fn the_structure_item_is_spelled_only_in_the_grammar_and_the_structure_reader() {
    // Spec 06 invariants I24 and I25: the token of the structure item appears in no other non-test file, and
    // the two that spell it really do.
    let sources = sources();
    let allowed = ["command.rs", "fetch/structure.rs"];
    for token in ["BODYSTRUCTURE", "bodystructure"] {
        let bad = offenders(&sources, &allowed, |l| {
            l.to_ascii_lowercase().contains(&token.to_ascii_lowercase())
        });
        assert!(
            bad.is_empty(),
            "`{token}` outside command.rs and fetch/structure.rs:\n{}",
            bad.join("\n")
        );
    }
    for file in allowed {
        let (_, lines) = sources.iter().find(|(f, _)| f == file).expect(file);
        assert!(
            lines.iter().any(|l| l.contains("BODYSTRUCTURE")),
            "{file} does not spell the structure item"
        );
    }
}

#[test]
fn the_structure_reader_never_names_a_body_item_or_a_command() {
    // The structure reader reads metadata: it spells no body fetch item and (like the rest of `fetch/`) no
    // command text; `BODY` is only ever a prefix of the structure item.
    let sources = sources();
    let (_, lines) = sources
        .iter()
        .find(|(f, _)| f == "fetch/structure.rs")
        .expect("structure.rs");
    for (n, line) in lines.iter().enumerate() {
        let without_item = line.replace("BODYSTRUCTURE", "");
        for forbidden in ["BODY", "RFC822", "PEEK", "UID FETCH", "UID SEARCH"] {
            assert!(
                !without_item.contains(forbidden),
                "fetch/structure.rs:{}: `{forbidden}`",
                n + 1
            );
        }
    }
}

#[test]
fn the_structure_method_takes_a_range_and_never_a_string() {
    let sources = sources();
    let (_, module) = sources.iter().find(|(f, _)| f == "session.rs").unwrap();
    let start = module
        .iter()
        .position(|l| l.contains("pub async fn uid_fetch_structure"))
        .expect("the method");
    let signature: String = module[start..]
        .iter()
        .take_while(|l| !l.trim_start().starts_with('{'))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("uid_fetch_structure", "");
    assert!(signature.contains("UidRange"), "{signature}");
    assert!(
        !signature.contains("str") && !signature.contains("String"),
        "{signature}"
    );
    // The command is built by the grammar variant, nowhere else.
    let bad = offenders(&sources, &["session.rs", "command.rs"], |l| {
        l.contains("UidFetchStructure")
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// One byte offset per whole-word occurrence of `word` in `text` (a word is bounded by non-identifier bytes).
fn word_offsets(text: &str, word: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(|&at| {
            let end = at + word.len();
            let before =
                at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
            let after =
                end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
            before && after
        })
        .collect()
}

/// The offset of the first byte at or after `at` that is not ASCII whitespace (a path split over lines is one path).
fn skip_ws(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

/// The offset just after `pat` when it starts at `at`, else `None`.
fn eat(text: &str, at: usize, pat: &str) -> Option<usize> {
    text.get(at..)
        .filter(|r| r.starts_with(pat))
        .map(|_| at + pat.len())
}

/// Whether `word` starts at `at` as a whole word.
fn word_at(text: &str, at: usize, word: &str) -> bool {
    word_offsets(&text[at..(at + word.len() + 1).min(text.len())], word).first() == Some(&0)
}

/// `Policy::TrashMove` in every spelling the compiler accepts: the bare variant name (so `Policy::{ReadOnly,
/// TrashMove}` and an alias `P::TrashMove` are caught), and `Policy::*` or `Policy::{` (a glob or a group).
fn policy_trash_move(text: &str) -> Vec<usize> {
    let mut hits = word_offsets(text, "TrashMove");
    for at in word_offsets(text, "Policy") {
        let after = skip_ws(text, at + "Policy".len());
        if let Some(next) = eat(text, after, "::") {
            let next = skip_ws(text, next);
            if eat(text, next, "*").is_some() || eat(text, next, "{").is_some() {
                hits.push(at);
            }
        }
    }
    hits
}

/// `MoveAuthorization::new`, `MoveAuthorization::{new, ..}`, `MoveAuthorization::*`, the qualified path
/// `<MoveAuthorization>::new` (also `<MoveAuthorization as Tr>::new`), a path split over lines, and an alias
/// (`MoveAuthorization as MA`).
fn move_authorization_new(text: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    for at in word_offsets(text, "MoveAuthorization") {
        let after = skip_ws(text, at + "MoveAuthorization".len());
        if let Some(next) = eat(text, after, "::") {
            let next = skip_ws(text, next);
            if word_at(text, next, "new")
                || eat(text, next, "*").is_some()
                || eat(text, next, "{").is_some()
            {
                hits.push(at);
                continue;
            }
        }
        if word_at(text, after, "as") {
            hits.push(at);
            continue;
        }
        // `<MoveAuthorization ... >::new`: the opening `<` comes before the name, the `>` before the `::`.
        let opened = text[..at].trim_end().ends_with('<');
        if opened && let Some(close) = text[at..].find('>') {
            let tail = skip_ws(text, at + close + 1);
            if let Some(next) = eat(text, tail, "::")
                && word_at(text, skip_ws(text, next), "new")
            {
                hits.push(at);
            }
        }
    }
    hits
}

/// The text of the move line: `UID MOVE` with any whitespace between the words, or `concat!` / `stringify!`
/// themselves (they can cut the word anywhere). The bare word `MOVE` is the capability name and is not matched.
fn uid_move_text(text: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    for at in word_offsets(text, "UID") {
        let next = skip_ws(text, at + "UID".len());
        if next > at + "UID".len() && word_at(text, next, "MOVE") {
            hits.push(at);
        }
    }
    for name in ["concat", "stringify"] {
        for at in word_offsets(text, name) {
            if eat(text, skip_ws(text, at + name.len()), "!").is_some() {
                hits.push(at);
            }
        }
    }
    hits
}

/// One token of the Trash move write surface: where it may be named, in this crate (`src/`, `src/fetch/`,
/// `src/trash/`; the engine's `mover.rs`, `verify.rs` and `observe.rs` are outside this crate and are judged by
/// `make check-net` check 7).
struct Rule {
    name: &'static str,
    find: fn(&str) -> Vec<usize>,
    files: &'static [&'static str],
    folders: &'static [&'static str],
}

fn whole_word(word: &'static str) -> impl Fn(&str) -> Vec<usize> {
    move |text| word_offsets(text, word)
}

fn rules() -> Vec<Rule> {
    // `fn` pointers, not closures: each word gets its own tiny function.
    fn trash_move_command(t: &str) -> Vec<usize> {
        whole_word("TrashMoveCommand")(t)
    }
    fn trash_move_scope(t: &str) -> Vec<usize> {
        whole_word("TrashMoveScope")(t)
    }
    fn uid_move_variant(t: &str) -> Vec<usize> {
        whole_word("UidMove")(t)
    }
    fn trash_move_session(t: &str) -> Vec<usize> {
        whole_word("TrashMoveSession")(t)
    }
    fn uid_fetch_ids(t: &str) -> Vec<usize> {
        whole_word("uid_fetch_ids")(t)
    }
    vec![
        Rule {
            name: "Policy::TrashMove",
            find: policy_trash_move,
            files: &["wire.rs"],
            folders: &["trash/"],
        },
        Rule {
            name: "TrashMoveCommand",
            find: trash_move_command,
            files: &["wire.rs"],
            folders: &["trash/"],
        },
        Rule {
            name: "TrashMoveScope",
            find: trash_move_scope,
            files: &["wire.rs"],
            folders: &["trash/"],
        },
        Rule {
            name: "UidMove",
            find: uid_move_variant,
            files: &["wire.rs"],
            folders: &["trash/"],
        },
        Rule {
            name: "UID MOVE",
            find: uid_move_text,
            files: &["command.rs", "trash/command.rs"],
            folders: &[],
        },
        Rule {
            name: "TrashMoveSession",
            find: trash_move_session,
            files: &["lib.rs"],
            folders: &["trash/"],
        },
        Rule {
            name: "MoveAuthorization::new",
            find: move_authorization_new,
            files: &[],
            folders: &["trash/"],
        },
        Rule {
            name: "uid_fetch_ids",
            find: uid_fetch_ids,
            files: &["session.rs"],
            folders: &[],
        },
    ]
}

/// The findings of every rule on one file (`file` as named by [`sources`], `text` its code): one per token and
/// line, `file:line: token outside ...`.
fn trash_findings(file: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for rule in rules() {
        if rule.files.contains(&file) || rule.folders.iter().any(|f| file.starts_with(f)) {
            continue;
        }
        let mut lines: Vec<usize> = (rule.find)(text)
            .into_iter()
            .map(|at| text[..at].matches('\n').count() + 1)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        found.extend(
            lines
                .into_iter()
                .map(|n| format!("{file}:{n}: `{}` outside its files", rule.name)),
        );
    }
    found
}

#[test]
fn the_trash_tokens_are_named_only_in_the_guard_and_the_trash_folder() {
    // Spec 07 invariants I33, I34 and I36, the in-crate half of `make check-net` check 7 (widened by S7-6): the
    // policy, the grammar of the two write lines, the scope, the session, the authorization constructor and the
    // ids read are named where the rules say and nowhere else, in every spelling (group, glob, alias, qualified
    // path, a path split over two lines).
    let sources = sources();
    let mut bad = Vec::new();
    for (file, lines) in &sources {
        bad.extend(trash_findings(file, &lines.join("\n")));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    let (_, grammar) = sources
        .iter()
        .find(|(f, _)| f == "trash/command.rs")
        .expect("trash/command.rs");
    assert!(grammar.iter().any(|l| l.contains("UID MOVE")));
    assert!(grammar.iter().any(|l| l.contains("SELECT")));
}

#[test]
fn the_trash_scan_sees_every_spelling_of_a_token() {
    // The scanner proves itself on fixtures (a file outside every allow-list): each of these must be found.
    let outside = "other.rs";
    for (label, code) in [
        ("plain variant", "let p = Policy::TrashMove;"),
        ("group", "use crate::wire::Policy::{ReadOnly, TrashMove};"),
        ("glob", "use crate::wire::Policy::*;"),
        ("glob after a gap", "use crate::wire::Policy\n    ::*;"),
        (
            "alias",
            "use crate::wire::Policy as P;\nlet p = P::TrashMove;",
        ),
        ("command", "fn f(c: TrashMoveCommand) {}"),
        ("scope", "static S: Option<TrashMoveScope> = None;"),
        ("variant", "match c { Kind::UidMove => {} }"),
        ("move line", "const L: &str = \"UID MOVE 1 x\";"),
        (
            "move line, two spaces",
            "const L: &str = \"UID  MOVE 1 x\";",
        ),
        ("move line, split", "const L: &str = \"UID\n    MOVE 1 x\";"),
        ("concat", "const L: &str = concat!(\"UID M\", \"OVE\");"),
        ("stringify", "const L: &str = stringify!(UID MOVE);"),
        ("session", "fn f(s: &mut TrashMoveSession) {}"),
        ("authorization", "let a = MoveAuthorization::new(1, v);"),
        ("authorization, group", "use x::MoveAuthorization::{new};"),
        ("authorization, glob", "use x::MoveAuthorization::*;"),
        (
            "authorization, qualified",
            "let a = <MoveAuthorization>::new(1, v);",
        ),
        (
            "authorization, qualified with a trait",
            "let a = <MoveAuthorization as Sized>::new(1, v);",
        ),
        (
            "authorization, alias",
            "use x::MoveAuthorization as MA;\nlet a = MA::new(1, v);",
        ),
        (
            "authorization, split",
            "let a = MoveAuthorization\n    ::new(1, v);",
        ),
        ("ids", "s.uid_fetch_ids(&set, cb);"),
    ] {
        assert!(
            !trash_findings(outside, code).is_empty(),
            "{label}: not found in {code:?}"
        );
    }
    // The lines are numbered where the match starts.
    assert!(
        trash_findings(
            outside,
            "fn f() {}\nlet a = MoveAuthorization\n    ::new(1, v);"
        )[0]
        .starts_with("other.rs:2:")
    );
}

#[test]
fn the_trash_scan_leaves_the_allowed_files_and_innocent_text_alone() {
    let outside = "other.rs";
    for (label, code) in [
        (
            "the capability name",
            "const MOVE_CAPABILITY: &str = \"MOVE\";",
        ),
        (
            "the type without a constructor",
            "fn f(a: &MoveAuthorization) -> u32 { a.uidvalidity() }",
        ),
        (
            "a longer identifier",
            "fn f(c: TrashMoveCommandKind, s: MoveAuthorizationError) {}",
        ),
        ("the read-only policy", "let p = Policy::ReadOnly;"),
        ("a method of the same stem", "s.uid_fetch_ids_count();"),
        ("UID alone", "let l = \"UID FETCH 1\";"),
    ] {
        assert!(
            trash_findings(outside, code).is_empty(),
            "{label}: wrongly found in {code:?}"
        );
    }
    // The allowed places: the guard, the folder, the grammar, the session file, the lib re-export.
    assert!(
        trash_findings(
            "wire.rs",
            "Policy::TrashMove; TrashMoveCommand; TrashMoveScope; UidMove"
        )
        .is_empty()
    );
    assert!(
        trash_findings(
            "trash/session.rs",
            "TrashMoveSession; MoveAuthorization::new(1, v); Policy::*"
        )
        .is_empty()
    );
    assert!(trash_findings("command.rs", "\"UID MOVE\"").is_empty());
    assert!(trash_findings("trash/command.rs", "concat!(\"UID MOVE\")").is_empty());
    assert!(trash_findings("lib.rs", "pub use trash::TrashMoveSession;").is_empty());
    assert!(trash_findings("session.rs", "pub async fn uid_fetch_ids() {}").is_empty());
    // But a neighbour of an allowed file is not allowed.
    assert!(!trash_findings("fetch/ids.rs", "TrashMoveSession").is_empty());
    assert!(!trash_findings("session.rs", "MoveAuthorization::new(1, v)").is_empty());
    assert!(!trash_findings("lib.rs", "Policy::TrashMove").is_empty());
}

#[test]
fn the_trash_folder_overrides_no_lint_and_calls_no_write_method() {
    // Layer 2 has no exception but `raw.rs`; the write lines go through the guarded stream (spec 07 D3, D17).
    let sources = sources();
    for (file, lines) in sources.iter().filter(|(f, _)| f.starts_with("trash/")) {
        for (n, line) in lines.iter().enumerate() {
            for forbidden in [
                "disallowed_methods",
                "async_imap",
                ".run_command",
                ".uid_mv(",
                ".mv(",
                ".select(",
            ] {
                assert!(
                    !line.contains(forbidden),
                    "{file}:{}: `{forbidden}` in the trash move folder",
                    n + 1
                );
            }
        }
    }
}

#[test]
fn the_ids_read_is_built_by_the_grammar_and_takes_a_set_never_a_string() {
    let sources = sources();
    let (_, module) = sources.iter().find(|(f, _)| f == "session.rs").unwrap();
    let start = module
        .iter()
        .position(|l| l.contains("pub async fn uid_fetch_ids"))
        .expect("the method");
    let signature: String = module[start..]
        .iter()
        .take_while(|l| !l.trim_start().starts_with('{'))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("uid_fetch_ids", "");
    assert!(signature.contains("UidSet"), "{signature}");
    assert!(
        !signature.contains("str") && !signature.contains("String"),
        "{signature}"
    );
    let bad = offenders(&sources, &["session.rs", "command.rs"], |l| {
        l.contains("UidFetchIds")
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // The item list is one constant of the grammar; the ids reader never spells a command.
    let bad = offenders(
        &sources,
        &["command.rs", "fetch/parse.rs", "fetch/ids.rs"],
        |l| l.contains("X-GM-MSGID"),
    );
    assert!(
        bad.is_empty(),
        "`X-GM-MSGID` outside the grammar and the parsers:\n{}",
        bad.join("\n")
    );
}
