#!/usr/bin/env python3
"""One version for the whole product (spec 08 D13, invariant I51), standard library only.

The source of truth is `[workspace.package].version` of the root `Cargo.toml`. Four other places must carry the
same number: `version` of `app/src-tauri/tauri.conf.json`, `version` of `app/package.json`, and the two version
fields of `app/package-lock.json` (the root and `packages[""]`). The top release entry of `CHANGELOG.md` is the
fifth, checked on request.

Usage:
    python scripts/set_version.py --check             every place agrees (a CHANGELOG headed [Unreleased] is fine)
    python scripts/set_version.py --check --release   also the top CHANGELOG entry is exactly this version
    python scripts/set_version.py X.Y.Z               write the number everywhere, then refresh Cargo.lock
    python scripts/set_version.py X.Y.Z --no-lock     same, without running cargo

A version is `MAJOR.MINOR.PATCH` and nothing else (no pre-release suffix, spec 08 D13). Writing edits the text of
each file in place (no reformatting), checks the result by reading it back, and then runs
`cargo update --workspace --offline` so that the workspace crates in `Cargo.lock` follow; that command changes no
external crate. Exit codes: 0 done or consistent, 1 a place disagrees or a file could not be changed, 2 usage.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

CARGO_TOML = "Cargo.toml"
TAURI_CONF = "app/src-tauri/tauri.conf.json"
PACKAGE_JSON = "app/package.json"
PACKAGE_LOCK = "app/package-lock.json"
CHANGELOG = "CHANGELOG.md"

VERSION_RE = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
# The first `version = "..."` line inside the `[workspace.package]` table.
WORKSPACE_TABLE_RE = re.compile(r"^\[workspace\.package\][ \t]*\r?\n(?P<body>(?:(?!\[).*\r?\n?)*)", re.MULTILINE)
CARGO_VERSION_LINE_RE = re.compile(r'^(?P<head>version[ \t]*=[ \t]*")(?P<value>[^"]*)(?P<tail>")', re.MULTILINE)
# The first top-level `"version": "..."` of a JSON file written by npm or Tauri (two-space indentation).
JSON_TOP_VERSION_RE = re.compile(r'^(?P<head>  "version"[ \t]*:[ \t]*")(?P<value>[^"]*)(?P<tail>")', re.MULTILINE)
# `"version"` of the root package inside `packages[""]` of an npm lockfile (four-space indentation).
LOCK_ROOT_PACKAGE_RE = re.compile(
    r'(?P<head>"packages"[ \t]*:[ \t]*\{\s*""[ \t]*:[ \t]*\{(?:(?!\n    \}).)*?\n      "version"[ \t]*:[ \t]*")(?P<value>[^"]*)(?P<tail>")',
    re.DOTALL,
)
CHANGELOG_HEADING_RE = re.compile(r"^## \[(?P<name>[^\]]+)\]", re.MULTILINE)


class VersionError(Exception):
    """A version that cannot be read or written; the text says which place."""


def is_valid_version(text: str) -> bool:
    """Whether `text` is `MAJOR.MINOR.PATCH` with no leading zeros and no suffix."""
    return VERSION_RE.fullmatch(text) is not None  # fullmatch: `$` would accept a trailing newline


def cargo_version(text: str) -> str:
    """The `[workspace.package].version` of a root `Cargo.toml` text. Raises `VersionError` when it has none."""
    table = WORKSPACE_TABLE_RE.search(text)
    if table is None:
        raise VersionError(f"{CARGO_TOML}: no [workspace.package] table")
    line = CARGO_VERSION_LINE_RE.search(table.group("body"))
    if line is None:
        raise VersionError(f"{CARGO_TOML}: [workspace.package] has no version")
    return line.group("value")


def with_cargo_version(text: str, new: str) -> str:
    """`text` with `[workspace.package].version` set to `new`; nothing else changes."""
    table = WORKSPACE_TABLE_RE.search(text)
    if table is None:
        raise VersionError(f"{CARGO_TOML}: no [workspace.package] table")
    body = table.group("body")
    changed, count = CARGO_VERSION_LINE_RE.subn(lambda m: m.group("head") + new + m.group("tail"), body, count=1)
    if count != 1:
        raise VersionError(f"{CARGO_TOML}: [workspace.package] has no version")
    start = table.start("body")
    return text[:start] + changed + text[start + len(body) :]


def json_version(text: str, where: str) -> str:
    """The top-level `version` of a JSON document."""
    try:
        value = json.loads(text).get("version")
    except (ValueError, AttributeError) as error:
        raise VersionError(f"{where}: not a JSON object ({error.__class__.__name__})") from None
    if not isinstance(value, str):
        raise VersionError(f"{where}: no string `version`")
    return value


def with_json_version(text: str, new: str, where: str) -> str:
    """`text` with its first top-level `"version"` set to `new` (text edit, formatting untouched)."""
    changed, count = JSON_TOP_VERSION_RE.subn(lambda m: m.group("head") + new + m.group("tail"), text, count=1)
    if count != 1:
        raise VersionError(f'{where}: no top-level "version" line to edit')
    return changed


def lock_root_version(text: str) -> str:
    """The version of the root package inside `packages[""]` of an npm lockfile."""
    try:
        packages = json.loads(text).get("packages")
        value = packages[""].get("version")
    except (ValueError, AttributeError, KeyError, TypeError):
        raise VersionError(f'{PACKAGE_LOCK}: no packages[""].version') from None
    if not isinstance(value, str):
        raise VersionError(f'{PACKAGE_LOCK}: no packages[""].version')
    return value


def with_lock_version(text: str, new: str) -> str:
    """`text` with both version fields of an npm lockfile set to `new`."""
    top = with_json_version(text, new, PACKAGE_LOCK)
    changed, count = LOCK_ROOT_PACKAGE_RE.subn(lambda m: m.group("head") + new + m.group("tail"), top, count=1)
    if count != 1:
        raise VersionError(f'{PACKAGE_LOCK}: no packages[""] version to edit')
    return changed


def changelog_top(text: str) -> tuple[str | None, bool]:
    """(the first released version heading, whether an `[Unreleased]` heading sits above it)."""
    unreleased = False
    for match in CHANGELOG_HEADING_RE.finditer(text):
        name = match.group("name").strip()
        if name.lower() == "unreleased":
            unreleased = True
            continue
        return name, unreleased
    return None, unreleased


def read_all(root: Path) -> dict[str, str]:
    """Every place's version, keyed by file. Raises `VersionError` for an unreadable file."""
    found: dict[str, str] = {}

    def read(rel: str) -> str:
        try:
            return (root / rel).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            raise VersionError(f"{rel}: cannot be read ({error.__class__.__name__})") from None

    found[CARGO_TOML] = cargo_version(read(CARGO_TOML))
    found[TAURI_CONF] = json_version(read(TAURI_CONF), TAURI_CONF)
    found[PACKAGE_JSON] = json_version(read(PACKAGE_JSON), PACKAGE_JSON)
    lock = read(PACKAGE_LOCK)
    found[PACKAGE_LOCK + " (root)"] = json_version(lock, PACKAGE_LOCK)
    found[PACKAGE_LOCK + ' (packages[""])'] = lock_root_version(lock)
    return found


