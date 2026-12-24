#!/usr/bin/env python3
"""`THIRD-PARTY-NOTICES.md`, generated offline from the release graph (spec 08 D9, invariant I48), standard library only.

What it reads:
- Rust: `cargo metadata --format-version 1 --offline --locked --filter-platform <host>`; the packages reachable from
  `whosmailing-app` and `whosmailing-cli` through **normal and build** dependencies (dev dependencies are not shipped), the
  same graph `make check-net` reads. The workspace's own crates are WhosMailing itself (AGPL-3.0-only) and are not listed.
- The UI bundle: the production packages of `app/package-lock.json` (every entry that is not `dev`), which is what
  `npm ls --omit=dev --all` lists, read without running npm. Their license files come from `app/node_modules`
  (run `make ui-install` first).
For each package it copies the license files found in the package folder (`LICENSE*`, `COPYING*`, `NOTICE*`,
`UNLICENSE*`), writes identical texts once with the list of the packages that share them, and fails when a package has
no license file and `scripts/notices_extra/<name>.txt` does not exist (that file holds the SPDX standard text and the
authors, written by a person). The output must contain the four notices that `DEPENDANCE.md` deferred to step 8:
MPL-2.0 (the Public Suffix List data of `psl` and the MPL crates), Unicode-3.0, CDLA-Permissive-2.0 and OFL-1.1; one
of them missing is a failure.

Usage:
    python scripts/gen_notices.py                   write dist/THIRD-PARTY-NOTICES.md
    python scripts/gen_notices.py --output FILE     write somewhere else
    python scripts/gen_notices.py --check           build in memory, print the problems, write nothing

Exit codes: 0 done (or complete, with `--check`), 1 a package has no license text or a required notice is missing,
2 a tool is unavailable or the arguments are wrong. Never reads `target/`, a database or a keyring.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXTRA_DIR = Path(__file__).resolve().parent / "notices_extra"
DEFAULT_OUTPUT = ROOT / "dist" / "THIRD-PARTY-NOTICES.md"
ROOT_PACKAGES = ("whosmailing-app", "whosmailing-cli")
LICENSE_FILE_RE = re.compile(r"^(licen[cs]e|copying|notice|unlicense)([-_. ].*)?$", re.IGNORECASE)
MAX_LICENSE_BYTES = 256 * 1024
UI_PACKAGE_LOCK = "app/package-lock.json"
UI_MODULES = "app/node_modules"

# (SPDX id, what the notice is about, a phrase that must occur in the license texts, written in lower case with
# single spaces).
REQUIRED = (
    ("MPL-2.0", "mozilla public license version 2.0"),
    ("Unicode-3.0", "unicode license v3"),
    ("CDLA-Permissive-2.0", "community data license agreement"),
    ("OFL-1.1", "sil open font license"),
)

HEADER = """# Third-party notices

WhosMailing is free software under the GNU Affero General Public License, version 3 only (the file `LICENSE`). This
program includes the third-party software listed below. Each package keeps its own license, copied here from the
package itself. The corresponding source of WhosMailing is described in `SOURCE.txt`.

## Notices that need a word of their own

- **MPL-2.0.** The Public Suffix List data compiled into the `psl` crate is distributed under the Mozilla Public License
  2.0; its source is `https://github.com/publicsuffix/list`. `option-ext`, `cssparser`, `cssparser-macros`,
  `dtoa-short` and `selectors` are also MPL-2.0 and are used unmodified; their source is on crates.io and the license
  text is `https://mozilla.org/MPL/2.0/` (the text is also reproduced below).
- **Unicode-3.0.** The ICU4X crates and `unicode-normalization` carry data under the Unicode License v3.
- **CDLA-Permissive-2.0.** `webpki-roots` carries Mozilla's list of certificate authorities under the Community Data
  License Agreement, Permissive, Version 2.0.
- **OFL-1.1.** The Inter font (`@fontsource-variable/inter`) is bundled in the user interface under the SIL Open Font
  License 1.1.
