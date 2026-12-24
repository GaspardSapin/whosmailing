#!/usr/bin/env python3
"""`make source-publish`: prepares the folder of the public source repository (spec 10 D8, I87, I93), stdlib only.

It unpacks `dist/whosmailing-<version>-source.tar.gz`, after checking it against `dist/SHA256SUMS`, into a new folder
under `target/` or into an empty folder that already exists, adds `SOURCE-OFFER.md`, and lists what a person should read
before the first push. It refuses an archive that holds a working note (`PRIVATE`, the `export-ignore` of
`.gitattributes`) and reports a relative link of a Markdown file that leads nowhere. It creates no repository, runs no git, uses no network and deletes nothing.

`--forbid WORD` (repeatable) also searches the files for a word that must not be published (a real name, an account
handle) without writing it anywhere. The whole text and each of its words are searched, ignoring case and accents, in
file names and in contents read as UTF-8 and UTF-16; a text under 3 characters is refused (exit 2), and so short a word
inside a longer text is not searched alone. A word of 5 characters or more is also found glued to others. The home
folder and user name of this computer are always searched.

`SOURCE-OFFER.md` gives `WHOSMAILING_CONTACT_EMAIL` as the contact; unset, the issues of the repository, with their
address when `WHOSMAILING_REPOSITORY_URL` is set. That exact address is the one text where a forbidden word may stand.

Usage: python scripts/public/publish_source.py [--out DIR] [--dist DIR] [--forbid WORD]
Exit codes: 0 done, 1 a forbidden text or a broken link was found (the folder stays, do not publish it), 2 usage or a
bad input.
"""

from __future__ import annotations

import argparse
import getpass
import hashlib
import os
import re
import sys
import tarfile
import unicodedata
from pathlib import Path

import build_site

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # scripts/, for dist (the address rule)

import dist as packaging

DEFAULT_OUT = build_site.ROOT / "target" / "public-source"
OFFER_NAME = "SOURCE-OFFER.md"
CREDIT_MARK = "github.com/louis49/purgatorius"
MAX_UNPACKED_BYTES = 200 * 1024 * 1024
MIN_WORD = 3
GLUED_WORD = 5  # from this length a forbidden word is also found inside a longer one
# The working notes left out of `git archive` (`.gitattributes`): an archive that holds one is refused.
PRIVATE = re.compile(r"(CLAUDE\.md|AGENCEMENT\.md|\.claudeignore|\.claude(/.*)?|\.github/README\.md|docs/(maquette\.png|DEVELOPMENT\.md|PUBLISHING[^/]*\.md|specs(/.*)?))\Z", re.IGNORECASE)
# What GitHub shows as the front page before the root `README.md` (its order: `.github/`, the root, then `docs/`, so
# `docs/README.md` never wins while the root one is there).
FRONT_PAGE_RIVAL = re.compile(r"\.github/readme[^/]*\Z", re.IGNORECASE)
# Paths (files, or folders with a final `/`) a person reads before the first push; only those present are listed. The
# first group speaks of how the author works or of the author's machine. Whether to keep them is the person's choice.
READ_FIRST = (
    "docs/bench/",
    "SECURITY.md",
)
ALSO_READ = (
    ".github/",
    "docs/BENCHMARKS.md",
    "docs/RELEASE.md",
    "CHANGELOG.md",
)
# Links from a file of the root to a page of the repository on GitHub, not to a file of it.
GITHUB_PAGES = frozenset({"../../releases", "../../releases/latest", "../../issues"})
# Markdown links to a file: inline, reference definitions and HTML attributes. Code is removed before the search.
LINKS = re.compile(r'''\]\(\s*(<[^>\n]*>|[^)\s]+)(?:\s+"[^"\n]*")?\s*\)|^ {0,3}\[[^\]\n]+\]:\s*(<[^>\n]*>|\S+)|\b(?:href|src)="([^"\n]+)"''', re.MULTILINE)
CODE = re.compile(r"^ {0,3}(```|~~~).*?^ {0,3}\1[^\n]*$|(`+)(?:(?!\n\n).)+?\2", re.MULTILINE | re.DOTALL)
OFFER = """# Source of WhosMailing {version}

This repository holds the source code of the published programs of WhosMailing, one commit per release.
WhosMailing is free software under the GNU Affero General Public License, version 3 only (`LICENSE`).

Each program is built from the archive `{archive}`, published next to it.
SHA-256 of that archive: `{digest}`

Contact: {contact}
"""


