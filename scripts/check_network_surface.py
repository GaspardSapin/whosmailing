#!/usr/bin/env python3
"""Network-surface checks of steps 3 to 8 (specs docs/specs/03-auth-imap.md section 13,
docs/specs/04-scan.md section 15, docs/specs/07-trash.md sections 6.1 and 15 and docs/specs/08-polish-packaging.md
sections 13 and 19, `make check-net`).

The checks, standard library only:

1. The release dependency graph of `whosmailing-cli` and `whosmailing-app` (`cargo tree -e normal,build`, every
   target) contains neither the feature `fake-endpoints`, nor the crate `rcgen`, nor `whosmailing-fake-imap`:
   the fake server and its test-only switches can never reach a shipped binary (invariants I1, I5, I7).
2. The word `expose` (the only way out of `whosmailing_net::Secret`), in any form: a method call (`s.expose()`,
   `s.expose::<>()`), a path call (`Secret::expose(&s)`) or a function value (`.map(Secret::expose)`), appears only in the allow-listed files, in a `tests/` or `benches/` folder, or
   inside the body of a `#[cfg(test)] mod name { ... }` block (braces matched on the source with comments,
   strings and char literals blanked out). Any other `#[cfg(test)]` item (a function, a `use`) is not
   exempt (invariant I3).
3. No secret-looking text in any tracked or not-yet-tracked file (ignored files excluded): `GOCSPX-`, a
   real-looking `<digits>-<id>.apps.googleusercontent.com`, `ya29.` and `1//0` (the prefixes of Google
   access and refresh tokens) outside `crates/fake-imap/` and the sentinel leak tests (invariant I6).
   Markdown files may *describe* those prefixes, so there only a realistic token (prefix followed by a long
   run of token characters) counts.

4. Step 4, invariant I10 (spec 04 section 15): in `crates/imap/src`, outside `#[cfg(test)] mod` bodies and
   ignoring comments, the text `UID FETCH` and `BODY.PEEK` appear only in `command.rs` (the one producer of
   command text), and the tokens `BODY[`, `RFC822.TEXT`, `RFC822.HEADER` and a bare `RFC822` (not followed by
   `.SIZE`) appear only in `fetch/parse.rs` (the server echoes `BODY[HEADER.FIELDS (...)]`). String literals
   are scanned, comments are not. Step 5 (spec 05 section 6.1) adds `UID SEARCH` and `CHANGEDSINCE` (only
   `command.rs`), the response item `MODSEQ` and the response keyword `SEARCH` (only `fetch/parse.rs`,
   `fetch/changes.rs`, `fetch/search.rs`; `command.rs` may also spell `SEARCH` in its refused-verb table).
   Step 6 (spec 06 sections 6.1 and 16, invariants I24, I25 and I31) adds the structure item `BODYSTRUCTURE`
   (only `command.rs` and `fetch/structure.rs`) and a caller rule: the identifier `uid_fetch_structure` appears,
   in any non-test Rust source outside `tests/` and `benches/` folders and `#[cfg(test)] mod` bodies, only in
   `crates/engine/src/attachments/worker.rs` (the one caller) and `crates/imap/src/session.rs` (the definition).
5. Step 4: the release graphs of check 1 also exclude the underscore spelling `fake_endpoints` of the feature
   (the graph parser has its own self-tests).
6. Step 4, invariant I16: the capability of the window `main` (`app/src-tauri/capabilities/default.json`) lists
   exactly the expected permissions, each once, and no `core:` or plugin permission. Expected set: the nine of
   step 3 (`STEP3_PERMISSIONS`) while the file holds no `scan` permission; the twelve of step 4
   (`STEP4_PERMISSIONS`, spec 04 sections 10 and 11) as soon as it holds any permission with `scan` in its
   name. So the check passes today (nine) and becomes the full twelve-permission gate the moment the shell
   stream adds its first scan permission; a half-added set (one or two of the three) fails. Step 7 (spec 07
   section 15, A6): the fifteen of `STEP7_PERMISSIONS` (the twelve plus `allow-trash-plan`,
   `allow-trash-batches`, `allow-trash-apply`) as soon as the file holds any permission with
   `trash` in its name, so the check keeps passing with twelve until the shell stream adds the first one and a
   half-added set fails. Step 9 (spec 09 D7, D8, D19, I72) ends that staging: the file must hold exactly the
   seventeen of `STEP9_PERMISSIONS` (the fifteen plus `allow-account-login-app-password` and
   `allow-account-open-app-password-page`); fifteen, sixteen or eighteen fail.
7. Step 7, invariants I33, I34 and I36 (spec 07 sections 6.1 "Source scans" and 15), in non-test Rust sources
   (not in `tests/` or `benches/`, not in `#[cfg(test)] mod` bodies, comments ignored, string literals scanned):
   in `crates/imap/src`, `Policy::TrashMove`, `TrashMoveCommand`, `TrashMoveScope` and `UidMove` only in `wire.rs` and
   `trash/`, and the text `UID MOVE` only in `trash/command.rs` and `command.rs` (its refusal table);
   the bare variant name `TrashMove` counts as `Policy::TrashMove` (so `Policy::{ReadOnly, TrashMove}`, `use
   Policy::*` and an alias are caught), `concat!` and `stringify!` count as `UID MOVE` (they can cut the word),
   and `MoveAuthorization::new` also covers `<MoveAuthorization>::new`, `MoveAuthorization as X` and a path split
   over two lines;
   anywhere in the project, `TrashMoveSession` only in `crates/imap/src/trash/`, `crates/imap/src/lib.rs`
   (the re-export) and `crates/engine/src/trash/mover.rs`, `MoveAuthorization::new` only in
   `crates/imap/src/trash/` and `mover.rs`, and `uid_fetch_ids` only in `crates/imap/src/session.rs` (the
   definition) and `crates/engine/src/trash/{verify,observe}.rs`; and in `crates/imap/src`, no
   `allow(clippy::disallowed_methods)` (or `expect(...)`) outside `raw.rs` (layer 2 has no exception for the
   Trash move). Every token has its own self-test.

8. Step 7 amendment, invariant I44 (spec 07 sections 8.5, 11.5, 14 and 15): who may be a `MoveConfirmer`, in non-test
   Rust sources (not in `tests/` or `benches/`, not in `#[cfg(test)] mod` bodies, comments blanked). (a) An `impl`
   whose trait path ends in `MoveConfirmer` (any generics, any path, split over lines, `impl<T> MoveConfirmer for
   T`) and the alias `MoveConfirmer as X` appear only in `app/src-tauri/src/confirm.rs`,
   `crates/engine/src/trash/confirm.rs`; `CliConfirm` is named only in `crates/engine/src/trash/{confirm,mod}.rs`,
   `crates/engine/src/lib.rs` and `crates/cli/src/cmd/trash.rs`; `ScriptedConfirmer` is named only under
   `crates/engine/src/trash/` and `crates/engine/src/lib.rs`, and each item that defines, implements or
   re-exports it carries `feature = "fake-endpoints"` in its attributes. (b) `rfd` is named only in
   `app/src-tauri/src/confirm.rs`, `app/src-tauri/examples/` (Rust) and in the root `Cargo.toml` and
   `app/src-tauri/Cargo.toml` (any `Cargo.toml`: a rename with `package = "rfd"` is caught). (c) The release graph
   of `whosmailing-cli` has no `rfd`. (d) No `.plugin(` call in `app/src-tauri/src/` and no `tauri_plugin_` name
   there (the native window is a plain Rust call, nothing new is callable from the page).

9. Step 8, invariant I47 (spec 08 sections 1 D4, 13 and 19): the packaged product has the network surface of the
   source. (a) The release graphs of check 1 contain no updater or telemetry crate: an explicit deny list
   (`DENIED_CRATE_FAMILIES`: `tauri-plugin-updater`, `self-update`, `sentry`, `posthog`, `segment`, `mixpanel`,
   `opentelemetry`, ...), each a family matched as the exact name or `name-...`, underscores read as hyphens, each
   with its own self-test. (b) `app/src-tauri/tauri.conf.json` has no `plugins.updater` and no
   `bundle.createUpdaterArtifacts` other than `false`, and no `bundle.resources` or `bundle.externalBin` (the
   resources rule is also the update of check 6, I52). (c) When `dist/` exists (git-ignored, written by `make dist`),
   no file in it, and no member of a `.zip`, `.tar.gz` or `.tgz` in it, holds a realistic Google client secret, client
   id, access token or refresh token (the Markdown patterns of check 3: a prefix followed by a long run of token
   characters; a compressed installer payload cannot be read and is not covered). The members of
   `whosmailing-<ver>-source.tar.gz` (a `git archive` of the tree) are judged under their tree path, prefix stripped,
   with the allowances of check 3 (the scanner itself, the fake and the sentinel test for token prefixes); any other
   member still fails, and every other artifact keeps the strict rule. (d) The string literals of
   `crates/net/src/endpoints.rs` outside its test module that look like a host or a URL are exactly the four
   destinations of rule 2 (`imap.gmail.com`, the three Google OAuth URLs) and the Gmail scope. Findings never
   print the matched text.

   Step 8 adds two parts (spec 08 sections 13, 21.3 and 21.6, invariants I55 and I56). (e) Every
   `.github/workflows/*.yml` is read as text (no YAML parser; comments are ignored): the top-level `permissions:` is
   exactly `contents: read` and no job has its own; no `secrets.` and no `secrets` context inside any `${{ }}` (`secrets['X']`, `toJSON(secrets)`), no `contents: write` or any other `: write`,
   `pull_request`, `pull_request_target`, `workflow_run`, `schedule:`, `self-hosted`, `WHOSMAILING_GOOGLE_CLIENT_*` or
   `WHOSMAILING_REPOSITORY_URL`; no `curl` or `wget` piped to a shell; every job has `timeout-minutes`; every `uses:` is
   `actions/<name>@<40 hex>` (a trailing comment is allowed; a local `./` action is not); `retention-days` is a number
   of at most 3 and every `actions/upload-artifact` step sets it. (f) No tracked or untracked-not-ignored file holds the
   URL of the `origin` remote or the account handle in it; both are read at run time with `git remote get-url origin`,
   so this script holds neither; when `origin` is missing the part prints that it was skipped.

11. Step 10, spec 10 I80, I81, I88 and I91. (a) `msix.manifest_problems` finds nothing in the manifest template nor in
   the app and probe manifests written from it. (b) The scripts of the step (`SCRIPT_FILES_11`) import only the modules of
   an allow-list (`ALLOWED_IMPORTS`; `RESTRICTED_IMPORTS` are for named scripts only), so no networking module
   (`socket`, `urllib.request`, `http.client`, `webbrowser`, ...) can be imported; aliases are resolved; they use neither
   `os.system`, `os.popen`, `os.startfile`, the `os.exec` and `os.spawn` families, `eval`, `exec` nor a dynamic import,
   and hold no publishing or downloading command (`git push`, `gh`, `curl`, `wget`, `npm publish`, `cargo publish`,
   `signtool`, `Invoke-WebRequest`, ...) in a string or an argument list (docstrings and comments excepted). `msix.py`
   calls `subprocess` only in the two functions that run the SDK tools and cargo. (c) No file under `site/`
   holds a URL, an e-mail address, a GUID, `<script` or `<form` (the link lists are constants of `build_site.py` and
   `check_site.py`, outside `site/`); under `scripts/msix/` the same holds for addresses and GUIDs, the XML namespaces and
   documentation pages of Microsoft excepted. (d) The value of a publication-time variable set in the environment
   (`WHOSMAILING_MSIX_*`, `WHOSMAILING_SITE_*`, the contact, Store, download and repository ones) is in no tracked or
   untracked-not-ignored file. Check 9 (c) also reads the members of a `.msix`. A missing script or an empty `site/`
   is a finding, never a silent pass. Findings never print the matched text.

10. Step 9, invariants I60 and I61 (spec 09 sections 1 and 12): in non-test Rust sources (not in `tests/` or `benches/`,
    not in `#[cfg(test)] mod` bodies, comments blanked, not in `crates/fake-imap/`), the variant `AuthenticatePlain`
    and the string literal `"PLAIN"` appear only in `crates/imap/src/{command,wire,plain,connect}.rs` and
    `crates/imap/src/trash/command.rs`, and a string literal that starts with `LOGIN` only in
    `crates/imap/src/{command,wire}.rs` (their refusal tables): the password mechanism cannot spread, and `LOGIN` is
    never built anywhere. Each token has its own self-test; step 9 also adds `crates/auth/src/app_password.rs` and
    `crates/imap/src/plain.rs` to the `expose` allow-list and the app-passwords URL to rule 2 of check 9 (d).

11. (Number not used.)

12. Spec 11, invariant I96: the product's former name (the word `mailscan`, any case) appears in no tracked or
    untracked-not-ignored code, script, manifest or locale file, neither in its text nor in its path. Markdown and the
    history folders `docs/specs/` and `docs/bench/` are not judged (spec 11 D7). The closed list of exceptions: the
    persisted digest tag `mailscan-purgatory-v2` (D4) in its two files, the compat test of the 0.10.0 fixture, and this
    script. The check fails when it judged no file.

`--self-test` runs the unit tests of the checker itself (`make check-net` runs them before the checks).

Exit codes: 0 all good, 1 a check failed (findings are printed as `path:line: message`, never with the
matched text), 2 the tooling is unavailable (cargo or git failed). Run from anywhere: the repository root is
the parent of this script's folder.
"""

from __future__ import annotations

import ast
import bisect
import io
import os
import re
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parent.parent
SELF = "scripts/check_network_surface.py"

# --- check 1 -----------------------------------------------------------------------------------------------
GRAPH_ROOTS = ("whosmailing-cli", "whosmailing-app")
FORBIDDEN_CRATES = frozenset({"rcgen", "whosmailing-fake-imap"})
FORBIDDEN_FEATURE = "fake-endpoints"

# --- check 2 -----------------------------------------------------------------------------------------------
# The bare word, on source whose comments and strings are blanked: any use of the name is flagged, whatever the
# form (`s.expose()`, `s.expose::<>()`, `Secret::expose(&s)`, `.map(Secret::expose)`, `let g = Secret::expose;`).
# The `\b` on both sides keeps `exposed`, `unexpose` and `expose_secret` out.
EXPOSE_CALL = re.compile(r"\bexpose\b")
EXPOSE_ALLOWED_FILES = frozenset(
    {
        "crates/auth/src/client.rs",
        "crates/auth/src/flow.rs",
        "crates/auth/src/tokens.rs",
        "crates/auth/src/keyring_store.rs",
        "crates/auth/src/store.rs",
        "crates/auth/src/testing.rs",
        # `AppPassword::from_secret` re-validates a value read back from the keyring (spec 09 I64): a crafted entry must
        # never reach the SASL line, so the text is read once to apply the same parser as a typed value.
        "crates/auth/src/app_password.rs",
        "crates/imap/src/plain.rs",
        "crates/imap/src/xoauth2.rs",
        "crates/net/src/secret.rs",
    }
)
TEST_FOLDERS = frozenset({"tests", "benches"})
# `#[cfg(test)]`, more attributes, a visibility, then `mod name {`: the braced body is test code.
CFG_TEST_MOD = re.compile(
    r"#\[cfg\(test\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_]\w*\s*\{"
)
RAW_STRING_START = re.compile(r'b?r(#*)"')

# --- check 3 -----------------------------------------------------------------------------------------------
# (name, pattern for source files, pattern for Markdown files). A Markdown file may name a prefix.
SECRET_PATTERNS = (
    ("OAuth client secret (GOCSPX- prefix)", re.compile(r"GOCSPX-"), re.compile(r"GOCSPX-[A-Za-z0-9_-]{10,}")),
    (
        "real-looking Google client id",
        re.compile(r"\b[0-9]{6,}-[a-z0-9]{8,}\.apps\.googleusercontent\.com\b"),
        re.compile(r"\b[0-9]{6,}-[a-z0-9]{8,}\.apps\.googleusercontent\.com\b"),
    ),
    ("Google access token (ya29. prefix)", re.compile(r"ya29\."), re.compile(r"ya29\.[A-Za-z0-9_-]{20,}")),
    (
        "Google refresh token (1//0 prefix)",
        re.compile(r"(?<![A-Za-z0-9])1//0"),
        re.compile(r"(?<![A-Za-z0-9])1//0[A-Za-z0-9_-]{20,}"),
    ),
)
# Token prefixes are allowed where the fake issues them and where sentinels prove they never leak.
TOKEN_PREFIX_ALLOWED_DIRS = ("crates/fake-imap/",)
TOKEN_PREFIX_ALLOWED_NAMES = frozenset({"auth_leaks.rs"})
TOKEN_PREFIX_CHECKS = frozenset({"Google access token (ya29. prefix)", "Google refresh token (1//0 prefix)"})
BINARY_SNIFF_BYTES = 8192


def run(args: list[str]) -> subprocess.CompletedProcess[str]:
    """Runs a command in the repository root; exits with code 2 when it cannot run or fails."""
    try:
        done = subprocess.run(
            args, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace", check=False
        )
    except OSError as e:
        print(f"check-net: cannot run {args[0]}: {e}", file=sys.stderr)
        sys.exit(2)
    if done.returncode != 0:
        print(f"check-net: `{' '.join(args)}` failed (exit {done.returncode})", file=sys.stderr)
        print(done.stderr.strip(), file=sys.stderr)
        sys.exit(2)
    return done


def graph_findings(out: str) -> tuple[list[str], set[str]]:
    """Parses `cargo tree -f "{p}|{f}"` output: (problems, root crates seen).

    Pure function, self-tested. Flags the crates `rcgen` and `whosmailing-fake-imap`, and the feature
    `fake-endpoints` (also spelled `fake_endpoints`) on any package.
    """
    problems: list[str] = []
    seen_roots: set[str] = set()
    for raw in out.splitlines():
        line = raw.strip()
        if not line or line.startswith("["):  # blank, or a heading such as [build-dependencies]
            continue
        package, _, features = line.rpartition("|")
        features = features.removesuffix("(*)").strip()
        name = package.split(" ", 1)[0]
        if name in GRAPH_ROOTS:
            seen_roots.add(name)
        if name in FORBIDDEN_CRATES:
            problems.append(f"release graph: crate `{name}` is reachable from the CLI or the shell")
        if name and (family := denied_crate(name)) is not None:
            problems.append(f"release graph: crate `{name}` ({family}: an updater or telemetry crate) is reachable")
        for feature in features.split(","):
            if feature.strip().replace("_", "-") == FORBIDDEN_FEATURE:
                problems.append(f"release graph: feature `{FORBIDDEN_FEATURE}` is enabled on `{name}`")
    return sorted(set(problems)), seen_roots


def check_release_graph() -> list[str]:
    """Checks 1 and 5: no fake-endpoints, rcgen or whosmailing-fake-imap behind the CLI or the shell."""
    args = ["cargo", "tree", "--target", "all", "--prefix", "none", "-e", "normal,build", "-f", "{p}|{f}"]
    for root in GRAPH_ROOTS:
        args += ["-p", root]
    problems, seen_roots = graph_findings(run(args).stdout)
    missing = [r for r in GRAPH_ROOTS if r not in seen_roots]
    if missing:  # a parsing problem must not turn into a silent pass
        print(f"check-net: cargo tree did not list {', '.join(missing)}: output not understood", file=sys.stderr)
        sys.exit(2)
    return problems


