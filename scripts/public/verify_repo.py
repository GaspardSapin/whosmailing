#!/usr/bin/env python3
"""Checks the public source repository after its commit and before it is sent to GitHub (audit S10-9).

It only reads: the Git commands of `git()` change nothing and reach no server. It fails unless the folder is outside this
repository (or under its `target/`), every commit and annotated tag carries the given `noreply` address, the history has
the expected number of commits, the committed files are exactly the source archive of `dist/` plus the `SOURCE-OFFER.md`
that `publish_source.py` writes (same `WHOSMAILING_CONTACT_EMAIL` and `WHOSMAILING_REPOSITORY_URL`), no remote is
another address than `WHOSMAILING_REPOSITORY_URL`, and no tag is other than `v<version>`. A wrong e-mail address is
never printed.

Usage: python scripts/public/verify_repo.py DIR --author-email VALUE [--commits N] [--dist DIR]
Exit codes: 0 every check passed, 1 a check failed (do not send), 2 usage or a bad input.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import subprocess
import sys
import tarfile
from pathlib import Path

import build_site
import publish_source

NOREPLY = "@users.noreply.github.com"
# What would point `git` at another repository than the folder given.
REDIRECTING = ("GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE")
READ_ONLY = frozenset({"rev-parse", "rev-list", "log", "ls-tree", "for-each-ref", "remote"})


def git(folder: Path, *args: str) -> list[str]:
    """The NUL or line separated output of one read-only Git command on `folder`. Raises `SiteError` when it fails."""
    if args[0] not in READ_ONLY or (args[0] == "remote" and args[1:2] not in ((), ("get-url",))):
        raise build_site.SiteError("not a read-only git command")
    env = {k: v for k, v in os.environ.items() if k not in REDIRECTING}
    env.update(GIT_OPTIONAL_LOCKS="0", GIT_NO_LAZY_FETCH="1", GIT_NO_REPLACE_OBJECTS="1", GIT_TERMINAL_PROMPT="0")
    command = ["git", "-c", "core.fsmonitor=false", "--git-dir", str(folder / ".git"), "--work-tree", str(folder), *args]
    done = subprocess.run(command, env=env, capture_output=True, check=False, timeout=120)
    if done.returncode != 0:
        raise build_site.SiteError(f"git {args[0]} failed on the folder")
    text = done.stdout.decode("utf-8", errors="surrogateescape")
    return [part for part in text.split("\0" if "-z" in args else "\n") if part]


def location_problems(folder: Path, root: Path) -> list[str]:
    """Where the folder may be: outside this repository, or under its `target/`, with a `.git` directory of its own."""
    inside = folder == root or root in folder.parents
    if inside and (root / "target").resolve() not in folder.parents:
        return ["the folder is this repository, or inside it outside target/"]
    own = folder / ".git"
    if own.is_symlink() or not own.is_dir() or (own / "commondir").exists():
        return ["the folder has no .git directory of its own (run `git init` in it)"]
    return []


def archive_blobs(dist: Path, version: str) -> tuple[dict[str, str], str]:
    """`{path: git blob id}` of the source archive of `dist` (hash checked), and the archive's SHA-256."""
    name = f"whosmailing-{version}-source.tar.gz"
    archive_path = dist / name
    listed = build_site.read_sums(dist).get(name)
    if listed is None or not archive_path.is_file():
        raise build_site.SiteError(f"{name} is not in the dist folder and its SHA256SUMS")
    with open(archive_path, "rb") as handle:
        digest = hashlib.file_digest(handle, "sha256").hexdigest()
    if digest != listed:
        raise build_site.SiteError(f"{name} does not match SHA256SUMS")
    with tarfile.open(archive_path, "r:gz") as archive:
        files = publish_source.checked_members(archive, f"whosmailing-{version}")
        return {"/".join(parts): blob_id(archive.extractfile(member).read()) for member, parts in files}, digest


def blob_id(data: bytes) -> str:
    """The SHA-1 object id Git gives a file of these bytes."""
    return hashlib.sha1(b"blob %d\0" % len(data) + data, usedforsecurity=False).hexdigest()