def offer_text(version: str, archive: str, digest: str, contact: str | None, repository: str | None) -> str:
    """`SOURCE-OFFER.md`. Raises `SiteError` when `repository` is not a repository address."""
    try:
        packaging.validate_repository_url(repository)
    except packaging.DistError as error:
        raise build_site.SiteError(str(error)) from None
    issues = "open an issue in this repository" + (f" ({repository}/issues)" if repository else "")
    return OFFER.format(version=version, archive=archive, digest=digest, contact=contact or issues)


def target_folder(out: Path, target: Path) -> Path:
    """`out` when it may be written: an empty folder, or a new one under `target`. Raises `SiteError`."""
    if out.is_symlink():
        raise build_site.SiteError("the output folder is a link")
    out = out.resolve()
    if out.exists():
        if not out.is_dir() or any(out.iterdir()):
            raise build_site.SiteError("the output folder is not empty (it is never cleared: choose another)")
    elif target.resolve() not in out.parents:
        raise build_site.SiteError("a folder that does not exist yet must be under target/")
    return out


def checked_members(archive: tarfile.TarFile, prefix: str) -> list[tuple[tarfile.TarInfo, list[str]]]:
    """The files of the archive with their path parts, every member checked before anything is written."""
    files, total = [], 0
    for member in archive.getmembers():
        parts = member.name.rstrip("/").split("/")
        unsafe = any(p in ("", ".", "..") or p.lower() == ".git" or p[-1] in ". " or "\\" in p or ":" in p for p in parts)
        if unsafe or parts[0] != prefix or not (member.isfile() or member.isdir()):
            raise build_site.SiteError(f"the archive holds an entry that is not allowed: {member.name!r}")
        total += member.size
        if total > MAX_UNPACKED_BYTES:
            raise build_site.SiteError("the archive is larger than expected")
        if member.isfile() and len(parts) > 1:
            files.append((member, parts[1:]))
    return files


def folded(text: str) -> str:
    """`text` for comparison: no case, no accent, every run of white space one space."""
    bare = "".join(c for c in unicodedata.normalize("NFKD", text) if not unicodedata.combining(c))
    return " ".join(bare.casefold().split())


def forbidden_patterns(extra: list[str]) -> list[re.Pattern[str]]:
    """What must not be in a published file, matched against `folded` text: the home folder, the user name, and each
    text of `extra` as a whole and word by word. Raises `SiteError` on a text of `extra` under `MIN_WORD` characters."""
    home = os.path.expanduser("~")
    user = getpass.getuser()
    words = {folded(w): False for w in (home, home.replace("\\", "/"), user if len(user) > MIN_WORD else "")}
    for text in extra:
        whole = folded(text)
        if len(whole) < MIN_WORD:
            raise build_site.SiteError(f"--forbid needs at least {MIN_WORD} characters")
        for part in (whole, *whole.split()):
            words[part] = True
    return [
        re.compile(re.escape(w) if given and len(w) >= GLUED_WORD else rf"(?<![a-z0-9]){re.escape(w)}(?![a-z0-9])")
        for w, given in words.items()
        if len(w) >= MIN_WORD
    ]


def readings(data: bytes) -> list[str]:
    """The ways `data` may spell text: UTF-8, and UTF-16 in both byte orders when it holds zero bytes."""
    texts = [data.decode("utf-8", errors="ignore")]
    if b"\0" in data:
        texts += [data[start:].decode(codec, errors="ignore") for codec in ("utf-16-le", "utf-16-be") for start in (0, 1)]
    return texts


def broken_links(folder: Path) -> list[str]:
    """`file: target` of each relative link of a Markdown file of `folder` that leads to nothing inside it (the case of
    the name counts, as on the public site; anchors inside a file are not checked)."""
    present = {""} | {p.relative_to(folder).as_posix() for p in folder.rglob("*")}
    broken = []
    for path in sorted(folder.rglob("*.md")):
        relative = path.relative_to(folder).as_posix()
        text = CODE.sub(" ", path.read_text(encoding="utf-8", errors="replace"))
        for found in LINKS.finditer(text):
            target = next(g for g in found.groups() if g is not None).strip("<>")
            if target.startswith("#") or ("/" not in relative and target in GITHUB_PAGES) or re.match(r"[A-Za-z][A-Za-z0-9+.-]+:", target):
                continue
            name = target.split("#")[0].split("?")[0].replace("%20", " ")
            parts = [] if name.startswith("/") else relative.split("/")[:-1]
            for part in name.split("/"):
                if part == ".." and parts:
                    parts.pop()
                elif part not in ("", "."):
                    parts.append(part)
            if "/".join(parts) not in present:
                broken.append(f"{relative}: {target}")
    return broken