def list_files() -> list[str]:
    """Tracked files plus untracked files that are not ignored, as repository-relative POSIX paths."""
    out = run(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"]).stdout
    return sorted({p for p in out.split("\0") if p})


def read_text(rel: str) -> str | None:
    """The file as text, or None when it is missing (deleted, not yet removed from the index) or binary."""
    path = ROOT / rel
    try:
        data = path.read_bytes()
    except OSError:
        return None
    if b"\0" in data[:BINARY_SNIFF_BYTES]:
        return None
    return data.decode("utf-8", errors="replace")


def is_test_path(rel: str) -> bool:
    """A file inside a `tests/` or `benches/` folder."""
    return any(part in TEST_FOLDERS for part in PurePosixPath(rel).parts[:-1])


def blank_rust(text: str, blank_strings: bool = True) -> str:
    """The Rust source with comments, string literals and char literals replaced by spaces.

    Newlines are kept, so offsets and line numbers stay those of the original, and braces or `expose` inside
    a comment or a string neither count nor match. Handles nested block comments, escapes, raw strings
    (`r#"..."#`, `br"..."`) and tells a char literal (`'{'`, `'\\n'`) from a lifetime (`'a`). With
    `blank_strings=False` the string literals are kept (comments and char literals are still blanked), to look
    for text that a program writes to a socket.
    """
    out = list(text)
    n = len(text)

    def blank(start: int, end: int) -> None:
        for k in range(start, min(end, n)):
            if out[k] != "\n":
                out[k] = " "

    i = 0
    while i < n:
        c = text[i]
        two = text[i : i + 2]
        raw = None
        if c in "rb" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            raw = RAW_STRING_START.match(text, i)
        if two == "//":
            end = text.find("\n", i)
            end = n if end < 0 else end
            blank(i, end)
            i = end
        elif two == "/*":
            depth, j = 1, i + 2
            while j < n and depth:
                if text[j : j + 2] == "/*":
                    depth, j = depth + 1, j + 2
                elif text[j : j + 2] == "*/":
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            blank(i, j)
            i = j
        elif raw:
            closing = '"' + raw.group(1)
            end = text.find(closing, raw.end())
            end = n if end < 0 else end + len(closing)
            if blank_strings:
                blank(i, end)
            i = end
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            if blank_strings:
                blank(i, j + 1)
            i = j + 1
        elif c == "'":
            if text[i + 1 : i + 2] == "\\":  # an escaped char: '\n', '\'', '\u{1F600}'
                j = text.find("'", i + 3)
                j = n if j < 0 else j + 1
                blank(i, j)
                i = j
            elif text[i + 2 : i + 3] == "'":  # a one-char literal: 'x', '{'
                blank(i, i + 3)
                i += 3
            else:  # a lifetime
                i += 1
        else:
            i += 1
    return "".join(out)


def test_module_lines(code: str, opener: re.Pattern[str] = CFG_TEST_MOD) -> set[int]:
    """1-based lines inside the body of every `#[cfg(test)] mod name { ... }`; `code` comes from `blank_rust`.

    `opener` can be another pattern that ends at the `{` of a module (check 8 uses it for the fake-endpoints gate).
    """
    lines: set[int] = set()
    for m in opener.finditer(code):
        depth, j = 1, m.end()
        while j < len(code) and depth:
            depth += {"{": 1, "}": -1}.get(code[j], 0)
            j += 1
        lines.update(range(code.count("\n", 0, m.end()) + 1, code.count("\n", 0, j) + 1))
    return lines


def expose_findings(rel: str, text: str) -> list[str]:
    """The uses of `expose` in one Rust source that lie outside its `#[cfg(test)]` modules, as findings."""
    code = blank_rust(text)
    exempt = test_module_lines(code)
    return [
        f"{rel}:{number}: `expose` outside the allow-listed files"
        for number, line in enumerate(code.split("\n"), start=1)
        if number not in exempt and EXPOSE_CALL.search(line)
    ]


def check_expose(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 2: `expose` only from the allow-list, from tests, or inside a `#[cfg(test)]` module."""
    problems: list[str] = []
    for rel in files:
        if not rel.endswith(".rs") or rel in EXPOSE_ALLOWED_FILES or is_test_path(rel):
            continue
        text = texts.get(rel)
        if text is not None:
            problems += expose_findings(rel, text)
    return problems


def token_prefix_allowed(rel: str) -> bool:
    """Where `ya29.` and `1//0` may appear: the fake server and the sentinel leak tests."""
    return rel.startswith(TOKEN_PREFIX_ALLOWED_DIRS) or PurePosixPath(rel).name in TOKEN_PREFIX_ALLOWED_NAMES


def check_secret_patterns(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 3: no secret-looking text in any file."""
    problems: list[str] = []
    for rel in files:
        if rel == SELF:
            continue  # this file spells the patterns
        text = texts.get(rel)
        if text is None:
            continue
        markdown = rel.endswith(".md")
        for name, source_pattern, markdown_pattern in SECRET_PATTERNS:
            if name in TOKEN_PREFIX_CHECKS and token_prefix_allowed(rel):
                continue
            pattern = markdown_pattern if markdown else source_pattern
            for number, line in enumerate(text.splitlines(), start=1):
                if pattern.search(line):
                    problems.append(f"{rel}:{number}: {name}")
    return problems


# --- check 4 (spec 04 invariant I10) ----------------------------------------------------------------------
IMAP_SRC = "crates/imap/src/"
COMMAND_FILE = "crates/imap/src/command.rs"
FETCH_PARSE_FILE = "crates/imap/src/fetch/parse.rs"
FETCH_CHANGES_FILE = "crates/imap/src/fetch/changes.rs"
FETCH_SEARCH_FILE = "crates/imap/src/fetch/search.rs"
FETCH_STRUCTURE_FILE = "crates/imap/src/fetch/structure.rs"
# (name, pattern, the files allowed to hold it). `RFC822` followed by `.SIZE` is the size item, which the
# scan asks for; any other `RFC822` (`RFC822`, `RFC822.TEXT`, `RFC822.HEADER`) is a body fetch.
# Step 5 (spec 05 section 6.1): `UID SEARCH` and `CHANGEDSINCE` only in `command.rs`; `MODSEQ` (the response
# item) and the response keyword `SEARCH` only in the three response parsers. `command.rs` also holds the word
# `SEARCH` in its table of refused verbs, so it is allowed there too. `HIGHESTMODSEQ` and `MAX_HIGHEST_MODSEQ`
# are other words (no match).
# Step 6 (spec 06 section 6.1): the structure item `BODYSTRUCTURE` only in `command.rs` (the one producer of the
# command text) and `fetch/structure.rs` (the reader of the answer).
FETCH_TOKENS = (
    ("UID FETCH", re.compile(r"UID\s+FETCH"), (COMMAND_FILE,)),
    ("UID SEARCH", re.compile(r"UID\s+SEARCH"), (COMMAND_FILE,)),
    ("CHANGEDSINCE", re.compile(r"CHANGEDSINCE"), (COMMAND_FILE,)),
    ("BODY.PEEK", re.compile(r"BODY\.PEEK"), (COMMAND_FILE,)),
    (
        "BODYSTRUCTURE",
        re.compile(r"(?<![A-Za-z0-9_])BODYSTRUCTURE(?![A-Za-z0-9_])"),
        (COMMAND_FILE, FETCH_STRUCTURE_FILE),
    ),
    ("MODSEQ", re.compile(r"(?<![A-Za-z0-9_])MODSEQ(?![A-Za-z0-9_])"), (FETCH_PARSE_FILE, FETCH_CHANGES_FILE, FETCH_SEARCH_FILE)),
    (
        "SEARCH",
        re.compile(r"(?<![A-Za-z0-9_])SEARCH(?![A-Za-z0-9_])"),
        (COMMAND_FILE, FETCH_PARSE_FILE, FETCH_CHANGES_FILE, FETCH_SEARCH_FILE),
    ),
    ("BODY[", re.compile(r"BODY\["), (FETCH_PARSE_FILE,)),
    ("RFC822.TEXT", re.compile(r"RFC822\.TEXT"), (FETCH_PARSE_FILE,)),
    ("RFC822.HEADER", re.compile(r"RFC822\.HEADER"), (FETCH_PARSE_FILE,)),
    ("bare RFC822", re.compile(r"RFC822(?!\.SIZE)"), (FETCH_PARSE_FILE,)),
)


def fetch_token_findings(rel: str, text: str) -> list[str]:
    """Check 4 on one source file of `crates/imap/src`: the command tokens outside the files allowed to hold them.

    Comments are blanked, string literals are kept, `#[cfg(test)] mod` bodies are exempt. One finding per
    line and token; the finding names the token, never the line.
    """
    code = blank_rust(text, blank_strings=False)
    exempt = test_module_lines(blank_rust(text))
    problems: list[str] = []
    for number, line in enumerate(code.split("\n"), start=1):
        if number in exempt:
            continue
        for name, pattern, allowed in FETCH_TOKENS:
            if rel not in allowed and pattern.search(line):
                where = " or ".join(f"`{a.removeprefix(IMAP_SRC)}`" for a in allowed)
                problems.append(f"{rel}:{number}: `{name}` outside {where}")
    return problems


def check_fetch_tokens(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 4: the FETCH, SEARCH, MODSEQ and BODYSTRUCTURE tokens appear only in the files allowed to hold them."""
    problems: list[str] = []
    for rel in files:
        if rel.startswith(IMAP_SRC) and rel.endswith(".rs") and (text := texts.get(rel)) is not None:
            problems += fetch_token_findings(rel, text)
    return problems


# --- check 4, caller rule (spec 06 invariant I31) --------------------------------------------------------------
STRUCTURE_CALL = re.compile(r"\buid_fetch_structure\b")
STRUCTURE_DEFINITION_FILE = "crates/imap/src/session.rs"
STRUCTURE_CALLER_FILE = "crates/engine/src/attachments/worker.rs"
STRUCTURE_ALLOWED = (STRUCTURE_DEFINITION_FILE, STRUCTURE_CALLER_FILE)


def structure_caller_findings(rel: str, text: str) -> list[str]:
    """The uses of `uid_fetch_structure` in one Rust source outside the two files allowed to name it.

    Comments and string literals are blanked, `#[cfg(test)] mod` bodies are exempt. One finding per line; the
    finding names the rule, never the line.
    """
    if rel in STRUCTURE_ALLOWED:
        return []
    code = blank_rust(text)
    exempt = test_module_lines(code)
    return [
        f"{rel}:{number}: `uid_fetch_structure` outside `{STRUCTURE_CALLER_FILE}`"
        for number, line in enumerate(code.split("\n"), start=1)
        if number not in exempt and STRUCTURE_CALL.search(line)
    ]


def check_structure_callers(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 4, I31: only a run of kind `attachments` (its worker) sends the structure command."""
    problems: list[str] = []
    for rel in files:
        if rel.endswith(".rs") and not is_test_path(rel) and (text := texts.get(rel)) is not None:
            problems += structure_caller_findings(rel, text)
    return problems


# --- check 7 (spec 07 invariants I33, I34 and I36) ------------------------------------------------------------
TRASH_MOVE_DIR = "crates/imap/src/trash/"
IMAP_WIRE_FILE = "crates/imap/src/wire.rs"
IMAP_LIB_FILE = "crates/imap/src/lib.rs"
IMAP_RAW_FILE = "crates/imap/src/raw.rs"
IMAP_SESSION_FILE = "crates/imap/src/session.rs"
TRASH_MOVE_COMMAND_FILE = "crates/imap/src/trash/command.rs"
ENGINE_MOVER_FILE = "crates/engine/src/trash/mover.rs"
ENGINE_VERIFY_FILE = "crates/engine/src/trash/verify.rs"
ENGINE_OBSERVE_FILE = "crates/engine/src/trash/observe.rs"
# (name, pattern, scope prefix, allowed exact files, allowed folder prefixes). A file is judged only when it starts
# with the scope prefix; it is allowed when it is one of the exact files or lies under one of the prefixes.
WRITE_TOKENS = (
    # The bare variant name, so that `Policy::{ReadOnly, TrashMove}`, `use Policy::*` and an alias (`use .. as P;
    # P::TrashMove`) are caught as well as the plain spelling.
    ("Policy::TrashMove", re.compile(r"\bTrashMove\b|\bPolicy\s*::\s*[*{]"), IMAP_SRC, (IMAP_WIRE_FILE,), (TRASH_MOVE_DIR,)),
    ("TrashMoveCommand", re.compile(r"\bTrashMoveCommand\b"), IMAP_SRC, (IMAP_WIRE_FILE,), (TRASH_MOVE_DIR,)),
    ("TrashMoveScope", re.compile(r"\bTrashMoveScope\b"), IMAP_SRC, (IMAP_WIRE_FILE,), (TRASH_MOVE_DIR,)),
    ("UidMove", re.compile(r"\bUidMove\b"), IMAP_SRC, (IMAP_WIRE_FILE,), (TRASH_MOVE_DIR,)),
    # `concat!` and `stringify!` themselves, which can cut the word anywhere (`concat!("UID M", "OVE")`). The bare
    # word `MOVE` is not matched: it is also the capability name (`"MOVE"` in `trash/session.rs`, the
    # CAPABILITY lines of `testing.rs`), and no allow-list is widened for it.
    ("UID MOVE", re.compile(r"UID\s+MOVE|\b(?:concat|stringify)\s*!"), IMAP_SRC, (COMMAND_FILE, TRASH_MOVE_COMMAND_FILE), ()),
    ("TrashMoveSession", re.compile(r"\bTrashMoveSession\b"), "", (IMAP_LIB_FILE, ENGINE_MOVER_FILE), (TRASH_MOVE_DIR,)),
    # `MoveAuthorization::new`, `use ..::MoveAuthorization::{new}` / `::*`, the qualified path
    # `<MoveAuthorization>::new` (also `<MoveAuthorization as Tr>::new`) and an alias (`MoveAuthorization as MA`).
    (
        "MoveAuthorization::new",
        re.compile(
            r"\bMoveAuthorization\s*::\s*(?:new\b|[*{])|<\s*MoveAuthorization\b[^>]*>\s*::\s*new\b|\bMoveAuthorization\s+as\b"
        ),
        "",
        (ENGINE_MOVER_FILE,),
        (TRASH_MOVE_DIR,),
    ),
    ("uid_fetch_ids", re.compile(r"\buid_fetch_ids\b"), "", (IMAP_SESSION_FILE, ENGINE_VERIFY_FILE, ENGINE_OBSERVE_FILE), ()),
)
# Layer 2 has no exception but `raw.rs`: the lint override of the disallowed methods, as `allow` or `expect`.
LINT_OVERRIDE = re.compile(r"\b(?:allow|expect)\s*\(\s*clippy\s*::\s*disallowed_methods\b")


def write_token_findings(rel: str, text: str) -> list[str]:
    """Check 7 on one non-test Rust source: the write tokens outside the files and folders allowed to hold them.

    Comments are blanked, string literals are kept, `#[cfg(test)] mod` bodies are exempt. One finding per line and
    token; the finding names the token, never the line.
    """
    code = blank_rust(text, blank_strings=False)
    exempt = test_module_lines(blank_rust(text))
    # Each pattern runs on the whole text, so a path split over two lines (`MoveAuthorization\n::new`) is seen; the
    # finding is on the line where the match starts.
    starts = [m.start() for m in re.finditer(r"\n", code)]
    problems: list[str] = []
    seen: set[tuple[int, str]] = set()
    for name, pattern, scope, files, folders in WRITE_TOKENS:
        if not rel.startswith(scope) or rel in files or rel.startswith(folders):
            continue
        where = " or ".join(f"`{a}`" for a in (*files, *folders))
        for match in pattern.finditer(code):
            number = bisect.bisect_left(starts, match.start()) + 1
            if number not in exempt and (number, name) not in seen:
                seen.add((number, name))
                problems.append(f"{rel}:{number}: `{name}` outside {where}")
    if rel.startswith(IMAP_SRC) and rel != IMAP_RAW_FILE:
        for number, line in enumerate(code.split("\n"), start=1):
            if number not in exempt and LINT_OVERRIDE.search(line):
                problems.append(f"{rel}:{number}: lint override of `clippy::disallowed_methods` outside `{IMAP_RAW_FILE}`")
    problems.sort(key=lambda f: int(f.split(":")[1]))
    return problems


def check_write_tokens(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 7: the Trash move write tokens appear only where spec 07 section 6.1 allows them."""
    problems: list[str] = []
    for rel in files:
        if rel.endswith(".rs") and not is_test_path(rel) and (text := texts.get(rel)) is not None:
            problems += write_token_findings(rel, text)
    return problems


# --- check 8 (spec 07 invariant I44, D20) ----------------------------------------------------------------------
SHELL_SRC = "app/src-tauri/src/"
SHELL_CONFIRM_FILE = "app/src-tauri/src/confirm.rs"
ENGINE_CONFIRM_FILE = "crates/engine/src/trash/confirm.rs"
ENGINE_TRASH_MOVE_DIR = "crates/engine/src/trash/"
ENGINE_MOD_FILE = "crates/engine/src/trash/mod.rs"
ENGINE_LIB_FILE = "crates/engine/src/lib.rs"
CLI_TRASH_FILE = "crates/cli/src/cmd/trash.rs"
SHELL_EXAMPLES_DIR = "app/src-tauri/examples/"
CARGO_TOML_RFD_ALLOWED = frozenset({"Cargo.toml", "app/src-tauri/Cargo.toml"})
# An implementation header: `impl`, anything but a brace or a semicolon, the trait name, then `for` (`impl<T: Fn()>
# MoveConfirmer for T`, `impl whosmailing_engine::MoveConfirmer for X`, a header split over lines).
CONFIRMER_IMPL = re.compile(r"\bimpl\b[^{};]*?\bMoveConfirmer\b[^{};]*?\bfor\b")
CONFIRMER_ALIAS = re.compile(r"\bMoveConfirmer\s+as\b")
CONFIRMER_IMPL_FILES = (SHELL_CONFIRM_FILE, ENGINE_CONFIRM_FILE)
CLI_CONFIRM = re.compile(r"\bCliConfirm\b")
CLI_CONFIRM_FILES = (ENGINE_CONFIRM_FILE, ENGINE_MOD_FILE, ENGINE_LIB_FILE, CLI_TRASH_FILE)
SCRIPTED_CONFIRMER = re.compile(r"\bScriptedConfirmer\b")
SCRIPTED_CONFIRMER_FILES = (ENGINE_LIB_FILE,)
# The lines that open an item naming `ScriptedConfirmer`: its definition, an impl header, a `use` or a type alias.
SCRIPTED_ITEM_HEAD = re.compile(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:struct|enum|impl|use|type)\b")
FAKE_FEATURE_GATE = re.compile(r'feature\s*=\s*"fake-endpoints"')
# A module whose attributes carry the gate: every item inside is gated (`blank_rust` blanks the string, so the
# gate itself is looked for in the original text, see `gated_module_lines`).
GATED_MOD_HEAD = re.compile(
    r"#\[cfg\([^\]]*\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_]\w*\s*\{"
)
SCRIPTED_HEADER_LINES = 40
RFD_NAME = re.compile(r"\brfd\b")
PLUGIN_CALL = re.compile(r"\.\s*plugin\s*\(|\btauri_plugin_\w*")
RELEASE_GRAPH_NO_RFD_ROOT = "whosmailing-cli"


def confirmer_findings(rel: str, text: str) -> list[str]:
    """Check 8 (a) and (b, Rust side) and (d) on one non-test Rust source; one finding per line and rule.

    Comments and string literals are blanked (a name in text is not a use), `#[cfg(test)] mod` bodies are exempt. The
    finding names the rule, never the line.
    """
    code = blank_rust(text)
    exempt = test_module_lines(code)
    starts = [m.start() for m in re.finditer(r"\n", code)]
    lines = code.split("\n")
    found: dict[tuple[int, str], str] = {}

    def add(offset: int, rule: str, message: str) -> None:
        number = bisect.bisect_left(starts, offset) + 1
        if number not in exempt:
            found.setdefault((number, rule), f"{rel}:{number}: {message}")

    if rel not in CONFIRMER_IMPL_FILES:
        for pattern in (CONFIRMER_IMPL, CONFIRMER_ALIAS):
            for m in pattern.finditer(code):
                add(m.start(), "impl", f"`MoveConfirmer` implemented or aliased outside {_or(CONFIRMER_IMPL_FILES)}")
    if rel not in CLI_CONFIRM_FILES:
        for m in CLI_CONFIRM.finditer(code):
            add(m.start(), "cli", f"`CliConfirm` named outside {_or(CLI_CONFIRM_FILES)}")
    if not (rel.startswith(ENGINE_TRASH_MOVE_DIR) or rel in SCRIPTED_CONFIRMER_FILES):
        for m in SCRIPTED_CONFIRMER.finditer(code):
            add(m.start(), "scripted", f"`ScriptedConfirmer` named outside `{ENGINE_TRASH_MOVE_DIR}`")
    else:
        original = text.split("\n")
        gated = gated_module_lines(text)
        for number in range(1, len(lines) + 1):
            if number in exempt or number in gated or not _item_names_scripted(lines, number):
                continue
            if not FAKE_FEATURE_GATE.search("\n".join(_attribute_block(original, number))):
                found.setdefault(
                    (number, "gate"),
                    f'{rel}:{number}: an item naming `ScriptedConfirmer` without `feature = "fake-endpoints"`',
                )
    if rel.startswith(SHELL_SRC) and not is_test_path(rel):
        for m in PLUGIN_CALL.finditer(code):
            add(m.start(), "plugin", "a Tauri plugin in the shell (`.plugin(` or `tauri_plugin_`): nothing new may be callable from the page")
    if (
        rel.endswith(".rs")
        and rel != SHELL_CONFIRM_FILE
        and not rel.startswith(SHELL_EXAMPLES_DIR)
    ):
        for m in RFD_NAME.finditer(code):
            add(m.start(), "rfd", f"`rfd` named outside `{SHELL_CONFIRM_FILE}` and `{SHELL_EXAMPLES_DIR}`")
    return [found[key] for key in sorted(found)]


def gated_module_lines(text: str) -> set[int]:
    """1-based lines inside a `mod name { ... }` whose `#[cfg(...)]` names `feature = "fake-endpoints"`."""
    code = blank_rust(text)
    gated: set[int] = set()
    for m in GATED_MOD_HEAD.finditer(code):
        if FAKE_FEATURE_GATE.search(text[m.start() : m.end()]):
            gated |= test_module_lines(code[: m.end()] + code[m.end() :], re.compile(re.escape(code[m.start() : m.end()])))
    return gated


def _attribute_block(original: list[str], number: int) -> list[str]:
    """The attribute and doc-comment lines directly above line `number` (1-based), plus the line itself.

    Walks up while the line above is an attribute (`#[...]`, also over several lines), a doc comment or a comment, so
    the gate of the item above never counts for this one.
    """
    block = [original[number - 1]]
    i = number - 2
    while i >= 0:
        line = original[i].strip()
        if line.startswith(("#[", "#![", "//", "/*", "*")) or _inside_attribute(original, i):
            block.append(original[i])
            i -= 1
        else:
            break
    return block


def _inside_attribute(original: list[str], i: int) -> bool:
    """True when line `i` is the continuation of a multi-line attribute that starts above it."""
    j = i
    while j >= 0 and original[j].strip() and not original[j].lstrip().startswith(("#[", "#![")):
        j -= 1
        if i - j > 6:
            return False
    return j >= 0 and original[j].lstrip().startswith(("#[", "#![")) and "]" not in "".join(original[j : i])


def _or(files: tuple[str, ...]) -> str:
    return " or ".join(f"`{f}`" for f in files)


def _item_names_scripted(lines: list[str], number: int) -> bool:
    """True when the item that starts on line `number` names `ScriptedConfirmer` in its header.

    The head is `struct`, `enum`, `impl`, `use` or `type`. The header runs to the first `;` (a `use` group, a type
    alias) or `{` (a definition, an impl), at most `SCRIPTED_HEADER_LINES` lines, so a group split over many lines
    or `impl<T>\\n    MoveConfirmer for ScriptedConfirmer` is read whole.
    """
    head = lines[number - 1]
    if not SCRIPTED_ITEM_HEAD.match(head):
        return False
    text = "\n".join(lines[number - 1 : number - 1 + SCRIPTED_HEADER_LINES])
    stops = r";" if re.match(r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:use|type)\b", head) else r"[;{]"
    cut = re.search(stops, text)
    return bool(SCRIPTED_CONFIRMER.search(text[: cut.start()] if cut else text))


def cargo_toml_findings(rel: str, text: str) -> list[str]:
    """Check 8 (b), manifest side: `rfd` named in a `Cargo.toml` that is neither the root's nor the shell's.

    Comments are dropped (`# rfd` is a note); a dependency key, a `package = "rfd"` rename and a feature path all count.
    """
    if rel in CARGO_TOML_RFD_ALLOWED:
        return []
    return [
        f"{rel}:{number}: `rfd` named outside the root `Cargo.toml` and `app/src-tauri/Cargo.toml`"
        for number, line in enumerate(text.split("\n"), start=1)
        if RFD_NAME.search(line.split("#", 1)[0])
    ]


def release_graph_rfd_findings(out: str) -> list[str]:
    """Check 8 (c): `rfd` anywhere in the `cargo tree` output of `whosmailing-cli` (pure, self-tested)."""
    return sorted(
        {
            "release graph: crate `rfd` is reachable from the CLI"
            for raw in out.splitlines()
            if raw.strip().split(" ", 1)[0] == "rfd"
        }
    )


def check_cli_graph_has_no_rfd() -> list[str]:
    """Check 8 (c): the release graph of `whosmailing-cli` has no native dialog crate."""
    args = [
        "cargo", "tree", "--target", "all", "--prefix", "none", "-e", "normal,build", "-f", "{p}|{f}",
        "-p", RELEASE_GRAPH_NO_RFD_ROOT,
    ]
    out = run(args).stdout
    if RELEASE_GRAPH_NO_RFD_ROOT not in out:  # a parsing problem must not turn into a silent pass
        print(f"check-net: cargo tree did not list {RELEASE_GRAPH_NO_RFD_ROOT}: output not understood", file=sys.stderr)
        sys.exit(2)
    return release_graph_rfd_findings(out)


def check_confirmers_sources(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 8 over source and manifest files only (no `cargo tree`); `check_confirmers` adds the graph."""
    problems: list[str] = []
    for rel in files:
        text = texts.get(rel)
        if text is None:
            continue
        if rel.endswith(".rs") and not is_test_path(rel):
            problems += confirmer_findings(rel, text)
        elif rel.endswith(".rs") and rel.startswith("app/src-tauri/tests/"):
            problems += [f for f in confirmer_findings(rel, text) if "`rfd` named" in f]
        elif PurePosixPath(rel).name == "Cargo.toml":
            problems += cargo_toml_findings(rel, text)
    return problems


def check_confirmers(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 8: the native confirmation window and the engine's confirmer seam stay where spec 07 puts them."""
    return check_confirmers_sources(files, texts) + check_cli_graph_has_no_rfd()


# --- check 9 (spec 08 invariant I47, D4) ------------------------------------------------------------------------
# Crate families that are an updater, a telemetry client or a crash reporter. A package matches a family when its name
# (underscores read as hyphens) is the family or starts with `<family>-`. The list is explicit on purpose: a new
# family is a line here and a self-test below.
DENIED_CRATE_FAMILIES = (
    "tauri-plugin-updater",
    "tauri-plugin-sentry",
    "tauri-plugin-aptabase",
    "aptabase",
    "self-update",
    "self-replace",
    "update-informer",
    "sentry",
    "posthog",
    "segment",
    "mixpanel",
    "amplitude",
    "opentelemetry",
    "datadog",
    "bugsnag",
    "rollbar",
    "newrelic",
    "honeycomb",
    "minidumper",
    "crash-handler",
    "breakpad",
    "google-analytics",
)
TAURI_CONF_FILE = "app/src-tauri/tauri.conf.json"
ENDPOINTS_FILE = "crates/net/src/endpoints.rs"
# The destinations of rule 2 in `endpoints.rs` (the loopback redirect listener is a template, not a literal host).
ENDPOINT_LITERALS = frozenset(
    {
        "imap.gmail.com",
        "https://accounts.google.com/o/oauth2/v2/auth",
        "https://oauth2.googleapis.com/token",
        "https://oauth2.googleapis.com/revoke",
        "https://mail.google.com/",
        # Spec 09 D8, I71: opened in the user's browser by Rust, never connected to by WhosMailing.
        "https://myaccount.google.com/apppasswords",
    }
)
STRING_LITERAL = re.compile(r'"([^"\\\n]*)"')
HOST_LIKE = re.compile(r"^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$")
DIST_DIR = "dist"
DIST_ARCHIVE_SUFFIXES = (".zip", ".tar.gz", ".tgz", ".msix")
DIST_CHUNK_BYTES = 16 * 1024 * 1024
DIST_OVERLAP_BYTES = 512  # longer than any token pattern run is read across a chunk border


def denied_crate(name: str) -> str | None:
    """The denied family a package name belongs to, or None."""
    normal = name.strip().lower().replace("_", "-")
    for family in DENIED_CRATE_FAMILIES:
        if normal == family or normal.startswith(family + "-"):
            return family
    return None


def tauri_conf_findings(text: str) -> list[str]:
    """Check 9 (b) and the resources rule of check 6 on `tauri.conf.json`."""
    import json

    where = TAURI_CONF_FILE
    try:
        conf = json.loads(text)
    except ValueError:
        return [f"{where}:1: not valid JSON"]
    if not isinstance(conf, dict):
        return [f"{where}:1: the configuration is not an object"]
    problems: list[str] = []
    plugins = conf.get("plugins")
    if isinstance(plugins, dict) and any("updater" in str(key).lower() for key in plugins):
        problems.append(f"{where}:1: `plugins.updater` is configured (no updater, spec 08 D4)")
    bundle = conf.get("bundle")
    bundle = bundle if isinstance(bundle, dict) else {}
    if bundle.get("createUpdaterArtifacts", False) is not False:
        problems.append(f"{where}:1: `bundle.createUpdaterArtifacts` is not false (no updater, spec 08 D4)")
    for key in ("resources", "externalBin"):
        if key in bundle:
            problems.append(f"{where}:1: `bundle.{key}` is present (the shell bundles no resource or sidecar, spec 08 I52)")
    return problems


def check_tauri_conf(texts: dict[str, str]) -> list[str]:
    """Check 9 (b): the shell configuration."""
    text = texts.get(TAURI_CONF_FILE)
    if text is None:
        return [f"{TAURI_CONF_FILE}:1: configuration missing or unreadable"]
    return tauri_conf_findings(text)


def endpoint_findings(text: str) -> list[str]:
    """Check 9 (d) on the source of `endpoints.rs`: the host-like and URL-like literals outside the test module.

    A literal counts when it contains `://` and no `{` (a template such as `http://{}/` is a format string), or is a
    dotted host name. The set found must equal `ENDPOINT_LITERALS`; a difference is reported without the text.
    """
    code = blank_rust(text, blank_strings=False)
    exempt = test_module_lines(blank_rust(text))
    found: set[str] = set()
    for number, line in enumerate(code.split("\n"), start=1):
        if number in exempt:
            continue
        for literal in STRING_LITERAL.findall(line):
            if ("://" in literal and "{" not in literal) or HOST_LIKE.match(literal):
                found.add(literal)
    problems = [f"{ENDPOINTS_FILE}:1: a network destination literal that rule 2 does not list" for _ in sorted(found - ENDPOINT_LITERALS)]
    problems += [f"{ENDPOINTS_FILE}:1: a destination of rule 2 is missing from the list" for _ in sorted(ENDPOINT_LITERALS - found)]
    return problems


def check_endpoints(texts: dict[str, str]) -> list[str]:
    """Check 9 (d): the endpoint list of the network crate."""
    text = texts.get(ENDPOINTS_FILE)
    if text is None:
        return [f"{ENDPOINTS_FILE}:1: file missing or unreadable"]
    return endpoint_findings(text)


def secret_stream_findings(label: str, chunks, skip: frozenset[str] = frozenset()) -> list[str]:
    """Check 9 (c) on one byte stream (a file or an archive member), read as Latin-1 in overlapping chunks.

    `skip` names the patterns that do not apply to this stream (the tree's allowances, see `tree_member_skips`).
    """
    names: set[str] = set()
    tail = ""
    for chunk in chunks:
        window = tail + chunk.decode("latin-1")
        for name, _source, markdown_pattern in SECRET_PATTERNS:
            if name not in skip and markdown_pattern.search(window):
                names.add(name)
        tail = window[-DIST_OVERLAP_BYTES:]
    return [f"{label}: {name}" for name in sorted(names)]


def read_chunks(handle):
    """Yields the bytes of a binary handle in `DIST_CHUNK_BYTES` pieces."""
    while piece := handle.read(DIST_CHUNK_BYTES):
        yield piece


SOURCE_ARCHIVE = re.compile(r"^(whosmailing-[0-9][^/]*)-source\.tar\.gz$")


def tree_member_skips(rel: str) -> frozenset[str] | None:
    """The patterns of check 3 that do not apply to the tree file `rel`: None for all of them (the scanner itself, which
    spells the patterns), the token-prefix ones in the fake and the sentinel tests, else none."""
    if rel == SELF:
        return None
    return TOKEN_PREFIX_CHECKS if token_prefix_allowed(rel) else frozenset()


def source_member_path(archive_name: str, member: str) -> str | None:
    """The tree path of a member of `whosmailing-<ver>-source.tar.gz` (the `whosmailing-<ver>/` prefix stripped), or None
    when `archive_name` is not that archive or the member is not under that prefix."""
    found = SOURCE_ARCHIVE.match(archive_name)
    prefix = f"{found.group(1)}/" if found else ""
    if not prefix or not member.startswith(prefix):
        return None
    tree = member[len(prefix) :]
    if any(part in ("", ".", "..") for part in tree.split("/")):
        return None  # a path that is not in normal form gets no allowance
    return tree


NESTED_MAX_DEPTH = 3  # archives inside archives opened below a `dist/` file
NESTED_MAX_BYTES = 64 * 1024 * 1024  # the largest nested archive read into memory


def archive_findings(label: str, handle, lower: str, depth: int, source_name: str | None) -> list[str]:
    """Check 9 (c) on the members of one archive (`handle` is a binary file object, `lower` the lowercase name).

    A member that is itself an archive is opened up to `NESTED_MAX_DEPTH` levels and `NESTED_MAX_BYTES` each; beyond
    the bound it is a finding, never silence. Only a top-level source archive (`source_name`) gets the tree allowances.
    """
    import tarfile
    import zipfile

    problems: list[str] = []
    members: list[tuple[str, int, object]] = []  # (name, size, opener)
    if lower.endswith((".zip", ".msix")):
        archive = zipfile.ZipFile(handle)
        for info in archive.infolist():
            if not info.is_dir():
                members.append((info.filename, info.file_size, lambda info=info: archive.open(info)))
    else:
        tar = tarfile.open(fileobj=handle, mode="r:gz")
        for info in tar:
            if info.isfile():
                members.append((info.name, info.size, lambda info=info: tar.extractfile(info)))
    for name, size, opener in members:
        skip: frozenset[str] | None = frozenset()
        if source_name is not None and (tree := source_member_path(source_name, name)) is not None:
            skip = tree_member_skips(tree)
        if skip is None:
            continue
        member = opener()
        if member is None:
            continue
        with member:
            problems += secret_stream_findings(f"{label}!{name}", read_chunks(member), skip)
        nested = name.lower()
        if nested.endswith(DIST_ARCHIVE_SUFFIXES):
            if depth >= NESTED_MAX_DEPTH or size > NESTED_MAX_BYTES:
                problems.append(f"{label}!{name}: a nested archive too deep or too large to scan")
                continue
            with opener() as again:
                data = again.read(NESTED_MAX_BYTES + 1)
            try:
                problems += archive_findings(f"{label}!{name}", io.BytesIO(data), nested, depth + 1, None)
            except (OSError, zipfile.BadZipFile, tarfile.TarError, EOFError) as e:
                problems.append(f"{label}!{name}: unreadable nested archive ({type(e).__name__})")
    return problems


def dist_findings(dist: Path) -> list[str]:
    """Check 9 (c): realistic secrets in a `dist/` folder, in its files and in the members of its archives.

    The source archive (`git archive` of the tree, which check 3 already covers) follows the tree's path rules: its
    members are judged under their tree path with the same allowances, and a secret in any other member still fails.
    The archive file itself is compressed, so it is only read member by member. Every other artifact is strict.
    Archives nested in archives are opened to a bounded depth and size (see `archive_findings`).
    """
    import tarfile
    import zipfile

    problems: list[str] = []
    if not dist.is_dir():
        return problems
    for path in sorted(p for p in dist.rglob("*") if p.is_file() and not p.is_symlink()):
        rel = f"{DIST_DIR}/{path.relative_to(dist).as_posix()}"
        try:
            lower = path.name.lower()
            is_source = SOURCE_ARCHIVE.match(path.name) is not None
            if not is_source:  # the source archive's own bytes are compressed: its members are read below
                with path.open("rb") as handle:
                    problems += secret_stream_findings(rel, read_chunks(handle))
            if lower.endswith(DIST_ARCHIVE_SUFFIXES):
                with path.open("rb") as handle:
                    problems += archive_findings(rel, handle, lower, 1, path.name if is_source else None)
        except (OSError, zipfile.BadZipFile, tarfile.TarError, EOFError) as e:
            problems.append(f"{rel}: unreadable archive or file ({type(e).__name__})")
    return problems


def check_dist() -> list[str]:
    """Check 9 (c): `dist/` at the repository root, when it exists."""
    return dist_findings(ROOT / DIST_DIR)


# --- check 9 (e), spec 08 I56, section 21: the CI workflows, line based --------------------------------------
WORKFLOW_DIR = ".github/workflows/"
MAX_RETENTION_DAYS = 3
SHA_PINNED_ACTION = re.compile(r"^actions/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_./-]+)?@[0-9a-f]{40}$")
# (message, pattern) on a line of a workflow with its comment removed; every pattern has a failing fixture.
WORKFLOW_LINE_RULES = (
    ("a `secrets.` reference", re.compile(r"\bsecrets\.", re.IGNORECASE)),
    ("a write permission", re.compile(r"^\s*[A-Za-z-]+\s*:\s*write\b")),
    ("`pull_request` or `pull_request_target`", re.compile(r"\bpull_request(?:_target)?\b")),
    ("`workflow_run`", re.compile(r"\bworkflow_run\b")),
    ("a `schedule:` trigger", re.compile(r"^\s*schedule\s*:")),
    ("a self-hosted runner", re.compile(r"self-hosted")),
    ("the OAuth client or repository variables (CI builds the neutral text)", re.compile(r"WHOSMAILING_(?:GOOGLE_CLIENT_|REPOSITORY_URL)")),
    ("`curl` or `wget` piped to a shell", re.compile(r"\b(?:curl|wget)\b[^|\n]*\|\s*(?:sudo\s+)?(?:ba|z|da|k)?sh\b|<\(\s*(?:curl|wget)\b")),
)
# An expression, possibly over several lines, or unterminated (then it runs to the end of the file). The `secrets` context
# is refused in any form inside one: `secrets.X`, `secrets['X']`, `secrets [ "X" ]`, `toJSON(secrets)`, `format('{0}', secrets)`.
EXPRESSION = re.compile(r"\$\{\{(.*?)(?:\}\}|\Z)", re.DOTALL)
SECRETS_CONTEXT = re.compile(r"(?<![A-Za-z0-9_-])secrets(?![A-Za-z0-9_-])", re.IGNORECASE)
USES_LINE = re.compile(r"^\s*(?:-\s+)?uses\s*:\s*(.*?)\s*$")
RETENTION_LINE = re.compile(r"^\s*retention-days\s*:\s*(.*?)\s*$")
# A job key alone on its line, quoted or not, dotted or not, at any indentation.
JOB_KEY_ANY = re.compile(r"^\s*(?:\"[^\"]*\"|'[^']*'|[^\s:#'\"{}\[\],&*!|>%@`][^:#]*?)\s*:\s*$")
FLOW_USES = re.compile(r"[{,]\s*[\"']?uses[\"']?\s*:\s*([^,}]*)")
FLOW_RETENTION = re.compile(r"[{,]\s*[\"']?retention-days[\"']?\s*:\s*([^,}]*)")


def workflow_code_lines(text: str) -> list[str]:
    """The lines of a workflow with comments removed (a `#` outside quotes starts one); numbering is kept."""
    out: list[str] = []
    for line in text.split("\n"):
        quote = ""
        cut = len(line)
        for i, ch in enumerate(line):
            if quote:
                if ch == quote:
                    quote = ""
            elif ch in "\"'":
                quote = ch
            elif ch == "#" and (i == 0 or line[i - 1] in " \t"):
                cut = i
                break
        out.append(line[:cut].rstrip())
    return out


def indent_of(line: str) -> int:
    return len(line) - len(line.lstrip(" "))


def step_bounds(lines: list[str], at: int) -> tuple[int, int]:
    """Index range of the step (a `- ` list item) that holds line `at`; the whole file when none is found."""
    start = at
    while start > 0 and not (lines[start].lstrip().startswith("- ") and indent_of(lines[start]) <= indent_of(lines[at])):
        start -= 1
    base = indent_of(lines[start])
    end = at + 1
    while end < len(lines) and (not lines[end].strip() or indent_of(lines[end]) > base):
        end += 1
    return start, end


def workflow_findings(rel: str, text: str) -> list[str]:
    """Check 9 (e) on one workflow file: one finding per violated rule and line, never the text of the line."""
    lines = workflow_code_lines(text)
    problems: list[str] = []

    def add(number: int, message: str) -> None:
        problems.append(f"{rel}:{number}: {message}")

    top = next((i for i, line in enumerate(lines) if re.match(r"^permissions\s*:", line)), None)
    if top is None:
        add(1, "no top-level `permissions: contents: read`")
    else:
        entries = []
        j = top + 1
        while j < len(lines) and (not lines[j].strip() or indent_of(lines[j]) > 0):
            if lines[j].strip():
                entries.append(re.sub(r"\s+", "", lines[j]))
            j += 1
        if re.match(r"^permissions\s*:\s*\S", lines[top]) or entries != ["contents:read"]:
            add(top + 1, "top-level `permissions` is not exactly `contents: read`")
    for number, line in enumerate(lines, start=1):
        if re.match(r"^\s+permissions\s*:", line):
            add(number, "a `permissions:` block below the top level (nothing per job, spec 08 section 21.3)")
        for message, pattern in WORKFLOW_LINE_RULES:
            if pattern.search(line):
                add(number, f"{message}")
    flagged = {n for n, line in enumerate(lines, start=1) if WORKFLOW_LINE_RULES[0][1].search(line)}
    code = "\n".join(lines)
    for expression in EXPRESSION.finditer(code):
        found = SECRETS_CONTEXT.search(expression.group(1))
        if found:
            number = code.count("\n", 0, expression.start(1) + found.start()) + 1
            if number not in flagged:
                flagged.add(number)
                add(number, "the `secrets` context inside a `${{ }}` expression")
    jobs = next((i for i, line in enumerate(lines) if re.match(r"^jobs\s*:", line)), None)
    if jobs is None:
        add(1, "no `jobs:` section")
    else:
        end_of_jobs = next((k for k in range(jobs + 1, len(lines)) if lines[k].strip() and indent_of(lines[k]) == 0), len(lines))
        body = [k for k in range(jobs + 1, end_of_jobs) if lines[k].strip()]
        job_indent = indent_of(lines[body[0]]) if body else 0
        starts = [k for k in body if indent_of(lines[k]) == job_indent]
        for k in starts:
            if not JOB_KEY_ANY.match(lines[k]):
                add(k + 1, "a job line whose shape is not understood (a job key alone on its line is expected)")
        for n, k in enumerate(starts):
            stop = starts[n + 1] if n + 1 < len(starts) else end_of_jobs
            children = [x for x in range(k + 1, stop) if lines[x].strip()]
            child_indent = indent_of(lines[children[0]]) if children else job_indent + 2
            wanted = re.compile(r"^ {%d}timeout-minutes\s*:\s*[0-9]+\s*$" % child_indent)
            if not any(wanted.match(lines[x]) for x in children):
                add(k + 1, "a job without `timeout-minutes`")
    for i, line in enumerate(lines):
        number = i + 1
        flow = FLOW_USES.search(line) if USES_LINE.match(line) is None else None
        if (m := USES_LINE.match(line) or flow) is not None:
            value = m.group(1).strip().strip("\"'")
            if not value.startswith("actions/"):
                add(number, "a `uses:` that is not owned by `actions/`")
            elif not SHA_PINNED_ACTION.match(value):
                add(number, "a `uses:` not pinned by a 40-hex commit")
            if value.startswith("actions/upload-artifact"):
                lo, hi = step_bounds(lines, i)
                if not any(RETENTION_LINE.match(x) or FLOW_RETENTION.search(x) for x in lines[lo:hi]):
                    add(number, "an `upload-artifact` step without `retention-days`")
        for m in [RETENTION_LINE.match(line)] if RETENTION_LINE.match(line) else FLOW_RETENTION.finditer(line):
            value = m.group(1).strip().strip("\"'")
            if not value.isdigit() or int(value) > MAX_RETENTION_DAYS:
                add(number, f"`retention-days` is not a number of at most {MAX_RETENTION_DAYS}")
    return problems


def check_workflows(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 9 (e): every workflow under `.github/workflows/`."""
    problems: list[str] = []
    for rel in files:
        if rel.startswith(WORKFLOW_DIR) and rel.endswith((".yml", ".yaml")) and (text := texts.get(rel)) is not None:
            problems += workflow_findings(rel, text)
    return problems


# --- check 9 (f), spec 08 I55: no personal URL or handle in a versioned file --------------------------------------
def origin_url(runner=None) -> str | None:
    """The URL of the `origin` remote, or None when git or the remote is missing. `runner` replaces git in tests."""
    if runner is not None:
        return runner()
    try:
        done = subprocess.run(
            ["git", "remote", "get-url", "origin"], cwd=ROOT, capture_output=True, text=True,
            encoding="utf-8", errors="replace", check=False,
        )
    except OSError:
        return None
    url = done.stdout.strip()
    return url if done.returncode == 0 and url else None


def remote_markers(url: str) -> list[re.Pattern[str]]:
    """The patterns a versioned file must not match: the address of the remote and the account handle in it.

    The address is `host` and the path with the `.git` suffix and credentials dropped, with `/` or `:` between them
    (so the https and the scp-like `git@host:owner/repo` spellings both match); the handle is the first path
    component of an `owner/repo` path, matched as a whole word, case-insensitively.
    """
    stripped = url.strip()
    bare = re.sub(r"^[A-Za-z][A-Za-z0-9+.-]*://", "", stripped)
    bare = bare.split("@", 1)[-1] if "@" in bare.split("/", 1)[0] else bare
    bare = bare.rstrip("/").removesuffix(".git")
    if "://" in stripped:  # `host:port/owner/repo`: the port is not part of the address
        authority, slash, rest = bare.partition("/")
        bare = re.sub(r":[0-9]*$", "", authority) + slash + rest
    parts = re.split(r"[/:]", bare, maxsplit=1)
    host = parts[0]
    path = parts[1] if len(parts) > 1 else ""
    markers: list[re.Pattern[str]] = []
    if host and path:
        markers.append(re.compile(re.escape(host) + r"[/:]" + re.escape(path), re.IGNORECASE))
    components = [c for c in path.split("/") if c]
    if len(components) >= 2 and len(components[0]) >= 3:
        markers.append(re.compile(r"(?<![A-Za-z0-9_-])" + re.escape(components[0]) + r"(?![A-Za-z0-9_-])", re.IGNORECASE))
    return markers


def remote_findings(files: list[str], texts: dict[str, str], markers: list[re.Pattern[str]]) -> list[str]:
    """Check 9 (f): `path:line` of every line that matches a marker; the matched text is never printed."""
    problems: list[str] = []
    for rel in files:
        if (text := texts.get(rel)) is None:
            continue
        for number, line in enumerate(text.splitlines(), start=1):
            if any(marker.search(line) for marker in markers):
                problems.append(f"{rel}:{number}: the address of the origin remote or its account handle")
    return problems


def check_remote(files: list[str], texts: dict[str, str], runner=None) -> list[str]:
    """Check 9 (f); prints a note and passes when there is no `origin` remote (a source tarball, a CI clone)."""
    url = origin_url(runner)
    if url is None:
        print("check-net: check 9 (f) skipped: no `origin` remote to compare with")
        return []
    return remote_findings(files, texts, remote_markers(url))


# --- check 10 (spec 09 invariants I60 and I61, section 12 item 4) ---------------------------------------------
# The app-password mechanism is spelled in few places: the enum variant `AuthenticatePlain`, the mechanism name as a
# string literal `"PLAIN"`, and (never as a sent command) `LOGIN`. Non-test Rust sources only: comments are blanked
# (the words appear in doc comments of `options.rs` and elsewhere), `#[cfg(test)] mod` bodies and `tests/` or
# `benches/` folders are exempt, and the fake Gmail (`crates/fake-imap/`) is a server, not a client.
PLAIN_ALLOWED_FILES = (
    "crates/imap/src/command.rs",
    "crates/imap/src/wire.rs",
    "crates/imap/src/plain.rs",
    "crates/imap/src/connect.rs",
    "crates/imap/src/trash/command.rs",
)
LOGIN_ALLOWED_FILES = ("crates/imap/src/command.rs", "crates/imap/src/wire.rs")
PLAIN_ALLOWED_DIRS = ("crates/fake-imap/",)
PLAIN_TOKENS = (
    ("AuthenticatePlain", re.compile(r"\bAuthenticatePlain\b"), PLAIN_ALLOWED_FILES),
    ('"PLAIN"', re.compile(r'"PLAIN"'), PLAIN_ALLOWED_FILES),
    # A string literal that starts with the verb: the refusal tables of `command.rs` and `wire.rs` name it, nothing else
    # may build or send it.
    ('"LOGIN', re.compile(r'"\s*LOGIN\b'), LOGIN_ALLOWED_FILES),
)


def plain_token_findings(rel: str, text: str) -> list[str]:
    """Check 10 on one non-test Rust source; one finding per line and token, never the text of the line."""
    if rel.startswith(PLAIN_ALLOWED_DIRS):
        return []
    code = blank_rust(text, blank_strings=False)
    exempt = test_module_lines(blank_rust(text))
    problems: list[str] = []
    for name, pattern, files in PLAIN_TOKENS:
        if rel in files:
            continue
        where = " or ".join(f"`{f.removeprefix('crates/imap/src/')}`" for f in files)
        for number, line in enumerate(code.split("\n"), start=1):
            if number not in exempt and pattern.search(line):
                problems.append(f"{rel}:{number}: `{name}` outside {where} of `crates/imap/src/` (spec 09 I60)")
    return problems


CFG_TEST_MOD_FILE = re.compile(r"#\[cfg\(test\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*;")


def test_module_files(files: list[str], texts: dict[str, str]) -> set[str]:
    """Files that only exist as `#[cfg(test)] mod name;` of another file (`crates/imap/src/testing.rs`): test code."""
    found: set[str] = set()
    for rel in files:
        if not rel.endswith(".rs") or (text := texts.get(rel)) is None:
            continue
        path = PurePosixPath(rel)
        base = path.parent if path.stem in ("lib", "main", "mod") else path.parent / path.stem
        for m in CFG_TEST_MOD_FILE.finditer(blank_rust(text)):
            found.add(str(base / f"{m.group(1)}.rs"))
            found.add(str(base / m.group(1) / "mod.rs"))
            found.add(str(base / m.group(1)) + "/")
    return found


def check_plain_tokens(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 10: the app-password mechanism and `LOGIN` appear only where spec 09 section 12 allows them."""
    problems: list[str] = []
    test_files = test_module_files(files, texts)
    for rel in files:
        if not rel.endswith(".rs") or is_test_path(rel) or (text := texts.get(rel)) is None:
            continue
        if rel in test_files or any(t.endswith("/") and rel.startswith(t) for t in test_files):
            continue
        problems += plain_token_findings(rel, text)
    return problems


# --- check 6 (spec 04 invariant I16) -----------------------------------------------------------------------
CAPABILITY_FILE = "app/src-tauri/capabilities/default.json"
CAPABILITY_WINDOWS = ["main"]
STEP3_PERMISSIONS = frozenset(
    {
        "allow-backend-init",
        "allow-backend-query-level",
        "allow-backend-node-detail",
        "allow-account-list",
        "allow-account-login-start",
        "allow-account-login-status",
        "allow-account-login-cancel",
        "allow-account-folders",
        "allow-account-logout",
    }
)
# The twelve of step 4: the nine above plus the three scan commands (spec 04 sections 10 and 11).
STEP4_PERMISSIONS = STEP3_PERMISSIONS | {"allow-scan-start", "allow-scan-status", "allow-scan-cancel"}
# The fifteen of step 7: the twelve above plus the three Trash move commands (spec 07 sections 11.1 and 15, A6).
STEP7_PERMISSIONS = STEP4_PERMISSIONS | {"allow-trash-plan", "allow-trash-batches", "allow-trash-apply"}


# The seventeen of step 9: the fifteen above plus the two app-password commands (spec 09 D7, D8, D19, I72).
STEP9_PERMISSIONS = STEP7_PERMISSIONS | {"allow-account-login-app-password", "allow-account-open-app-password-page"}


def capability_findings(text: str) -> list[str]:
    """Check 6 on the content of the capability file; see the module docstring for the rule."""
    import json

    where = CAPABILITY_FILE
    try:
        cap = json.loads(text)
    except ValueError:
        return [f"{where}:1: not valid JSON"]
    permissions = cap.get("permissions") if isinstance(cap, dict) else None
    if not isinstance(permissions, list) or not all(isinstance(p, str) for p in permissions):
        return [f"{where}:1: `permissions` is not a list of strings"]
    problems: list[str] = []
    if cap.get("windows") != CAPABILITY_WINDOWS:
        problems.append(f"{where}:1: the capability must target exactly the window `main`")
    expected = STEP9_PERMISSIONS  # exactly seventeen, whatever the file holds today (spec 09 I72)
    if len(set(permissions)) != len(permissions):
        problems.append(f"{where}:1: a permission is listed twice")
    for extra in sorted(set(permissions) - expected):
        problems.append(f"{where}:1: unexpected permission `{extra}` (expected exactly {len(expected)})")
    for absent in sorted(expected - set(permissions)):
        problems.append(f"{where}:1: missing permission `{absent}` (expected exactly {len(expected)})")
    return problems


def check_capability(texts: dict[str, str]) -> list[str]:
    """Check 6: the shell capability lists exactly the expected permissions."""
    text = texts.get(CAPABILITY_FILE)
    if text is None:
        return [f"{CAPABILITY_FILE}:1: capability file missing or unreadable"]
    return capability_findings(text)


# --- check 11 (spec 10 I80, I81, I88, I91) ----------------------------------------------------------------------
PUBLIC_SCRIPTS_11 = tuple(f"scripts/public/{name}.py" for name in ("build_site", "check_site", "publish_source"))
# The one public script that runs a program: `git`, read-only, in its function `git` (audit S10-9).
VERIFY_SCRIPT = "scripts/public/verify_repo.py"
SCRIPT_FILES_11 = ("scripts/msix.py", "scripts/dist.py", "scripts/smoke_dist.py", *PUBLIC_SCRIPTS_11, VERIFY_SCRIPT)
ALLOWED_IMPORTS = frozenset(
    "__future__ argparse base64 collections.abc dataclasses datetime getpass gzip hashlib html html.parser io ipaddress "
    "json os os.path pathlib platform re shutil struct sys tarfile tempfile time unicodedata uuid xml.etree.ElementTree "
    "zipfile zlib build_site check_network_surface dist gen_notices locale_sheet msix set_version smoke_dist publish_source".split()
)
# Modules that only some scripts need. `urllib.parse` only spells strings (the leak needles of `dist.py`).
RESTRICTED_IMPORTS = {
    "subprocess": ("scripts/msix.py", "scripts/dist.py", "scripts/smoke_dist.py", VERIFY_SCRIPT),
    "ctypes": ("scripts/dist.py", "scripts/smoke_dist.py"),
    "ctypes.wintypes": ("scripts/smoke_dist.py",),
    "winreg": ("scripts/smoke_dist.py",),
    "urllib.parse": ("scripts/dist.py",),
}
NO_SUBPROCESS_FILES = PUBLIC_SCRIPTS_11
OS_LAUNCHERS = re.compile(r"(system|popen|startfile|exec[lv]p?e?|spawn[lv]p?e?|posix_spawnp?)$")
DYNAMIC_NAMES = frozenset({"__import__", "__builtins__", "eval", "exec"})
# Names reached through another module (`dist.subprocess`) that would go around the list above.
GUARDED_MODULES = frozenset({"subprocess", "ctypes", "winreg", "os"})
MSIX_SCRIPT = "scripts/msix.py"
MSIX_SUBPROCESS_FUNCTIONS = frozenset({"run_tool", "build_probe_executable"})
# A command line: a program name alone, or followed by arguments (a sentence that mentions it in passing is not one).
PUBLISH_COMMAND = re.compile(
    r"\bgit\b[^\n]{0,80}\bpush\b|\b(?:npm|pnpm|yarn|cargo)(?:\.cmd|\.exe)?\s+publish\b|\btwine\s+upload\b"
    r"|^\s*(?:[^\s\"']*[\\/])?(?:gh|curl|wget|signtool|scp|sftp|ftp|winget)(?:\.exe)?(?:\s|$)"
    r"|\b(?:Invoke-WebRequest|Invoke-RestMethod|Start-BitsTransfer|iwr|irm|webbrowser)\b",
    re.IGNORECASE,
)
SITE_DIR = "site/"
MSIX_DIR_11 = "scripts/msix/"
SITE_RULES = (
    (re.compile(r"""https?://|["'(=]\s*//[\w-]+\.""", re.IGNORECASE), "a URL"),
    (re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}"), "an e-mail address"),
    (re.compile(r"\b[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\b", re.IGNORECASE), "a GUID"),
    (re.compile(r"<\s*(?:script|form)\b", re.IGNORECASE), "a script or a form"),
)
# Under `scripts/msix/` only: XML namespaces and the documentation pages the README cites.
MSIX_ALLOWED_URL = re.compile(r"https?://(?:schemas|learn)\.microsoft\.com/")
VALUE_PREFIXES = ("WHOSMAILING_MSIX_", "WHOSMAILING_SITE_")
VALUE_NAMES = frozenset(
    {"WHOSMAILING_CONTACT_EMAIL", "WHOSMAILING_STORE_URL", "WHOSMAILING_DOWNLOAD_BASE_URL", "WHOSMAILING_REPOSITORY_URL"}
)
MIN_VALUE_LENGTH = 6  # a shorter value would be found by chance


def manifest_findings(label: str, text: str) -> list[str]:
    """Check 11 (a): the closed manifest of I80, judged by `msix.manifest_problems`; element names are not repeated."""
    import msix  # imported here: `msix` imports `dist`, which imports this module

    return [f"{label}:1: {re.sub(r'the element .*?, which', 'an element which', p)}" for p in msix.manifest_problems(text)]


def check_manifests() -> list[str]:
    """Check 11 (a) on the template and on the two manifests written from it."""
    import msix

    try:
        template = msix.MANIFEST_TEMPLATE.read_text(encoding="utf-8")
        # The placeholders that stand for elements or for the application are filled in: its elements and attributes are what the template fixes.
        template = template.replace("@APPLICATION_ID@", msix.PRODUCT).replace("@EXECUTABLE@", msix.APP_EXE)
        template = template.replace("@RESOURCES@", '<Resource Language="en" />')
        built = {
            label: msix.manifest_text(msix.PLACEHOLDER, "1.0.0.0", probe=probe)
            for label, probe in (("app manifest", False), ("probe manifest", True))
        }
    except (OSError, KeyError) as e:
        return [f"{MSIX_DIR_11}AppxManifest.xml.in:1: cannot write the manifests ({type(e).__name__})"]
    problems = manifest_findings(f"{MSIX_DIR_11}AppxManifest.xml.in", template)
    for label, text in built.items():
        problems += manifest_findings(label, text)
    return problems


def script_findings(rel: str, text: str) -> list[str]:
    """Check 11 (b) on one script, read as a syntax tree."""
    try:
        tree = ast.parse(text)
    except SyntaxError as e:
        return [f"{rel}:{e.lineno or 1}: does not parse"]
    problems: list[tuple[int, str]] = []
    docstrings = set()
    for node in ast.walk(tree):
        if isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)) and node.body:
            first = node.body[0]
            if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant):
                docstrings.add(id(first.value))

    aliases: dict[str, str] = {}  # local name -> the module it stands for
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for a in node.names:
                aliases[a.asname or a.name.split(".")[0]] = a.name if a.asname else a.name.split(".")[0]
    bases = {id(n.value) for n in ast.walk(tree) if isinstance(n, ast.Attribute)}

    def judge_import(line: int, module: str) -> None:
        if module in RESTRICTED_IMPORTS:
            if rel not in RESTRICTED_IMPORTS[module]:
                problems.append((line, "a module this script may not import"))
        elif module not in ALLOWED_IMPORTS:
            problems.append((line, "a module outside the allow-list of imports"))

    def visit(node: ast.AST, function: str | None) -> None:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            function = node.name
        if isinstance(node, ast.Import):
            for a in node.names:
                judge_import(node.lineno, a.name)
        elif isinstance(node, ast.ImportFrom):
            module = node.module or ""
            judge_import(node.lineno, module if not node.level else ".")
            for a in node.names:
                if module == "os" and OS_LAUNCHERS.match(a.name):
                    problems.append((node.lineno, "a shell command through `os`"))
                if a.name in GUARDED_MODULES or a.name == "*":
                    problems.append((node.lineno, "a module reached through another one"))
            if rel == MSIX_SCRIPT and module == "subprocess":
                problems.append((node.lineno, "imports a name from `subprocess` (call it through the module)"))
        if isinstance(node, ast.Name):
            if node.id in DYNAMIC_NAMES:
                problems.append((node.lineno, "a dynamic import or evaluation"))
            # `winreg` and `ctypes` are already limited to named scripts, so holding them is not a way around.
            if aliases.get(node.id) in ("os", "subprocess") and id(node) not in bases:
                problems.append((node.lineno, "a guarded module used as a value"))
        if isinstance(node, ast.Attribute):
            base = aliases.get(node.value.id) if isinstance(node.value, ast.Name) else None
            if base == "os" and OS_LAUNCHERS.match(node.attr):
                problems.append((node.lineno, "a shell command through `os`"))
            if rel == MSIX_SCRIPT and base == "subprocess" and function not in MSIX_SUBPROCESS_FUNCTIONS:
                problems.append((node.lineno, "`subprocess` outside the functions that run the build tools"))
            if rel == VERIFY_SCRIPT and base == "subprocess" and node.attr != "TimeoutExpired" and function != "git":
                problems.append((node.lineno, "`subprocess` outside the function that runs `git`"))
            if base is not None and node.attr in GUARDED_MODULES:
                problems.append((node.lineno, "a module reached through another one"))
        if isinstance(node, (ast.List, ast.Tuple)):
            words = [e.value for e in node.elts if isinstance(e, ast.Constant) and isinstance(e.value, str)]
            if words and PUBLISH_COMMAND.search(" ".join(words)):
                problems.append((node.lineno, "a publishing command"))
        if isinstance(node, ast.Constant) and isinstance(node.value, str) and id(node) not in docstrings:
            if PUBLISH_COMMAND.search(node.value):
                problems.append((node.lineno, "a publishing command"))
        for child in ast.iter_child_nodes(node):
            visit(child, function)

    visit(tree, None)
    return [f"{rel}:{line}: {what} (spec 10 I88)" for line, what in sorted(set(problems))]


def site_findings(rel: str, text: str) -> list[str]:
    """Check 11 (c) on one file of `site/` or `scripts/msix/`."""
    problems = []
    for number, line in enumerate(text.split("\n"), start=1):
        if rel.startswith(MSIX_DIR_11):
            line = MSIX_ALLOWED_URL.sub("", line)
        rules = SITE_RULES if rel.startswith(SITE_DIR) else SITE_RULES[:3]
        problems += [f"{rel}:{number}: {what} (spec 10 I81, I91)" for pattern, what in rules if pattern.search(line)]
    return problems


def value_findings(files: list[str], texts: dict[str, str], environ: dict[str, str]) -> list[str]:
    """Check 11 (d): no publication-time value of the environment is written in a file; the name is printed, not the value."""
    values = {
        name: value.strip().casefold()
        for name, value in environ.items()
        if (name in VALUE_NAMES or name.startswith(VALUE_PREFIXES))
        and len(value.strip()) >= MIN_VALUE_LENGTH
        and value.strip().casefold() != "whosmailing"
    }
    problems = []
    for rel in files:
        lowered = texts.get(rel, "").casefold()
        for name, value in sorted(values.items()):
            if value in lowered:
                problems.append(f"{rel}:{lowered[: lowered.index(value)].count(chr(10)) + 1}: holds the value of {name}")
    return problems


def check_publication(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 11 (b), (c) and (d) over the listed files."""
    problems = []
    for rel in SCRIPT_FILES_11:
        text = texts.get(rel)
        problems += [f"{rel}:1: script missing or unreadable"] if text is None else script_findings(rel, text)
    judged = [rel for rel in files if rel.startswith((SITE_DIR, MSIX_DIR_11)) and rel in texts]
    if not any(rel.startswith(SITE_DIR) for rel in judged):
        problems.append(f"{SITE_DIR}:1: check 11 judged no file of the site, so it proves nothing")
    for rel in judged:
        problems += site_findings(rel, texts[rel])
    return problems + value_findings(files, texts, dict(os.environ))


# --- check 12 ----------------------------------------------------------------------------------------------
OLD_NAME = re.compile(r"mailscan", re.IGNORECASE)
# The persisted format constant of spec 11 D4, allowed only where it is defined and where its test re-derives it.
DIGEST_TAG_LITERAL = "mailscan-purgatory-v2"
DIGEST_TAG_FILES = frozenset({"crates/store/src/trash_move_digest.rs", "crates/store/tests/trash/qa_step7.rs"})
# Files that are about the old name: the test of the database written by 0.10.0, and this checker.
OLD_NAME_FILES = frozenset({"crates/store/tests/compat_0_10.rs", "crates/store/tests/fixtures/db_0_10_0.db", SELF})
OLD_NAME_SKIPPED_DIRS = ("docs/specs/", "docs/bench/")


def old_name_judged(rel: str) -> bool:
    """Whether check 12 judges this file: not Markdown, not a history folder, not one of the closed exceptions."""
    return not (rel.lower().endswith(".md") or rel.startswith(OLD_NAME_SKIPPED_DIRS) or rel in OLD_NAME_FILES)


def old_name_findings(rel: str, text: str) -> list[str]:
    """Findings of one judged file: its path, then every line that still holds the former name."""
    findings = [f"{rel}:1: the file name holds the former product name"] if OLD_NAME.search(rel) else []
    for number, line in enumerate(text.split("\n"), start=1):
        if rel in DIGEST_TAG_FILES:
            line = line.replace(DIGEST_TAG_LITERAL, "")
        if OLD_NAME.search(line):
            findings.append(f"{rel}:{number}: the former product name (spec 11 I96)")
    return findings


def check_old_name(files: list[str], texts: dict[str, str]) -> list[str]:
    """Check 12. Inputs: every file path and the text of the readable ones. A binary file is judged by its path only.
    A run that judged no file is a finding, never a silent pass."""
    judged = [rel for rel in files if old_name_judged(rel)]
    if not any(rel in texts for rel in judged):
        return ["scripts:1: check 12 judged no file, so it proves nothing"]
    findings: list[str] = []
    for rel in judged:
        findings += old_name_findings(rel, texts.get(rel, ""))
    return findings


class SelfTest(unittest.TestCase):
    """Tests of the checker itself (`--self-test`): what it must flag and what it must let through."""

    @staticmethod
    def flagged(source: str) -> list[int]:
        """Line numbers reported by check 2 for a source file outside the allow-list."""
        return [int(f.split(":")[1]) for f in expose_findings("crates/x/src/a.rs", source)]

    def test_check12_flags_the_former_name_in_text_and_in_paths(self) -> None:
        for source in ("use mailscan_store::Store;", 'const S: &str = "MailScan";', "MAILSCAN_DB=x", "Mailscan"):
            with self.subTest(source=source):
                self.assertEqual(len(check_old_name(["a/b.rs"], {"a/b.rs": source})), 1)
        self.assertEqual(len(check_old_name(["app/mailscan-mark.svg"], {"app/mailscan-mark.svg": "<svg/>"})), 1)
        self.assertEqual(len(check_old_name(["a.rs", "x/MailScan.bin"], {"a.rs": ""})), 1)
        self.assertEqual(check_old_name(["a.rs"], {"a.rs": "whosmailing, the mail scan and a gmail scan"}), [])

    def test_check12_allows_only_the_closed_list(self) -> None:
        tag = 'const DIGEST_TAG: &[u8] = b"mailscan-purgatory-v2\\0";'
        for rel in DIGEST_TAG_FILES:
            with self.subTest(rel=rel):
                self.assertEqual(check_old_name([rel], {rel: tag}), [])
                self.assertEqual(len(check_old_name([rel], {rel: tag + " // mailscan"})), 1)
                self.assertTrue((ROOT / rel).is_file())
        self.assertEqual(len(check_old_name(["crates/x/src/a.rs"], {"crates/x/src/a.rs": tag})), 1)
        for rel in ("README.md", "docs/specs/s.py", "docs/bench/r.json", "crates/store/tests/compat_0_10.rs", SELF):
            with self.subTest(rel=rel):
                self.assertFalse(old_name_judged(rel))
        self.assertTrue(old_name_judged("docs/other.json"))

    def test_check12_fails_when_it_judged_nothing(self) -> None:
        self.assertEqual(len(check_old_name([], {})), 1)
        self.assertEqual(len(check_old_name(["README.md"], {"README.md": "x"})), 1)
        self.assertEqual(len(check_old_name(["a.rs"], {})), 1)

    def test_i98_the_names_the_checks_look_for_exist_in_the_project(self) -> None:
        """Positive controls: a list that names a crate, a file name or a variable must name one that exists."""
        manifests = [*ROOT.glob("crates/*/Cargo.toml"), ROOT / "app/src-tauri/Cargo.toml"]
        packages = {re.search(r'^name = "([^"]+)"', m.read_text(encoding="utf-8"), re.MULTILINE).group(1) for m in manifests}
        self.assertEqual(set(GRAPH_ROOTS) - packages, set())
        self.assertEqual(FORBIDDEN_CRATES - packages, {"rcgen"})
        self.assertIn(RELEASE_GRAPH_NO_RFD_ROOT, packages)
        dist = (ROOT / "scripts/dist.py").read_text(encoding="utf-8")
        self.assertIn('f"whosmailing-{version}-source.tar.gz"', dist)
        self.assertIsNotNone(SOURCE_ARCHIVE.match("whosmailing-1.0.0-source.tar.gz"))
        for name, source in (
            ("WHOSMAILING_REPOSITORY_URL", "crates/cli/build.rs"),
            ("WHOSMAILING_GOOGLE_CLIENT_ID", "crates/auth/src/client.rs"),
        ):
            with self.subTest(name=name):
                self.assertIn(name, (ROOT / source).read_text(encoding="utf-8"))
                self.assertTrue(any(rule.search(name) for _, rule in WORKFLOW_LINE_RULES))

    def test_calls_and_function_values_are_flagged(self) -> None:
        for call in (
            "s.expose()",
            "s . expose ()",
            "Secret::expose(&s)",
            "whosmailing_net::Secret::expose(s)",
            "eprintln!(\"{}\", creds.access_token.expose())",
            "s.expose::<>()",
            "s.expose :: <> ()",
            "let shown = tok.as_ref().map(Secret::expose)",
            "let g = Secret::expose",
            "let g: fn(&Secret) -> &str = whosmailing_net::Secret::expose",
        ):
            with self.subTest(call=call):
                self.assertEqual(self.flagged(f"fn f() {{\n    {call};\n}}\n"), [2])

    def test_look_alike_names_are_not_calls(self) -> None:
        for name in ("exposed(", "expose_secret(", "unexpose(", "self.expose_all(", "exposed", "exposes"):
            with self.subTest(name=name):
                self.assertEqual(self.flagged(f"fn f() {{ x.{name}1); }}\n"), [])

    def test_comments_and_strings_are_ignored(self) -> None:
        source = (
            "// s.expose()\n"
            "/// Calls `Secret::expose(&s)` in the docs.\n"
            "/* block s.expose()\n"
            "   /* nested expose( */ still comment expose( */\n"
            'fn f() { let _ = "s.expose()"; let _ = r#"Secret::expose(x)"#; let _ = br"expose("; }\n'
        )
        self.assertEqual(self.flagged(source), [])

    def test_a_single_cfg_test_item_does_not_hide_the_rest_of_the_file(self) -> None:
        source = (
            "#[cfg(test)]\n"
            "use helper::x;\n"
            "fn connect() {\n"
            "    eprintln!(\"{}\", creds.access_token.expose());\n"
            "}\n"
        )
        self.assertEqual(self.flagged(source), [4])
        source = "#[cfg(test)]\nfn only_in_tests() {}\nfn later() { s.expose(); }\n"
        self.assertEqual(self.flagged(source), [3])

    def test_cfg_test_module_body_is_exempt_and_only_the_body(self) -> None:
        source = (
            "fn before() { a.expose(); }\n"  # 1: flagged
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn t() { if true { s.expose(); } }\n"  # 4: exempt, nested braces
            "}\n"
            "fn after() { b.expose(); }\n"  # 6: flagged
        )
        self.assertEqual(self.flagged(source), [1, 6])

    def test_cfg_test_module_with_attributes_and_visibility(self) -> None:
        source = (
            "#[cfg(test)]\n#[allow(dead_code)]\npub(crate) mod tests {\n    fn t() { s.expose(); }\n}\n"
            "fn after() { s.expose(); }\n"
        )
        self.assertEqual(self.flagged(source), [6])

    def test_braces_in_strings_chars_and_comments_do_not_move_the_module_end(self) -> None:
        source = (
            "#[cfg(test)]\n"
            "mod tests {\n"
            '    const OPEN: &str = "{";\n'  # a string brace must not extend the module
            "    const CLOSE: char = '}';\n"  # nor a char brace shorten it
            '    const RAW: &str = r#"}}}"#;\n'
            "    // } in a comment\n"
            "    fn t<'a>(x: &'a str) { s.expose(); }\n"  # 7: exempt (a lifetime is not a char)
            "}\n"
            "fn after() { s.expose(); }\n"  # 9: flagged
        )
        self.assertEqual(self.flagged(source), [9])

    def test_an_unclosed_test_module_is_exempt_to_the_end_but_does_not_crash(self) -> None:
        self.assertEqual(self.flagged("#[cfg(test)]\nmod tests {\n    fn t() { s.expose(); }\n"), [])

    def test_cfg_test_with_other_predicates_is_not_a_test_module(self) -> None:
        source = '#[cfg(feature = "x")]\nmod m {\n    fn f() { s.expose(); }\n}\n'
        self.assertEqual(self.flagged(source), [3])

    def test_blank_rust_keeps_offsets_and_lines(self) -> None:
        source = "a // c\n\"b\\\"}\" 'x' '\'' r##\"}\"# \"##\nz /* }\n{ */ y\n"
        blank = blank_rust(source)
        self.assertEqual(len(blank), len(source))
        self.assertEqual(blank.count("\n"), source.count("\n"))
        self.assertNotIn("}", blank)
        self.assertNotIn("{", blank)
        self.assertTrue(blank.startswith("a "))
        self.assertTrue(blank.rstrip().endswith("y"))

    def test_allow_list_and_test_folders(self) -> None:
        text = "fn f() { s.expose(); }\n"
        files = [
            "crates/auth/src/flow.rs",
            "crates/net/src/secret.rs",
            "crates/imap/src/xoauth2.rs",
            "crates/imap/src/plain.rs",
            "crates/auth/src/app_password.rs",
            "crates/auth/tests/flow.rs",
            "crates/imap/benches/wire.rs",
            "crates/imap/src/connect.rs",
            "crates/imap/src/connect.txt",
        ]
        problems = check_expose(files, {f: text for f in files})
        self.assertEqual(problems, ["crates/imap/src/connect.rs:1: `expose` outside the allow-listed files"])

    PLAIN_SOURCE = (
        "// AuthenticatePlain and \"PLAIN\" and \"LOGIN a b\" in a comment\n"
        "fn f() { let m = Mechanism::AuthenticatePlain; let n = \"PLAIN\"; let l = \"LOGIN user pass\"; }\n"
        "#[cfg(test)]\nmod tests {\n    fn t() { let m = Mechanism::AuthenticatePlain; let n = \"PLAIN\"; let l = \"LOGIN x\"; }\n}\n"
    )

    def test_step9_check_10_tokens_outside_the_allowed_files_are_flagged(self) -> None:
        found = plain_token_findings("crates/engine/src/login.rs", self.PLAIN_SOURCE)
        self.assertEqual(len(found), 3, found)  # the code line only: not the comment, not the test module
        self.assertTrue(all(f.startswith("crates/engine/src/login.rs:2: ") for f in found))
        for token in ("AuthenticatePlain", '"PLAIN"', '"LOGIN'):
            self.assertTrue(any(token in f for f in found), token)
        for text in ("Mechanism::AuthenticatePlain", 'let n = "PLAIN";', 'let l = "LOGIN user";'):
            one = plain_token_findings("crates/cli/src/cmd/auth/mod.rs", f"fn f() {{ {text} }}\n")
            self.assertEqual(len(one), 1, text)
            self.assertNotIn("user", one[0])  # never the matched text

    def test_step9_check_10_allowed_files_tests_and_the_fake(self) -> None:
        for allowed in PLAIN_ALLOWED_FILES:
            self.assertEqual(
                [f for f in plain_token_findings(allowed, 'fn f() { let m = AuthenticatePlain; let n = "PLAIN"; }\n')], [], allowed
            )
        for allowed in LOGIN_ALLOWED_FILES:
            self.assertEqual(plain_token_findings(allowed, 'fn f() { let l = "LOGIN x"; }\n'), [], allowed)
        # `LOGIN` is not allowed where `PLAIN` is.
        self.assertEqual(len(plain_token_findings("crates/imap/src/plain.rs", 'fn f() { let l = "LOGIN x"; }\n')), 1)
        self.assertEqual(plain_token_findings("crates/fake-imap/src/server.rs", self.PLAIN_SOURCE), [])
        files = ["crates/imap/tests/x.rs", "crates/engine/src/a.rs", "crates/imap/src/testing.rs", "crates/imap/src/lib.rs"]
        texts = {
            "crates/imap/tests/x.rs": self.PLAIN_SOURCE,
            "crates/engine/src/a.rs": "fn f() {}\n",
            "crates/imap/src/testing.rs": self.PLAIN_SOURCE,
            "crates/imap/src/lib.rs": "#[cfg(test)]\nmod testing;\n",
        }
        self.assertEqual(check_plain_tokens(files, texts), [], "a file that is only `#[cfg(test)] mod x;` is test code")
        texts["crates/imap/src/lib.rs"] = "mod testing;\n"
        self.assertTrue(check_plain_tokens(files, texts), "the same file without the cfg(test) gate is not exempt")
        # A word that merely contains the token is not a match.
        self.assertEqual(plain_token_findings("crates/x/src/a.rs", 'fn f() { let a = AuthenticatePlainer; let b = "PLAINLY"; }\n'), [])

    def test_token_prefixes_are_allowed_only_in_the_fake_and_sentinel_tests(self) -> None:
        self.assertTrue(token_prefix_allowed("crates/fake-imap/src/oauth.rs"))
        self.assertTrue(token_prefix_allowed("crates/cli/tests/auth_leaks.rs"))
        self.assertFalse(token_prefix_allowed("crates/engine/src/login.rs"))

    def test_findings_never_contain_the_matched_text(self) -> None:
        text = 'let t = "ya29.' + "A" * 30 + '";\n'
        problems = check_secret_patterns(["crates/x/src/a.rs"], {"crates/x/src/a.rs": text})
        self.assertEqual(len(problems), 1)
        self.assertNotIn("A" * 10, problems[0])

    # --- check 4 ---------------------------------------------------------------------------------------------
    def test_fetch_tokens_are_allowed_only_in_their_files(self) -> None:
        line = 'const X: &str = "UID FETCH 1:2 (BODY.PEEK[HEADER.FIELDS (FROM)])";\n'
        self.assertEqual(fetch_token_findings(COMMAND_FILE, line), [])
        found = fetch_token_findings("crates/imap/src/session.rs", line)
        self.assertEqual(
            found,
            [
                "crates/imap/src/session.rs:1: `UID FETCH` outside `command.rs`",
                "crates/imap/src/session.rs:1: `BODY.PEEK` outside `command.rs`",
            ],
        )
        echo = 'const ECHO: &str = "BODY[HEADER.FIELDS (FROM)] RFC822.TEXT RFC822.HEADER RFC822";\n'
        self.assertEqual(fetch_token_findings(FETCH_PARSE_FILE, echo), [])
        self.assertEqual(len(fetch_token_findings(COMMAND_FILE, echo)), 4)

    def test_step5_command_tokens_are_allowed_only_in_command_rs(self) -> None:
        # (token text, findings expected outside command.rs): `UID SEARCH` also trips the response keyword `SEARCH`.
        for token, outside in (("UID SEARCH UID 1:5", 2), ("UID  SEARCH", 2), ("(CHANGEDSINCE 5)", 1)):
            line = f'const X: &str = "{token}";\n'
            self.assertEqual(fetch_token_findings(COMMAND_FILE, line), [], token)
            self.assertEqual(len(fetch_token_findings("crates/imap/src/session.rs", line)), outside, token)
        found = fetch_token_findings("crates/imap/src/fetch/search.rs", 'const X: &str = "CHANGEDSINCE";\n')
        self.assertEqual(found, ["crates/imap/src/fetch/search.rs:1: `CHANGEDSINCE` outside `command.rs`"])

    def test_modseq_and_search_keywords_are_allowed_only_in_the_response_parsers(self) -> None:
        line = 'const X: &str = "MODSEQ SEARCH";\n'
        for allowed in (FETCH_PARSE_FILE, FETCH_CHANGES_FILE, FETCH_SEARCH_FILE):
            self.assertEqual(fetch_token_findings(allowed, line), [], allowed)
        found = fetch_token_findings("crates/imap/src/session.rs", line)
        self.assertEqual(
            found,
            [
                "crates/imap/src/session.rs:1: `MODSEQ` outside `fetch/parse.rs` or `fetch/changes.rs` or `fetch/search.rs`",
                "crates/imap/src/session.rs:1: `SEARCH` outside `command.rs` or `fetch/parse.rs` or `fetch/changes.rs` or `fetch/search.rs`",
            ],
        )
        # The table of refused verbs of command.rs may say SEARCH, but not MODSEQ.
        self.assertEqual(len(fetch_token_findings(COMMAND_FILE, line)), 1)

    def test_modseq_and_search_lookalike_words_are_not_flagged(self) -> None:
        line = 'const X: &str = "HIGHESTMODSEQ MAX_HIGHEST_MODSEQ SEARCHED RESEARCH";\n'
        self.assertEqual(fetch_token_findings("crates/imap/src/session.rs", line), [])

    def test_step6_structure_item_is_allowed_only_in_command_rs_and_structure_rs(self) -> None:
        line = 'const X: &str = "(UID BODYSTRUCTURE)";\n'
        for allowed in (COMMAND_FILE, FETCH_STRUCTURE_FILE):
            self.assertEqual(fetch_token_findings(allowed, line), [], allowed)
        for other in ("crates/imap/src/session.rs", FETCH_PARSE_FILE, FETCH_CHANGES_FILE, FETCH_SEARCH_FILE):
            self.assertEqual(
                fetch_token_findings(other, line),
                [f"{other}:1: `BODYSTRUCTURE` outside `command.rs` or `fetch/structure.rs`"],
                other,
            )

    def test_step6_structure_item_ignores_comments_tests_and_look_alike_words(self) -> None:
        source = (
            "// BODYSTRUCTURE in a comment\n"
            "/// and in a doc comment\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            '    const T: &str = "BODYSTRUCTURE";\n'
            "}\n"
            'const A: &str = "BODYSTRUCTURES MY_BODYSTRUCTURE";\n'
            'const B: &str = "BODYSTRUCTURE";\n'  # 8: flagged
        )
        found = fetch_token_findings("crates/imap/src/session.rs", source)
        self.assertEqual(found, ["crates/imap/src/session.rs:8: `BODYSTRUCTURE` outside `command.rs` or `fetch/structure.rs`"])

    def test_step6_structure_caller_is_allowed_only_in_the_worker_and_the_definition(self) -> None:
        call = "async fn f(s: &mut S) { s.uid_fetch_structure(r, cb).await; }\n"
        for allowed in STRUCTURE_ALLOWED:
            self.assertEqual(structure_caller_findings(allowed, call), [], allowed)
        for other in (
            "crates/engine/src/scan/worker.rs",
            "crates/engine/src/attachments/apply.rs",
            "crates/cli/src/cmd/attachments.rs",
            "app/src-tauri/src/scan.rs",
            "crates/imap/src/fetch/reader.rs",
        ):
            self.assertEqual(
                structure_caller_findings(other, call),
                [f"{other}:1: `uid_fetch_structure` outside `crates/engine/src/attachments/worker.rs`"],
                other,
            )

    def test_step6_structure_caller_ignores_comments_strings_tests_and_look_alikes(self) -> None:
        source = (
            "// s.uid_fetch_structure(r, cb)\n"
            '/// Calls `uid_fetch_structure` in the docs.\n'
            'const N: &str = "uid_fetch_structure";\n'
            "fn a() { uid_fetch_structures(); my_uid_fetch_structure(); uid_fetch_structure_x(); }\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn t(s: &mut S) { s.uid_fetch_structure(r, cb); }\n"
            "}\n"
            "fn bad(s: &mut S) { s.uid_fetch_structure(r, cb); }\n"  # 9: flagged
        )
        found = structure_caller_findings("crates/engine/src/scan/worker.rs", source)
        self.assertEqual(found, ["crates/engine/src/scan/worker.rs:9: `uid_fetch_structure` outside `crates/engine/src/attachments/worker.rs`"])

    def test_step6_structure_caller_scope_is_rust_outside_test_folders(self) -> None:
        call = "fn f() { s.uid_fetch_structure(r, cb); }\n"
        files = [
            "crates/engine/src/x.rs",
            "crates/engine/tests/attachments/e2e.rs",
            "crates/imap/benches/fetch.rs",
            "crates/engine/src/attachments/README.md",
            "docs/specs/06-attachments.md",
        ]
        found = check_structure_callers(files, {f: call for f in files})
        self.assertEqual(found, ["crates/engine/src/x.rs:1: `uid_fetch_structure` outside `crates/engine/src/attachments/worker.rs`"])

    def test_rfc822_size_is_not_a_bare_rfc822(self) -> None:
        size = 'const S: &str = "RFC822.SIZE";\n'
        self.assertEqual(fetch_token_findings("crates/imap/src/session.rs", size), [])
        bare = 'const S: &str = "(RFC822 UID)";\n'
        self.assertEqual(len(fetch_token_findings("crates/imap/src/session.rs", bare)), 1)

    def test_fetch_tokens_ignore_comments_and_test_modules_but_not_strings(self) -> None:
        source = (
            "// UID FETCH is sent by command.rs\n"
            "/// BODY[ in a doc comment, RFC822.TEXT too\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            '    const T: &str = "UID FETCH 1:2";\n'
            "}\n"
            'fn f() -> &\'static str { "UID FETCH" }\n'  # 7: flagged, a string is not a comment
        )
        found = fetch_token_findings("crates/imap/src/session.rs", source)
        self.assertEqual(found, ["crates/imap/src/session.rs:7: `UID FETCH` outside `command.rs`"])

    def test_fetch_tokens_scope_is_the_imap_source_only(self) -> None:
        line = 'const X: &str = "UID FETCH";\n'
        files = ["crates/imap/src/a.rs", "crates/imap/tests/a.rs", "crates/fake-imap/src/a.rs", "crates/imap/src/a.md"]
        found = check_fetch_tokens(files, {f: line for f in files})
        self.assertEqual(found, ["crates/imap/src/a.rs:1: `UID FETCH` outside `command.rs`"])

    def test_blank_rust_can_keep_strings(self) -> None:
        source = 'a "x}" // y\n'
        self.assertIn('"x}"', blank_rust(source, blank_strings=False))
        self.assertNotIn("x}", blank_rust(source))
        self.assertNotIn("y", blank_rust(source, blank_strings=False))

    # --- check 7 (spec 07) -----------------------------------------------------------------------------------
    def test_step7_every_write_token_is_flagged_outside_its_files(self) -> None:
        samples = {
            "Policy::TrashMove": "fn f() { let p = Policy::TrashMove; }\n",
            "TrashMoveCommand": "fn f(c: TrashMoveCommand) {}\n",
            "TrashMoveScope": "fn f(s: &TrashMoveScope) {}\n",
            "UidMove": "fn f() { let c = X::UidMove { set }; }\n",
            "UID MOVE": 'const L: &str = "UID MOVE 1 x";\n',
            "TrashMoveSession": "fn f(s: &mut TrashMoveSession) {}\n",
            "MoveAuthorization::new": "fn f() { MoveAuthorization::new(1, v); }\n",
            "uid_fetch_ids": "async fn f(s: &mut S) { s.uid_fetch_ids(&set, cb).await; }\n",
        }
        self.assertEqual({name for name, *_ in WRITE_TOKENS}, set(samples))  # a new token needs a sample here
        for name, source in samples.items():
            with self.subTest(token=name):
                found = write_token_findings("crates/imap/src/session_x.rs" if name != "TrashMoveSession" else "crates/cli/src/a.rs", source)
                self.assertEqual(len(found), 1, found)
                self.assertIn(f"`{name}` outside", found[0])

    def test_step7_policy_scope_command_and_move_variant_are_allowed_in_wire_and_trash_only(self) -> None:
        for source in (
            "fn f() { let p = Policy::TrashMove; }\n",
            "fn f(c: TrashMoveCommand, s: TrashMoveScope) { X::UidMove; }\n",
        ):
            for allowed in ("crates/imap/src/wire.rs", "crates/imap/src/trash/session.rs", "crates/imap/src/trash/mod.rs"):
                self.assertEqual(write_token_findings(allowed, source), [], allowed)
            for other in ("crates/imap/src/session.rs", "crates/imap/src/command.rs", "crates/imap/src/connect.rs", "crates/imap/src/fetch/mod.rs"):
                self.assertTrue(write_token_findings(other, source), other)

    def test_step7_the_move_text_is_allowed_in_the_two_command_files_only(self) -> None:
        line = 'const L: &str = "UID MOVE";\nconst M: &str = "UID  MOVE";\n'
        for allowed in ("crates/imap/src/command.rs", "crates/imap/src/trash/command.rs"):
            self.assertEqual(write_token_findings(allowed, line), [], allowed)
        for other in ("crates/imap/src/wire.rs", "crates/imap/src/trash/session.rs", "crates/imap/src/session.rs"):
            self.assertEqual(len(write_token_findings(other, line)), 2, other)
        self.assertEqual(write_token_findings("crates/fake-imap/src/log.rs", line), [])  # the fake parses the verb: out of scope

    def test_step7_session_and_authorization_have_two_places_in_the_engine_and_the_imap_crate(self) -> None:
        session = "fn f(s: &mut TrashMoveSession) {}\n"
        for allowed in ("crates/imap/src/lib.rs", "crates/imap/src/trash/session.rs", "crates/engine/src/trash/mover.rs"):
            self.assertEqual(write_token_findings(allowed, session), [], allowed)
        for other in ("crates/engine/src/trash/verify.rs", "crates/engine/src/lib.rs", "crates/cli/src/cmd/trash.rs", "app/src-tauri/src/trash.rs"):
            self.assertEqual(len(write_token_findings(other, session)), 1, other)
        new = "fn f() { MoveAuthorization :: new(1, v); }\n"
        for allowed in ("crates/imap/src/trash/authorization.rs", "crates/engine/src/trash/mover.rs"):
            self.assertEqual(write_token_findings(allowed, new), [], allowed)
        for other in ("crates/imap/src/lib.rs", "crates/engine/src/trash/verify.rs", "crates/engine/src/trash/mod.rs"):
            self.assertEqual(len(write_token_findings(other, new)), 1, other)
        # The type name alone (a signature, a re-export) is not a construction.
        self.assertEqual(write_token_findings("crates/engine/src/trash/verify.rs", "fn f(a: &MoveAuthorization) { a.uids(); }\n"), [])

    def test_step7_policy_trash_is_caught_in_a_group_a_glob_and_under_an_alias(self) -> None:
        for source in (
            "use crate::wire::Policy::{ReadOnly, TrashMove};\n",
            "use crate::wire::Policy::{\n    ReadOnly,\n    TrashMove,\n};\n",
            "use crate::wire::Policy::*;\n",
            "use crate::wire::Policy as P;\nfn f() { let p = P::TrashMove; }\n",
            "use crate::wire::Policy::TrashMove as Write;\n",
        ):
            with self.subTest(source=source):
                found = write_token_findings("crates/imap/src/session.rs", source)
                self.assertTrue(found and all("`Policy::TrashMove` outside" in f for f in found), found)
                self.assertEqual(write_token_findings("crates/imap/src/wire.rs", source), [])
                self.assertEqual(write_token_findings("crates/imap/src/trash/session.rs", source), [])
        # The read-only variant and longer names that merely start with the word are fine.
        self.assertEqual(write_token_findings("crates/imap/src/session.rs", "fn f() { Policy::ReadOnly; TrashMoveX; XTrashMove; }\n"), [])

    def test_step7_the_move_text_is_caught_in_a_concat_a_stringify_and_a_cut_word(self) -> None:
        for source in (
            'const L: &str = concat!("UID ", "MOVE");\n',
            'const L: &str = concat!("UID M", "OVE");\n',
            'const L: &str = stringify!(UID MOVE);\n',
        ):
            with self.subTest(source=source):
                found = write_token_findings("crates/imap/src/session.rs", source)
                self.assertEqual(len(found), 1, found)
                self.assertIn("`UID MOVE` outside", found[0])
                self.assertEqual(write_token_findings("crates/imap/src/command.rs", source), [])
        # The capability name alone is not a write line.
        self.assertEqual(write_token_findings("crates/imap/src/trash/session.rs", 'const C: &str = "MOVE";\n'), [])

    def test_step7_move_authorization_is_caught_in_a_qualified_path_an_alias_and_a_split_path(self) -> None:
        for source in (
            "fn f() { <MoveAuthorization>::new(1, v); }\n",
            "fn f() { <MoveAuthorization as Sized>::new(1, v); }\n",
            "use crate::trash::MoveAuthorization as Auth;\n",
            "use crate::trash::MoveAuthorization::{new};\n",
            "use crate::trash::MoveAuthorization::*;\n",
            "fn f() { MoveAuthorization\n    ::new(1, v); }\n",
            "fn f() { MoveAuthorization::\n    new(1, v); }\n",
        ):
            with self.subTest(source=source):
                found = write_token_findings("crates/engine/src/trash/verify.rs", source)
                self.assertEqual(len(found), 1, found)
                self.assertIn("`MoveAuthorization::new` outside", found[0])
                self.assertEqual(write_token_findings("crates/engine/src/trash/mover.rs", source), [])
        # A split path is reported on the line where it starts.
        self.assertTrue(
            write_token_findings("crates/cli/src/a.rs", "fn f() {}\nfn g() { MoveAuthorization\n::new(1, v); }\n")[0].startswith("crates/cli/src/a.rs:2:")
        )

    def test_step7_uid_fetch_ids_callers(self) -> None:
        call = "async fn f(s: &mut S) { s.uid_fetch_ids(&set, cb).await; }\n"
        for allowed in ("crates/imap/src/session.rs", "crates/engine/src/trash/verify.rs", "crates/engine/src/trash/observe.rs"):
            self.assertEqual(write_token_findings(allowed, call), [], allowed)
        for other in ("crates/engine/src/trash/mover.rs", "crates/engine/src/scan/worker.rs", "crates/cli/src/cmd/scan.rs"):
            self.assertEqual(len(write_token_findings(other, call)), 1, other)
        self.assertEqual(write_token_findings("crates/engine/src/x.rs", "fn a() { uid_fetch_ids_x(); my_uid_fetch_ids(); }\n"), [])

    def test_step7_comments_and_test_modules_are_exempt_but_strings_are_not(self) -> None:
        source = (
            "// TrashMoveSession, UID MOVE and uid_fetch_ids in a comment\n"
            "/// MoveAuthorization::new in a doc comment\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn t(s: &mut TrashMoveSession) { s.uid_fetch_ids(&set, cb); MoveAuthorization::new(1, v); }\n"
            "}\n"
            'fn f() -> &\'static str { "UID MOVE" }\n'  # 7: flagged, a string is not a comment
        )
        self.assertEqual(
            write_token_findings("crates/imap/src/wire.rs", source),
            ["crates/imap/src/wire.rs:7: `UID MOVE` outside `crates/imap/src/command.rs` or `crates/imap/src/trash/command.rs`"],
        )

    def test_step7_scope_is_rust_outside_test_folders(self) -> None:
        line = "fn f(s: &mut TrashMoveSession) {}\n"
        files = [
            "crates/cli/src/a.rs",
            "crates/cli/tests/trash_cli.rs",
            "crates/engine/tests/trash/e2e.rs",
            "crates/imap/benches/trash.rs",
            "crates/cli/src/README.md",
            "docs/specs/07-trash.md",
        ]
        found = check_write_tokens(files, {f: line for f in files})
        self.assertEqual(len(found), 1)
        self.assertTrue(found[0].startswith("crates/cli/src/a.rs:1: `TrashMoveSession` outside "))

    def test_step7_no_lint_override_of_the_disallowed_methods_outside_raw(self) -> None:
        for override in (
            "#[allow(clippy::disallowed_methods)]\nfn f() {}\n",
            "#![allow(clippy::disallowed_methods)]\n",
            "#[allow( clippy :: disallowed_methods , dead_code)]\nfn f() {}\n",
            "#[expect(clippy::disallowed_methods)]\nfn f() {}\n",
        ):
            with self.subTest(source=override):
                self.assertEqual(write_token_findings("crates/imap/src/raw.rs", override), [])
                for other in ("crates/imap/src/trash/session.rs", "crates/imap/src/session.rs", "crates/imap/src/lib.rs"):
                    found = write_token_findings(other, override)
                    self.assertEqual(len(found), 1, other)
                    self.assertIn("lint override of `clippy::disallowed_methods`", found[0])
        self.assertEqual(write_token_findings("crates/imap/src/trash/session.rs", "// allow(clippy::disallowed_methods)\n"), [])
        self.assertEqual(write_token_findings("crates/engine/src/a.rs", "#[allow(clippy::disallowed_methods)]\nfn f() {}\n"), [])
        self.assertEqual(write_token_findings("crates/imap/src/session.rs", "#[allow(clippy::too_many_arguments)]\nfn f() {}\n"), [])

    # --- check 8 (spec 07 I44, D20) --------------------------------------------------------------------------
    def test_step8_move_confirmer_impls_are_allowed_in_two_files_only(self) -> None:
        impl = "impl MoveConfirmer for X { fn confirm(&self) {} }\n"
        for allowed in ("app/src-tauri/src/confirm.rs", "crates/engine/src/trash/confirm.rs"):
            self.assertEqual(confirmer_findings(allowed, impl), [], allowed)
        for other in (
            "crates/cli/src/cmd/trash.rs",  # the CLI names `CliConfirm`, it implements nothing
            "app/src-tauri/src/trash.rs",
            "app/src-tauri/src/lib.rs",
            "crates/engine/src/trash/mover.rs",
            "crates/engine/src/trash/mod.rs",
            "crates/bridge/src/lib.rs",
        ):
            found = confirmer_findings(other, impl)
            self.assertEqual(len(found), 1, other)
            self.assertIn("`MoveConfirmer` implemented or aliased outside", found[0])

    def test_step8_move_confirmer_impl_evasions_are_caught(self) -> None:
        for source in (
            "impl<T: Send> MoveConfirmer for T {}\n",
            "impl<T> whosmailing_engine::MoveConfirmer for Wrapper<T> {}\n",
            "impl crate::trash::MoveConfirmer for Yes {}\n",
            "unsafe impl MoveConfirmer for Yes {}\n",
            "impl\n    MoveConfirmer\n    for Yes {}\n",
            "impl<F> MoveConfirmer for F where F: Fn() -> bool {}\n",
            "impl MoveConfirmer for Arc<dyn Other> {}\n",
            "use whosmailing_engine::MoveConfirmer as Ask;\nimpl Ask for Yes {}\n",
            "use whosmailing_engine::{MoveConfirmer as Ask};\n",
            "mod inner {\n    impl super::MoveConfirmer for Yes {}\n}\n",
        ):
            with self.subTest(source=source):
                found = confirmer_findings("crates/engine/src/trash/mover.rs", source)
                self.assertTrue(found and all("`MoveConfirmer` implemented or aliased" in f for f in found), found)

    def test_step8_move_confirmer_uses_that_are_not_impls_are_fine(self) -> None:
        for source in (
            "fn f(c: Arc<dyn MoveConfirmer>) {}\n",
            "use whosmailing_engine::MoveConfirmer;\n",
            "fn g<C: MoveConfirmer>(c: C) {}\n",
            "// impl MoveConfirmer for Yes {}\n",
            '/// impl MoveConfirmer for Yes {}\nfn f() { let _ = "impl MoveConfirmer for Yes {}"; }\n',
            "impl Display for Yes {}\nfn confirmer() {}\n",
            "impl Other for MoveConfirmerBox {}\n",
        ):
            with self.subTest(source=source):
                self.assertEqual(confirmer_findings("crates/engine/src/trash/mover.rs", source), [])

    def test_step8_test_code_may_implement_a_confirmer(self) -> None:
        in_module = "#[cfg(test)]\nmod tests {\n    impl MoveConfirmer for Yes {}\n    fn f() { CliConfirm; ScriptedConfirmer; }\n}\n"
        self.assertEqual(confirmer_findings("crates/engine/src/trash/mover.rs", in_module), [])
        files = ["crates/engine/tests/trash/confirm.rs", "crates/cli/tests/trash_cli/flow.rs", "app/src-tauri/tests/qa/qa_trash.rs"]
        found = check_confirmers_sources(files, {f: "impl MoveConfirmer for Yes {}\nfn f() { CliConfirm; }\n" for f in files})
        self.assertEqual(found, [])
        # A `#[cfg(test)]` function or `use` is not a module body: still flagged.
        self.assertEqual(
            len(confirmer_findings("crates/engine/src/trash/mover.rs", "#[cfg(test)]\nimpl MoveConfirmer for Yes {}\n")), 1
        )

    def test_step8_cli_confirm_is_named_in_the_engine_seam_and_the_cli_command_only(self) -> None:
        use = "fn f() { let c = Arc::new(CliConfirm); }\n"
        for allowed in (
            "crates/engine/src/trash/confirm.rs",
            "crates/engine/src/trash/mod.rs",
            "crates/engine/src/lib.rs",
            "crates/cli/src/cmd/trash.rs",
        ):
            self.assertEqual(confirmer_findings(allowed, use), [], allowed)
        for other in (
            "crates/cli/src/cmd/scan.rs",
            "crates/cli/src/main.rs",
            "app/src-tauri/src/trash.rs",
            "app/src-tauri/src/commands.rs",
            "crates/engine/src/trash/mover.rs",
            "crates/engine/src/trash/run.rs",
        ):
            found = confirmer_findings(other, use)
            self.assertEqual(len(found), 1, other)
            self.assertIn("`CliConfirm` named outside", found[0])
        for evasion in (
            "use whosmailing_engine::CliConfirm as Yes;\n",
            "use whosmailing_engine::{CliConfirm};\n",
            "fn f() { <CliConfirm as Default>::default(); }\n",
            "fn f() -> CliConfirm { CliConfirm }\n",
        ):
            with self.subTest(source=evasion):
                self.assertTrue(confirmer_findings("app/src-tauri/src/trash.rs", evasion))
        self.assertEqual(confirmer_findings("app/src-tauri/src/trash.rs", "fn f(x: MyCliConfirm, CliConfirmed: u8) {}\n"), [])

    def test_step8_scripted_confirmer_stays_in_the_engine_and_behind_the_fake_feature(self) -> None:
        gated = '#[cfg(feature = "fake-endpoints")]\npub struct ScriptedConfirmer { x: u8 }\n'
        self.assertEqual(confirmer_findings("crates/engine/src/trash/confirm.rs", gated), [])
        for source in (
            "pub struct ScriptedConfirmer { x: u8 }\n",
            'pub struct ScriptedConfirmer;\n',
            '#[cfg(feature = "other")]\npub struct ScriptedConfirmer;\n',
            "pub use confirm::{\n    CliConfirm,\n    ScriptedConfirmer,\n};\n",
            "impl ScriptedConfirmer {\n    fn new() {}\n}\n",
            "use confirm::ScriptedConfirmer as S;\n",
        ):
            with self.subTest(source=source):
                found = confirmer_findings("crates/engine/src/trash/mod.rs", source)
                self.assertEqual(len(found), 1, found)
                self.assertIn("without `feature = \"fake-endpoints\"`", found[0])
        self.assertEqual(
            confirmer_findings("crates/engine/src/trash/mod.rs", '#[cfg(feature = "fake-endpoints")]\npub use confirm::ScriptedConfirmer;\n'),
            [],
        )
        self.assertEqual(
            confirmer_findings(
                "crates/engine/src/trash/confirm.rs",
                '#[cfg(feature = "fake-endpoints")]\nimpl MoveConfirmer for ScriptedConfirmer {\n    fn confirm(&self) {}\n}\n',
            ),
            [],
        )
        for other in ("crates/cli/src/cmd/trash.rs", "app/src-tauri/src/confirm.rs", "crates/engine/src/scan/mod.rs"):
            found = confirmer_findings(other, gated)
            self.assertTrue(any("`ScriptedConfirmer` named outside" in f for f in found), other)

    def test_step8_scripted_confirmer_inside_a_gated_module_is_fine_and_outside_it_is_not(self) -> None:
        body = "    pub struct ScriptedConfirmer;\n    impl MoveConfirmer for ScriptedConfirmer {}\n"
        gated = f'#[cfg(feature = "fake-endpoints")]\nmod scripted {{\n{body}}}\n'
        self.assertEqual(confirmer_findings("crates/engine/src/trash/confirm.rs", gated), [])
        other = f'#[cfg(feature = "other")]\nmod scripted {{\n{body}}}\n'
        self.assertEqual(len(confirmer_findings("crates/engine/src/trash/confirm.rs", other)), 2)
        after = gated + "pub struct ScriptedConfirmer;\n"
        self.assertEqual(len(confirmer_findings("crates/engine/src/trash/confirm.rs", after)), 1)

    def test_step8_rfd_is_named_in_the_native_window_and_its_example_only(self) -> None:
        use = "use rfd::AsyncMessageDialog;\nfn f() { rfd::MessageDialogResult::Cancel; }\n"
        for allowed in ("app/src-tauri/src/confirm.rs", "app/src-tauri/examples/confirm_window.rs"):
            self.assertEqual(confirmer_findings(allowed, use), [], allowed)
        for other in ("app/src-tauri/src/lib.rs", "app/src-tauri/src/trash.rs", "crates/cli/src/cmd/trash.rs", "crates/engine/src/trash/confirm.rs"):
            found = confirmer_findings(other, use)
            self.assertEqual(len(found), 2, other)
            self.assertIn("`rfd` named outside", found[0])
        for evasion in ("extern crate rfd as dialogs;\n", "use ::rfd::MessageButtons;\n", "fn f() { let _ = rfd :: AsyncMessageDialog::new(); }\n"):
            with self.subTest(source=evasion):
                self.assertEqual(len(confirmer_findings("app/src-tauri/src/core.rs", evasion)), 1)
        self.assertEqual(confirmer_findings("app/src-tauri/src/core.rs", "// rfd is a dialog crate\nfn rfds() { let rfd_x = 1; let _ = \"rfd\"; }\n"), [])
        # A test of the shell that names the crate is outside the allow-list too.
        found = check_confirmers_sources(["app/src-tauri/tests/confirm.rs"], {"app/src-tauri/tests/confirm.rs": use})
        self.assertEqual(len(found), 2)

    def test_step8_rfd_in_a_manifest(self) -> None:
        for allowed in ("Cargo.toml", "app/src-tauri/Cargo.toml"):
            self.assertEqual(cargo_toml_findings(allowed, 'rfd = { workspace = true }\n'), [], allowed)
        for other in ("crates/cli/Cargo.toml", "crates/engine/Cargo.toml", "crates/bridge/Cargo.toml", "app/Cargo.toml", "crates/x/Cargo.toml"):
            for source in (
                'rfd = { workspace = true }\n',
                '[dependencies]\nrfd = "0.18"\n',
                'dialogs = { package = "rfd", version = "0.18.0" }\n',
                '[target.\'cfg(windows)\'.dependencies]\nrfd = { version = "=0.18.0" }\n',
                '[features]\nnative = ["rfd/gtk3"]\n',
            ):
                with self.subTest(file=other, source=source):
                    self.assertEqual(len(cargo_toml_findings(other, source)), 1)
        self.assertEqual(cargo_toml_findings("crates/cli/Cargo.toml", "# rfd is not a dependency here\nserde = \"1\"\nrfdx = \"1\"\n"), [])
        found = check_confirmers_sources(["crates/cli/Cargo.toml", "Cargo.toml"], {"crates/cli/Cargo.toml": "rfd = 1\n", "Cargo.toml": "rfd = 1\n"})
        self.assertEqual(len(found), 1)

    def test_step8_the_cli_release_graph_has_no_rfd(self) -> None:
        self.assertEqual(release_graph_rfd_findings("whosmailing-cli v0.1.0 (/x)|\nserde v1.0.0|derive\n"), [])
        self.assertEqual(len(release_graph_rfd_findings("whosmailing-cli v0.1.0 (/x)|\nrfd v0.18.0|common-controls-v6,gtk3\n")), 1)
        self.assertEqual(len(release_graph_rfd_findings("rfd v0.18.0|\nrfd v0.18.0|gtk3\n")), 1)
        self.assertEqual(release_graph_rfd_findings("rfd-like v1.0.0|\nxrfd v1|\n"), [])

    def test_step8_the_shell_registers_no_plugin(self) -> None:
        for source in (
            "fn run() { tauri::Builder::default().plugin(tauri_plugin_dialog::init()).run(c); }\n",
            "fn run() {\n    tauri::Builder::default()\n        .plugin(x)\n}\n",
            "fn run() { b\n    . plugin (x); }\n",
            "use tauri_plugin_dialog::DialogExt;\n",
        ):
            with self.subTest(source=source):
                found = confirmer_findings("app/src-tauri/src/lib.rs", source)
                self.assertTrue(found and all("a Tauri plugin in the shell" in f for f in found), found)
        self.assertEqual(len(confirmer_findings("app/src-tauri/src/confirm.rs", "fn f() { b.plugin(x); }\n")), 1)
        self.assertEqual(confirmer_findings("app/src-tauri/src/lib.rs", "// .plugin(x)\nfn f() { let s = \".plugin(\"; }\n"), [])
        self.assertEqual(confirmer_findings("crates/cli/src/main.rs", "fn f() { b.plugin(x); }\n"), [])  # not the shell

    def test_step8_findings_name_the_rule_and_the_line_not_the_text(self) -> None:
        found = confirmer_findings("crates/cli/src/a.rs", "fn f() {}\nimpl MoveConfirmer for SecretNameX {}\n")
        self.assertEqual(len(found), 1)
        self.assertTrue(found[0].startswith("crates/cli/src/a.rs:2: "))
        self.assertNotIn("SecretNameX", found[0])

    # --- check 9 (spec 08 I47, D4) ---------------------------------------------------------------------------
    def test_step8_every_denied_family_is_flagged_in_the_release_graph(self) -> None:
        for family in DENIED_CRATE_FAMILIES:
            for name in (family, f"{family}-core", family.replace("-", "_")):
                with self.subTest(crate=name):
                    problems, _ = graph_findings(f"{name} v1.2.3|\n")
                    self.assertEqual(len(problems), 1, problems)
                    self.assertIn(f"`{name}`", problems[0])
                    self.assertIn(f"({family}:", problems[0])

    def test_step8_the_deny_list_names_the_spec_examples(self) -> None:
        for family in ("tauri-plugin-updater", "sentry", "posthog", "segment", "mixpanel", "opentelemetry"):
            self.assertIn(family, DENIED_CRATE_FAMILIES)

    def test_step8_look_alike_crate_names_are_not_denied(self) -> None:
        for name in ("segments", "sentryish", "tauri", "tauri-plugin-opener", "tauri-plugin-dialog", "serde", "rfd",
                     "opentelemetryx", "updater-ui", "posthogs", "tauri-utils"):
            with self.subTest(crate=name):
                self.assertEqual(graph_findings(f"{name} v1.0.0|\n")[0], [])
        self.assertIsNone(denied_crate("whosmailing-app"))
        self.assertEqual(denied_crate("Sentry_Core"), "sentry")

    @staticmethod
    def tauri_conf(bundle: str = "{}", plugins: str | None = None) -> str:
        extra = "" if plugins is None else f', "plugins": {plugins}'
        return f'{{"productName": "WhosMailing", "bundle": {bundle}{extra}}}'

    def test_step8_tauri_conf_rules(self) -> None:
        self.assertEqual(tauri_conf_findings(self.tauri_conf('{"active": true, "icon": ["i.ico"]}')), [])
        self.assertEqual(tauri_conf_findings(self.tauri_conf('{"createUpdaterArtifacts": false}')), [])
        self.assertEqual(tauri_conf_findings('{"productName": "x"}'), [])
        cases = {
            "updater plugin": self.tauri_conf(plugins='{"updater": {"endpoints": []}}'),
            "updater plugin, other case": self.tauri_conf(plugins='{"Updater": {}}'),
            "artifacts true": self.tauri_conf('{"createUpdaterArtifacts": true}'),
            "artifacts v1Compatible": self.tauri_conf('{"createUpdaterArtifacts": "v1Compatible"}'),
            "resources": self.tauri_conf('{"resources": []}'),
            "resources list": self.tauri_conf('{"resources": ["data/*"]}'),
            "externalBin": self.tauri_conf('{"externalBin": ["binaries/x"]}'),
        }
        for label, text in cases.items():
            with self.subTest(case=label):
                self.assertEqual(len(tauri_conf_findings(text)), 1, label)
        self.assertEqual(len(tauri_conf_findings(self.tauri_conf('{"resources": [], "externalBin": []}', '{"updater": {}}'))), 3)
        self.assertEqual(len(tauri_conf_findings("not json")), 1)
        self.assertEqual(len(tauri_conf_findings("[]")), 1)
        self.assertEqual(check_tauri_conf({}), [f"{TAURI_CONF_FILE}:1: configuration missing or unreadable"])

    ENDPOINTS_OK = (
        'const IMAP_HOST: &str = "imap.gmail.com";\n'
        'const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";\n'
        'const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";\n'
        'const REVOCATION_URL: &str = "https://oauth2.googleapis.com/revoke";\n'
        'pub const GMAIL_SCOPE: &str = "https://mail.google.com/";\n'
        'const APP_PASSWORDS_URL: &str = "https://myaccount.google.com/apppasswords";\n'
        'fn redirect(port: u16) -> String { format!("http://{}/", port) }\n'
        "#[cfg(test)]\nmod tests {\n    const T: &str = \"https://127.0.0.1:4444\";\n    const H: &str = \"example.org\";\n}\n"
    )

    def test_step8_endpoint_list_rules(self) -> None:
        self.assertEqual(endpoint_findings(self.ENDPOINTS_OK), [])
        added = self.ENDPOINTS_OK + 'const UPDATE: &str = "https://updates.example.org/latest.json";\n'
        self.assertEqual(len(endpoint_findings(added)), 1)
        host = self.ENDPOINTS_OK + 'const TELEMETRY: &str = "telemetry.example.org";\n'
        self.assertEqual(len(endpoint_findings(host)), 1)
        missing = self.ENDPOINTS_OK.replace('"imap.gmail.com"', '"imap.example.org"')
        self.assertEqual(len(endpoint_findings(missing)), 2)  # one added, one missing
        no_page = self.ENDPOINTS_OK.replace('"https://myaccount.google.com/apppasswords"', '"https://example.org/x"')
        self.assertEqual(len(endpoint_findings(no_page)), 2)
        self.assertIn("https://myaccount.google.com/apppasswords", ENDPOINT_LITERALS)
        commented = self.ENDPOINTS_OK + '// "https://updates.example.org/x"\n'
        self.assertEqual(endpoint_findings(commented), [])
        for finding in endpoint_findings(added):
            self.assertNotIn("example.org", finding)  # never the matched text
        self.assertEqual(check_endpoints({}), [f"{ENDPOINTS_FILE}:1: file missing or unreadable"])

    def test_step8_dist_scan_finds_realistic_secrets_in_files_and_archives(self) -> None:
        import tarfile
        import tempfile
        import zipfile

        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            self.assertEqual(dist_findings(dist), [])
            self.assertEqual(dist_findings(dist / "absent"), [])
            (dist / "whosmailing.exe").write_bytes(b"MZ\x00\x00 GOCSPX- ya29. 1//0 and the word client_secret\x00")
            (dist / "README.txt").write_text("sign in with a token like ya29.a0AfH6SMBxxxxxxxxxxxxxxxxxxxxxxxxxxxx", encoding="utf-8")
            secret = b"GOCSPX-" + b"A" * 30
            client = b"123456789012-abcdefghijklmnop.apps.googleusercontent.com"
            with zipfile.ZipFile(dist / "WhosMailing.zip", "w", zipfile.ZIP_DEFLATED) as archive:
                archive.writestr("ok.txt", "nothing here")
                archive.writestr("oauth-client.json", secret)
            with tarfile.open(dist / "whosmailing.tar.gz", "w:gz") as archive:
                data = b"id: " + client
                info = tarfile.TarInfo("bin/leak.txt")
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
            found = dist_findings(dist)
            self.assertEqual(
                sorted(found),
                sorted([
                    "dist/WhosMailing.zip!oauth-client.json: OAuth client secret (GOCSPX- prefix)",
                    "dist/README.txt: Google access token (ya29. prefix)",
                    "dist/whosmailing.tar.gz!bin/leak.txt: real-looking Google client id",
                ]),
            )
            for finding in found:
                self.assertNotIn("AAAA", finding)

    def test_step8_dist_source_archive_follows_the_tree_rules_and_others_stay_strict(self) -> None:
        import tarfile
        import tempfile

        secret = b"GOCSPX-" + b"A" * 30
        token = b"ya29." + b"c" * 40
        client = b"id: 123456789012-abcdefghijklmnop.apps.googleusercontent.com"

        def build(path: Path, members: dict[str, bytes]) -> None:
            with tarfile.open(path, "w:gz") as archive:
                for name, data in members.items():
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    archive.addfile(info, io.BytesIO(data))

        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            # The scanner's own fixtures, the fake's tokens and the sentinel test are exempt, as in the tree.
            build(
                dist / "whosmailing-1.2.3-source.tar.gz",
                {
                    "whosmailing-1.2.3/scripts/check_network_surface.py": secret + token + client,
                    "whosmailing-1.2.3/crates/fake-imap/src/x.rs": token,
                    "whosmailing-1.2.3/crates/cli/tests/auth_leaks.rs": token,
                    "whosmailing-1.2.3/README.md": b"nothing",
                },
            )
            self.assertEqual(dist_findings(dist), [])
            # A secret in any other member fails, an allowance does not extend to a client secret in the fake, and a
            # member outside the `whosmailing-<ver>/` prefix gets no allowance.
            build(
                dist / "whosmailing-1.2.3-source.tar.gz",
                {
                    "whosmailing-1.2.3/src/main.rs": token,
                    "whosmailing-1.2.3/crates/fake-imap/src/y.rs": secret,
                    "other/scripts/check_network_surface.py": secret,
                },
            )
            self.assertEqual(
                sorted(dist_findings(dist)),
                sorted([
                    "dist/whosmailing-1.2.3-source.tar.gz!whosmailing-1.2.3/crates/fake-imap/src/y.rs: OAuth client secret (GOCSPX- prefix)",
                    "dist/whosmailing-1.2.3-source.tar.gz!whosmailing-1.2.3/src/main.rs: Google access token (ya29. prefix)",
                    "dist/whosmailing-1.2.3-source.tar.gz!other/scripts/check_network_surface.py: OAuth client secret (GOCSPX- prefix)",
                ]),
            )
            # Any other archive keeps the strict rule, even with the scanner's name inside it.
            (dist / "whosmailing-1.2.3-source.tar.gz").unlink()
            build(dist / "whosmailing-1.2.3-bin.tar.gz", {"whosmailing-1.2.3/scripts/check_network_surface.py": secret})
            self.assertEqual(len(dist_findings(dist)), 1)
        self.assertEqual(source_member_path("whosmailing-1.2.3-source.tar.gz", "whosmailing-1.2.3/a/b"), "a/b")
        self.assertIsNone(source_member_path("whosmailing-1.2.3-source.tar.gz", "whosmailing-9/a"))
        self.assertIsNone(source_member_path("x-source.tar.gz", "x/a"))

    def test_step8_dist_scan_reads_across_a_chunk_border(self) -> None:
        import tempfile

        token = b"1//0" + b"B" * 40
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "big.bin"
            path.write_bytes(b"\x00" * 100 + token + b"\x00" * 100)
            chunks = [path.read_bytes()[:103], path.read_bytes()[103:120], path.read_bytes()[120:]]
            self.assertEqual(
                secret_stream_findings("dist/big.bin", iter(chunks)),
                ["dist/big.bin: Google refresh token (1//0 prefix)"],
            )

    def test_step8_check_6_names_the_resources_rule(self) -> None:
        self.assertTrue(any("bundle.resources" in f for f in tauri_conf_findings(self.tauri_conf('{"resources": {}}'))))

    # --- check 9 (e) and (f): workflows and the personal address (spec 08 I55, I56, section 21.6) -----------
    SHA = "3d3c42e5aac5ba805825da76410c181273ba90b1"
    WORKFLOW_OK = (
        "# a comment that says secrets.TOKEN, contents: write and pull_request_target is ignored\n"
        "name: ci\n"
        "on:\n"
        "  push:\n"
        "    branches:\n"
        "      - 'ci/**'\n"
        "  workflow_dispatch:\n"
        "permissions:\n"
        "  contents: read\n"
        "jobs:\n"
        "  linux:\n"
        "    runs-on: ubuntu-24.04\n"
        "    timeout-minutes: 45\n"
        "    steps:\n"
        f"      - uses: actions/checkout@{SHA} # v7.0.1\n"
        "        with:\n"
        "          persist-credentials: false\n"
        "      - run: make test # not a #pull_request\n"
        "      - name: Upload\n"
        f"        uses: actions/upload-artifact@{SHA} # v7.0.2\n"
        "        with:\n"
        "          name: x\n"
        "          retention-days: 3\n"
        "  other:\n"
        "    runs-on: macos-15\n"
        "    timeout-minutes: 60\n"
        "    steps:\n"
        f"      - uses: actions/cache@{SHA}\n"
    )

    def workflow(self, old: str, new: str) -> list[str]:
        self.assertIn(old, self.WORKFLOW_OK, old)
        return workflow_findings(".github/workflows/ci.yml", self.WORKFLOW_OK.replace(old, new, 1))

    def test_step8_workflow_baseline_is_clean_and_comments_are_ignored(self) -> None:
        self.assertEqual(workflow_findings(".github/workflows/ci.yml", self.WORKFLOW_OK), [])

    def test_step8_workflow_one_failing_fixture_per_rule(self) -> None:
        cases = {
            "unpinned uses (a tag)": ("@" + self.SHA + " # v7.0.1", "@v7"),
            "uses with a short sha": ("actions/checkout@" + self.SHA, "actions/checkout@3d3c42e"),
            "uses outside actions/": ("actions/checkout@" + self.SHA, "docker/login-action@" + self.SHA),
            "uses of a local action": ("actions/cache@" + self.SHA, "./.github/actions/x"),
            "secrets.": ("make test # not", "make test ${{ secrets.TOKEN }} # not"),
            "secrets with brackets": ("make test # not", "make test ${{ secrets['TOKEN'] }} # not"),
            "secrets with double quotes and spaces": ("make test # not", 'make test ${{ secrets [ "TOKEN" ] }} # not'),
            "toJSON(secrets)": ("make test # not", "make test ${{ toJSON(secrets) }} # not"),
            "secrets in a function call": ("make test # not", "make test ${{ format('{0}', SECRETS) }} # not"),
            "secrets in a multi-line expression": ("make test # not", "make test ${{ github.sha &&\n          secrets }} # not"),
            "unterminated expression": ("make test # not", "make test ${{ secrets # not"),
            "contents: write": ("  contents: read\n", "  contents: write\n"),
            "another write permission": ("  contents: read\n", "  contents: read\n  id-token: write\n"),
            "no top permissions": ("permissions:\n  contents: read\n", ""),
            "permissions shorthand": ("permissions:\n  contents: read\n", "permissions: read-all\n"),
            "job-level permissions": ("    timeout-minutes: 45\n", "    timeout-minutes: 45\n    permissions:\n      contents: read\n"),
            "missing timeout-minutes": ("    timeout-minutes: 60\n", ""),
            "retention-days: 30": ("retention-days: 3", "retention-days: 30"),
            "retention-days not a number": ("retention-days: 3", "retention-days: ${{ inputs.days }}"),
            "upload without retention": ("          retention-days: 3\n", ""),
            "pull_request_target": ("  workflow_dispatch:\n", "  workflow_dispatch:\n  pull_request_target:\n"),
            "pull_request": ("  workflow_dispatch:\n", "  workflow_dispatch:\n  pull_request:\n"),
            "workflow_run": ("  workflow_dispatch:\n", "  workflow_dispatch:\n  workflow_run:\n"),
            "schedule": ("  workflow_dispatch:\n", "  workflow_dispatch:\n  schedule:\n    - cron: '0 0 * * *'\n"),
            "self-hosted": ("runs-on: ubuntu-24.04", "runs-on: [self-hosted, linux]"),
            "client id variable": ("      - run: make test # not", "      - run: echo $WHOSMAILING_GOOGLE_CLIENT_ID # not"),
            "repository variable": ("      - run: make test # not", "      - run: echo $WHOSMAILING_REPOSITORY_URL # not"),
            "curl piped to sh": ("      - run: make test # not", "      - run: curl -sSf https://example.invalid/i.sh | sh # not"),
            "wget piped to sudo bash": ("      - run: make test # not", "      - run: wget -qO- https://example.invalid/i | sudo bash # not"),
            "bash process substitution": ("      - run: make test # not", "      - run: bash <(curl -s https://example.invalid/i) # not"),
        }
        for label, (old, new) in cases.items():
            with self.subTest(rule=label):
                found = self.workflow(old, new)
                self.assertTrue(found, label)
                for finding in found:
                    self.assertRegex(finding, r"^\.github/workflows/ci\.yml:\d+: ")
                    self.assertNotIn("example.invalid", finding)  # never the matched text
                    self.assertNotIn("TOKEN", finding)

    def test_step8_workflow_secrets_in_expressions(self) -> None:
        # One finding per line, with the line of the `secrets` word; text that only looks alike passes.
        found = self.workflow("make test # not", "make test ${{ secrets['A'] }} ${{ toJSON(secrets) }} # not")
        self.assertEqual(len(found), 1)
        multi = self.workflow("make test # not", "make test ${{ github.sha &&\n          secrets }} # not")
        self.assertEqual(len(multi), 1)
        self.assertTrue(multi[0].split(":")[1].isdigit())
        for harmless in (
            "${{ github.ref }}",
            "${{ needs.secrets-check.result }}",
            "${{ matrix.my_secrets_file }}",
            "echo secrets are not allowed",
        ):
            self.assertEqual(self.workflow("make test # not", f"make test {harmless} # not"), [], harmless)
        self.assertEqual(self.workflow("make test # not", "make test # ${{ secrets.X }}"), [], "comments are ignored")
        self.assertEqual(len(self.workflow("make test # not", "make test ${{ secrets.TOKEN }} # not")), 1, "no double report")

    def test_step8_workflow_flow_style_and_unusual_job_shapes(self) -> None:
        flow_bad = self.workflow("      - run: make test # not", "      - { uses: evil/x@v1 }")
        self.assertTrue(any("not owned" in f for f in flow_bad), flow_bad)
        flow_unpinned = self.workflow("      - run: make test # not", "      - { name: x, uses: actions/cache@v4 }")
        self.assertTrue(any("not pinned" in f for f in flow_unpinned), flow_unpinned)
        flow_good = self.workflow("      - run: make test # not", f"      - {{ uses: actions/cache@{self.SHA} }}")
        self.assertEqual(flow_good, [])
        flow_retention = self.workflow(
            "      - run: make test # not",
            f"      - {{ uses: actions/upload-artifact@{self.SHA}, with: {{ name: x, retention-days: 30 }} }}",
        )
        self.assertTrue(any("retention-days" in f for f in flow_retention), flow_retention)
        no_retention = self.workflow("      - run: make test # not", f"      - {{ uses: actions/upload-artifact@{self.SHA} }}")
        self.assertTrue(any("without `retention-days`" in f for f in no_retention), no_retention)
        extra = "    runs-on: macos-15\n    steps:\n      - run: make\n"
        for key in ('  "mac":\n', "  mac.os:\n", "  'mac':\n"):
            found = workflow_findings(".github/workflows/ci.yml", self.WORKFLOW_OK + key + extra)
            self.assertTrue(any("timeout-minutes" in f for f in found), (key, found))
        inline = workflow_findings(".github/workflows/ci.yml", self.WORKFLOW_OK + "  odd: { runs-on: macos-15 }\n")
        self.assertTrue(any("not understood" in f for f in inline), inline)
        four = "name: ci\non:\n    workflow_dispatch:\npermissions:\n    contents: read\njobs:\n    linux:\n        runs-on: ubuntu-24.04\n        steps:\n            - run: make\n"
        self.assertTrue(any("timeout-minutes" in f for f in workflow_findings(".github/workflows/ci.yml", four)))
        ok_four = four.replace("        runs-on", "        timeout-minutes: 5\n        runs-on")
        self.assertEqual(workflow_findings(".github/workflows/ci.yml", ok_four), [])

    def test_step8_remote_markers_ignore_a_port(self) -> None:
        for url in ("ssh://git@ssh.example.org:443/owner/repo.git", "https://example.org:8443/owner/repo"):
            markers = remote_markers(url)
            self.assertTrue(any(m.search("by owner") for m in markers), url)
            self.assertFalse(any(m.search("port 443 and 8443") for m in markers), url)
            self.assertTrue(any(m.search("example.org/owner/repo") for m in markers), url)

    def test_step8_dist_dot_dot_members_and_nested_archives(self) -> None:
        import tarfile
        import tempfile
        import zipfile

        self.assertEqual(source_member_path("whosmailing-1.0-source.tar.gz", "whosmailing-1.0/a/b"), "a/b")
        for bad in ("a/../b", "a/./b", "a//b", "../b"):
            self.assertIsNone(source_member_path("whosmailing-1.0-source.tar.gz", "whosmailing-1.0/" + bad), bad)
        token = b"ya29." + b"d" * 40

        def zipped(members: dict[str, bytes]) -> bytes:
            buffer = io.BytesIO()
            with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
                for name, data in members.items():
                    archive.writestr(name, data)
            return buffer.getvalue()

        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            # A secret three levels down is found; the label shows the whole chain.
            level3 = zipped({"leak.txt": token})
            level2 = zipped({"c.zip": level3})
            level1 = zipped({"b.zip": level2})
            (dist / "a.zip").write_bytes(level1)
            found = dist_findings(dist)
            self.assertEqual(len(found), 1, found)
            self.assertIn("a.zip!b.zip!c.zip!leak.txt", found[0])
            # Beyond the depth bound it is a finding, never silence.
            deep = zipped({"leak.txt": token})
            for n in range(NESTED_MAX_DEPTH + 1):
                deep = zipped({f"n{n}.zip": deep})
            (dist / "a.zip").write_bytes(deep)
            self.assertTrue(any("too deep or too large" in f for f in dist_findings(dist)))
            (dist / "a.zip").unlink()
            # A tar.gz inside a source archive is opened too, without any tree allowance for its members.
            inner = io.BytesIO()
            with tarfile.open(fileobj=inner, mode="w:gz") as archive:
                info = tarfile.TarInfo("crates/fake-imap/x.txt")
                info.size = len(token)
                archive.addfile(info, io.BytesIO(token))
            with tarfile.open(dist / "whosmailing-1.0-source.tar.gz", "w:gz") as archive:
                info = tarfile.TarInfo("whosmailing-1.0/data.tar.gz")
                info.size = len(inner.getvalue())
                archive.addfile(info, io.BytesIO(inner.getvalue()))
            self.assertEqual(len(dist_findings(dist)), 1)
            # A nested archive that cannot be read is a finding.
            (dist / "whosmailing-1.0-source.tar.gz").unlink()
            (dist / "b.zip").write_bytes(zipped({"broken.zip": b"PK\x03\x04 not an archive"}))
            self.assertTrue(any("unreadable nested archive" in f for f in dist_findings(dist)))

    def test_step8_workflow_exact_counts_for_single_violations(self) -> None:
        self.assertEqual(len(self.workflow("retention-days: 3", "retention-days: 30")), 1)
        self.assertEqual(len(self.workflow("    timeout-minutes: 60\n", "")), 1)
        self.assertEqual(len(self.workflow("actions/cache@" + self.SHA, "actions/cache@main")), 1)
        found = self.workflow("actions/cache@" + self.SHA, "docker/login-action@v3")
        self.assertEqual(len(found), 1)  # one rule per uses: line (owner first)
        self.assertIn("not owned by `actions/`", found[0])

    def test_step8_workflow_scope_is_the_workflow_folder(self) -> None:
        bad = self.WORKFLOW_OK.replace("contents: read", "contents: write")
        files = [".github/workflows/ci.yml", ".github/workflows/x.yaml", ".github/README.md", ".github/workflows/README.md", "docs/ci.yml"]
        found = check_workflows(files, {f: bad for f in files})
        self.assertEqual(sorted({f.split(":")[0] for f in found}), [".github/workflows/ci.yml", ".github/workflows/x.yaml"])
        self.assertEqual(check_workflows([], {}), [])

    def test_step8_the_committed_workflow_passes(self) -> None:
        path = ROOT / ".github" / "workflows" / "ci.yml"
        if path.is_file():
            self.assertEqual(workflow_findings(".github/workflows/ci.yml", path.read_text(encoding="utf-8")), [])

    FAKE_REMOTE = "https://git.example.invalid/fakeowner/fakerepo.git"

    def test_step8_remote_markers_cover_every_spelling_of_the_address(self) -> None:
        for url in (
            self.FAKE_REMOTE,
            "https://token@git.example.invalid/fakeowner/fakerepo",
            "git@git.example.invalid:fakeowner/fakerepo.git",
            "ssh://git@git.example.invalid/fakeowner/fakerepo.git/",
        ):
            with self.subTest(url=url):
                markers = remote_markers(url)
                self.assertEqual(len(markers), 2)
                for line in (
                    "see https://git.example.invalid/fakeowner/fakerepo for the source",
                    "clone git@git.example.invalid:fakeowner/fakerepo.git",
                    "(c) FakeOwner 2026",
                    "by @fakeowner on the forge",
                ):
                    self.assertTrue(any(m.search(line) for m in markers), line)
                for line in ("fakeowners and notfakeowner", "git.example.invalid/other/thing", "fake-owner", "plain text"):
                    self.assertFalse(any(m.search(line) for m in markers), line)

    def test_step8_remote_findings_print_the_place_never_the_text(self) -> None:
        files = ["README.md", "docs/a.md", "src/x.rs"]
        texts = {
            "README.md": "intro\nclone https://git.example.invalid/fakeowner/fakerepo here\n",
            "docs/a.md": "nothing\nthe account fakeowner wrote it\n",
            "src/x.rs": "fn main() {}\n",
        }
        found = check_remote(files, texts, runner=lambda: self.FAKE_REMOTE)
        self.assertEqual(
            [f.split(": ")[0] for f in found],
            ["README.md:2", "docs/a.md:2"],
        )
        for finding in found:
            self.assertNotIn("fakeowner", finding)
            self.assertNotIn("example.invalid", finding)
        self.assertEqual(check_remote(["src/x.rs"], {"src/x.rs": "fn main() {}\n"}, runner=lambda: self.FAKE_REMOTE), [])

    def test_step8_remote_check_is_skipped_without_an_origin_remote(self) -> None:
        import contextlib

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            found = check_remote(["a.md"], {"a.md": "https://git.example.invalid/fakeowner/fakerepo\n"}, runner=lambda: None)
        self.assertEqual(found, [])
        self.assertIn("skipped", out.getvalue())
        self.assertIsNone(origin_url(runner=lambda: None))

    def test_step8_remote_without_an_owner_path_gives_no_handle_marker(self) -> None:
        self.assertEqual(len(remote_markers("https://git.example.invalid/single")), 1)
        self.assertEqual(remote_markers("file-without-separator"), [])
        self.assertEqual(len(remote_markers("https://git.example.invalid/ab/repo")), 1)  # a 2-letter handle is too common a word

    # --- check 5 ---------------------------------------------------------------------------------------------
    def test_release_graph_parser(self) -> None:
        clean = "whosmailing-cli v0.1.0 (/x)|\nwhosmailing-app v0.1.0 (/x)|\nserde v1.0.0|derive,std\n"
        self.assertEqual(graph_findings(clean), ([], {"whosmailing-cli", "whosmailing-app"}))
        for feature in ("fake-endpoints", "fake_endpoints", "std,fake-endpoints"):
            with self.subTest(feature=feature):
                problems, _ = graph_findings(f"whosmailing-net v0.1.0 (/x)|{feature}\n")
                self.assertEqual(len(problems), 1)
        problems, _ = graph_findings("rcgen v0.14.0|\nwhosmailing-fake-imap v0.1.0 (/x)|\n")
        self.assertEqual(len(problems), 2)
        self.assertEqual(graph_findings("whosmailing-net v0.1.0 (/x)|fake-endpoints-extra\n")[0], [])
        self.assertEqual(graph_findings("[build-dependencies]\nrcgen-like v1|\n")[0], [])

    # --- check 6 ---------------------------------------------------------------------------------------------
    @staticmethod
    def capability(permissions: list[str], windows: str = '["main"]') -> str:
        import json

        return f'{{"windows": {windows}, "permissions": {json.dumps(permissions)}}}'

    def test_capability_exactly_seventeen_permissions_pass(self) -> None:
        self.assertEqual(capability_findings(self.capability(sorted(STEP9_PERMISSIONS))), [])
        self.assertEqual(len(STEP9_PERMISSIONS), 17)
        self.assertEqual(
            STEP9_PERMISSIONS - STEP7_PERMISSIONS,
            {"allow-account-login-app-password", "allow-account-open-app-password-page"},
        )
        self.assertEqual(len(STEP7_PERMISSIONS), 15)
        self.assertEqual(len(STEP4_PERMISSIONS), 12)
        self.assertEqual(len(STEP3_PERMISSIONS), 9)

    def test_capability_fifteen_sixteen_and_eighteen_permissions_fail(self) -> None:
        fifteen = capability_findings(self.capability(sorted(STEP7_PERMISSIONS)))
        self.assertEqual(len(fifteen), 2)
        self.assertTrue(all("missing permission `allow-account-" in p and "app-password" in p for p in fifteen))
        sixteen = capability_findings(self.capability(sorted(STEP7_PERMISSIONS | {"allow-account-login-app-password"})))
        self.assertEqual(len(sixteen), 1)
        self.assertIn("allow-account-open-app-password-page", sixteen[0])
        eighteen = capability_findings(self.capability(sorted(STEP9_PERMISSIONS) + ["allow-account-undo"]))
        self.assertEqual(len(eighteen), 1)
        self.assertIn("unexpected permission", eighteen[0])
        for older in (STEP3_PERMISSIONS, STEP4_PERMISSIONS):
            self.assertTrue(capability_findings(self.capability(sorted(older))))
        partial = sorted(STEP4_PERMISSIONS | {"allow-trash-plan"})
        self.assertTrue(capability_findings(self.capability(partial)))
        extra = sorted(STEP9_PERMISSIONS) + ["allow-trash-undo"]
        self.assertEqual(len(capability_findings(self.capability(extra))), 1)

    def test_capability_a_partial_scan_set_fails(self) -> None:
        partial = sorted(STEP9_PERMISSIONS - {"allow-scan-status", "allow-scan-cancel"})
        problems = capability_findings(self.capability(partial))
        self.assertEqual(len(problems), 2)
        self.assertTrue(all("missing permission `allow-scan-" in p for p in problems))

    def test_capability_extra_core_duplicate_and_missing_fail(self) -> None:
        base = sorted(STEP9_PERMISSIONS)
        self.assertEqual(len(capability_findings(self.capability(base + ["core:event:allow-listen"]))), 1)
        self.assertEqual(len(capability_findings(self.capability(base + ["allow-account-list"]))), 1)
        self.assertEqual(len(capability_findings(self.capability(base[1:]))), 1)
        self.assertEqual(len(capability_findings(self.capability(base + ["core:default"]))), 1)

    def test_capability_window_and_shape(self) -> None:
        names = sorted(STEP9_PERMISSIONS)
        self.assertEqual(len(capability_findings(self.capability(names, windows='["main", "other"]'))), 1)
        self.assertEqual(len(capability_findings("not json")), 1)
        self.assertEqual(len(capability_findings('{"windows": ["main"], "permissions": [1]}')), 1)
        self.assertEqual(len(capability_findings("[]")), 1)
        self.assertEqual(check_capability({}), [f"{CAPABILITY_FILE}:1: capability file missing or unreadable"])

    def test_check11_manifest_template_passes_and_forbidden_elements_fail(self) -> None:
        self.assertEqual(check_manifests(), [])
        import msix

        good = msix.manifest_text(msix.PLACEHOLDER, "1.0.0.0")
        for planted in (
            '<Capability Name="internetClientServer" /></Capabilities>',
            '<rescap:Capability Name="unvirtualizedResources" /></Capabilities>',
            '<DeviceCapability Name="webcam" /></Capabilities>',
            '</Capabilities><Extensions><Extension Category="windows.startupTask" /></Extensions>',
            '</Capabilities><Extensions><uap:Extension Category="windows.protocol"><uap:Protocol Name="zz-secret" /></uap:Extension></Extensions>',
        ):
            with self.subTest(planted=planted):
                found = manifest_findings("m", good.replace("</Capabilities>", planted))
                self.assertTrue(found)
                self.assertNotIn("zz-secret", " ".join(found))
                self.assertNotIn("Extension", " ".join(found))
        self.assertTrue(manifest_findings("m", "<Package>"))

    def test_check11_scripts_network_and_publishing(self) -> None:
        for source in (
            "import socket",
            "import urllib.request",
            "from http import client",
            "import ftplib, os",
            "def f():\n    import smtplib",
            "import ssl",
            "import importlib",
            "__import__('x')",
            "import os\nos.system('dir')",
            "from os import popen",
            "run(['git', '-C', root, 'push'])",
            "CMD = 'git push origin zz-secret'",
            "run(['gh', 'release', 'create'])",
            "run(['curl', url])",
            "tool = 'C:/kits/signtool.exe'",
            "s = 'Invoke-WebRequest x'",
        ):
            with self.subTest(source=source):
                found = script_findings("scripts/dist.py", source)
                self.assertTrue(found)
                self.assertNotIn("zz-secret", " ".join(found))
        for source in (
            "from html.parser import HTMLParser\nimport subprocess\nrun(['git', 'archive'])",
            '"""Never runs `git push` nor curl."""\nX = "files you push yourself"',
        ):
            with self.subTest(source=source):
                self.assertEqual(script_findings("scripts/dist.py", source), [])

    def test_check11_imports_are_an_allow_list_and_aliases_are_resolved(self) -> None:
        for source in (
            "import asyncio",
            "import imaplib",
            "from xmlrpc import client",
            "import webbrowser",
            "from . import x",
            "import os as o\no.startfile('a')",
            "import os as o\no.system('a')",
            "from os import execv as run_it",
            "import os\nf = os\n",
            "import subprocess as sp\nq = sp",
            "import dist\ndist.subprocess.run([])",
            "from dist import subprocess",
            "eval('1')",
            "run(['wget', url])",
            "run(['npm', 'publish'])",
            "c = 'cargo publish'",
            "c = 'Invoke-RestMethod zz'",
            "import winreg",
        ):
            with self.subTest(source=source):
                self.assertTrue(script_findings("scripts/dist.py", source))
        aliased = "import subprocess as sp\ndef other():\n    sp.run([])\n"
        self.assertTrue(script_findings(MSIX_SCRIPT, aliased))
        self.assertTrue(script_findings("scripts/public/build_site.py", "import ctypes"))
        for rel in SCRIPT_FILES_11:
            self.assertTrue((ROOT / rel).is_file(), rel)  # a moved script would go unjudged

    def test_check11_subprocess_only_where_allowed(self) -> None:
        self.assertEqual(script_findings("scripts/dist.py", "from urllib.parse import quote"), [])
        self.assertTrue(script_findings("scripts/dist.py", "from urllib import request"))
        self.assertTrue(script_findings("scripts/msix.py", "from urllib.parse import quote"))
        self.assertTrue(script_findings(VERIFY_SCRIPT, "import subprocess\ndef other():\n    subprocess.run([])\n"))
        self.assertEqual(script_findings(VERIFY_SCRIPT, "import subprocess\ndef git():\n    subprocess.run([])\n"), [])
        for rel in NO_SUBPROCESS_FILES:
            self.assertTrue(script_findings(rel, "import subprocess"))
        good = "import subprocess\ndef run_tool(c):\n    subprocess.run(c)\n"
        self.assertEqual(script_findings(MSIX_SCRIPT, good), [])
        self.assertTrue(script_findings(MSIX_SCRIPT, good + "def other():\n    subprocess.run([])\n"))
        self.assertTrue(script_findings(MSIX_SCRIPT, "from subprocess import run"))

    def test_check11_site_holds_no_address_script_or_form(self) -> None:
        for planted in (
            "see https://zz-secret.example",
            '<img src="//cdn.zz-secret.net/a.png">',
            "write to someone@zz-secret.org",
            "id 01234567-89ab-cdef-0123-456789abcdef",
            "<script>",
            "<FORM action=x>",
        ):
            with self.subTest(planted=planted):
                found = site_findings("site/templates/a.html", "ok\n" + planted)
                self.assertEqual([f.split(":")[1] for f in found], ["2"])
                self.assertNotIn("zz-secret", found[0])
        self.assertEqual(site_findings("site/assets/style.css", "@media (x) { a: 1 }  /* a // b */"), [])
        namespace = 'xmlns="http://schemas.microsoft.com/appx/x"'
        self.assertEqual(site_findings("scripts/msix/a.in", namespace), [])
        self.assertTrue(site_findings("site/a.html", namespace))
        self.assertTrue(site_findings("scripts/msix/a.in", "https://zz.example"))

    def test_check11_missing_script_or_site_is_a_finding(self) -> None:
        found = check_publication([], {})
        self.assertEqual(len(found), len(SCRIPT_FILES_11) + 1)

    def test_check11_environment_values_are_never_in_a_file(self) -> None:
        environ = {
            "WHOSMAILING_MSIX_IDENTITY_NAME": "1234ZZSecret.App",
            "WHOSMAILING_SITE_HOST_PHONE": "+1 555 010 0000",
            "WHOSMAILING_CONTACT_EMAIL": "Zz-Secret@example.org",
            "WHOSMAILING_MSIX_PUBLISHER_DISPLAY": "WhosMailing",
            "WHOSMAILING_STORE_URL": "x",
            "OTHER_VALUE": "1234ZZSecret.App",
        }
        texts = {"a.md": "one\nwrite zz-secret@example.org", "b.py": "1234zzsecret.app WhosMailing x", "c": "+1 555 010 0000"}
        found = value_findings(list(texts), texts, environ)
        self.assertEqual(
            found,
            [
                "a.md:2: holds the value of WHOSMAILING_CONTACT_EMAIL",
                "b.py:1: holds the value of WHOSMAILING_MSIX_IDENTITY_NAME",
                "c:1: holds the value of WHOSMAILING_SITE_HOST_PHONE",
            ],
        )

    def test_check9c_reads_msix_members(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            token = "ya29." + "A" * 60
            with zipfile.ZipFile(Path(folder) / "p.msix", "w", zipfile.ZIP_DEFLATED) as package:
                package.writestr("Assets/a.txt", token)
            found = dist_findings(Path(folder))
            self.assertTrue(any("p.msix!Assets/a.txt" in f for f in found))
            self.assertNotIn(token, " ".join(found))


def self_test() -> int:
    """Runs `SelfTest`; exit code 0 when every test passes, 1 otherwise."""
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(SelfTest)
    report = io.StringIO()
    result = unittest.TextTestRunner(stream=report, verbosity=0).run(suite)
    if result.wasSuccessful():
        print(f"check-net: self-test ok ({result.testsRun} tests)")
        return 0
    print(report.getvalue(), file=sys.stderr)
    return 1


def main() -> int:
    problems = check_release_graph()
    files = list_files()
    texts = {rel: text for rel in files if (text := read_text(rel)) is not None}
    problems += check_expose(files, texts)
    problems += check_secret_patterns(files, texts)
    problems += check_fetch_tokens(files, texts)
    problems += check_structure_callers(files, texts)
    problems += check_write_tokens(files, texts)
    problems += check_confirmers(files, texts)
    problems += check_plain_tokens(files, texts)
    # A tracked file removed but not yet staged is not part of the tree.
    problems += check_old_name([rel for rel in files if (ROOT / rel).exists()], texts)
    problems += check_capability(texts)
    problems += check_tauri_conf(texts)
    problems += check_endpoints(texts)
    problems += check_manifests()
    problems += check_publication(files, texts)
    problems += check_dist()
    problems += check_workflows(files, texts)
    problems += check_remote(files, texts)
    if problems:
        for problem in problems:
            print(f"check-net: {problem}")
        print(f"check-net: {len(problems)} problem(s)")
        return 1
    print(f"check-net: ok ({len(files)} files scanned, release graph of {', '.join(GRAPH_ROOTS)} clean)")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main())