def check(root: Path, release: bool = False) -> list[str]:
    """The disagreements between the places (an empty list means one version). `release` adds the CHANGELOG rule."""
    try:
        found = read_all(root)
    except VersionError as error:
        return [str(error)]
    problems: list[str] = []
    wanted = found[CARGO_TOML]
    if not is_valid_version(wanted):
        problems.append(f"{CARGO_TOML}: `{wanted}` is not MAJOR.MINOR.PATCH")
    for place, value in found.items():
        if value != wanted:
            problems.append(f"{place}: `{value}` but {CARGO_TOML} says `{wanted}`")
    changelog = root / CHANGELOG
    if changelog.is_file():
        try:
            top, unreleased = changelog_top(changelog.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError) as error:
            return problems + [f"{CHANGELOG}: cannot be read ({error.__class__.__name__})"]
        if release and (top != wanted or unreleased):
            problems.append(
                f"{CHANGELOG}: the top entry must be [{wanted}] (found {top or 'none'}"
                + (", with an [Unreleased] heading above it" if unreleased else "")
                + ")"
            )
        elif not release and top is not None and top != wanted and not unreleased:
            problems.append(f"{CHANGELOG}: the top entry is [{top}] but the version is {wanted}")
    elif release:
        problems.append(f"{CHANGELOG}: missing")
    return problems