def front_page_problems(paths: list[str]) -> list[str]:
    """Why GitHub would not show the root `README.md` first for a tree of these files; empty when it would."""
    problems = [f"{p} would be the front page instead of the root README.md" for p in sorted(paths) if FRONT_PAGE_RIVAL.match(p)]
    if "README.md" not in paths:
        problems.append("there is no root README.md")
    return problems


def publish(out: Path, dist: Path, forbid: list[str], contact: str | None, root: Path = build_site.ROOT, repository: str | None = None) -> tuple[list[str], list[str], list[str]]:
    """Writes the folder. Returns `(files with a forbidden text, paths of `READ_FIRST` present, those of `ALSO_READ`)`."""
    version = build_site.product_version()
    name = f"whosmailing-{version}-source.tar.gz"
    listed = build_site.read_sums(dist).get(name)
    archive_path = dist / name
    if listed is None or not archive_path.is_file():
        raise build_site.SiteError(f"{name} is not in the dist folder and its SHA256SUMS")
    with open(archive_path, "rb") as handle:
        digest = hashlib.file_digest(handle, "sha256").hexdigest()
    if digest != listed:
        raise build_site.SiteError(f"{name} does not match SHA256SUMS")
    patterns = forbidden_patterns(forbid)  # refuses before anything is written
    offer_text(version, name, digest, contact, repository)
    out = target_folder(out, root / "target")

    bad, written = [], []
    with tarfile.open(archive_path, "r:gz") as archive:
        files = checked_members(archive, f"whosmailing-{version}")
        front = front_page_problems(["/".join(parts) for _, parts in files])
        if front:
            raise build_site.SiteError("; ".join(front[:4]))
        private = sorted("/".join(parts) for _, parts in files if PRIVATE.match("/".join(parts)))
        if private:
            raise build_site.SiteError(f"the archive holds working notes (see .gitattributes): {', '.join(private[:4])}")
        out.mkdir(parents=True, exist_ok=True)
        for member, parts in files:
            data = archive.extractfile(member).read()
            path = out.joinpath(*parts)
            path.parent.mkdir(parents=True, exist_ok=True)
            with open(path, "xb") as handle:  # never overwrites (two names that differ only in case)
                handle.write(data)
            relative = "/".join(parts)
            written.append(relative)
            texts = [folded(t) for t in (relative, *readings(data))]
            if any(p.search(t) for p in patterns for t in texts):
                bad.append(relative)

    readme = out / "README.md"
    if not readme.is_file() or CREDIT_MARK not in readme.read_text(encoding="utf-8"):
        raise build_site.SiteError("the archive's README.md lacks the credit to Purgatorius")
    offer = offer_text(version, name, digest, contact, repository)
    rest = offer.encode("utf-8")
    for address in packaging.address_patterns(repository) if repository else ():
        rest = address.sub(b" ", rest)
    scanned = folded(rest.decode("utf-8"))
    if any(p.search(scanned) for p in patterns):
        bad.append(OFFER_NAME)
    (out / OFFER_NAME).write_bytes(offer.encode("utf-8"))
    def present(paths: tuple[str, ...]) -> list[str]:
        return [p for p in paths if any(f == p or (p.endswith("/") and f.startswith(p)) for f in written)]

    return bad, present(READ_FIRST), present(ALSO_READ)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Prepare the public source folder (nothing is published).")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--dist", type=Path, default=build_site.DEFAULT_DIST)
    parser.add_argument("--forbid", action="append", default=[], metavar="WORD")
    args = parser.parse_args(argv)
    try:
        values = build_site.read_values(dict(os.environ))
        bad, read, also = publish(args.out, args.dist, args.forbid, values.contact, repository=values.repository)
        broken = broken_links(args.out)
    except (build_site.SiteError, OSError, tarfile.TarError, ValueError) as error:
        print(f"publish_source: {error}", file=sys.stderr)
        return 2
    print(f"publish_source: written to {args.out}")
    print("Read before the first push; these speak of the author's habits or machine:")
    for path in read:
        print(f"  {path}")
    print("Also worth a look:")
    for path in also:
        print(f"  {path}")
    print("Proposal only: nothing was left out. Whatever you remove must not be needed to build the program (AGPL).")
    if broken:
        print("DO NOT PUBLISH: broken relative links:", file=sys.stderr)
        for link in broken:
            print(f"  {link}", file=sys.stderr)
    if bad:
        print("DO NOT PUBLISH: a forbidden text (home folder, user name or --forbid word) is in:", file=sys.stderr)
        for path in bad:
            print(f"  {path}", file=sys.stderr)
    return 1 if bad or broken else 0


if __name__ == "__main__":
    raise SystemExit(main())