def history_problems(folder: Path, email: str, commits: int) -> list[str]:
    """The number of commits and the addresses of commits and annotated tags."""
    problems = []
    found = int(git(folder, "rev-list", "--all", "--count")[0])
    if found != commits:
        problems.append(f"the history has {found} commit(s), {commits} expected")
    wanted = email.casefold()
    for line in git(folder, "log", "--all", "--format=%H%x09%ae%x09%ce"):
        commit, *addresses = line.split("\t")
        for role, address in zip(("author", "committer"), addresses):
            if address.casefold() != wanted:
                problems.append(f"commit {commit[:12]}: the {role} address is wrong (not shown)")
    for line in git(folder, "for-each-ref", "--format=%(objecttype)%09%(taggeremail)", "refs/tags"):
        kind, _, tagger = line.partition("\t")
        if kind == "tag" and tagger.strip("<>").casefold() != wanted:
            problems.append("an annotated tag has a wrong tagger address (not shown)")
    return problems


def tree_problems(folder: Path, expected: dict[str, str]) -> list[str]:
    """The committed files of `HEAD` against the expected blob ids."""
    committed, problems = {}, []
    for entry in git(folder, "ls-tree", "-r", "-z", "--full-tree", "HEAD"):
        meta, _, path = entry.partition("\t")
        mode, kind, oid = meta.split()
        if kind != "blob" or mode not in ("100644", "100755"):
            problems.append(f"{path!r} is not a regular file")
        committed[path] = oid
    for title, paths in (
        ("committed but not in the archive", set(committed) - set(expected)),
        ("in the archive but not committed", set(expected) - set(committed)),
        ("changed", {p for p in set(committed) & set(expected) if committed[p] != expected[p]}),
    ):
        if paths:
            problems.append(f"{len(paths)} file(s) {title}: {', '.join(repr(p) for p in sorted(paths)[:5])}")
    return problems


def reference_problems(folder: Path, version: str, repository: str | None) -> list[str]:
    """Remotes (as Git would use them, rewriting rules included) and tags."""
    problems = []
    allowed = {repository, f"{repository}.git"} if repository else set()
    for name in git(folder, "remote"):
        urls = git(folder, "remote", "get-url", "--all", name) + git(folder, "remote", "get-url", "--push", "--all", name)
        if any(url not in allowed for url in urls):
            problems.append("a remote is not WHOSMAILING_REPOSITORY_URL (address not shown)")
    head = git(folder, "rev-parse", "HEAD")[0]
    for line in git(folder, "for-each-ref", "--format=%(refname:strip=2)%09%(objectname)%09%(*objectname)", "refs/tags"):
        tag, target, peeled = (line.split("\t") + [""])[:3]
        if tag != f"v{version}":
            problems.append(f"a tag other than v{version}")
        elif (peeled or target) != head:
            problems.append(f"the tag v{version} is not on the last commit")
    return problems


def verify(folder: Path, dist: Path, email: str, commits: int, contact: str | None, repository: str | None, root: Path = build_site.ROOT) -> list[str]:
    """Every problem of the folder; empty when it may be sent. Raises `SiteError` on a bad input."""
    if not email.casefold().endswith(NOREPLY) or len(email) <= len(NOREPLY):
        raise build_site.SiteError(f"--author-email must be a GitHub address ending with {NOREPLY}")
    folder = folder.resolve()
    problems = location_problems(folder, root.resolve())
    if problems:
        return problems
    version = build_site.product_version()
    expected, digest = archive_blobs(dist, version)
    offer = publish_source.offer_text(version, f"whosmailing-{version}-source.tar.gz", digest, contact, repository)
    expected[publish_source.OFFER_NAME] = blob_id(offer.encode("utf-8"))
    return history_problems(folder, email, commits) + tree_problems(folder, expected) + reference_problems(folder, version, repository)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Check the public source repository before it is sent (reads only).")
    parser.add_argument("folder", type=Path)
    parser.add_argument("--author-email", required=True)
    parser.add_argument("--commits", type=int, default=1)
    parser.add_argument("--dist", type=Path, default=build_site.DEFAULT_DIST)
    args = parser.parse_args(argv)
    try:
        values = build_site.read_values(dict(os.environ))
        found = verify(args.folder, args.dist, args.author_email, args.commits, values.contact, values.repository)
    except (build_site.SiteError, OSError, tarfile.TarError, ValueError, IndexError, subprocess.TimeoutExpired) as error:
        print(f"verify_repo: {error if isinstance(error, build_site.SiteError) else type(error).__name__}", file=sys.stderr)
        return 2
    for problem in found:
        print(f"verify_repo: {problem}", file=sys.stderr)
    print("verify_repo: DO NOT SEND" if found else "verify_repo: ok")
    return 1 if found else 0


if __name__ == "__main__":
    raise SystemExit(main())
