#!/usr/bin/env python3
"""`make dist`: build and assemble every artifact this machine can into `dist/` (spec 08 D2, D3, D10, D14), stdlib only.

In order: the release gate (`make release-check`, which refuses a dirty tree), `THIRD-PARTY-NOTICES.md`
(`gen_notices.py`) and the installer's text files (they need no executable), `cargo build --release --locked -p
whosmailing-cli`, then ONE `tauri build` of the UI and the shell: `--bundles nsis` on Windows (`deb` on Linux, `dmg` on macOS;
the bundler downloads its own tool the first time) when an installer is wanted, `--no-bundle` with `--no-installer`. The
portable archive (`WhosMailing-<ver>-<os>-<arch>.zip`, or `.tar.gz` off Windows) is made from the executable that build
leaves, never from a second build of the shell (the bundler would relink it: another timestamp and PDB id). Then the
source archive (`whosmailing-<ver>-source.tar.gz`, from `git archive`), on Windows with `makeappx.exe` the Store package of
`msix.py` (spec 10; in `SHA256SUMS` only with a real identity), `SHA256SUMS`, the size gates of spec 08 section 11
and a record `docs/bench/<date>-dist-<os>-<arch>.json`. Everything is written in `<out>.partial` and renamed to `<out>`
only when every check passed, so a failed run leaves no finished-looking folder. The archive is run by `smoke_dist.py`
unless `--no-smoke`.

Environment (read here, never written to a file that is versioned):
- `WHOSMAILING_REPOSITORY_URL`: the address printed in `SOURCE.txt` and compiled into `whosmailing --version` (it reaches
  the CLI build because cargo inherits the variable). Validated by `validate_repository_url`: exactly https://github.com/<owner>/<repository>, at most 200 bytes,
  printable ASCII, no space, no user information, no query or fragment. An invalid value stops the build. Unset: the
  neutral source text of spec 08 D10 is used, and a reminder is printed.
- `SOURCE_DATE_EPOCH`: the time written in archive entries; default the time of `HEAD`.
- `WHOSMAILING_SIGN_COMMAND` (Windows) and `WHOSMAILING_APPLE_IDENTITY` (macOS): the two switches of a signed build (spec 08
  D3). They are passed to the bundler only when set; this script never invents one. A release of 0.9 does not set them.

Options: `--out DIR` (default `dist`), `--skip-release-check` (a rehearsal on a dirty tree: the result is not a
release), `--no-installer`, `--no-smoke`, `--no-build` (assemble from what is in `target/`; no installer then, the bundler
would rebuild), `--clean-install` (run
`npm ci` first). Exit codes: 0 done, 1 a step or a gate failed, 2 usage or a missing tool.

This script never reads, lists or removes anything under `target/` except the build outputs it names in `target/dist-build/`.
"""

from __future__ import annotations

import datetime
import gzip
import hashlib
import io
import json
import os
import platform
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import time
import zipfile
from pathlib import Path

import check_network_surface
import gen_notices
import set_version

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "dist"
# The release build has its own target folder: path remapping changes the flags of every crate, so building into
# `target/release` would rebuild everything there and disturb a developer's own builds (spec 08 I59).
BUILD_TARGET = ROOT / "target" / "dist-build"
BENCH_DIR = ROOT / "docs" / "bench"

REPOSITORY_ENV = "WHOSMAILING_REPOSITORY_URL"
SIGN_ENV = "WHOSMAILING_SIGN_COMMAND"
APPLE_ENV = "WHOSMAILING_APPLE_IDENTITY"
EPOCH_ENV = "SOURCE_DATE_EPOCH"
MAX_URL_BYTES = 200
ZIP_EPOCH_FLOOR = 315532800  # 1980-01-01, the earliest time a zip entry can hold

MB = 1024 * 1024
# Spec 08 section 11: targets are recorded, gates fail the build.
GATE_EXE_BYTES = 20 * MB  # B1 (target 14 MB)
GATE_ARTIFACT_BYTES = 25 * MB  # B2 (target 12 MB)
TARGET_EXE_BYTES = 14 * MB
TARGET_ARTIFACT_BYTES = 12 * MB
GATE_VERSION_MS = 100

NEUTRAL_SOURCE_LINE = (
    "The corresponding source of this exact version is the archive {archive} distributed with this program; "
    "ask whoever gave you this program for it."
)
SOURCE_TEXT = """WhosMailing {version}

WhosMailing is free software under the GNU Affero General Public License, version 3 only (see LICENSE).

{source_line}

If you pass this program on, pass the source archive with it (AGPL-3.0, sections 4 to 6).
Third-party software and its licenses: THIRD-PARTY-NOTICES.md.
"""
README_FILE = Path(__file__).with_name("dist_readme.txt")  # the text of the archives' `README.txt`, `{version}` is the placeholder

# The app keeps the name cargo gives it: `WhosMailing.exe` and the CLI's `whosmailing.exe` are one name on NTFS, so the two
# cannot share a folder (spec 08 D1 says to rename; that would make the archive unextractable on Windows).
APP_NAME = "whosmailing-app"
CLI_NAME = "whosmailing"


class DistError(Exception):
    """A step or a gate that failed; the text says which."""


# Spec 08 I48 and the orchestrator's decision: the one closed list of text files that sit at the root of the install
# folder (the installer) and of the portable archive. The versioned `tauri.conf.json` keeps no `bundle.resources`
# (check 9 of `check_network_surface.py`); the installer gets this list only through the `--config` override below.
# The languages of the app are the files of the native window (a shell test keeps them equal to `UiLanguage::ALL`); the
# guide names are derived from their codes, never from a listing of `docs/`, so the list stays closed (I48, I52).
NATIVE_LOCALE_DIR = ROOT / "app" / "src-tauri" / "locale"
GUIDES = ("GOOGLE-SETUP", "USER-GUIDE")
LANGUAGE_RS = ROOT / "crates" / "bridge" / "src" / "language.rs"  # the source of truth for the codes (spec 12 D1)


def declared_codes(source: Path = LANGUAGE_RS) -> tuple[str, ...]:
    """The codes of the one `ui_languages! { Variant => "code", ... }` of `source`, sorted.

    Raises `DistError` when there is not exactly one such list, or it holds anything else."""
    found = re.findall(r"^ui_languages!\s*\{([^{}]*)\}", source.read_text(encoding="utf-8"), re.MULTILINE)
    entry = r'\s*[A-Z][A-Za-z0-9]*\s*=>\s*"([a-z]{2,3}(?:-[a-z]{2,4})?)"\s*'
    if len(found) != 1 or not re.fullmatch(f"{entry}(?:,{entry})*,?\\s*", found[0]):
        raise DistError(f"no readable `ui_languages!` list in {source.name}")
    return tuple(sorted(re.findall(entry, found[0])))