"""


class NoticeError(Exception):
    """A tool that cannot run or an input that cannot be read (exit code 2)."""


@dataclass(frozen=True)
class Package:
    """One third-party package of a release graph."""

    ecosystem: str  # "cargo" or "npm"
    name: str
    version: str
    license: str  # the SPDX expression the package declares ("" when none)
    directory: Path | None  # where its files are (None when they are not on disk)
    license_file: str = ""  # the `license-file` of a Cargo manifest, relative to `directory`

    @property
    def label(self) -> str:
        """`name version`."""
        return f"{self.name} {self.version}"


@dataclass
class Result:
    """What the generator produced."""

    text: str = ""
    problems: list[str] = field(default_factory=list)


# --- reading the Rust graph ------------------------------------------------------------------------------------


def host_triple() -> str:
    """The host target triple, from `rustc -vV`."""
    try:
        out = subprocess.run(["rustc", "-vV"], capture_output=True, check=True).stdout.decode("utf-8", "replace")
    except (OSError, subprocess.CalledProcessError):
        raise NoticeError("rustc is not available") from None
    for line in out.splitlines():
        if line.startswith("host:"):
            return line.split(":", 1)[1].strip()
    raise NoticeError("rustc -vV printed no host triple")


def cargo_metadata(root: Path, triple: str) -> dict:
    """`cargo metadata` of the workspace for `triple`, offline and locked (the lockfile is never changed)."""
    command = ["cargo", "metadata", "--format-version", "1", "--offline", "--locked", "--filter-platform", triple]
    try:
        done = subprocess.run(command, cwd=root, capture_output=True, check=False)
    except OSError:
        raise NoticeError("cargo is not available") from None
    if done.returncode != 0:
        raise NoticeError("`cargo metadata --offline --locked` failed (is the registry cache complete?)")
    try:
        return json.loads(done.stdout.decode("utf-8"))
    except ValueError:
        raise NoticeError("`cargo metadata` printed something that is not JSON") from None


def shipped_cargo_packages(metadata: dict, roots: tuple[str, ...] = ROOT_PACKAGES) -> list[Package]:
    """The non-workspace packages reachable from `roots` by normal or build dependencies, sorted by name and version."""
    by_id = {p["id"]: p for p in metadata.get("packages", [])}
    nodes = {n["id"]: n for n in metadata.get("resolve", {}).get("nodes", [])}
    members = set(metadata.get("workspace_members", []))
    start = [pid for pid, p in by_id.items() if p["name"] in roots and pid in members]
    seen: set[str] = set()
    stack = list(start)
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dep in nodes.get(current, {}).get("deps", []):
            kinds = {k.get("kind") for k in dep.get("dep_kinds", [])}
            if kinds & {None, "build"}:
                stack.append(dep["pkg"])
    found = []
    for pid in seen:
        package = by_id.get(pid)
        if package is None or pid in members:
            continue
        found.append(
            Package(
                ecosystem="cargo",
                name=package["name"],
                version=package["version"],
                license=package.get("license") or "",
                directory=Path(package["manifest_path"]).parent,
                license_file=package.get("license_file") or "",
            )
        )
    return sorted(found, key=lambda p: (p.name, p.version))


# --- reading the UI packages -----------------------------------------------------------------------------------


def shipped_npm_packages(root: Path) -> list[Package]:
    """The production packages of `app/package-lock.json` (no `dev` entry), with their folders in `node_modules`."""
    try:
        lock = json.loads((root / UI_PACKAGE_LOCK).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        raise NoticeError(f"{UI_PACKAGE_LOCK} cannot be read") from None
    found = []
    for key, entry in lock.get("packages", {}).items():
        if not key or entry.get("dev") or entry.get("link"):
            continue
        name = key.rsplit("node_modules/", 1)[-1]
        folder = root / "app" / key
        found.append(
            Package(
                ecosystem="npm",
                name=name,
                version=str(entry.get("version", "")),
                license=str(entry.get("license", "")),
                directory=folder if folder.is_dir() else None,
            )
        )
    return sorted(found, key=lambda p: (p.name, p.version))


# --- license texts ---------------------------------------------------------------------------------------------


def find_license_files(directory: Path | None, declared: str = "") -> list[Path]:
    """The license files directly inside `directory` (and the manifest's `license-file`), sorted by name."""
    if directory is None or not directory.is_dir():
        return []
    files = {
        child
        for child in directory.iterdir()
        if child.is_file() and LICENSE_FILE_RE.match(child.name) and child.stat().st_size <= MAX_LICENSE_BYTES
    }
    if declared and not declared_outside(directory, declared):
        path = directory / declared
        if path.is_file() and path.stat().st_size <= MAX_LICENSE_BYTES:
            files.add(path)
    return sorted(files, key=lambda p: p.name)


def declared_outside(directory: Path | None, declared: str) -> bool:
    """Whether a manifest's `license-file` leaves the package folder (`..`, an absolute path, a link out): such a path is
    never read, so a manifest cannot make the notices copy a file of this machine."""
    if directory is None or not declared:
        return False
    try:
        resolved = (directory / declared).resolve()
        return not resolved.is_relative_to(directory.resolve())
    except (OSError, ValueError):
        return True


def normalize(text: str) -> str:
    """A text with Unix newlines and no trailing blanks: what two copies of one license have in common."""
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    return "\n".join(lines).strip("\n")


def read_text(path: Path) -> str:
    """A license file as text (bytes that are not UTF-8 are replaced, never an error)."""
    return normalize(path.read_bytes().decode("utf-8", errors="replace"))


def texts_of(package: Package, extra_dir: Path) -> list[str]:
    """Every license text of a package: its files, else the hand-written `notices_extra/<name>.txt`."""
    texts = [read_text(path) for path in find_license_files(package.directory, package.license_file)]
    texts = [t for t in texts if t]
    if texts:
        return texts
    extra = extra_dir / f"{package.name}.txt"
    if extra.is_file():
        text = read_text(extra)
        return [text] if text else []
    return []


def squash(text: str) -> str:
    """Lower case with single spaces: the form the required phrases are searched in."""
    return " ".join(text.lower().split())


def missing_required(all_text: str) -> list[str]:
    """The SPDX ids of the required notices whose phrase is absent from `all_text`."""
    haystack = squash(all_text)
    return [spdx for spdx, phrase in REQUIRED if phrase not in haystack]


# --- assembling ------------------------------------------------------------------------------------------------


def build(packages: list[Package], extra_dir: Path = EXTRA_DIR) -> Result:
    """The notices text for `packages` and the problems found (a missing text, a missing required notice)."""
    result = Result()
    groups: dict[str, tuple[str, list[str]]] = {}  # digest -> (text, packages that carry it)
    for package in packages:
        if declared_outside(package.directory, package.license_file):
            result.problems.append(f"{package.ecosystem} package {package.label}: its license-file points outside the package folder and was not read")
        texts = texts_of(package, extra_dir)
        if not texts:
            result.problems.append(
                f"{package.ecosystem} package {package.label} ({package.license or 'no license declared'}) has no license "
                f"file and no scripts/notices_extra/{package.name}.txt"
            )
            continue
        for text in texts:
            digest = hashlib.sha256(text.encode("utf-8")).hexdigest()
            groups.setdefault(digest, (text, []))[1].append(package.label)
    ordered = sorted(groups.values(), key=lambda g: (-len(g[1]), g[1][0]))
    all_text = "\n".join(text for text, _ in ordered)
    for spdx in missing_required(all_text):
        result.problems.append(f"the required {spdx} notice is not in the license texts of the packages")
    lines = [HEADER, "## Packages", ""]
    for package in packages:
        declared = package.license or "(not declared)"
        lines.append(f"- {package.label} ({package.ecosystem}): {declared}")
    lines += ["", "## License texts", ""]
    for number, (text, users) in enumerate(ordered, start=1):
        lines.append(f"### License text {number}")
        lines.append("")
        lines.append("Used by: " + ", ".join(sorted(set(users))) + ".")
        lines += ["", "~~~~text", text, "~~~~", ""]
    result.text = "\n".join(lines)
    return result


def collect(root: Path = ROOT, extra_dir: Path = EXTRA_DIR) -> Result:
    """Reads both graphs of the repository at `root` and builds the notices."""
    packages = shipped_cargo_packages(cargo_metadata(root, host_triple())) + shipped_npm_packages(root)
    result = build(packages, extra_dir)
    for package in packages:
        if package.ecosystem == "npm" and package.directory is None:
            result.problems.append(f"npm package {package.label} is not installed in {UI_MODULES}: run `make ui-install`")
    return result


def main(argv: list[str]) -> int:
    """Entry point."""
    check_only = "--check" in argv
    rest = [a for a in argv if a != "--check"]
    output = DEFAULT_OUTPUT
    if rest:
        if len(rest) == 2 and rest[0] == "--output":
            output = Path(rest[1])
        else:
            print(__doc__, file=sys.stderr)
            return 2
    try:
        result = collect()
    except NoticeError as error:
        print(f"gen_notices: {error}", file=sys.stderr)
        return 2
    for problem in result.problems:
        print(f"gen_notices: {problem}")
    if result.problems:
        return 1
    if check_only:
        print("gen_notices: every package has a license text and the four required notices are present")
        return 0
    output.parent.mkdir(parents=True, exist_ok=True)
    with open(output, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(result.text)
    print(f"gen_notices: wrote {output} ({len(result.text) // 1024} KiB)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