def restore(root: Path, names: list[str], originals: dict[str, str]) -> bool:
    """Puts back the original text of the files already written after a failed write; whether every one went back."""
    ok = True
    for rel in names:
        try:
            with open(root / rel, "w", encoding="utf-8", newline="") as handle:
                handle.write(originals[rel])
        except OSError:
            ok = False
    return ok


def write_all(root: Path, new: str) -> None:
    """Writes `new` in every place, then reads everything back. Raises `VersionError` on any failure."""
    if not is_valid_version(new):
        raise VersionError(f"`{new}` is not MAJOR.MINOR.PATCH")
    edits = (
        (CARGO_TOML, lambda text: with_cargo_version(text, new)),
        (TAURI_CONF, lambda text: with_json_version(text, new, TAURI_CONF)),
        (PACKAGE_JSON, lambda text: with_json_version(text, new, PACKAGE_JSON)),
        (PACKAGE_LOCK, lambda text: with_lock_version(text, new)),
    )
    pending: dict[str, str] = {}
    originals: dict[str, str] = {}
    for rel, edit in edits:  # compute every edit before writing one, so a failure leaves the tree untouched
        try:
            old = (root / rel).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            raise VersionError(f"{rel}: cannot be read ({error.__class__.__name__})") from None
        originals[rel] = old
        pending[rel] = edit(old)
    written: list[str] = []
    for rel, text in pending.items():
        try:
            with open(root / rel, "w", encoding="utf-8", newline="") as handle:
                handle.write(text)
            written.append(rel)
        except OSError as error:
            restored = restore(root, written, originals)
            raise VersionError(f"{rel}: cannot be written ({error.__class__.__name__}); " + ("the files already written were put back" if restored else "some files already written could not be put back: check `git diff`")) from None
    problems = [p for p in check(root) if not p.startswith(CHANGELOG)]
    if problems:
        raise VersionError("the files disagree after writing: " + "; ".join(problems))


def refresh_lock(root: Path) -> bool:
    """Runs `cargo update --workspace --offline` so the workspace crates of `Cargo.lock` follow. True on success."""
    try:
        done = subprocess.run(
            ["cargo", "update", "--workspace", "--offline"], cwd=root, capture_output=True, text=True, check=False
        )
    except OSError:
        return False
    return done.returncode == 0


def main(argv: list[str]) -> int:
    """Entry point."""
    args = [a for a in argv if not a.startswith("--")]
    flags = {a for a in argv if a.startswith("--")}
    unknown = flags - {"--check", "--release", "--no-lock"}
    if unknown or len(args) > 1 or (not args and "--check" not in flags) or (args and "--check" in flags):
        print(__doc__, file=sys.stderr)
        return 2
    if "--check" in flags:
        problems = check(ROOT, release="--release" in flags)
        for problem in problems:
            print(f"set_version: {problem}")
        if not problems:
            print(f"set_version: one version everywhere ({read_all(ROOT)[CARGO_TOML]})")
        return 1 if problems else 0
    try:
        write_all(ROOT, args[0])
    except VersionError as error:
        print(f"set_version: {error}", file=sys.stderr)
        return 1
    print(f"set_version: {args[0]} written to {CARGO_TOML}, {TAURI_CONF}, {PACKAGE_JSON}, {PACKAGE_LOCK}")
    if "--no-lock" not in flags and not refresh_lock(ROOT):
        print("set_version: `cargo update --workspace --offline` failed; run it by hand to refresh Cargo.lock", file=sys.stderr)
        return 1
    print(f"set_version: now add the [{args[0]}] entry to {CHANGELOG} (it must be the top one)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