def language_codes(folder: Path = NATIVE_LOCALE_DIR, source: Path = LANGUAGE_RS) -> tuple[str, ...]:
    """The codes of `<code>.json` in `folder`, sorted.

    Raises `DistError` on a name that is no code, without `en`, or on a code that `source` does not declare."""
    codes = tuple(sorted(path.stem for path in folder.glob("*.json")))
    wrong = [code for code in codes if not re.fullmatch(r"[a-z]{2,3}(-[a-z]{2,4})?", code)]
    if wrong or "en" not in codes:
        raise DistError(f"the locale folder of the shell is not a list of languages: {', '.join(wrong) or 'no en.json'}")
    unknown = sorted(set(codes) - set(declared_codes(source)))
    if unknown:
        raise DistError(f"a locale file of the shell names no language of {source.name}: {', '.join(unknown)}")
    return codes


def guide_name(guide: str, code: str) -> str:
    """The file of `guide` in the language `code`: no suffix for English, `.<code>` for the others (spec 12 D11)."""
    return f"{guide}.md" if code == "en" else f"{guide}.{code}.md"


def guide_problems(docs: Path, codes: tuple[str, ...]) -> list[str]:
    """What is wrong with the guides of `codes` in `docs`: one is absent, or is a copy of the English one."""
    problems = []
    for guide in GUIDES:
        english = docs / guide_name(guide, "en")
        for code in codes:
            path = docs / guide_name(guide, code)
            if not path.is_file():
                problems.append(f"{path.name} is missing")
            elif code != "en" and english.is_file() and path.read_text(encoding="utf-8").split() == english.read_text(encoding="utf-8").split():
                problems.append(f"{path.name} is the English guide, not a translation")
    return problems


LANGUAGE_CODES = language_codes()
GUIDE_FILES = tuple(sorted(guide_name(guide, code) for guide in GUIDES for code in LANGUAGE_CODES))
INSTALL_TEXT_FILES = ("LICENSE", "THIRD-PARTY-NOTICES.md", "SOURCE.txt", *GUIDE_FILES)
PARTIAL_SUFFIX = ".partial"  # `<out>.partial`: where a run writes until every check has passed
STAGE_FOLDER = "stage"  # `<out>/stage/`: where these files are gathered for the bundler (spec 08 5.3)


# --- small pure helpers (unit-tested) ----------------------------------------------------------------------------


# The one shape of the repository address (S10-10): GitHub's own characters, nothing after the repository name.
GITHUB_ADDRESS = re.compile(r"https://github\.com/[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})/(?!\.{1,2}\Z)(?![^/]*\.\.)[A-Za-z0-9._-]{1,100}")


def validate_repository_url(value: str | None) -> str | None:
    """The repository URL when valid, `None` when unset or empty. Raises `DistError` when it is set and is not exactly
    `https://github.com/<owner>/<repository>`; the message never holds the value."""
    if value is None or value == "":
        return None
    if len(value) > MAX_URL_BYTES or GITHUB_ADDRESS.fullmatch(value) is None or value.lower().endswith(".git"):
        raise DistError(f"{REPOSITORY_ENV} is not usable: it must be exactly https://github.com/<owner>/<repository>")
    return value


def address_patterns(url: str) -> tuple[re.Pattern[bytes], ...]:
    """`url` in UTF-8 and in UTF-16LE, only where the next character cannot make it a longer address."""
    more = rb"[A-Za-z0-9._%~-]"
    return (
        re.compile(re.escape(url.encode("utf-8")) + rb"(?!" + more + rb")"),
        re.compile(re.escape(url.encode("utf-16-le")) + rb"(?!" + more + rb"\x00)"),
    )


def source_text(version: str, repository_url: str | None) -> str:
    """`SOURCE.txt`: the neutral offer, plus the repository line when a URL was injected (a convenience, not the offer)."""
    archive = f"whosmailing-{version}-source.tar.gz"
    lines = [NEUTRAL_SOURCE_LINE.format(archive=archive)]
    if repository_url:
        lines.append(f"Repository (a convenience for copies of this program; the archive above is the offer): {repository_url}")
        lines.append(f"Tag: v{version}")
    return SOURCE_TEXT.format(version=version, source_line="\n".join(lines))


def readme_text(version: str, codes: tuple[str, ...] = LANGUAGE_CODES) -> str:
    """`README.txt` of the archive; `{translations}` becomes one line per language that has its own guides."""
    lines = [
        f"  {', '.join(guide_name(guide, code) for guide in GUIDES)}   the same guides, language {code}"
        for code in codes
        if code != "en"
    ]
    text = README_FILE.read_text(encoding="utf-8")
    return text.replace("{version}", version).replace("{translations}", "\n".join(lines))


def host_os() -> str:
    """`windows`, `linux` or `macos`."""
    system = platform.system().lower()
    return {"darwin": "macos"}.get(system, system if system in ("windows", "linux") else system)


def host_arch() -> str:
    """`x86_64` or `aarch64` (or the raw machine name)."""
    machine = platform.machine().lower()
    return {"amd64": "x86_64", "x86_64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}.get(machine, machine)


def sha256_bytes(data: bytes) -> str:
    """Hex SHA-256 of `data`."""
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    """Hex SHA-256 of a file, read in blocks."""
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def sums_text(entries: dict[str, str]) -> str:
    """`SHA256SUMS` text (`<hex>  <name>` per line, sorted by name, binary-mode marker `*` not used)."""
    return "".join(f"{digest}  {name}\n" for name, digest in sorted(entries.items()))


def zip_time(epoch: int) -> tuple[int, int, int, int, int, int]:
    """The `date_time` of a zip entry for a Unix time (never before 1980, seconds rounded to even by zip)."""
    moment = datetime.datetime.fromtimestamp(max(epoch, ZIP_EPOCH_FLOOR), datetime.timezone.utc)
    return (moment.year, moment.month, moment.day, moment.hour, moment.minute, moment.second - moment.second % 2)


def write_zip(target: Path, files: dict[str, Path | bytes], epoch: int, prefix: str, executable: frozenset[str] = frozenset()) -> None:
    """A zip with the entries under `prefix/` sorted by name, one fixed time, fixed permissions and deflate: same input, same bytes."""
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name in sorted(files):
            source = files[name]
            data = source if isinstance(source, bytes) else source.read_bytes()
            info = zipfile.ZipInfo(f"{prefix}/{name}", date_time=zip_time(epoch))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = (0o755 if name in executable else 0o644) << 16
            archive.writestr(info, data)


def write_targz(target: Path, files: dict[str, Path | bytes], epoch: int, prefix: str, executable: frozenset[str] = frozenset()) -> None:
    """A `.tar.gz` with the entries sorted, one fixed time, no owner names and no gzip timestamp."""
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", format=tarfile.PAX_FORMAT) as archive:
        for name in sorted(files):
            source = files[name]
            data = source if isinstance(source, bytes) else source.read_bytes()
            info = tarfile.TarInfo(f"{prefix}/{name}")
            info.size = len(data)
            info.mtime = epoch
            info.mode = 0o755 if name in executable else 0o644
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            archive.addfile(info, io.BytesIO(data))
    with open(target, "wb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0, compresslevel=9) as packed:
        packed.write(buffer.getvalue())


def archive_contents(version: str, exe_dir: Path, notices: Path, source_txt: str, windows: bool) -> dict[str, Path | bytes]:
    """The files of the portable archive: name inside the archive -> file on disk or bytes (I48: licenses always)."""
    suffix = ".exe" if windows else ""
    return {
        f"{APP_NAME}{suffix}": exe_dir / f"{APP_NAME}{suffix}",
        f"{CLI_NAME}{suffix}": exe_dir / f"{CLI_NAME}{suffix}",
        "LICENSE": ROOT / "LICENSE",
        "THIRD-PARTY-NOTICES.md": notices,
        "SOURCE.txt": source_txt.encode("utf-8"),
        "README.txt": readme_text(version).encode("utf-8"),
        **{name: ROOT / "docs" / name for name in GUIDE_FILES},
    }


def with_inner_sums(files: dict[str, Path | bytes]) -> dict[str, Path | bytes]:
    """`files` plus the `SHA256SUMS` of the other entries (the archive's own, spec 08 D1)."""
    sums = {name: sha256_bytes(src if isinstance(src, bytes) else src.read_bytes()) for name, src in files.items()}
    return {**files, "SHA256SUMS": sums_text(sums).encode("utf-8")}


def missing_license_files(names: set[str]) -> list[str]:
    """The entries of the closed list (`INSTALL_TEXT_FILES`) that an artifact, archive or installer, lacks (I48)."""
    return [n for n in INSTALL_TEXT_FILES if n not in names]


def install_resources(staging: Path) -> dict[str, str]:
    """The `bundle.resources` map of the override: staged file -> its name at the root of the install folder."""
    return {str(staging / name): name for name in INSTALL_TEXT_FILES}


def stage_install_files(staging: Path, notices: Path, source_txt: str) -> dict[str, str]:
    """Gathers the files of `INSTALL_TEXT_FILES` in `staging` (created if needed, existing files overwritten, nothing deleted).

    Raises `DistError` when a guide is missing or untranslated, or a file is empty."""
    problems = guide_problems(ROOT / "docs", LANGUAGE_CODES)
    if problems:
        raise DistError("; ".join(problems))
    staging.mkdir(parents=True, exist_ok=True)
    sources: dict[str, Path | bytes] = {
        "LICENSE": ROOT / "LICENSE",
        "THIRD-PARTY-NOTICES.md": notices,
        "SOURCE.txt": source_txt.encode("utf-8"),
        **{name: ROOT / "docs" / name for name in GUIDE_FILES},
    }
    for name in INSTALL_TEXT_FILES:
        source = sources[name]
        data = source if isinstance(source, bytes) else source.read_bytes()
        if not data.strip():
            raise DistError(f"{name} is empty: the installer would carry an empty file")
        (staging / name).write_bytes(data)
    return install_resources(staging)


def size_problems(sizes: dict[str, int], windows: bool = True) -> list[str]:
    """The gates B1 and B2 over `{artifact name: bytes}`; an empty list means every gate holds."""
    problems = []
    for name, size in sizes.items():
        if size == 0:
            problems.append(f"{name} is empty")
        elif name.startswith(APP_NAME) and size > GATE_EXE_BYTES:
            problems.append(f"{name} is {size / MB:.1f} MB, over the {GATE_EXE_BYTES // MB} MB gate (B1)")
        elif name.endswith((".zip", ".tar.gz", "-setup.exe", ".deb", ".dmg")) and "source" not in name and size > GATE_ARTIFACT_BYTES:
            problems.append(f"{name} is {size / MB:.1f} MB, over the {GATE_ARTIFACT_BYTES // MB} MB gate (B2)")
    return problems


def bench_record(version: str, sizes: dict[str, int], version_ms: float | None, smoke: str, when: datetime.date) -> dict:
    """The JSON of `docs/bench/<date>-dist-<os>-<arch>.json`."""
    return {
        "date": when.isoformat(),
        "version": version,
        "os": host_os(),
        "arch": host_arch(),
        "sizesBytes": dict(sorted(sizes.items())),
        "targets": {
            "exeBytes": TARGET_EXE_BYTES,
            "artifactBytes": TARGET_ARTIFACT_BYTES,
            "versionMs": GATE_VERSION_MS,
        },
        "versionMs": None if version_ms is None else round(version_ms, 1),
        "smoke": smoke,
    }


# --- builder paths (spec 08 I59, S8-1) ----------------------------------------------------------------------------

REMAP_ROOT = "/whosmailing"
REMAP_CARGO = "/cargo"
REMAP_TOOLCHAIN = "/toolchain"
REMAP_HOME = "/home"
MIN_USER_NAME = 3  # a shorter name is only searched inside a full home path, where it cannot be confused with a letter


def home_folders() -> list[str]:
    """The user's home folder as the environment and Python spell it (no duplicates); computed, never written down."""
    found: list[str] = []
    for text in (os.path.expanduser("~"), os.environ.get("USERPROFILE", ""), os.environ.get("HOME", "")):
        if text and text not in found and text != "~":
            found.append(text)
    return found


def user_names(homes: list[str]) -> list[str]:
    """The OS user name and the last component of each home folder."""
    import getpass

    names: list[str] = []
    try:
        names.append(getpass.getuser())
    except (OSError, KeyError, ImportError):
        pass
    names += [Path(h).name for h in homes]
    return sorted({n for n in names if n})


def remap_pairs(root: Path, cargo_home: Path, sysroot: Path, homes: list[str]) -> list[tuple[str, str]]:
    """`(from, to)` for `--remap-path-prefix`, most general first: rustc applies the last one that matches."""
    pairs = [(h, REMAP_HOME) for h in homes]
    pairs += [(str(cargo_home), REMAP_CARGO), (str(sysroot), REMAP_TOOLCHAIN), (str(root), REMAP_ROOT)]
    seen: set[str] = set()
    return [(a, b) for a, b in pairs if a and not (a in seen or seen.add(a))]


def rustflags(pairs: list[tuple[str, str]], windows_msvc: bool, existing: list[str]) -> list[str]:
    """The flags to add to `CARGO_ENCODED_RUSTFLAGS`: the remaps, and the PDB name only (no path) in a Windows binary."""
    flags = list(existing)
    for source, target in pairs:
        flags.append(f"--remap-path-prefix={source}={target}")
    if windows_msvc:
        flags += ["-C", "link-arg=/PDBALTPATH:%_PDB%"]
    return flags


def c_flags(pairs: list[tuple[str, str]], windows_msvc: bool) -> str:
    """Flags for the C compiler of the C dependencies (`CFLAGS`): the same prefixes, in the dialect of the compiler.

    The C build scripts split the variable on white space, so a prefix that holds a space (the repository, in a folder
    with a space in its name) cannot be passed; the registry sources that hold the C code are under the home folder, which
    is passed."""
    usable = [(source, target) for source, target in pairs if not any(c.isspace() for c in source)]
    if windows_msvc:
        return " ".join(f"/d1trimfile:{source}" for source, _ in usable)
    return " ".join(f"-ffile-prefix-map={source}={target}" for source, target in usable)


def build_env(windows: bool) -> dict[str, str]:
    """The environment of every build step: a private target folder, remapped paths, and the user's other flags kept."""
    env = dict(os.environ)
    cargo_home = Path(env.get("CARGO_HOME") or Path(os.path.expanduser("~")) / ".cargo")
    sysroot = Path(capture(["rustc", "--print", "sysroot"]).strip())
    pairs = remap_pairs(ROOT, cargo_home, sysroot, home_folders())
    existing: list[str] = []
    if env.get("CARGO_ENCODED_RUSTFLAGS"):
        existing = env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
    elif env.get("RUSTFLAGS"):
        existing = env["RUSTFLAGS"].split()
    msvc = windows and "msvc" in capture(["rustc", "-vV"])
    # The repository path holds a space, so the flags travel in the encoded variable (separator U+001F).
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(rustflags(pairs, msvc, existing))
    env.pop("RUSTFLAGS", None)
    c = c_flags(pairs, msvc)
    for key in ("CFLAGS", "CXXFLAGS", "AWS_LC_SYS_CFLAGS"):
        env[key] = f"{env.get(key, '')} {c}".strip()
    env["CARGO_TARGET_DIR"] = str(BUILD_TARGET)
    return env


def cli_env(env: dict[str, str], windows: bool) -> dict[str, str]:
    """The environment of the CLI's release build: on Windows, `env` plus a statically linked C runtime, in its own target
    folder (other flags would otherwise rebuild the shell's dependencies each time). Elsewhere `env` itself.

    The shell gets the same through `tauri-build` (`staticVCRuntime`, on by default); nothing does it for the CLI, which
    then needs `VCRUNTIME140.dll` and does not start on a Windows without the Visual C++ redistributable."""
    if not windows:
        return env
    flags = [f for f in env.get("CARGO_ENCODED_RUSTFLAGS", "").split("\x1f") if f]
    return {
        **env,
        "CARGO_ENCODED_RUSTFLAGS": "\x1f".join([*flags, "-C", "target-feature=+crt-static"]),
        "CARGO_TARGET_DIR": str(BUILD_TARGET / "cli"),
    }


USERS_FOLDERS = ("users", "home")  # the folder names under which a bare user name is a home folder


def short_forms(folders: list[str]) -> list[str]:
    """The 8.3 short spelling of each folder that has one (Windows, `GetShortPathNameW`, computed at run time)."""
    if os.name != "nt":
        return []
    import ctypes

    found = []
    for folder in folders:
        buffer = ctypes.create_unicode_buffer(1024)
        length = ctypes.windll.kernel32.GetShortPathNameW(folder, buffer, 1024)  # type: ignore[attr-defined]
        if 0 < length < 1024 and buffer.value and buffer.value.lower() != folder.lower():
            found.append(buffer.value)
    return found


def case_variants(text: str) -> set[str]:
    """`text` in the cases a path can be spelled in; a non-ASCII letter has its own bytes in each case."""
    return {text, text.lower(), text.upper(), text.title(), text.capitalize(), text.casefold()}


def path_spellings(folder: str) -> set[str]:
    """A folder as a path: both slashes, and percent-encoded (a `file:` URL, a log line)."""
    from urllib.parse import quote

    forward = folder.replace("\\", "/")
    backward = folder.replace("/", "\\")
    spellings = {folder, forward, backward}
    for form, safe in ((forward, "/"), (forward, "/:"), (forward, ""), (backward, "")):
        spellings.add(quote(form, safe=safe))
    return spellings


def leak_needles(homes: list[str], names: list[str]) -> list[bytes]:
    """Byte patterns of the home folders and of the user names, UTF-8 and UTF-16LE, both slashes, percent-encoded, in the
    cases a name can be spelled in. ASCII letters are lower-cased (the scan lower-cases the data the same way).

    A name is searched between separators, and at the end of a path only after a users folder (`\\Users\\<name>`,
    `/home/<name>`), where it cannot be confused with a word. A name shorter than `MIN_USER_NAME` is searched in full
    home folders only."""
    from urllib.parse import quote

    texts: set[str] = set()
    for home in homes:
        for variant in case_variants(home):
            texts |= path_spellings(variant)
    for name in names:
        if len(name) < MIN_USER_NAME:
            continue
        for spelled in case_variants(name) | {quote(v, safe="") for v in case_variants(name)}:
            for left in ("\\", "/"):
                texts.update(f"{left}{spelled}{right}" for right in ("\\", "/"))
                texts.update(f"{left}{users}{left}{spelled}" for users in USERS_FOLDERS)
    needles: set[bytes] = set()
    for text in texts:
        needles.add(text.encode("utf-8").lower())
        needles.add(text.encode("utf-16-le").lower())
    return sorted(needles)


def builder_needles() -> list[bytes]:
    """The needles for the machine this runs on, with the short (8.3) spelling of the home folder; computed, never written down."""
    homes = home_folders()
    shorts = short_forms(homes)
    return leak_needles(homes + shorts, user_names(homes + shorts))


# The files meant to hold the repository address: its owner's handle may hold the builder's user name.
ADDRESS_CARRIERS = frozenset({"SOURCE.txt", "README.txt", APP_NAME, CLI_NAME, f"{APP_NAME}.exe", f"{CLI_NAME}.exe"})


def allowed_in(name: str) -> tuple[re.Pattern[bytes], ...]:
    """What the scan of the file or archive member `name` lets pass: the value of `REPOSITORY_ENV` as a whole address
    (`address_patterns`), in a file of `ADDRESS_CARRIERS`; nothing elsewhere or when the value is not valid."""
    url = os.environ.get(REPOSITORY_ENV)
    if not url or name.rsplit("/", 1)[-1] not in ADDRESS_CARRIERS:
        return ()
    try:
        validate_repository_url(url)
    except DistError:
        return ()
    return address_patterns(url)


def count_leaks(data: bytes, needles: list[bytes], allowed: tuple[re.Pattern[bytes], ...] = ()) -> int:
    """How many times a needle occurs in `data` (case-insensitive for ASCII), the addresses of `allowed` set aside."""
    for address in allowed:
        data = address.sub(b"\x01", data)
    low = data.lower()
    return sum(low.count(n) for n in needles)


def artifact_leaks(path: Path, needles: list[bytes]) -> list[tuple[str, int]]:
    """`(name, count)` for the file, or for each member of a zip or tar archive, that holds a needle. Never the text itself."""
    found: list[tuple[str, int]] = []
    name = path.name.lower()
    if name.endswith((".zip", ".msix")):
        with zipfile.ZipFile(path) as archive:
            for info in archive.infolist():
                if not info.is_dir():
                    count = count_leaks(archive.read(info), needles, allowed_in(info.filename))
                    if count:
                        found.append((f"{path.name}!{info.filename}", count))
    elif name.endswith((".tar.gz", ".tgz", ".tar")):
        with tarfile.open(path) as archive:
            for member in archive:
                handle = archive.extractfile(member) if member.isfile() else None
                if handle is not None:
                    count = count_leaks(handle.read(), needles, allowed_in(member.name))
                    if count:
                        found.append((f"{path.name}!{member.name}", count))
    else:
        count = count_leaks(path.read_bytes(), needles, allowed_in(path.name))
        if count:
            found.append((path.name, count))
    return found


def leak_problems(out: Path, needles: list[bytes]) -> list[str]:
    """Every file of `out` (and member of every archive) that holds the builder's home folder or user name (I59)."""
    problems = []
    for path in sorted(p for p in out.rglob("*") if p.is_file()):
        for name, count in artifact_leaks(path, needles):
            problems.append(f"{path.parent.relative_to(out).as_posix() + '/' if path.parent != out else ''}{name}: {count} occurrence(s) of the builder's home folder or user name (text withheld)")
    return problems


BUNDLE_MARK = re.compile(rb"__TAURI_BUNDLE_TYPE_VAR_[A-Z]{3}")
BUNDLE_MARK_NEUTRAL = b"__TAURI_BUNDLE_TYPE_VAR_???"


def exe_fingerprint(data: bytes) -> tuple[str, str, list[str]]:
    """`(sha256, sha256 with the bundle type neutralised, the bundle types found)` of an executable.

    Tauri's bundler writes the bundle type into the executable it packages: the static string
    `__TAURI_BUNDLE_TYPE_VAR_UNK` of `tauri-utils` becomes `..._NSS` for NSIS (same length, three letters). That is the one
    difference a rebuilt or patched executable may show without being another build."""
    marks = sorted({m.group(0).decode("ascii")[-3:] for m in BUNDLE_MARK.finditer(data)})
    neutral = BUNDLE_MARK.sub(BUNDLE_MARK_NEUTRAL, data)
    return hashlib.sha256(data).hexdigest(), hashlib.sha256(neutral).hexdigest(), marks


def exe_change_problems(before: dict[str, tuple[str, str, list[str]]], after: dict[str, tuple[str, str, list[str]]]) -> tuple[list[str], list[str]]:
    """`(problems, notes)`: an executable that changed after the archive was written is a problem unless only the bundle
    type differs (then it is a note: the executable in the installer is that version, and is scanned after installation)."""
    problems: list[str] = []
    notes: list[str] = []
    for name, (digest, neutral, marks) in sorted(before.items()):
        now = after.get(name)
        if now is None:
            problems.append(f"{name} is gone from the build folder")
        elif now[0] == digest:
            continue
        elif now[1] == neutral:
            notes.append(f"{name}: the bundle type differs ({'/'.join(marks) or 'none'} -> {'/'.join(now[2]) or 'none'}); nothing else differs from the archived copy; the installed copy is scanned by `smoke_dist.py --installer`")
        else:
            problems.append(f"{name} differs from the copy in the archive by more than its bundle type: the archive does not hold the executable that was scanned")
    return problems, notes


def exe_fingerprints(folder: Path, names: list[str]) -> dict[str, tuple[str, str, list[str]]]:
    """`exe_fingerprint` of each named file of `folder`."""
    return {name: exe_fingerprint((folder / name).read_bytes()) for name in names}


def executable_leak_problems(folder: Path, names: list[str], needles: list[bytes]) -> list[str]:
    """Home folder or user name in the executables of the build folder (the version the installer carries)."""
    counts = {name: count_leaks((folder / name).read_bytes(), needles, allowed_in(name)) for name in names}
    return [f"{name} (build folder): {count} occurrence(s) of the builder's home folder or user name (text withheld)" for name, count in counts.items() if count]


# The closed list of DLLs a shipped executable may import: each is part of Windows 10 and 11. The `api-ms-win-crt-*`
# names are the Universal C Runtime, part of Windows; `vcruntime140.dll` and `msvcp140.dll` are not.
WINDOWS_DLLS = frozenset(
    {f"{name}.dll" for name in (
        "advapi32 bcrypt bcryptprimitives combase comctl32 crypt32 dwmapi gdi32 imm32 kernel32 msimg32 ntdll ole32 "
        "oleaut32 psapi shell32 shlwapi user32 ws2_32 api-ms-win-core-synch-l1-2-0 api-ms-win-core-winrt-error-l1-1-0"
    ).split()}
    | {f"api-ms-win-crt-{name}-l1-1-0.dll" for name in "convert environment heap locale math runtime stdio string time utility".split()}
)


def pe_imports(data: bytes) -> list[str]:
    """The names of the DLLs a PE file imports, delay-loaded ones included, lower case and sorted.

    Raises `DistError` when the file is not a PE file or its import tables cannot be followed."""
    try:
        header = struct.unpack_from("<I", data, 0x3C)[0]
        if data[:2] != b"MZ" or data[header : header + 4] != b"PE\0\0":
            raise DistError("not a PE file")
        sections, optional_size = struct.unpack_from("<H", data, header + 6)[0], struct.unpack_from("<H", data, header + 20)[0]
        optional = header + 24
        magic = struct.unpack_from("<H", data, optional)[0]
        if magic not in (0x10B, 0x20B):
            raise DistError("an unknown PE format")
        directories = optional + (112 if magic == 0x20B else 96)
        table = [struct.unpack_from("<IIII", data, optional + optional_size + 40 * i + 8) for i in range(sections)]

        def offset(address: int) -> int:
            for virtual_size, virtual, raw_size, raw in table:
                if virtual <= address < virtual + max(virtual_size, raw_size):
                    return raw + address - virtual
            raise DistError("an address of the import table is outside every section")

        found = set()
        for index, size, name_field in ((1, 20, 12), (13, 32, 4)):  # import and delay-import directories
            address = struct.unpack_from("<I", data, directories + 8 * index)[0]
            position = offset(address) if address else None
            while position is not None:
                name = struct.unpack_from("<I", data, position + name_field)[0]
                if not name:
                    break
                start = offset(name)
                found.add(data[start : data.index(b"\0", start)].decode("ascii").lower())
                position += size
    except (struct.error, ValueError, IndexError):
        raise DistError("the import table cannot be read") from None
    return sorted(found)


def import_problems(executables: dict[str, bytes]) -> list[str]:
    """Every `{name: bytes}` executable that imports a DLL outside `WINDOWS_DLLS`, or cannot be read."""
    problems = []
    for name, data in sorted(executables.items()):
        try:
            imported = pe_imports(data)
        except DistError as error:
            problems.append(f"{name}: {error}")
            continue
        problems += [f"{name} imports {dll}, which is not part of Windows" for dll in imported if dll not in WINDOWS_DLLS]
    return problems


def secret_problems(out: Path) -> list[str]:
    """Check 9 (c) of `check_network_surface.py` on the finished folder (S8-5): realistic secrets in files and archive members."""
    return check_network_surface.dist_findings(out)


# --- the Store package (spec 10) ---------------------------------------------------------------------------------


def probe_problems(out: Path) -> list[str]:
    """A probe executable or package among the artifacts, or inside a binary archive (I84). The source archive is not
    read: it holds the probe's source."""
    def is_probe(name: str) -> bool:
        base = name.rsplit("/", 1)[-1].lower()
        return "probe" in base and base.endswith((".exe", ".msix"))

    problems = []
    for path in sorted(p for p in out.rglob("*") if p.is_file()):
        if is_probe(path.name):
            problems.append(f"{path.name} is a probe file, never a release file")
        elif path.name.lower().endswith((".zip", ".msix")):
            with zipfile.ZipFile(path) as archive:
                problems += [f"{path.name}!{name} is a probe file" for name in archive.namelist() if is_probe(name)]
    return problems


def check_msix_identity(version: str) -> None:
    """Refuses, before the long build, identity variables that `msix.py` would refuse after it (spec 10 D10, D11)."""
    import msix

    try:
        msix.identity_for(version, os.environ)
    except msix.MsixError as error:
        raise DistError(f"msix: {error}") from None


def build_msix(work: Path, archive: Path, version: str) -> tuple[Path, bool] | None:
    """The hook of `msix.py`: the MSIX made from `archive` into `work`, with its layout in a temporary folder.

    Returns `(package, has a placeholder identity)`, or `None` without `makeappx.exe` (said, not a failure). Raises
    `DistError` when the package cannot be made."""
    import tempfile

    import msix

    try:
        if msix.find_makeappx() is None:
            print("dist: makeappx.exe was not found (Windows SDK): no MSIX; every other artifact is made")
            return None
        with tempfile.TemporaryDirectory(prefix="whosmailing-msix-") as scratch:
            built = msix.build_release(archive, work, version, os.environ, Path(scratch) / "layout")
    except msix.MsixError as error:
        raise DistError(f"msix: {error}") from None
    if built.package is None:
        return None
    return built.package, built.placeholder


# --- running things --------------------------------------------------------------------------------------------


CONFIG_FLAGS = ("--config", "-c")  # `tauri build -c` is the short form of `--config`


def describe(command: list[str]) -> str:
    """The command as printed: the value of `--config` and of `-c` (it can hold a signing command, S8-10) is withheld."""
    shown = []
    hide_next = False
    for word in command:
        inline = next((flag for flag in CONFIG_FLAGS if word.startswith(flag + "=")), None)
        if hide_next:
            shown.append("<withheld>")
        elif inline is not None:
            shown.append(f"{inline}=<withheld>")
        else:
            shown.append(word)
        hide_next = not hide_next and word in CONFIG_FLAGS
    return " ".join(shown)


def run(command: list[str], cwd: Path = ROOT, env: dict[str, str] | None = None) -> None:
    """Runs a command, streaming its output; a non-zero exit raises `DistError`."""
    print("dist: $ " + describe(command), flush=True)
    try:
        done = subprocess.run(command, cwd=cwd, env=env, check=False)
    except OSError:
        raise DistError(f"`{command[0]}` is not available") from None
    if done.returncode != 0:
        raise DistError(f"`{describe(command[:3])} ...` failed with exit code {done.returncode}")


def capture(command: list[str], cwd: Path = ROOT) -> str:
    """The stdout of a command as text; a failure raises `DistError`."""
    try:
        done = subprocess.run(command, cwd=cwd, capture_output=True, check=False)
    except OSError:
        raise DistError(f"`{command[0]}` is not available") from None
    if done.returncode != 0:
        raise DistError(f"`{' '.join(command[:3])} ...` failed with exit code {done.returncode}")
    return done.stdout.decode("utf-8", "replace")


def source_epoch() -> int:
    """`SOURCE_DATE_EPOCH` when set, else the commit time of `HEAD`."""
    given = os.environ.get(EPOCH_ENV)
    if given:
        if not given.isdigit():
            raise DistError(f"{EPOCH_ENV} must be a number of seconds")
        return int(given)
    return int(capture(["git", "log", "-1", "--format=%ct", "HEAD"]).strip())


def npm_command() -> list[str]:
    """The `npm` executable (`npm.cmd` on Windows)."""
    found = shutil.which("npm")
    if found is None:
        raise DistError("npm is not available (Node 24 and npm are needed to build the UI)")
    return [found]


def shell_build_command(installer: list[str] | None) -> list[str]:
    """The one `tauri build`: the bundler command when an installer is wanted, else `--no-bundle`."""
    if installer is not None:
        return installer
    return [*npm_command(), "run", "tauri", "--prefix", "app", "--", "build", "--no-bundle"]


def build_shell_and_cli(clean_install: bool, env: dict[str, str], installer: list[str] | None = None) -> None:
    """The cargo release build of the CLI, then the UI and the shell in `BUILD_TARGET` with remapped paths: a single `tauri
    build`, with the bundler (`installer` is its command) or without. The executables in `BUILD_TARGET/release` are the ones
    every artifact carries."""
    windows = host_os() == "windows"
    run(["cargo", "build", "--release", "--locked", "-p", "whosmailing-cli"], env=cli_env(env, windows))
    if windows:  # every later step takes both executables from one folder
        built = BUILD_TARGET / "cli" / "release" / f"{CLI_NAME}.exe"
        if not built.is_file():
            raise DistError(f"{built} is missing: the build did not produce it")
        (BUILD_TARGET / "release").mkdir(parents=True, exist_ok=True)
        shutil.copy2(built, BUILD_TARGET / "release" / built.name)
    npm = npm_command()
    if clean_install or not (ROOT / "app" / "node_modules").is_dir():
        run([*npm, "ci", "--prefix", "app"])
    run(shell_build_command(installer), env=env)


def installer_command(windows: bool, resources: dict[str, str] | None = None) -> tuple[list[str], str]:
    """The bundler command and the folder (under `target/release/bundle`) where its output lands."""
    system = host_os()
    bundle = {"windows": "nsis", "linux": "deb", "macos": "dmg"}.get(system)
    if bundle is None:
        raise DistError(f"no installer is configured for {system}")
    command = [*npm_command(), "run", "tauri", "--prefix", "app", "--", "build", "--bundles", bundle]
    overrides: dict = {"bundle": {"active": True}}
    if resources is not None:
        overrides["bundle"]["resources"] = resources
    sign = os.environ.get(SIGN_ENV)
    if system == "windows" and sign:
        overrides["bundle"]["windows"] = {"signCommand": sign}
    apple = os.environ.get(APPLE_ENV)
    if system == "macos" and apple:
        overrides["bundle"]["macOS"] = {"signingIdentity": apple}
    command += ["--config", json.dumps(overrides, separators=(",", ":"))]
    return command, bundle


def collect_installer(work: Path, folder: str, version: str) -> Path | None:
    """Copies the installer the bundler left in `BUILD_TARGET/release/bundle/<folder>` to `work`; `None` when there is none."""
    produced = sorted((BUILD_TARGET / "release" / "bundle" / folder).glob("*" + {"nsis": ".exe", "deb": ".deb", "dmg": ".dmg"}[folder]))
    produced = [p for p in produced if version in p.name]
    if not produced:
        return None
    target = work / produced[-1].name
    shutil.copy2(produced[-1], target)
    return target


def archive_member(archive: Path, name: str) -> bytes | None:
    """The bytes of the member `name` (below the archive's one top folder) of a zip or tar.gz, or `None`."""
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as packed:
            for member in packed.namelist():
                if member.split("/", 1)[-1] == name and "/" in member:
                    return packed.read(member)
        return None
    with tarfile.open(archive, "r:gz") as packed:
        for member in packed.getmembers():
            if member.isfile() and "/" in member.name and member.name.split("/", 1)[1] == name:
                handle = packed.extractfile(member)
                return handle.read() if handle is not None else None
    return None


def archive_executable_problems(archive: Path, exe_dir: Path, names: list[str]) -> tuple[list[str], list[str]]:
    """`(problems, notes)`: the executables inside the archive must be the files of the build folder (bundle type aside)."""
    inside: dict[str, tuple[str, str, list[str]]] = {}
    problems: list[str] = []
    for name in names:
        data = archive_member(archive, name)
        if data is None:
            problems.append(f"{name} is not in {archive.name}")
        else:
            inside[name] = exe_fingerprint(data)
    found, notes = exe_change_problems(inside, exe_fingerprints(exe_dir, [n for n in names if n in inside]))
    return problems + found, notes


def check_source_tag(version: str, root: Path = ROOT) -> None:
    """Refuses a tag `v<version>` that is not the current commit: the source archive would be made from the tag, and so
    differ from the program built here (and could still publish a file removed since). No tag is fine: `HEAD` is used.

    Raises `DistError`."""
    tag = f"v{version}"
    if tag not in capture(["git", "tag", "--list", tag], cwd=root).split():
        return
    tagged = capture(["git", "rev-parse", f"refs/tags/{tag}^{{commit}}"], cwd=root).strip()
    head = capture(["git", "rev-parse", "HEAD^{commit}"], cwd=root).strip()
    if tagged != head:
        raise DistError(
            f"the tag {tag} exists and is not the current commit: the source archive would not be that of the program. "
            "Move the tag to this commit (only if it was never published), check out the tag, or raise the version"
        )


def build_source_archive(out: Path, version: str) -> Path:
    """`whosmailing-<ver>-source.tar.gz` by `git archive` of the tag `v<ver>` when it exists, else of `HEAD`."""
    revision = "HEAD"
    tags = capture(["git", "tag", "--list", f"v{version}"]).split()
    if f"v{version}" in tags:
        revision = f"v{version}"
    target = out / f"whosmailing-{version}-source.tar.gz"
    run(["git", "archive", "--format=tar.gz", f"--prefix=whosmailing-{version}/", "-o", str(target), revision])
    return target


def version_time_ms(exe: Path) -> float | None:
    """The best of five `--version` runs, in milliseconds (`None` when it cannot run)."""
    best = None
    for _ in range(5):
        started = time.perf_counter()
        try:
            done = subprocess.run([str(exe), "--version"], capture_output=True, check=False, timeout=30)
        except (OSError, subprocess.TimeoutExpired):
            return None
        if done.returncode != 0:
            return None
        elapsed = (time.perf_counter() - started) * 1000
        best = elapsed if best is None else min(best, elapsed)
    return best


def release_gate() -> None:
    """`make release-check` (clean tree, one version, notices, check-net, security, docs); then the strict CHANGELOG rule."""
    make = shutil.which("make")
    if make is None:
        raise DistError("make is not available: run the release gate by hand, then use --skip-release-check")
    run([make, "release-check"])
    problems = set_version.check(ROOT, release=True)
    if problems:
        raise DistError("; ".join(problems))


def parse_args(argv: list[str]) -> tuple[dict[str, bool], Path] | None:
    """The flags and the output folder, or `None` for a usage error."""
    flags = {"--skip-release-check", "--no-installer", "--no-smoke", "--no-build", "--clean-install"}
    chosen = {f: False for f in flags}
    out = DEFAULT_OUT
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg in flags:
            chosen[arg] = True
        elif arg == "--out" and i + 1 < len(argv):
            i += 1
            out = Path(argv[i])
        else:
            return None
        i += 1
    return chosen, out


def main(argv: list[str]) -> int:
    """Entry point."""
    parsed = parse_args(argv)
    if parsed is None:
        print(__doc__, file=sys.stderr)
        return 2
    flags, out = parsed
    try:
        return assemble(flags, out)
    except DistError as error:
        print(f"dist: {error}", file=sys.stderr)
        return 1
    except (gen_notices.NoticeError, set_version.VersionError) as error:
        print(f"dist: {error}", file=sys.stderr)
        return 1


def assemble(flags: dict[str, bool], out: Path) -> int:
    """All the steps of the module text; raises `DistError` on the first failure."""
    repository_url = validate_repository_url(os.environ.get(REPOSITORY_ENV))
    if repository_url is None:
        print(f"dist: {REPOSITORY_ENV} is not set: SOURCE.txt and --version will carry the neutral source text (allowed; the source archive must travel with the build)")
    if not flags["--skip-release-check"]:
        release_gate()
    else:
        print("dist: --skip-release-check: this is a rehearsal, not a release")
    versions = set_version.read_all(ROOT)
    version = versions[set_version.CARGO_TOML]
    if not set_version.is_valid_version(version):
        raise DistError(f"the version `{version}` is not MAJOR.MINOR.PATCH")
    check_source_tag(version)
    windows = host_os() == "windows"
    if windows:
        check_msix_identity(version)
    epoch = source_epoch()
    if out.exists() and any(out.iterdir()):
        raise DistError(f"{out} is not empty: remove it by hand (this script deletes nothing)")
    work = out.with_name(out.name + PARTIAL_SUFFIX)
    if work.exists():
        raise DistError(f"{work} is left from a failed run: remove it by hand (this script deletes nothing)")
    work.mkdir(parents=True)
    env = build_env(windows)
    source_txt = source_text(version, repository_url)

    # the notices and the installer's text files need no executable, so they come first: one `tauri build` then does it all
    notices = work / "THIRD-PARTY-NOTICES.md"
    result = gen_notices.collect()
    if result.problems:
        raise DistError("notices: " + "; ".join(result.problems))
    notices.write_text(result.text, encoding="utf-8", newline="\n")
    want_installer = not flags["--no-installer"] and not flags["--no-build"]
    if not flags["--no-installer"] and flags["--no-build"]:
        print("dist: --no-build: no installer is built (the bundler would rebuild the shell)")
    installer_cmd: list[str] | None = None
    bundle_folder = ""
    if want_installer:
        resources = stage_install_files(work / STAGE_FOLDER, notices, source_txt)
        installer_cmd, bundle_folder = installer_command(windows, resources)
    if not flags["--no-build"]:
        build_shell_and_cli(flags["--clean-install"], env, installer_cmd)
    exe_dir = BUILD_TARGET / "release"
    suffix = ".exe" if windows else ""
    exe_names = [f"whosmailing{suffix}", f"{APP_NAME}{suffix}"]
    for name in exe_names:
        if not (exe_dir / name).is_file():
            raise DistError(f"{exe_dir / name} is missing: the build did not produce it")

    contents = with_inner_sums(archive_contents(version, exe_dir, notices, source_txt, windows))
    missing = missing_license_files(set(contents))
    if missing:
        raise DistError("an artifact would lack " + ", ".join(missing))
    label = f"{host_os()}-{host_arch()}"
    executable = frozenset({APP_NAME, CLI_NAME}) if not windows else frozenset()
    if windows:
        archive = work / f"WhosMailing-{version}-{label}.zip"
        write_zip(archive, contents, epoch, f"WhosMailing-{version}", executable)
    else:
        archive = work / f"WhosMailing-{version}-{label}.tar.gz"
        write_targz(archive, contents, epoch, f"WhosMailing-{version}", executable)
    produced = [archive, build_source_archive(work, version)]
    if want_installer:
        installer = collect_installer(work, bundle_folder, version)
        if installer is None:
            print("dist: the bundler produced no installer (see its output above); the archive is still complete")
        else:
            produced.append(installer)
    package: Path | None = None
    if windows:
        made = build_msix(work, archive, version)
        if made is not None:
            package, placeholder = made
            if not placeholder:
                produced.append(package)  # a placeholder package is never listed in SHA256SUMS (spec 10 D11)

    if windows:
        foreign = import_problems({name: (exe_dir / name).read_bytes() for name in exe_names})
        if foreign:
            raise DistError("a shipped executable would not start on a clean Windows (nothing was finished):\n  " + "\n  ".join(foreign))
    needles = builder_needles()
    leaks = leak_problems(work, needles)
    changed, exe_notes = archive_executable_problems(archive, exe_dir, exe_names)
    for note in exe_notes:
        print(f"dist: note: {note}")
    leaks += changed + executable_leak_problems(exe_dir, exe_names, needles) + probe_problems(work)
    if leaks:
        raise DistError(f"an artifact holds the builder's home folder or user name, or is not the executable that was scanned (nothing was finished: {work.name} is kept for inspection):\n  " + "\n  ".join(leaks))
    sizes = {archive.name: archive.stat().st_size, APP_NAME + suffix: (exe_dir / f"{APP_NAME}{suffix}").stat().st_size}
    sizes.update({p.name: p.stat().st_size for p in produced[1:]})
    if package is not None:
        sizes[package.name] = package.stat().st_size
    problems = size_problems(sizes, windows)
    sums = {p.name: sha256_file(p) for p in [*produced, notices]}
    (work / "SHA256SUMS").write_text(sums_text(sums), encoding="utf-8", newline="\n")

    version_ms = version_time_ms(exe_dir / f"whosmailing{suffix}")
    smoke = "not run"
    if not flags["--no-smoke"] and not problems:
        import smoke_dist

        smoke = "passed" if smoke_dist.main(["--archive", str(archive)]) == 0 else "FAILED"
        if smoke == "FAILED":
            problems.append("smoke_dist.py failed on the archive")
    problems += [f"secret scan of {work.name}/: {finding}" for finding in secret_problems(work)]
    for name, size in sorted(sizes.items()):
        print(f"dist: {name}: {size / MB:.1f} MB")
    if problems:
        for problem in problems:
            print(f"dist: GATE FAILED: {problem}", file=sys.stderr)
        print(f"dist: nothing was finished: the files are in {work} for inspection", file=sys.stderr)
        return 1
    BENCH_DIR.mkdir(parents=True, exist_ok=True)
    record = BENCH_DIR / f"{datetime.date.today().isoformat()}-dist-{label}.json"
    record.write_text(json.dumps(bench_record(version, sizes, version_ms, smoke, datetime.date.today()), indent=2) + "\n", encoding="utf-8", newline="\n")
    if out.exists():
        out.rmdir()  # only reached when it is empty (checked above)
    work.rename(out)
    print(f"dist: wrote {out} and {record.name}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
